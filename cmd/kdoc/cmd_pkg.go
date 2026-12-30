package main

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"time"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer/nativepkg"
)

var (
	pkgIDRegexp     = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$`)
	pkgLocaleRegexp = regexp.MustCompile(`^[A-Za-z]{2,8}(-[A-Za-z0-9]{1,8})*$`)
	pkgSHA256Regexp = regexp.MustCompile(`^[0-9a-f]{64}$`)
)

func runPkg(env ioEnv, args []string) int {
	if len(args) == 0 {
		fmt.Fprintln(env.stderr, "usage: kdoc pkg <verify|unpack|pack> ...")
		return exitUsage
	}
	switch args[0] {
	case "verify":
		return runPkgVerify(env, args[1:])
	case "unpack":
		return runPkgUnpack(env, args[1:])
	case "pack":
		return runPkgPack(env, args[1:])
	case "--help", "-h", "help":
		fmt.Fprintln(env.stdout, "Usage:")
		fmt.Fprintln(env.stdout, "  kdoc pkg verify <file.dfpkg> [--json]")
		fmt.Fprintln(env.stdout, "  kdoc pkg unpack <file.dfpkg> -o <dir> [--json]")
		fmt.Fprintln(env.stdout, "  kdoc pkg pack <dir> -o <out.dfpkg> [--json]")
		return exitOK
	default:
		fmt.Fprintf(env.stderr, "kdoc pkg: unknown subcommand %q (expected verify|unpack|pack)\n", args[0])
		return exitUsage
	}
}

func emitPkgError(env ioEnv, jsonMode bool, err error) int {
	var pe *nativepkg.PackageError
	if errors.As(err, &pe) {
		issues := pe.Issues
		if issues == nil {
			issues = []kdoc.Issue{}
		}
		if jsonMode {
			_ = writeJSON(env.stdout, jsonErrorEnvelope{
				OK: false,
				Error: map[string]any{
					"code":    string(pe.Code),
					"path":    pe.Path,
					"message": pe.Message,
					"issues":  issues,
				},
			})
			return exitValidation
		}
		fmt.Fprintf(env.stderr, "package error: %s\n", pe.Error())
		for _, iss := range issues {
			fmt.Fprintf(env.stderr, "  - [%s] %s: %s\n", iss.Code, iss.Path, iss.Message)
		}
		return exitValidation
	}
	return emitError(env, jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
}

func runPkgVerify(env ioEnv, args []string) int {
	jsonHint := hasJSONFlag(args)
	fs := newFlagSet("pkg verify", env.stderr)
	jsonMode := fs.Bool("json", false, "output JSON manifest summary")
	pos, err := parseArgsInterspersed(fs, args)
	if err != nil {
		return handleFlagError(env, jsonHint, err)
	}
	if len(pos) != 1 {
		return emitError(env, *jsonMode, "USAGE_ERROR", "usage: kdoc pkg verify <file.dfpkg> [--json]", "", exitUsage)
	}

	arch, closer, err := nativepkg.OpenArchiveFile(pos[0], nil)
	if err != nil {
		return emitPkgError(env, *jsonMode, err)
	}
	if closer != nil {
		defer func() { _ = closer.Close() }()
	}

	if *jsonMode {
		if err := writeJSON(env.stdout, map[string]any{
			"ok":          true,
			"file":        pos[0],
			"manifest":    arch.Manifest,
			"files_count": len(arch.Manifest.Files),
		}); err != nil {
			fmt.Fprintf(env.stderr, "kdoc pkg verify: %v\n", err)
			return exitRuntime
		}
		return exitOK
	}

	fmt.Fprintf(env.stdout, "valid .dfpkg: %s (format=%s v%d, kind=%s, scope=%s, docs=%d, variants=%d, assets=%d, drawings=%d, snippets=%d, blobs=%d)\n",
		pos[0],
		arch.Manifest.Format,
		arch.Manifest.FormatVersion,
		arch.Manifest.Kind,
		arch.Manifest.Scope,
		arch.Manifest.Stats.DocumentCount,
		arch.Manifest.Stats.VariantCount,
		arch.Manifest.Stats.AssetCount,
		arch.Manifest.Stats.DrawingCount,
		arch.Manifest.Stats.SnippetCount,
		arch.Manifest.Stats.BlobCount,
	)
	return exitOK
}

func runPkgUnpack(env ioEnv, args []string) int {
	jsonHint := hasJSONFlag(args)
	fs := newFlagSet("pkg unpack", env.stderr)
	var outDir string
	fs.StringVar(&outDir, "output", "", "destination directory")
	fs.StringVar(&outDir, "o", "", "destination directory")
	jsonMode := fs.Bool("json", false, "output JSON summary")
	pos, err := parseArgsInterspersed(fs, args)
	if err != nil {
		return handleFlagError(env, jsonHint, err)
	}
	if len(pos) != 1 || outDir == "" {
		return emitError(env, *jsonMode, "USAGE_ERROR", "usage: kdoc pkg unpack <file.dfpkg> -o <dir> [--json]", "", exitUsage)
	}

	arch, closer, err := nativepkg.OpenArchiveFile(pos[0], nil)
	if err != nil {
		return emitPkgError(env, *jsonMode, err)
	}
	if closer != nil {
		defer func() { _ = closer.Close() }()
	}

	if err := os.MkdirAll(outDir, 0o755); err != nil {
		return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}

	writeRelJSON := func(rel string, v any) error {
		dst, err := safeJoinDir(outDir, rel)
		if err != nil {
			return err
		}
		raw, err := json.MarshalIndent(v, "", "  ")
		if err != nil {
			return err
		}
		raw = append(raw, '\n')
		return writeFileAtomic(dst, raw, 0o644)
	}

	filesWritten := 0
	if err := writeRelJSON("manifest.json", arch.Manifest); err != nil {
		return emitError(env, *jsonMode, "UNPACK_ERROR", err.Error(), "", exitValidation)
	}
	filesWritten++

	if arch.Space != nil {
		if err := writeRelJSON("space.json", arch.Space); err != nil {
			return emitError(env, *jsonMode, "UNPACK_ERROR", err.Error(), "", exitValidation)
		}
		filesWritten++
	}

	for _, db := range arch.Documents {
		docID := db.Document.OriginalID
		if !pkgIDRegexp.MatchString(docID) {
			return emitError(env, *jsonMode, "INVALID_PACKAGE_STRUCTURE", fmt.Sprintf("invalid document id %q", docID), "", exitValidation)
		}
		if err := writeRelJSON("documents/"+docID+"/document.json", db.Document); err != nil {
			return emitError(env, *jsonMode, "UNPACK_ERROR", err.Error(), "", exitValidation)
		}
		filesWritten++
		for _, v := range db.Variants {
			if !pkgLocaleRegexp.MatchString(v.Locale) {
				return emitError(env, *jsonMode, "INVALID_PACKAGE_STRUCTURE", fmt.Sprintf("invalid locale %q", v.Locale), "", exitValidation)
			}
			if err := writeRelJSON("documents/"+docID+"/variants/"+v.Locale+".json", v); err != nil {
				return emitError(env, *jsonMode, "UNPACK_ERROR", err.Error(), "", exitValidation)
			}
			filesWritten++
		}
	}

	writeOptional := func(rel string, empty bool, v any) error {
		if empty {
			return nil
		}
		if err := writeRelJSON(rel, v); err != nil {
			return err
		}
		filesWritten++
		return nil
	}
	if err := writeOptional("resources/assets.json", len(arch.Assets) == 0, arch.Assets); err != nil {
		return emitError(env, *jsonMode, "UNPACK_ERROR", err.Error(), "", exitValidation)
	}
	if err := writeOptional("resources/drawings.json", len(arch.Drawings) == 0, arch.Drawings); err != nil {
		return emitError(env, *jsonMode, "UNPACK_ERROR", err.Error(), "", exitValidation)
	}
	if err := writeOptional("resources/snippets.json", len(arch.Snippets) == 0, arch.Snippets); err != nil {
		return emitError(env, *jsonMode, "UNPACK_ERROR", err.Error(), "", exitValidation)
	}
	if err := writeOptional("resources/files.json", len(arch.Files) == 0, arch.Files); err != nil {
		return emitError(env, *jsonMode, "UNPACK_ERROR", err.Error(), "", exitValidation)
	}
	if err := writeOptional("resources/boards.json", len(arch.Boards) == 0, arch.Boards); err != nil {
		return emitError(env, *jsonMode, "UNPACK_ERROR", err.Error(), "", exitValidation)
	}

	seenBlobs := make(map[string]bool)
	for _, entry := range arch.Manifest.Files {
		if !strings.HasPrefix(entry.Path, "blobs/") {
			continue
		}
		shaHex := strings.TrimPrefix(entry.Path, "blobs/")
		if !pkgSHA256Regexp.MatchString(shaHex) {
			return emitError(env, *jsonMode, "INVALID_PACKAGE_STRUCTURE", fmt.Sprintf("invalid blob path %q", entry.Path), "", exitValidation)
		}
		if seenBlobs[shaHex] {
			continue
		}
		seenBlobs[shaHex] = true
		dst, err := safeJoinDir(outDir, "blobs/"+shaHex)
		if err != nil {
			return emitError(env, *jsonMode, "UNPACK_ERROR", err.Error(), "", exitValidation)
		}
		if err := os.MkdirAll(filepath.Dir(dst), 0o755); err != nil {
			return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
		}
		if err := copyBlobAtomic(arch, shaHex, dst); err != nil {
			return emitPkgError(env, *jsonMode, err)
		}
		filesWritten++
	}

	if *jsonMode {
		if err := writeJSON(env.stdout, map[string]any{
			"ok":            true,
			"file":          pos[0],
			"output":        outDir,
			"files_written": filesWritten,
			"blobs_written": len(seenBlobs),
		}); err != nil {
			fmt.Fprintf(env.stderr, "kdoc pkg unpack: %v\n", err)
			return exitRuntime
		}
		return exitOK
	}

	fmt.Fprintf(env.stdout, "unpacked %s -> %s (%d files, %d blobs)\n", pos[0], outDir, filesWritten, len(seenBlobs))
	return exitOK
}

func copyBlobAtomic(arch *nativepkg.Archive, shaHex, dst string) error {
	dir := filepath.Dir(dst)
	tmp, err := os.CreateTemp(dir, ".kdoc-blob-*")
	if err != nil {
		return err
	}
	tmpName := tmp.Name()
	cleanup := true
	defer func() {
		if cleanup {
			_ = os.Remove(tmpName)
		}
	}()
	if _, err := arch.CopyBlob(tmp, shaHex); err != nil {
		_ = tmp.Close()
		return err
	}
	if err := tmp.Chmod(0o644); err != nil {
		_ = tmp.Close()
		return err
	}
	if err := tmp.Close(); err != nil {
		return err
	}
	if err := os.Rename(tmpName, dst); err != nil {
		return err
	}
	cleanup = false
	return nil
}

func runPkgPack(env ioEnv, args []string) int {
	jsonHint := hasJSONFlag(args)
	fs := newFlagSet("pkg pack", env.stderr)
	var outFile string
	fs.StringVar(&outFile, "output", "", "destination .dfpkg path")
	fs.StringVar(&outFile, "o", "", "destination .dfpkg path")
	jsonMode := fs.Bool("json", false, "output JSON summary")
	pos, err := parseArgsInterspersed(fs, args)
	if err != nil {
		return handleFlagError(env, jsonHint, err)
	}
	if len(pos) != 1 || outFile == "" {
		return emitError(env, *jsonMode, "USAGE_ERROR", "usage: kdoc pkg pack <dir> -o <out.dfpkg> [--json]", "", exitUsage)
	}

	srcDir := pos[0]
	if _, err := os.Stat(srcDir); err != nil {
		return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	input, err := loadPackageInputFromDir(srcDir)
	if err != nil {
		var pe *nativepkg.PackageError
		if errors.As(err, &pe) {
			return emitPkgError(env, *jsonMode, err)
		}
		return emitError(env, *jsonMode, "INVALID_PACKAGE_STRUCTURE", err.Error(), "", exitValidation)
	}

	parentDir := filepath.Dir(outFile)
	if err := os.MkdirAll(parentDir, 0o755); err != nil {
		return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	tmp, err := os.CreateTemp(parentDir, ".kdoc-dfpkg-*")
	if err != nil {
		return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	tmpName := tmp.Name()
	cleanup := true
	defer func() {
		if cleanup {
			_ = os.Remove(tmpName)
		}
	}()

	manifest, err := nativepkg.WritePackage(tmp, input)
	if err != nil {
		_ = tmp.Close()
		return emitPkgError(env, *jsonMode, err)
	}
	if err := tmp.Chmod(0o644); err != nil {
		_ = tmp.Close()
		return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	if err := tmp.Close(); err != nil {
		return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	if err := os.Rename(tmpName, outFile); err != nil {
		return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	cleanup = false

	if *jsonMode {
		if err := writeJSON(env.stdout, map[string]any{
			"ok":       true,
			"input":    srcDir,
			"output":   outFile,
			"manifest": manifest,
		}); err != nil {
			fmt.Fprintf(env.stderr, "kdoc pkg pack: %v\n", err)
			return exitRuntime
		}
		return exitOK
	}

	fmt.Fprintf(env.stdout, "packed %s -> %s (docs=%d, variants=%d, blobs=%d)\n",
		srcDir, outFile, manifest.Stats.DocumentCount, manifest.Stats.VariantCount, manifest.Stats.BlobCount)
	return exitOK
}

func loadPackageInputFromDir(srcDir string) (nativepkg.PackageInput, error) {
	if _, err := os.Stat(srcDir); err != nil {
		return nativepkg.PackageInput{}, err
	}

	readJSONSafe := func(rel string, required bool, dst any) (bool, error) {
		full, err := safeJoinDir(srcDir, rel)
		if err != nil {
			return false, err
		}
		raw, err := os.ReadFile(full)
		if err != nil {
			if os.IsNotExist(err) && !required {
				return false, nil
			}
			return false, err
		}
		if err := decodeStrictJSON(raw, dst); err != nil {
			return false, fmt.Errorf("%s: %w", rel, err)
		}
		return true, nil
	}

	var manifest nativepkg.Manifest
	if _, err := readJSONSafe("manifest.json", true, &manifest); err != nil {
		return nativepkg.PackageInput{}, err
	}
	var exportedAt time.Time
	if manifest.ExportedAt != "" {
		if t, err := time.Parse(time.RFC3339, manifest.ExportedAt); err == nil {
			exportedAt = t
		}
	}
	input := nativepkg.PackageInput{
		Config: nativepkg.WriterConfig{
			Kind:                   manifest.Kind,
			Scope:                  manifest.Scope,
			ContentMode:            manifest.ContentMode,
			ExportedAt:             exportedAt,
			Locales:                manifest.Locales,
			Source:                 manifest.Source,
			SkippedUnapprovedCount: manifest.Stats.SkippedUnapprovedCount,
			TemplateMeta:           manifest.TemplateMeta,
		},
		BlobStreams: make(map[string]func() (io.ReadCloser, error)),
	}

	var space nativepkg.SpaceSnapshot
	if ok, err := readJSONSafe("space.json", false, &space); err != nil {
		return nativepkg.PackageInput{}, err
	} else if ok {
		input.Space = &space
	}

	if _, err := readJSONSafe("resources/assets.json", false, &input.Assets); err != nil {
		return nativepkg.PackageInput{}, err
	}
	if _, err := readJSONSafe("resources/drawings.json", false, &input.Drawings); err != nil {
		return nativepkg.PackageInput{}, err
	}
	if _, err := readJSONSafe("resources/snippets.json", false, &input.Snippets); err != nil {
		return nativepkg.PackageInput{}, err
	}
	if _, err := readJSONSafe("resources/files.json", false, &input.Files); err != nil {
		return nativepkg.PackageInput{}, err
	}
	if _, err := readJSONSafe("resources/boards.json", false, &input.Boards); err != nil {
		return nativepkg.PackageInput{}, err
	}

	docsRoot, err := safeJoinDir(srcDir, "documents")
	if err != nil {
		return nativepkg.PackageInput{}, err
	}
	if entries, err := os.ReadDir(docsRoot); err == nil {
		sort.Slice(entries, func(i, j int) bool { return entries[i].Name() < entries[j].Name() })
		for _, ent := range entries {
			docID := ent.Name()
			if !pkgIDRegexp.MatchString(docID) {
				return nativepkg.PackageInput{}, fmt.Errorf("invalid document directory name %q", docID)
			}
			docDir, err := safeJoinDir(srcDir, "documents/"+docID)
			if err != nil {
				return nativepkg.PackageInput{}, err
			}
			info, err := os.Lstat(docDir)
			if err != nil || !info.IsDir() || info.Mode()&os.ModeSymlink != 0 {
				return nativepkg.PackageInput{}, fmt.Errorf("invalid document entry %q", docID)
			}
			var meta nativepkg.DocumentMetadata
			if _, err := readJSONSafe("documents/"+docID+"/document.json", true, &meta); err != nil {
				return nativepkg.PackageInput{}, err
			}
			bundle := nativepkg.DocumentBundle{Document: meta}
			variantsRel := "documents/" + docID + "/variants"
			variantsDir, err := safeJoinDir(srcDir, variantsRel)
			if err != nil {
				return nativepkg.PackageInput{}, err
			}
			if vEntries, err := os.ReadDir(variantsDir); err == nil {
				sort.Slice(vEntries, func(i, j int) bool { return vEntries[i].Name() < vEntries[j].Name() })
				for _, ve := range vEntries {
					name := ve.Name()
					if !strings.HasSuffix(name, ".json") {
						return nativepkg.PackageInput{}, fmt.Errorf("unexpected file in %s: %q", variantsRel, name)
					}
					locale := strings.TrimSuffix(name, ".json")
					if !pkgLocaleRegexp.MatchString(locale) {
						return nativepkg.PackageInput{}, fmt.Errorf("invalid variant locale %q in %s", locale, variantsRel)
					}
					var v nativepkg.Variant
					if _, err := readJSONSafe(variantsRel+"/"+name, true, &v); err != nil {
						return nativepkg.PackageInput{}, err
					}
					bundle.Variants = append(bundle.Variants, v)
				}
			} else if !os.IsNotExist(err) {
				return nativepkg.PackageInput{}, err
			}
			input.Documents = append(input.Documents, bundle)
		}
	} else if !os.IsNotExist(err) {
		return nativepkg.PackageInput{}, err
	}

	blobsRoot, err := safeJoinDir(srcDir, "blobs")
	if err != nil {
		return nativepkg.PackageInput{}, err
	}
	if entries, err := os.ReadDir(blobsRoot); err == nil {
		sort.Slice(entries, func(i, j int) bool { return entries[i].Name() < entries[j].Name() })
		for _, ent := range entries {
			shaHex := ent.Name()
			if !pkgSHA256Regexp.MatchString(shaHex) {
				return nativepkg.PackageInput{}, fmt.Errorf("invalid blob filename %q (expected 64-char lowercase sha256 hex)", shaHex)
			}
			blobPath, err := safeJoinDir(srcDir, "blobs/"+shaHex)
			if err != nil {
				return nativepkg.PackageInput{}, err
			}
			info, err := os.Lstat(blobPath)
			if err != nil || !info.Mode().IsRegular() {
				return nativepkg.PackageInput{}, fmt.Errorf("blob %q must be a regular file", shaHex)
			}
			// Verify content digest before passing stream into WritePackage.
			if err := verifyFileSHA256(blobPath, shaHex); err != nil {
				return nativepkg.PackageInput{}, err
			}
			p := blobPath
			input.BlobStreams[shaHex] = func() (io.ReadCloser, error) {
				return os.Open(p)
			}
		}
	} else if !os.IsNotExist(err) {
		return nativepkg.PackageInput{}, err
	}

	return input, nil
}

func verifyFileSHA256(path, expectedHex string) error {
	f, err := os.Open(path)
	if err != nil {
		return err
	}
	defer func() { _ = f.Close() }()
	h := sha256.New()
	if _, err := io.Copy(h, f); err != nil {
		return err
	}
	got := hex.EncodeToString(h.Sum(nil))
	if got != expectedHex {
		return fmt.Errorf("blob %q sha256 mismatch: got %s", expectedHex, got)
	}
	return nil
}
