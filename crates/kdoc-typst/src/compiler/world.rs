//! In-memory `typst::World` and reusable `FontCollection` (zero filesystem IO
//! during compilation; zero `@preview/*` package network access).

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, RwLock};

use typst::World;
use typst::WorldExt;
use typst::diag::{FileError, FileResult, SourceDiagnostic};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{DiagSpan, FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt};

use crate::escape::posix_clean;
use crate::generator::{SourceFile, SourcePackage};

use super::StructuredDiagnostic;

/// Reusable parsed font collection shared across compilations and worker threads.
pub struct FontCollection {
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
}

impl Default for FontCollection {
    fn default() -> Self {
        Self::new()
    }
}

impl FontCollection {
    /// Creates an empty font collection (call `push_font_bytes` to load fonts on demand).
    pub fn new() -> Self {
        Self {
            book: LazyHash::new(FontBook::new()),
            fonts: Vec::new(),
        }
    }

    /// Creates a font collection preloaded with `typst-assets`'s built-in Latin/Math fonts.
    #[cfg(feature = "embed-default-fonts")]
    pub fn with_embedded_default_fonts() -> Self {
        let mut fc = Self::new();
        for data in typst_assets::fonts() {
            fc.push_font_slice(data);
        }
        fc
    }

    /// Parses all font faces in a `.ttf`, `.otf`, or `.ttc` buffer and appends them.
    /// Returns the number of loaded faces.
    pub fn push_font_bytes(&mut self, bytes: Vec<u8>) -> usize {
        let mut book = FontBook::from_infos(self.fonts.iter().map(|f| f.info().clone()));
        let mut added = 0usize;
        let data = Bytes::new(bytes);
        for font in Font::iter(data) {
            book.push(font.info().clone());
            self.fonts.push(font);
            added += 1;
        }
        if added > 0 {
            self.book = LazyHash::new(book);
        }
        added
    }

    /// Parses all font faces from a static slice without copying bytes.
    pub fn push_font_slice(&mut self, bytes: &'static [u8]) -> usize {
        let mut book = FontBook::from_infos(self.fonts.iter().map(|f| f.info().clone()));
        let mut added = 0usize;
        let data = Bytes::new(bytes);
        for font in Font::iter(data) {
            book.push(font.info().clone());
            self.fonts.push(font);
            added += 1;
        }
        if added > 0 {
            self.book = LazyHash::new(book);
        }
        added
    }

    /// Loads all `.ttf`, `.otf`, `.ttc`, `.otc` font files found under `dirs`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_from_dirs(&mut self, dirs: &[std::path::PathBuf]) -> usize {
        let mut added = 0usize;
        for dir in dirs {
            added += self.load_dir_recursive(dir);
        }
        added
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load_dir_recursive(&mut self, dir: &std::path::Path) -> usize {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return 0;
        };
        let mut added = 0usize;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                added += self.load_dir_recursive(&path);
                continue;
            }
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if matches!(ext.as_str(), "ttf" | "otf" | "ttc" | "otc")
                && let Ok(bytes) = std::fs::read(&path)
            {
                added += self.push_font_bytes(bytes);
            }
        }
        added
    }

    /// Number of loaded font faces.
    pub fn font_count(&self) -> usize {
        self.fonts.len()
    }

    /// Distinct font family names currently loaded in this collection.
    pub fn family_names(&self) -> Vec<String> {
        let mut names = BTreeSet::new();
        for f in &self.fonts {
            names.insert(f.info().family.clone());
        }
        names.into_iter().collect()
    }

    pub fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }

    pub fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }
}

fn normalize_virtual_rel(rel_path: &str) -> String {
    posix_clean(rel_path.trim().replace('\\', "/").trim_start_matches('/'))
}

pub(crate) fn project_file_id(rel_path: &str) -> FileId {
    let clean = normalize_virtual_rel(rel_path);
    RootedPath::new(VirtualRoot::Project, VirtualPath::new(clean).unwrap()).intern()
}

fn parse_cover_date(raw: &str) -> Datetime {
    let parts: Vec<&str> = raw.trim().split('-').collect();
    if parts.len() == 3
        && let (Ok(y), Ok(m), Ok(d)) = (
            parts[0].parse::<i32>(),
            parts[1].parse::<u8>(),
            parts[2].parse::<u8>(),
        )
        && let Some(dt) = Datetime::from_ymd(y, m, d)
    {
        return dt;
    }
    Datetime::from_ymd(2026, 1, 1).expect("valid fallback date")
}

/// Pure in-memory `typst::World` implementation that serves staged files and
/// rejects all external package imports (`VirtualRoot::Package`).
pub struct InMemoryWorld {
    library: LazyHash<Library>,
    fonts: Arc<FontCollection>,
    main_id: RwLock<FileId>,
    files: RwLock<HashMap<FileId, Bytes>>,
    sources: RwLock<HashMap<FileId, Source>>,
    today: Datetime,
}

impl InMemoryWorld {
    /// Seeds a virtual Typst world from a generated `SourcePackage`.
    pub fn from_source_package(
        pkg: &SourcePackage,
        fonts: Arc<FontCollection>,
        cover_date: &str,
    ) -> Self {
        Self::from_files("main.typ", &pkg.main_typst, &pkg.files, fonts, cover_date)
    }

    /// Seeds a virtual Typst world from an entry source string and extra virtual files.
    pub fn from_files(
        main_rel_path: &str,
        main_source: &str,
        extra_files: &[SourceFile],
        fonts: Arc<FontCollection>,
        cover_date: &str,
    ) -> Self {
        let main_id = project_file_id(main_rel_path);
        let mut files = HashMap::with_capacity(extra_files.len() + 1);
        let mut sources = HashMap::new();

        for f in extra_files {
            let clean = normalize_virtual_rel(&f.rel_path);
            if clean == "." || clean.starts_with("..") {
                continue;
            }
            let id = project_file_id(&clean);
            if clean.ends_with(".typ")
                && let Ok(text) = std::str::from_utf8(&f.data)
            {
                let src = Source::new(id, text.to_string());
                files.insert(id, Bytes::from_string(text.to_string()));
                sources.insert(id, src);
            } else {
                files.insert(id, Bytes::new(f.data.clone()));
            }
        }

        let main_src = Source::new(main_id, main_source.to_string());
        files.insert(main_id, Bytes::from_string(main_source.to_string()));
        sources.insert(main_id, main_src);

        Self {
            library: LazyHash::new(Library::default()),
            fonts,
            main_id: RwLock::new(main_id),
            files: RwLock::new(files),
            sources: RwLock::new(sources),
            today: parse_cover_date(cover_date),
        }
    }

    /// Replaces or inserts a virtual `.typ` source file inside this world.
    pub fn set_source(&self, rel_path: &str, text: String) -> FileId {
        let id = project_file_id(rel_path);
        let src = Source::new(id, text.clone());
        self.files
            .write()
            .expect("world files lock")
            .insert(id, Bytes::from_string(text));
        self.sources
            .write()
            .expect("world sources lock")
            .insert(id, src);
        id
    }

    /// Switches the active main compilation entry to an existing virtual file.
    pub fn set_main(&self, rel_path: &str) {
        let id = project_file_id(rel_path);
        *self.main_id.write().expect("world main lock") = id;
    }

    /// Resolves a `DiagSpan` directly to `(normalized_rel_path, 1_based_line)`.
    pub fn resolve_span_location(&self, span: DiagSpan) -> (Option<String>, Option<usize>) {
        let Some(id) = span.id() else {
            return (None, None);
        };
        if !matches!(id.root(), VirtualRoot::Project) {
            return (None, None);
        }
        let path = normalize_virtual_rel(id.vpath().get_with_slash());
        let line = self.range(span).and_then(|r| {
            let src = self.source(id).ok()?;
            src.lines().byte_to_line(r.start).map(|l| l + 1)
        });
        (Some(path), line)
    }

    /// Converts Typst `SourceDiagnostic`s into structured, regex-free diagnostics.
    pub fn convert_diagnostics(
        &self,
        diags: &[SourceDiagnostic],
        severity: &str,
    ) -> Vec<StructuredDiagnostic> {
        diags
            .iter()
            .map(|d| {
                let (path, line) = self.resolve_span_location(d.span);
                StructuredDiagnostic {
                    severity: severity.to_string(),
                    path,
                    line,
                    message: d.message.to_string(),
                    hints: d.hints.iter().map(|h| h.v.to_string()).collect(),
                }
            })
            .collect()
    }
}

impl World for InMemoryWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        self.fonts.book()
    }

    fn main(&self) -> FileId {
        *self.main_id.read().expect("world main lock")
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if !matches!(id.root(), VirtualRoot::Project) {
            return Err(FileError::AccessDenied);
        }
        self.sources
            .read()
            .expect("world sources lock")
            .get(&id)
            .cloned()
            .ok_or_else(|| FileError::NotFound(std::path::PathBuf::from(id.vpath().get_with_slash())))
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if !matches!(id.root(), VirtualRoot::Project) {
            return Err(FileError::AccessDenied);
        }
        self.files
            .read()
            .expect("world files lock")
            .get(&id)
            .cloned()
            .ok_or_else(|| FileError::NotFound(std::path::PathBuf::from(id.vpath().get_with_slash())))
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.font(index)
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        Some(self.today)
    }
}
