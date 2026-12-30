// Official KDoc Markdown -> KDoc V1 parser aligned 1:1 with
// transfer/markdown/parse.go. Uses markdown-it (CommonMark/GFM) and yaml,
// stays browser-safe with zero Node built-in imports.

import MarkdownIt, { type Token } from "markdown-it";
import { parse as parseYaml } from "yaml";
import {
  normalizeKDocArrays,
  normalizeKDocNesting,
  type NormalizableDocument,
  type NormalizableNode,
} from "./nestingNormalize.ts";
import { sha256Hex, utf8Bytes } from "./sha256.ts";

export type ImportWarningCode =
  | "front_matter_removed"
  | "html_stripped"
  | "image_unavailable"
  | "link_target_unresolved"
  | "table_merged_cells_flattened"
  | "style_ignored";

export interface ImportWarning {
  code: ImportWarningCode;
  message: string;
  path: string;
}

export type ImportImageKind = "embedded" | "external" | "local";

export interface ImportImageRef {
  kind: ImportImageKind;
  sourceRef: string;
  placeholderAssetId: string;
  altText: string;
  mediaType: string;
  byteSize?: number;
  resolvedAssetId?: string;
}

export interface ResolvedLocalDrawing {
  valid: boolean;
  reason?: string;
  sourceSvgPath: string;
  sourceSchemaPath: string;
  title?: string;
  widthPx: number;
  heightPx: number;
  svgBytes?: Uint8Array;
  schemaBytes?: Uint8Array;
}

export interface ImportedDrawing {
  placeholderDrawingId: string;
  sourceSvgPath: string;
  sourceSchemaPath: string;
  title: string;
  widthPx: number;
  heightPx: number;
  svgBytes?: Uint8Array;
  schemaBytes?: Uint8Array;
}

export interface ImportLinkStats {
  external: number;
  relativeTotal: number;
  resolved: number;
  unresolved: number;
}

export type KDocMarkLike = {
  type: string;
  attrs?: Record<string, unknown>;
};

export interface KDocNodeLike extends NormalizableNode {
  type: string;
  id?: string;
  attrs?: Record<string, unknown>;
  content?: KDocNodeLike[];
  text?: string;
  marks?: KDocMarkLike[];
}

export interface KDocDocumentLike extends NormalizableDocument {
  schema: "kdoc";
  version: 1;
  type: "document";
  content: KDocNodeLike[];
}

export interface MarkdownToKdocOptions {
  fileName?: string;
  entryPath?: string;
  resolveLocalDrawing?: (rawDest: string) => ResolvedLocalDrawing | null;
  resolveLocalImage?: (rawDest: string) => {
    resolvedSourceRef: string;
    data: Uint8Array;
    mediaType: string;
  } | null;
  resolveLocalImageMeta?: (rawDest: string) => {
    resolvedSourceRef: string;
    byteSize: number;
    mediaType: string;
  } | null;
  deferLinks?: boolean;
}

export interface MarkdownToKdocResult {
  suggestedTitle: string;
  explicitTitle: string;
  document: KDocDocumentLike;
  images: ImportImageRef[];
  imageBytes: Record<string, Uint8Array>;
  drawings: ImportedDrawing[];
  warnings: ImportWarning[];
  linkStats: ImportLinkStats;
  headingSlugToBlock: Record<string, string>;
  sourceSha256: string;
  byteSize: number;
}

const MAX_IMPORT_TITLE_RUNES = 200;
const MAX_IMPORT_WARNING_MESSAGE_RUNES = 500;
const MAX_IMPORT_WARNING_PATH_RUNES = 1024;
const MAX_IMPORT_WARNINGS = 1000;
const MAX_IMPORT_IMAGES = 2000;
const MAX_DRAWING_TITLE_RUNES = 200;

const SUPPORTED_IMPORT_IMAGE_MEDIA_TYPES = new Set([
  "image/png",
  "image/jpeg",
  "image/webp",
  "image/gif",
  "image/svg+xml",
]);

const KDOC_ID_RE = /^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/;
const KDOC_LANG_RE = /^[A-Za-z0-9_+.#-]{1,64}$/;
// Mirrors transfer/import_model.go kdocLinkHrefPattern.
const KDOC_LINK_HREF_RE =
  /^(?:https?:\/\/[^ \t\n\x0b\f\r\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000\ufeff<>"\\]+|mailto:[^ \t\n\x0b\f\r\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000\ufeff<>"\\]+|#[A-Za-z0-9][A-Za-z0-9_-]{0,127})$/;

const HTML_COMMENT_RE = /<!--[\s\S]*?-->/g;
const HTML_SCRIPT_BLOCK_RE =
  /<\s*script\b[^>]*>[\s\S]*?<\s*\/\s*script\s*>|<\s*style\b[^>]*>[\s\S]*?<\s*\/\s*style\s*>|<\s*iframe\b[^>]*>[\s\S]*?<\s*\/\s*iframe\s*>|<\s*object\b[^>]*>[\s\S]*?<\s*\/\s*object\s*>|<\s*embed\b[^>]*>[\s\S]*?<\s*\/\s*embed\s*>/gi;
const HTML_TAG_STRIP_RE = /<[^>]*>/g;
const BR_TAG_RE = /^<\s*br\s*\/?\s*>$/i;
const ALERT_PREFIX_RE = /^\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\](?:\s+|$)/i;
const COLUMNS_OPEN_RE = /^\s*:::\s*columns(?:\{([^}]*)\})?\s*$/;
const COLUMN_OPEN_RE = /^\s*:::\s*column(?:\{([^}]*)\})?\s*$/;
const HEADING_NUMBER_PREFIX_RE = /^\d+(?:\.\d+)*\s+/;
const BLOCK_ID_COMMENT_RE =
  /^\s*<!--\s*id=([A-Za-z0-9][A-Za-z0-9_-]{0,127})\s*-->\s*$/;
const DRAWING_COMMENT_RE =
  /^\s*<!--\s*docfabric:drawing\s+(\{[\s\S]*\})\s*-->\s*$/;
const HEADING_COMMENT_RE =
  /^\s*<!--\s*docfabric:heading\s+(\{[\s\S]*\})\s*-->\s*$/;
const KDOC_HEADING_COMMENT_RE =
  /^\s*<!--\s*kdoc:heading\s+([\s\S]*?)\s*-->\s*$/;
const TASK_PREFIX_RE = /^\[([ xX])\](?:\s+|$)/;
const KDOC_URI_SCHEME_PREFIX = "kdoc://";
const KDOC_DOC_URI_PREFIX = "kdoc://doc/";
const KDOC_ASSET_URI_PREFIX = "kdoc://asset/";
const DOCFABRIC_URI_SCHEME = "docfabric://";
const DOCFABRIC_ASSET_URI_PREFIX = "docfabric://asset/";

export function isValidKDocId(id: string): boolean {
  return KDOC_ID_RE.test(id);
}

export function isValidKDocCodeLanguage(lang: string): boolean {
  return KDOC_LANG_RE.test(lang);
}

export function isSafeKDocLinkHref(href: string): boolean {
  return KDOC_LINK_HREF_RE.test(href);
}

export function githubHeadingSlug(text: string): string {
  let out = "";
  let prevDash = false;
  for (const ch of text.trim().toLowerCase()) {
    if (/[\p{L}\p{N}_]/u.test(ch)) {
      out += ch;
      prevDash = false;
    } else if (/[\s-]/u.test(ch)) {
      if (!prevDash && out.length > 0) {
        out += "-";
        prevDash = true;
      }
    }
  }
  return out.replace(/^-+|-+$/g, "");
}

function runeLength(s: string): number {
  let count = 0;
  for (const _ of s) count += 1;
  return count;
}

function truncateRunes(s: string, maxRunes: number): string {
  let out = "";
  let count = 0;
  for (const ch of s) {
    if (count >= maxRunes) break;
    out += ch;
    count += 1;
  }
  return out;
}

function clampTitle(raw: string, fallback: string): string {
  let clean = raw.trim().split(/\s+/).filter(Boolean).join(" ");
  if (!clean) clean = fallback.trim();
  if (!clean) clean = "Untitled Document";
  if (runeLength(clean) > MAX_IMPORT_TITLE_RUNES) {
    clean = truncateRunes(clean, MAX_IMPORT_TITLE_RUNES).trim();
  }
  return clean || "Untitled Document";
}

function titleFromFilename(filename: string): string {
  const norm = filename.trim().replace(/\\/g, "/");
  const base = norm.slice(norm.lastIndexOf("/") + 1);
  if (!base || base === ".") return "Untitled Document";
  const dot = base.lastIndexOf(".");
  const stem = dot > 0 ? base.slice(0, dot).trim() : base;
  return clampTitle(stem || base, "Untitled Document");
}

function clampTrimmedString(s: string, maxLen: number): string {
  const trimmed = s.trim();
  if (!trimmed) return "";
  if (maxLen > 0 && runeLength(trimmed) > maxLen) {
    return truncateRunes(trimmed, maxLen);
  }
  return trimmed;
}

function deterministicPlaceholderAssetId(
  kind: ImportImageKind,
  sourceRef: string,
): string {
  return `imp_img_${sha256Hex(`${kind}:${sourceRef}`).slice(0, 20)}`;
}

function deterministicPlaceholderDrawingId(sourceSvgPath: string): string {
  return `imp_drw_${sha256Hex(`drawing:${sourceSvgPath}`).slice(0, 20)}`;
}

class BlockIdAllocator {
  private blockSeq = 0;
  private occSeq = 0;
  private used = new Set<string>();

  nextBlockId(): string {
    while (true) {
      this.blockSeq += 1;
      const cand = `b_imp_${this.blockSeq}`;
      if (!this.used.has(cand)) {
        this.used.add(cand);
        return cand;
      }
    }
  }

  nextOccurrenceId(): string {
    while (true) {
      this.occSeq += 1;
      const cand = `occ_imp_${this.occSeq}`;
      if (!this.used.has(cand)) {
        this.used.add(cand);
        return cand;
      }
    }
  }

  claimBlockId(preferred: string): string {
    if (preferred && isValidKDocId(preferred) && !this.used.has(preferred)) {
      this.used.add(preferred);
      return preferred;
    }
    return this.nextBlockId();
  }
}

function normalizeMarkdownNewlines(raw: string): string {
  let s = raw.startsWith("\ufeff") ? raw.slice(1) : raw;
  s = s.replace(/\r\n/g, "\n").replace(/\r/g, "\n");
  return s;
}

function extractYamlFrontmatter(src: string): {
  title: string;
  body: string;
  found: boolean;
} {
  if (!src.startsWith("---\n")) {
    return { title: "", body: src, found: false };
  }
  const lines = src.split("\n");
  let endIdx = -1;
  for (let i = 1; i < lines.length; i += 1) {
    const trimmed = lines[i].trim();
    if (trimmed === "---" || trimmed === "...") {
      endIdx = i;
      break;
    }
  }
  if (endIdx <= 1) {
    return { title: "", body: src, found: false };
  }
  const fmRaw = lines.slice(1, endIdx).join("\n");
  let parsed: unknown;
  try {
    parsed = parseYaml(fmRaw);
  } catch {
    return { title: "", body: src, found: false };
  }
  if (
    !parsed ||
    typeof parsed !== "object" ||
    Array.isArray(parsed) ||
    Object.keys(parsed as Record<string, unknown>).length === 0
  ) {
    return { title: "", body: src, found: false };
  }
  const meta = parsed as Record<string, unknown>;
  const title = typeof meta.title === "string" ? meta.title.trim() : "";
  const rest = lines
    .slice(endIdx + 1)
    .join("\n")
    .replace(/^\n+/, "");
  return { title, body: rest, found: true };
}

function parseDirectiveIntAttrs(raw: string): Record<string, number> {
  const attrs: Record<string, number> = {};
  if (!raw) return attrs;
  const fields = raw.split(/[\s,;]+/).filter(Boolean);
  for (const field of fields) {
    const eqIdx = field.indexOf("=");
    if (eqIdx === -1) continue;
    const key = field.slice(0, eqIdx).trim().toLowerCase();
    const val = field
      .slice(eqIdx + 1)
      .trim()
      .replace(/^["']|["']$/g, "");
    if (/^-?\d+$/.test(val)) {
      const parsed = Number.parseInt(val, 10);
      if (Number.isSafeInteger(parsed)) attrs[key] = parsed;
    }
  }
  return attrs;
}

function createMarkdownIt(): InstanceType<typeof MarkdownIt> {
  const md = new MarkdownIt({
    html: true,
    linkify: true,
    typographer: false,
    breaks: false,
  });
  // Allow all destinations (including kdoc://, docfabric://, javascript:, data:)
  // to reach our AST converter so we match Go's URI routing and warning behavior.
  md.validateLink = () => true;

  const getLine = (
    state: Parameters<Parameters<typeof md.block.ruler.before>[2]>[0],
    line: number,
  ): string => {
    const pos = state.bMarks[line] + state.tShift[line];
    const max = state.eMarks[line];
    return state.src.slice(pos, max);
  };

  const getRawLine = (
    state: Parameters<Parameters<typeof md.block.ruler.before>[2]>[0],
    line: number,
  ): string => {
    return state.src.slice(state.bMarks[line], state.eMarks[line]);
  };

  // Custom block rule: :::columns{gap=16} ... ::: and :::column{width=50} ... :::
  const makeContainerRule = (kind: "columns" | "column") => {
    const openRe = kind === "columns" ? COLUMNS_OPEN_RE : COLUMN_OPEN_RE;
    return (
      state: Parameters<Parameters<typeof md.block.ruler.before>[2]>[0],
      startLine: number,
      endLine: number,
      silent: boolean,
    ): boolean => {
      const rawLine = getRawLine(state, startLine);
      const match = openRe.exec(rawLine);
      if (!match) return false;
      if (silent) return true;

      let nextLine = startLine + 1;
      let nestedDepth = 0;
      let openFenceMarker = "";
      let openFenceLen = 0;
      let inMath = false;
      let foundClose = false;

      while (nextLine < endLine) {
        const lineText = getRawLine(state, nextLine);
        const trimmed = lineText.trim();

        if (openFenceMarker) {
          const closeFence = new RegExp(
            `^\\s{0,3}${openFenceMarker}{${openFenceLen},}\\s*$`,
          );
          if (closeFence.test(lineText)) {
            openFenceMarker = "";
            openFenceLen = 0;
          }
          nextLine += 1;
          continue;
        }
        if (inMath) {
          if (trimmed === "$$") inMath = false;
          nextLine += 1;
          continue;
        }

        const fenceMatch = /^\s{0,3}(`{3,}|~{3,})/.exec(lineText);
        if (fenceMatch) {
          openFenceMarker = fenceMatch[1][0];
          openFenceLen = fenceMatch[1].length;
          nextLine += 1;
          continue;
        }
        const mathMatch = /^\s{0,3}\$\$(.*)$/.exec(lineText);
        if (mathMatch) {
          const tail = mathMatch[1].trim();
          if (tail.length === 0) {
            inMath = true;
          }
          nextLine += 1;
          continue;
        }

        if (COLUMNS_OPEN_RE.test(lineText) || COLUMN_OPEN_RE.test(lineText)) {
          nestedDepth += 1;
          nextLine += 1;
          continue;
        }
        if (trimmed === ":::") {
          if (nestedDepth > 0) {
            nestedDepth -= 1;
            nextLine += 1;
            continue;
          }
          foundClose = true;
          break;
        }
        nextLine += 1;
      }

      const tokenOpen = state.push(`${kind}_open`, "div", 1);
      tokenOpen.block = true;
      tokenOpen.map = [startLine, foundClose ? nextLine + 1 : nextLine];
      const attrs = parseDirectiveIntAttrs(match[1] ?? "");
      if (kind === "columns") {
        if (attrs.gap !== undefined && attrs.gap >= 0 && attrs.gap <= 64) {
          tokenOpen.meta = { gap: attrs.gap };
        }
      } else if (
        attrs.width !== undefined &&
        attrs.width >= 10 &&
        attrs.width <= 90
      ) {
        tokenOpen.meta = { width: attrs.width };
      }

      const oldParent = state.parentType;
      const oldLineMax = state.lineMax;
      state.parentType = kind as typeof state.parentType;
      state.lineMax = nextLine;
      state.md.block.tokenize(state, startLine + 1, nextLine);
      state.parentType = oldParent;
      state.lineMax = oldLineMax;

      const tokenClose = state.push(`${kind}_close`, "div", -1);
      tokenClose.block = true;

      state.line = foundClose ? nextLine + 1 : nextLine;
      return true;
    };
  };

  md.block.ruler.before("fence", "kdoc_columns", makeContainerRule("columns"), {
    alt: ["paragraph", "reference", "blockquote", "list"],
  });
  md.block.ruler.before("fence", "kdoc_column", makeContainerRule("column"), {
    alt: ["paragraph", "reference", "blockquote", "list"],
  });

  // Custom block rule: $$ ... $$ (single-line and multi-line)
  md.block.ruler.before(
    "fence",
    "kdoc_math_block",
    (state, startLine, endLine, silent) => {
      const indent = state.sCount[startLine] - state.blkIndent;
      if (indent > 3) return false;
      const line = getLine(state, startLine);
      if (!line.startsWith("$$")) return false;
      const afterOpen = line.slice(2).trim();
      if (
        afterOpen.length > 0 &&
        afterOpen.endsWith("$$") &&
        afterOpen.length >= 2
      ) {
        if (silent) return true;
        const inner = afterOpen.slice(0, -2).trim();
        const tok = state.push("math_block", "div", 0);
        tok.block = true;
        tok.content = inner;
        tok.map = [startLine, startLine + 1];
        state.line = startLine + 1;
        return true;
      }
      if (afterOpen.length > 0) return false;
      if (silent) return true;

      let nextLine = startLine + 1;
      const bodyLines: string[] = [];
      let closed = false;
      while (nextLine < endLine) {
        const raw = state.src.slice(
          state.bMarks[nextLine],
          state.eMarks[nextLine],
        );
        if (raw.trim() === "$$") {
          closed = true;
          break;
        }
        bodyLines.push(raw);
        nextLine += 1;
      }
      const tok = state.push("math_block", "div", 0);
      tok.block = true;
      tok.content = bodyLines.join("\n").replace(/[\r\n]+$/, "");
      tok.map = [startLine, closed ? nextLine + 1 : nextLine];
      state.line = closed ? nextLine + 1 : nextLine;
      return true;
    },
    { alt: ["paragraph", "reference", "blockquote", "list"] },
  );

  // Custom inline rule: $...$ inlineMath
  md.inline.ruler.before("escape", "kdoc_inline_math", (state, silent) => {
    const start = state.pos;
    const src = state.src;
    const max = state.posMax;
    if (max - start < 3 || src[start] !== "$" || src[start + 1] === "$") {
      return false;
    }
    if (/\s/.test(src[start + 1])) return false;

    for (let i = start + 1; i < max; i += 1) {
      const ch = src[i];
      if (ch === "\\" && i + 1 < max) {
        i += 1;
        continue;
      }
      if (ch === "\n") return false;
      if (ch === "$") {
        if (i === start + 1) return false;
        if (/\s/.test(src[i - 1])) return false;
        const latex = src.slice(start + 1, i).trim();
        if (!latex) return false;
        if (!silent) {
          const tok = state.push("inline_math", "", 0);
          tok.content = latex;
        }
        state.pos = i + 1;
        return true;
      }
    }
    return false;
  });

  // Custom inline rule: ==...== highlight (matches Go: no nested marks inside)
  md.inline.ruler.before("emphasis", "kdoc_highlight", (state, silent) => {
    const start = state.pos;
    const src = state.src;
    const max = state.posMax;
    if (max - start < 5 || src[start] !== "=" || src[start + 1] !== "=") {
      return false;
    }
    const closeIdx = src.indexOf("==", start + 2);
    if (closeIdx <= start + 2 || closeIdx + 2 > max) return false;
    const inner = src.slice(start + 2, closeIdx);
    if (!inner.trim()) return false;
    if (!silent) {
      const tok = state.push("highlight_inline", "", 0);
      tok.content = inner;
    }
    state.pos = closeIdx + 2;
    return true;
  });

  return md;
}

const defaultMd = createMarkdownIt();

interface InlineMark {
  type: string;
  attrs?: Record<string, unknown>;
}

type FlowPiece =
  | { isBlock: true; block: KDocNodeLike }
  | { isBlock: false; inline: KDocNodeLike };

interface DrawingCommentMeta {
  drawingId?: string;
  version?: number;
  title?: string;
  width?: number;
  align?: string;
}

interface HeadingCommentMeta {
  numbering: boolean;
  numberingStart?: number;
}

function parseBlockIdComment(raw: string): string | null {
  const m = BLOCK_ID_COMMENT_RE.exec(raw);
  if (!m) return null;
  const id = m[1].trim();
  return isValidKDocId(id) ? id : null;
}

function parseDocFabricDrawingComment(raw: string): DrawingCommentMeta | null {
  const m = DRAWING_COMMENT_RE.exec(raw);
  if (!m) return null;
  try {
    const parsed = JSON.parse(m[1]);
    if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
      return parsed as DrawingCommentMeta;
    }
  } catch {
    return null;
  }
  return null;
}

function parseDocFabricHeadingComment(raw: string): HeadingCommentMeta | null {
  const m = HEADING_COMMENT_RE.exec(raw);
  if (m) {
    try {
      const parsed = JSON.parse(m[1]) as Record<string, unknown>;
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
        const meta: HeadingCommentMeta = {
          numbering: parsed.numbering === true,
        };
        if (
          typeof parsed.numberingStart === "number" &&
          Number.isSafeInteger(parsed.numberingStart) &&
          parsed.numberingStart >= 1
        ) {
          meta.numberingStart = parsed.numberingStart;
        }
        return meta;
      }
    } catch {
      // fall through to kdoc:heading syntax
    }
  }
  const km = KDOC_HEADING_COMMENT_RE.exec(raw);
  if (km) {
    const meta: HeadingCommentMeta = { numbering: false };
    let matched = false;
    for (const tok of km[1].trim().split(/\s+/).filter(Boolean)) {
      const eq = tok.indexOf("=");
      if (eq === -1) continue;
      const k = tok.slice(0, eq).toLowerCase();
      const v = tok.slice(eq + 1);
      if (k === "numbering" && v === "true") {
        meta.numbering = true;
        matched = true;
      } else if (k === "start" && /^\d+$/.test(v)) {
        const n = Number.parseInt(v, 10);
        if (n >= 1) {
          meta.numberingStart = n;
          matched = true;
        }
      }
    }
    if (matched) return meta;
  }
  return null;
}

function stripLeadingHeadingNumber(inlines: KDocNodeLike[]): KDocNodeLike[] {
  if (inlines.length === 0) return inlines;
  const first = inlines[0];
  if (first.type !== "text" || typeof first.text !== "string") return inlines;
  const m = HEADING_NUMBER_PREFIX_RE.exec(first.text);
  if (!m) return inlines;
  const rest = first.text.slice(m[0].length);
  const out: KDocNodeLike[] = [];
  if (rest) {
    out.push({ ...first, text: rest });
  }
  out.push(...inlines.slice(1));
  return out;
}

function parseKDocDocUri(dest: string): {
  docId: string;
  blockId: string;
  isKDocScheme: boolean;
  valid: boolean;
} {
  const trimmed = dest.trim();
  const lower = trimmed.toLowerCase();
  if (!lower.startsWith(KDOC_URI_SCHEME_PREFIX)) {
    return { docId: "", blockId: "", isKDocScheme: false, valid: false };
  }
  if (!lower.startsWith(KDOC_DOC_URI_PREFIX)) {
    return { docId: "", blockId: "", isKDocScheme: true, valid: false };
  }
  const rest = trimmed.slice(KDOC_DOC_URI_PREFIX.length);
  const hashIdx = rest.indexOf("#");
  if (hashIdx === -1) {
    return {
      docId: isValidKDocId(rest) ? rest : "",
      blockId: "",
      isKDocScheme: true,
      valid: isValidKDocId(rest),
    };
  }
  const rawDocId = rest.slice(0, hashIdx);
  const rawBlockId = rest.slice(hashIdx + 1);
  if (!isValidKDocId(rawDocId) || !rawBlockId || !isValidKDocId(rawBlockId)) {
    return { docId: "", blockId: "", isKDocScheme: true, valid: false };
  }
  return {
    docId: rawDocId,
    blockId: rawBlockId,
    isKDocScheme: true,
    valid: true,
  };
}

function decodeHtmlEntities(input: string): string {
  const named: Record<string, string> = {
    amp: "&",
    lt: "<",
    gt: ">",
    quot: '"',
    apos: "'",
    nbsp: "\u00a0",
  };
  return input.replace(
    /&(#x[0-9a-fA-F]+|#[0-9]+|[a-zA-Z]+);/g,
    (full, entity: string) => {
      if (entity.startsWith("#x") || entity.startsWith("#X")) {
        const code = Number.parseInt(entity.slice(2), 16);
        return Number.isFinite(code) && code >= 0 && code <= 0x10ffff
          ? String.fromCodePoint(code)
          : full;
      }
      if (entity.startsWith("#")) {
        const code = Number.parseInt(entity.slice(1), 10);
        return Number.isFinite(code) && code >= 0 && code <= 0x10ffff
          ? String.fromCodePoint(code)
          : full;
      }
      return named[entity] ?? full;
    },
  );
}

function isHtmlSpace(ch: string): boolean {
  return ch === " " || ch === "\t" || ch === "\n" || ch === "\r" || ch === "\f";
}

function scanHtmlTagEnd(s: string, start: number): number | null {
  if (start < 0 || start >= s.length || s[start] !== "<") return null;
  let quote = "";
  for (let i = start + 1; i < s.length; i += 1) {
    const ch = s[i];
    if (quote) {
      if (ch === quote) quote = "";
      continue;
    }
    if (ch === '"' || ch === "'") quote = ch;
    else if (ch === "<") return null;
    else if (ch === ">") return i + 1;
  }
  return null;
}

function isSafeHtmlImageSrc(src: string): boolean {
  if (!src || src.includes("\0")) return false;
  let norm = "";
  for (const ch of src) {
    const code = ch.codePointAt(0) ?? 0;
    if (code <= 0x20 || /\s/u.test(ch)) continue;
    norm += ch.toLowerCase();
  }
  if (!norm) return false;
  return (
    !norm.startsWith("javascript:") &&
    !norm.startsWith("data:") &&
    !norm.startsWith("vbscript:")
  );
}

function parseSingleImgTag(
  rawTag: string,
): { src: string; alt: string } | null {
  const trimmed = rawTag.trim();
  if (
    trimmed.length < 5 ||
    !trimmed.startsWith("<") ||
    !trimmed.endsWith(">")
  ) {
    return null;
  }
  const inner = trimmed.slice(1, -1);
  if (inner.length < 3 || inner.slice(0, 3).toLowerCase() !== "img") {
    return null;
  }
  let i = 3;
  if (i < inner.length && !isHtmlSpace(inner[i]) && inner[i] !== "/") {
    return null;
  }

  let hasSrc = false;
  let hasAlt = false;
  let src = "";
  let alt = "";

  while (i < inner.length) {
    while (i < inner.length && isHtmlSpace(inner[i])) i += 1;
    if (i >= inner.length) break;
    if (inner[i] === "/") {
      i += 1;
      while (i < inner.length && isHtmlSpace(inner[i])) i += 1;
      return i === inner.length
        ? hasSrc && isSafeHtmlImageSrc(src)
          ? { src, alt }
          : null
        : null;
    }

    const nameStart = i;
    while (
      i < inner.length &&
      !isHtmlSpace(inner[i]) &&
      inner[i] !== "=" &&
      inner[i] !== "/"
    ) {
      if (inner[i] === '"' || inner[i] === "'" || inner[i] === "<") return null;
      i += 1;
    }
    const attrName = inner.slice(nameStart, i).toLowerCase();
    if (!attrName) return null;

    while (i < inner.length && isHtmlSpace(inner[i])) i += 1;
    let attrVal = "";
    if (i < inner.length && inner[i] === "=") {
      i += 1;
      while (i < inner.length && isHtmlSpace(inner[i])) i += 1;
      if (i >= inner.length) return null;
      if (inner[i] === '"' || inner[i] === "'") {
        const q = inner[i];
        i += 1;
        const valStart = i;
        while (i < inner.length && inner[i] !== q) i += 1;
        if (i >= inner.length) return null;
        attrVal = inner.slice(valStart, i);
        i += 1;
      } else {
        const valStart = i;
        while (i < inner.length && !isHtmlSpace(inner[i])) {
          if (
            inner[i] === '"' ||
            inner[i] === "'" ||
            inner[i] === "=" ||
            inner[i] === "<" ||
            inner[i] === "`"
          ) {
            return null;
          }
          i += 1;
        }
        attrVal = inner.slice(valStart, i);
        if (!attrVal) return null;
      }
    }

    if (attrName === "src" && !hasSrc) {
      src = decodeHtmlEntities(attrVal).trim();
      hasSrc = true;
    } else if (attrName === "alt" && !hasAlt) {
      alt = decodeHtmlEntities(attrVal).trim();
      hasAlt = true;
    }
  }

  if (!hasSrc || !isSafeHtmlImageSrc(src)) return null;
  return { src, alt };
}

function extractWhitelistedHtmlImageBlock(
  rawHtml: string,
): { src: string; alt: string } | null {
  let i = 0;
  let seen: { src: string; alt: string } | null = null;
  while (i < rawHtml.length) {
    while (i < rawHtml.length && /\s/u.test(rawHtml[i])) i += 1;
    if (i >= rawHtml.length) break;
    if (rawHtml[i] !== "<") return null;
    const tagEnd = scanHtmlTagEnd(rawHtml, i);
    if (tagEnd === null) return null;
    const tag = rawHtml.slice(i, tagEnd);
    i = tagEnd;
    if (BR_TAG_RE.test(tag)) continue;
    const img = parseSingleImgTag(tag);
    if (!img || seen) return null;
    seen = img;
  }
  return seen;
}

function extractWhitelistedHtmlImageInline(
  rawHtml: string,
): { src: string; alt: string } | null {
  const trimmed = rawHtml.trim();
  if (trimmed.length < 5 || !trimmed.startsWith("<")) return null;
  const tagEnd = scanHtmlTagEnd(trimmed, 0);
  if (tagEnd === null || tagEnd !== trimmed.length) return null;
  return parseSingleImgTag(trimmed);
}

function stripHtmlToPlainText(raw: string): string {
  return raw
    .replace(HTML_COMMENT_RE, "")
    .replace(HTML_SCRIPT_BLOCK_RE, "")
    .replace(HTML_TAG_STRIP_RE, "")
    .trim();
}

function unescapeLocalImagePath(raw: string): string | null {
  if (!raw) return null;
  try {
    const decoded = decodeURIComponent(raw);
    return decoded && decoded !== raw ? decoded : null;
  } catch {
    return null;
  }
}

function appendMark(
  marks: readonly InlineMark[],
  extra: InlineMark,
): InlineMark[] {
  if (marks.some((m) => m.type === extra.type)) return marks as InlineMark[];
  return [...marks, extra];
}

function appendLinkMark(
  marks: readonly InlineMark[],
  link: InlineMark,
): InlineMark[] {
  if (
    marks.some(
      (m) =>
        m.type === "link" ||
        m.type === "__pendingLink" ||
        m.type === "documentLink",
    )
  ) {
    return marks as InlineMark[];
  }
  return [...marks, link];
}

function makeTextInline(
  text: string,
  marks: readonly InlineMark[],
): KDocNodeLike {
  const node: KDocNodeLike = { type: "text", text };
  if (marks.length > 0) {
    node.marks = marks.map((mk) =>
      mk.attrs && Object.keys(mk.attrs).length > 0
        ? { type: mk.type, attrs: { ...mk.attrs } }
        : { type: mk.type },
    );
  }
  return node;
}

function stableAttrsString(attrs: Record<string, unknown> | undefined): string {
  if (!attrs) return "";
  const keys = Object.keys(attrs).sort();
  return keys.map((k) => `${k}:${String(attrs[k])}`).join(",");
}

function marksEqual(
  a: KDocMarkLike[] | undefined,
  b: KDocMarkLike[] | undefined,
): boolean {
  if (!a?.length && !b?.length) return true;
  if (!a || !b || a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    if (a[i].type !== b[i].type) return false;
    if (stableAttrsString(a[i].attrs) !== stableAttrsString(b[i].attrs)) {
      return false;
    }
  }
  return true;
}

function trimWhitespaceInlines(inlines: KDocNodeLike[]): KDocNodeLike[] {
  if (inlines.length === 0) return [];
  const out: KDocNodeLike[] = [];
  for (const item of inlines) {
    if (item.type === "text") {
      const t = item.text ?? "";
      if (!t) continue;
      const prev = out[out.length - 1];
      if (prev && prev.type === "text" && marksEqual(prev.marks, item.marks)) {
        prev.text = (prev.text ?? "") + t;
        continue;
      }
    }
    out.push(item);
  }
  return out;
}

function plainTextFromInlines(inlines: readonly KDocNodeLike[]): string {
  let out = "";
  for (const item of inlines) {
    if (item.type === "text") out += item.text ?? "";
    else if (item.type === "hardBreak") out += " ";
    else if (
      item.type === "inlineMath" &&
      typeof item.attrs?.latex === "string"
    ) {
      out += item.attrs.latex;
    }
  }
  return out;
}

function collectTokenPlainText(tokens: readonly Token[]): string {
  let out = "";
  for (const tok of tokens) {
    if (tok.type === "text" || tok.type === "code_inline") {
      out += tok.content;
    } else if (tok.type === "softbreak" || tok.type === "hardbreak") {
      out += " ";
    } else if (tok.children) {
      out += collectTokenPlainText(tok.children);
    }
  }
  return out;
}

function getTokenAttr(tok: Token, name: string): string {
  const val = tok.attrGet(name);
  return val === null || val === undefined ? "" : String(val);
}

function findMatchingClose(
  tokens: readonly Token[],
  openIdx: number,
  openType: string,
  closeType: string,
): number {
  let depth = 1;
  for (let i = openIdx + 1; i < tokens.length; i += 1) {
    if (tokens[i].type === openType) depth += 1;
    else if (tokens[i].type === closeType) {
      depth -= 1;
      if (depth === 0) return i;
    }
  }
  return tokens.length;
}

class KDocBuilder {
  private opts: MarkdownToKdocOptions;
  private doc: MarkdownToKdocResult;
  private ids: BlockIdAllocator;
  private seenImgByKey = new Set<string>();
  private seenDrawingByKey = new Set<string>();
  private headingSlugSeen = new Map<string, number>();
  private seenTopLevelHeading = false;
  topLevelH1Count = 0;
  leadingTopLevelH1 = "";
  private pendingDrawingMeta: DrawingCommentMeta | null = null;
  private pendingHeadingMeta: HeadingCommentMeta | null = null;
  private pendingBlockId = "";
  private pendingInlineBlockId = "";

  constructor(
    opts: MarkdownToKdocOptions,
    doc: MarkdownToKdocResult,
    ids: BlockIdAllocator,
  ) {
    this.opts = opts;
    this.doc = doc;
    this.ids = ids;
  }

  addWarning(code: ImportWarningCode, message: string): void {
    if (this.doc.warnings.length >= MAX_IMPORT_WARNINGS) return;
    let msg = message.trim() || code;
    if (runeLength(msg) > MAX_IMPORT_WARNING_MESSAGE_RUNES) {
      msg = truncateRunes(msg, MAX_IMPORT_WARNING_MESSAGE_RUNES);
    }
    let path = (this.opts.entryPath ?? "").trim();
    if (runeLength(path) > MAX_IMPORT_WARNING_PATH_RUNES) {
      path = truncateRunes(path, MAX_IMPORT_WARNING_PATH_RUNES);
    }
    this.doc.warnings.push({ code, message: msg, path });
  }

  private takePendingBlockId(): string {
    const id = this.pendingBlockId;
    this.pendingBlockId = "";
    return id;
  }

  private allocateBlockId(...preferred: string[]): string {
    for (const cand of preferred) {
      if (cand) return this.ids.claimBlockId(cand);
    }
    return this.ids.nextBlockId();
  }

  private emptyParagraph(): KDocNodeLike {
    return { type: "paragraph", id: this.ids.nextBlockId(), content: [] };
  }

  convertBlocks(
    tokens: readonly Token[],
    start: number,
    end: number,
    isDocumentRoot: boolean,
  ): KDocNodeLike[] {
    const out: KDocNodeLike[] = [];
    let i = start;
    while (i < end) {
      const tok = tokens[i];
      if (tok.type !== "html_block" && tok.type !== "paragraph_open") {
        this.pendingDrawingMeta = null;
      }
      if (tok.type !== "html_block" && tok.type !== "heading_open") {
        this.pendingHeadingMeta = null;
      }

      switch (tok.type) {
        case "heading_open": {
          const closeIdx = findMatchingClose(
            tokens,
            i,
            "heading_open",
            "heading_close",
          );
          const prefixId = this.takePendingBlockId();
          this.pendingInlineBlockId = "";
          const rawLevel = Number.parseInt(tok.tag.slice(1), 10);
          const level = Math.min(
            6,
            Math.max(1, Number.isNaN(rawLevel) ? 1 : rawLevel),
          );
          const inlineTok = tokens[i + 1];
          const inlineChildren =
            inlineTok?.type === "inline" ? (inlineTok.children ?? []) : [];
          const pieces = this.collectInlinePieces(inlineChildren, []);
          let inlines: KDocNodeLike[] = [];
          const trailingImgs: KDocNodeLike[] = [];
          for (const pc of pieces) {
            if (pc.isBlock) trailingImgs.push(pc.block);
            else inlines.push(pc.inline);
          }
          inlines = trimWhitespaceInlines(inlines);
          const inlineId = this.pendingInlineBlockId;
          this.pendingInlineBlockId = "";
          const attrs: Record<string, unknown> = { level };
          if (this.pendingHeadingMeta) {
            if (this.pendingHeadingMeta.numbering) {
              attrs.numbering = true;
              if (
                this.pendingHeadingMeta.numberingStart !== undefined &&
                this.pendingHeadingMeta.numberingStart >= 1
              ) {
                attrs.numberingStart = this.pendingHeadingMeta.numberingStart;
              }
              inlines = stripLeadingHeadingNumber(inlines);
            }
            this.pendingHeadingMeta = null;
          }
          const id = this.allocateBlockId(inlineId, prefixId);
          const plain = plainTextFromInlines(inlines);
          if (isDocumentRoot) {
            const trimmed = plain.trim();
            if (level === 1) {
              this.topLevelH1Count += 1;
              if (!this.seenTopLevelHeading && trimmed) {
                this.leadingTopLevelH1 = trimmed;
              }
            }
            if (trimmed) this.seenTopLevelHeading = true;
          }
          this.registerHeadingAnchor(id, plain);
          out.push(
            { type: "heading", id, attrs, content: inlines },
            ...trailingImgs,
          );
          i = closeIdx + 1;
          break;
        }

        case "columns_open": {
          const closeIdx = findMatchingClose(
            tokens,
            i,
            "columns_open",
            "columns_close",
          );
          const prefixId = this.takePendingBlockId();
          const children = this.convertBlocks(tokens, i + 1, closeIdx, false);
          const blk: KDocNodeLike = {
            type: "columns",
            id: this.allocateBlockId(prefixId),
            content: children,
          };
          if (tok.meta?.gap !== undefined) {
            blk.attrs = { gap: tok.meta.gap };
          }
          out.push(blk);
          i = closeIdx + 1;
          break;
        }

        case "column_open": {
          const closeIdx = findMatchingClose(
            tokens,
            i,
            "column_open",
            "column_close",
          );
          const prefixId = this.takePendingBlockId();
          let children = this.convertBlocks(tokens, i + 1, closeIdx, false);
          if (children.length === 0) children = [this.emptyParagraph()];
          const blk: KDocNodeLike = {
            type: "column",
            id: this.allocateBlockId(prefixId),
            content: children,
          };
          if (tok.meta?.width !== undefined) {
            blk.attrs = { width: tok.meta.width };
          }
          out.push(blk);
          i = closeIdx + 1;
          break;
        }

        case "paragraph_open": {
          const closeIdx = findMatchingClose(
            tokens,
            i,
            "paragraph_open",
            "paragraph_close",
          );
          const inlineTok = tokens[i + 1];
          const inlineChildren =
            inlineTok?.type === "inline" ? (inlineTok.children ?? []) : [];
          out.push(...this.convertParagraphInlines(inlineChildren));
          i = closeIdx + 1;
          break;
        }

        case "blockquote_open": {
          const closeIdx = findMatchingClose(
            tokens,
            i,
            "blockquote_open",
            "blockquote_close",
          );
          const prefixId = this.takePendingBlockId();
          let children = this.convertBlocks(tokens, i + 1, closeIdx, false);
          if (children.length > 0 && children[0].type === "paragraph") {
            const alert = detectAndStripGfmAlert(children[0]);
            if (alert) {
              children = alert.updated
                ? [alert.updated, ...children.slice(1)]
                : children.slice(1);
              if (children.length === 0) children = [this.emptyParagraph()];
              out.push({
                type: "callout",
                id: this.allocateBlockId(prefixId),
                attrs: { kind: alert.kind },
                content: children,
              });
              i = closeIdx + 1;
              break;
            }
          }
          if (children.length === 0) children = [this.emptyParagraph()];
          out.push({
            type: "blockquote",
            id: this.allocateBlockId(prefixId),
            content: children,
          });
          i = closeIdx + 1;
          break;
        }

        case "fence": {
          const prefixId = this.takePendingBlockId();
          const info = tok.info.trim();
          const lang = info ? info.split(/\s+/)[0] : "";
          const code = tok.content;
          if (lang.toLowerCase() === "mermaid") {
            out.push(this.buildMermaidBlock(code, prefixId));
          } else {
            out.push(this.buildCodeBlock(lang, code, prefixId));
          }
          i += 1;
          break;
        }

        case "code_block": {
          const prefixId = this.takePendingBlockId();
          out.push(this.buildCodeBlock("", tok.content, prefixId));
          i += 1;
          break;
        }

        case "math_block": {
          const prefixId = this.takePendingBlockId();
          out.push({
            type: "mathBlock",
            id: this.allocateBlockId(prefixId),
            attrs: { latex: tok.content },
          });
          i += 1;
          break;
        }

        case "hr": {
          const prefixId = this.takePendingBlockId();
          out.push({
            type: "divider",
            id: this.allocateBlockId(prefixId),
          });
          i += 1;
          break;
        }

        case "bullet_list_open":
        case "ordered_list_open": {
          const isOrdered = tok.type === "ordered_list_open";
          const closeIdx = findMatchingClose(
            tokens,
            i,
            tok.type,
            isOrdered ? "ordered_list_close" : "bullet_list_close",
          );
          const listBlk = this.convertList(tokens, i, closeIdx, isOrdered);
          if (listBlk) out.push(listBlk);
          i = closeIdx + 1;
          break;
        }

        case "table_open": {
          const closeIdx = findMatchingClose(
            tokens,
            i,
            "table_open",
            "table_close",
          );
          const tblBlk = this.convertTable(tokens, i, closeIdx);
          if (tblBlk) out.push(tblBlk);
          i = closeIdx + 1;
          break;
        }

        case "html_block": {
          out.push(...this.handleHtmlBlock(tok.content));
          i += 1;
          break;
        }

        default:
          i += 1;
          break;
      }
    }
    return out;
  }

  private buildCodeBlock(
    lang: string,
    code: string,
    preferredId: string,
  ): KDocNodeLike {
    const trimmed = code.endsWith("\n") ? code.slice(0, -1) : code;
    const attrs: Record<string, unknown> = {};
    if (isValidKDocCodeLanguage(lang)) attrs.language = lang;
    const content: KDocNodeLike[] = trimmed
      ? [{ type: "text", text: trimmed }]
      : [];
    return {
      type: "codeBlock",
      id: this.allocateBlockId(preferredId),
      attrs,
      content,
    };
  }

  private buildMermaidBlock(code: string, preferredId: string): KDocNodeLike {
    const trimmed = code.endsWith("\n") ? code.slice(0, -1) : code;
    return {
      type: "mermaidBlock",
      id: this.allocateBlockId(preferredId),
      attrs: { code: trimmed },
    };
  }

  private convertParagraphInlines(
    inlineTokens: readonly Token[],
  ): KDocNodeLike[] {
    const prefixId = this.takePendingBlockId();
    this.pendingInlineBlockId = "";
    const pieces = this.collectInlinePieces(inlineTokens, []);
    const inlineId = this.pendingInlineBlockId;
    this.pendingInlineBlockId = "";
    this.pendingDrawingMeta = null;
    if (pieces.length === 0) return [];

    const out: KDocNodeLike[] = [];
    let usedPrefix = false;
    const consumePreferred = (): string => {
      if (usedPrefix) return "";
      usedPrefix = true;
      return inlineId || prefixId;
    };
    let curInlines: KDocNodeLike[] = [];
    const flushPara = () => {
      const trimmed = trimWhitespaceInlines(curInlines);
      if (trimmed.length > 0) {
        out.push({
          type: "paragraph",
          id: this.allocateBlockId(consumePreferred()),
          content: trimmed,
        });
      }
      curInlines = [];
    };

    for (const pc of pieces) {
      if (pc.isBlock) {
        flushPara();
        if (!usedPrefix && prefixId && !inlineId && pc.block.id) {
          pc.block.id = this.ids.claimBlockId(prefixId);
          usedPrefix = true;
        }
        out.push(pc.block);
      } else {
        curInlines.push(pc.inline);
      }
    }
    flushPara();
    return out;
  }

  private convertList(
    tokens: readonly Token[],
    openIdx: number,
    closeIdx: number,
    isOrdered: boolean,
  ): KDocNodeLike | null {
    const listId = this.takePendingBlockId();
    const itemRanges: Array<{ start: number; end: number }> = [];
    let cursor = openIdx + 1;
    while (cursor < closeIdx) {
      if (tokens[cursor].type === "list_item_open") {
        const itemClose = findMatchingClose(
          tokens,
          cursor,
          "list_item_open",
          "list_item_close",
        );
        itemRanges.push({ start: cursor + 1, end: itemClose });
        cursor = itemClose + 1;
      } else {
        cursor += 1;
      }
    }
    if (itemRanges.length === 0) return null;

    const isTask = itemRanges.some(
      (range) =>
        extractTaskCheckboxFromRange(tokens, range.start, range.end) !== null,
    );

    const items: KDocNodeLike[] = [];
    for (const range of itemRanges) {
      const taskInfo = isTask
        ? extractTaskCheckboxFromRange(tokens, range.start, range.end)
        : null;
      const itemTokens = taskInfo
        ? stripTaskPrefixInTokens(tokens, range.start, range.end)
        : tokens.slice(range.start, range.end);
      let content = this.convertBlocks(itemTokens, 0, itemTokens.length, false);
      if (content.length === 0) content = [this.emptyParagraph()];
      if (isTask) {
        items.push({
          type: "taskItem",
          id: this.ids.nextBlockId(),
          attrs: { checked: taskInfo?.checked ?? false },
          content,
        });
      } else {
        items.push({
          type: "listItem",
          id: this.ids.nextBlockId(),
          content,
        });
      }
    }

    if (isTask) {
      return {
        type: "taskList",
        id: this.allocateBlockId(listId),
        content: items,
      };
    }
    if (isOrdered) {
      const startAttr = Number.parseInt(
        getTokenAttr(tokens[openIdx], "start") || "1",
        10,
      );
      const start =
        Number.isSafeInteger(startAttr) && startAttr >= 1 ? startAttr : 1;
      return {
        type: "orderedList",
        id: this.allocateBlockId(listId),
        attrs: { start },
        content: items,
      };
    }
    return {
      type: "bulletList",
      id: this.allocateBlockId(listId),
      content: items,
    };
  }

  private convertTable(
    tokens: readonly Token[],
    openIdx: number,
    closeIdx: number,
  ): KDocNodeLike | null {
    const tableId = this.takePendingBlockId();
    const rows: KDocNodeLike[] = [];
    let i = openIdx + 1;
    let inHeader = false;
    while (i < closeIdx) {
      const tok = tokens[i];
      if (tok.type === "thead_open") {
        inHeader = true;
        i += 1;
      } else if (tok.type === "thead_close") {
        inHeader = false;
        i += 1;
      } else if (tok.type === "tr_open") {
        const trClose = findMatchingClose(tokens, i, "tr_open", "tr_close");
        const cells: KDocNodeLike[] = [];
        let j = i + 1;
        while (j < trClose) {
          const ct = tokens[j];
          if (ct.type === "th_open" || ct.type === "td_open") {
            const cellCloseType =
              ct.type === "th_open" ? "th_close" : "td_close";
            const cellClose = findMatchingClose(
              tokens,
              j,
              ct.type,
              cellCloseType,
            );
            const inlineTok = tokens[j + 1];
            const inlineChildren =
              inlineTok?.type === "inline" ? (inlineTok.children ?? []) : [];
            let cellBlocks = this.convertParagraphInlines(inlineChildren);
            if (cellBlocks.length === 0) cellBlocks = [this.emptyParagraph()];
            const styleAttr = String(ct.attrGet("style") ?? "");
            const alignMatch =
              /(?:^|;)\s*text-align\s*:\s*(left|center|right)\s*(?:;|$)/i.exec(
                styleAttr,
              );
            const cellObj: KDocNodeLike = {
              type:
                inHeader || ct.type === "th_open" ? "tableHeader" : "tableCell",
              id: this.ids.nextBlockId(),
              content: cellBlocks,
            };
            if (alignMatch) {
              cellObj.attrs = { align: alignMatch[1].toLowerCase() };
            }
            cells.push(cellObj);
            j = cellClose + 1;
          } else {
            j += 1;
          }
        }
        if (cells.length > 0) {
          rows.push({
            type: "tableRow",
            id: this.ids.nextBlockId(),
            content: cells,
          });
        }
        i = trClose + 1;
      } else {
        i += 1;
      }
    }
    if (rows.length === 0) return null;
    return {
      type: "table",
      id: this.allocateBlockId(tableId),
      content: rows,
    };
  }

  private handleHtmlBlock(rawHtml: string): KDocNodeLike[] {
    const blockId = parseBlockIdComment(rawHtml);
    if (blockId) {
      this.pendingBlockId = blockId;
      return [];
    }
    const drawMeta = parseDocFabricDrawingComment(rawHtml);
    if (drawMeta) {
      this.pendingDrawingMeta = drawMeta;
      this.pendingHeadingMeta = null;
      return [];
    }
    const headingMeta = parseDocFabricHeadingComment(rawHtml);
    if (headingMeta) {
      this.pendingHeadingMeta = headingMeta;
      this.pendingDrawingMeta = null;
      return [];
    }
    const img = extractWhitelistedHtmlImageBlock(rawHtml);
    if (img) {
      const prefixId = this.takePendingBlockId();
      this.pendingHeadingMeta = null;
      const blk = this.handleImage(img.src, img.alt);
      if (prefixId) blk.id = this.ids.claimBlockId(prefixId);
      return [blk];
    }
    const prefixId = this.takePendingBlockId();
    this.pendingDrawingMeta = null;
    this.pendingHeadingMeta = null;
    this.addWarning(
      "html_stripped",
      "raw HTML block was stripped or converted to plain text",
    );
    const plain = stripHtmlToPlainText(rawHtml);
    if (!plain) return [];
    return [
      {
        type: "paragraph",
        id: this.allocateBlockId(prefixId),
        content: [{ type: "text", text: plain }],
      },
    ];
  }

  private collectInlinePieces(
    tokens: readonly Token[],
    initialMarks: readonly InlineMark[],
  ): FlowPiece[] {
    const out: FlowPiece[] = [];
    const markStack: InlineMark[][] = [initialMarks as InlineMark[]];
    const curMarks = () => markStack[markStack.length - 1];

    for (let i = 0; i < tokens.length; i += 1) {
      const tok = tokens[i];
      switch (tok.type) {
        case "text":
          if (tok.content) {
            out.push({
              isBlock: false,
              inline: makeTextInline(tok.content, curMarks()),
            });
          }
          break;
        case "softbreak":
          out.push({
            isBlock: false,
            inline: makeTextInline(" ", curMarks()),
          });
          break;
        case "hardbreak":
          out.push({ isBlock: false, inline: { type: "hardBreak" } });
          break;
        case "code_inline":
          if (tok.content) {
            out.push({
              isBlock: false,
              inline: makeTextInline(
                tok.content,
                appendMark(curMarks(), { type: "code" }),
              ),
            });
          }
          break;
        case "strong_open":
          markStack.push(appendMark(curMarks(), { type: "bold" }));
          break;
        case "em_open":
          markStack.push(appendMark(curMarks(), { type: "italic" }));
          break;
        case "s_open":
          markStack.push(appendMark(curMarks(), { type: "strike" }));
          break;
        case "strong_close":
        case "em_close":
        case "s_close":
        case "link_close":
          if (markStack.length > 1) markStack.pop();
          break;
        case "highlight_inline":
          if (tok.content) {
            out.push({
              isBlock: false,
              inline: makeTextInline(
                tok.content,
                appendMark(curMarks(), { type: "highlight" }),
              ),
            });
          }
          break;
        case "inline_math":
          if (tok.content) {
            out.push({
              isBlock: false,
              inline: {
                type: "inlineMath",
                attrs: { latex: tok.content },
              },
            });
          }
          break;
        case "link_open": {
          const rawHref = getTokenAttr(tok, "href").trim();
          const lowerHref = rawHref.toLowerCase();
          const isAutoLink =
            tok.markup === "autolink" || tok.markup === "linkify";
          const parsedDocUri = parseKDocDocUri(rawHref);
          if (parsedDocUri.isKDocScheme) {
            if (parsedDocUri.valid) {
              const occId = this.ids.nextOccurrenceId();
              const attrs: Record<string, unknown> = {
                occurrenceId: occId,
                documentId: parsedDocUri.docId,
              };
              if (parsedDocUri.blockId) attrs.blockId = parsedDocUri.blockId;
              markStack.push(
                appendLinkMark(curMarks(), { type: "documentLink", attrs }),
              );
            } else {
              this.addWarning(
                "link_target_unresolved",
                `invalid kdoc link "${rawHref}" degraded to plain text`,
              );
              markStack.push(curMarks());
            }
            break;
          }
          if (isAutoLink) {
            if (isSafeKDocLinkHref(rawHref)) {
              this.doc.linkStats.external += 1;
              markStack.push(
                appendLinkMark(curMarks(), {
                  type: "link",
                  attrs: { href: rawHref },
                }),
              );
            } else {
              this.addWarning(
                "link_target_unresolved",
                `unsafe auto-link "${rawHref}" degraded to plain text`,
              );
              markStack.push(curMarks());
            }
            break;
          }
          if (
            lowerHref.startsWith("javascript:") ||
            lowerHref.startsWith("data:") ||
            lowerHref.startsWith("vbscript:")
          ) {
            this.addWarning(
              "html_stripped",
              `unsafe link scheme in "${rawHref}" stripped to plain text`,
            );
            markStack.push(curMarks());
          } else if (
            lowerHref.startsWith("http://") ||
            lowerHref.startsWith("https://") ||
            lowerHref.startsWith("mailto:")
          ) {
            if (isSafeKDocLinkHref(rawHref)) {
              this.doc.linkStats.external += 1;
              markStack.push(
                appendLinkMark(curMarks(), {
                  type: "link",
                  attrs: { href: rawHref },
                }),
              );
            } else {
              this.addWarning(
                "link_target_unresolved",
                `external link "${rawHref}" contains invalid characters and degraded to plain text`,
              );
              markStack.push(curMarks());
            }
          } else {
            const occId = this.ids.nextOccurrenceId();
            markStack.push(
              appendLinkMark(curMarks(), {
                type: "__pendingLink",
                attrs: { occurrenceId: occId, rawHref },
              }),
            );
          }
          break;
        }
        case "image": {
          const dest = getTokenAttr(tok, "src").trim();
          const alt = collectTokenPlainText(tok.children ?? []).trim();
          out.push({ isBlock: true, block: this.handleImage(dest, alt) });
          break;
        }
        case "html_inline": {
          const raw = tok.content;
          const blockId = parseBlockIdComment(raw);
          if (blockId) {
            this.pendingInlineBlockId = blockId;
            const prev = out[out.length - 1];
            if (
              prev &&
              !prev.isBlock &&
              prev.inline.type === "text" &&
              prev.inline.text?.endsWith(" ")
            ) {
              const trimmed = prev.inline.text.slice(0, -1);
              if (!trimmed) out.pop();
              else prev.inline.text = trimmed;
            }
            break;
          }
          const drawMeta = parseDocFabricDrawingComment(raw);
          if (drawMeta) {
            this.pendingDrawingMeta = drawMeta;
            break;
          }
          if (BR_TAG_RE.test(raw.trim())) {
            out.push({ isBlock: false, inline: { type: "hardBreak" } });
            break;
          }
          const img = extractWhitelistedHtmlImageInline(raw);
          if (img) {
            out.push({
              isBlock: true,
              block: this.handleImage(img.src, img.alt),
            });
            break;
          }
          this.addWarning("html_stripped", "inline raw HTML tag was stripped");
          const plain = stripHtmlToPlainText(raw);
          if (plain) {
            out.push({
              isBlock: false,
              inline: makeTextInline(plain, curMarks()),
            });
          }
          break;
        }
        default:
          break;
      }
    }
    return out;
  }

  private handleImage(rawDest: string, alt: string): KDocNodeLike {
    const meta = this.pendingDrawingMeta;
    this.pendingDrawingMeta = null;

    const dest = rawDest.trim();
    if (!isSafeHtmlImageSrc(dest)) {
      this.addWarning(
        "image_unavailable",
        "unsupported or empty image source degraded to text",
      );
      return this.unavailableImageParagraph(alt);
    }

    const lower = dest.toLowerCase();
    if (lower.startsWith("http://") || lower.startsWith("https://")) {
      if (dest.length > 2048) {
        this.addWarning(
          "image_unavailable",
          "external image URL exceeds maximum length",
        );
        return this.unavailableImageParagraph(alt);
      }
      const placeholder = this.recordImageRef("external", dest, alt, "", 0);
      return this.makeImageBlock(placeholder, alt);
    }

    if (
      lower.startsWith(KDOC_ASSET_URI_PREFIX) ||
      lower.startsWith(DOCFABRIC_ASSET_URI_PREFIX)
    ) {
      const prefix = lower.startsWith(KDOC_ASSET_URI_PREFIX)
        ? KDOC_ASSET_URI_PREFIX
        : DOCFABRIC_ASSET_URI_PREFIX;
      const assetId = dest.slice(prefix.length).trim();
      if (!isValidKDocId(assetId)) {
        this.addWarning(
          "image_unavailable",
          `invalid asset reference "${dest}" degraded to text`,
        );
        return this.unavailableImageParagraph(alt);
      }
      this.recordDirectAssetRef(`${prefix}${assetId}`, assetId, alt);
      return this.makeImageBlock(assetId, alt);
    }

    if (
      lower.startsWith(KDOC_URI_SCHEME_PREFIX) ||
      lower.startsWith(DOCFABRIC_URI_SCHEME)
    ) {
      this.addWarning(
        "image_unavailable",
        `unsupported asset URI "${dest}" degraded to text`,
      );
      return this.unavailableImageParagraph(alt);
    }

    const unescaped = unescapeLocalImagePath(dest);
    if (this.opts.resolveLocalDrawing) {
      const drw =
        this.opts.resolveLocalDrawing(dest) ??
        (unescaped ? this.opts.resolveLocalDrawing(unescaped) : null);
      if (drw) return this.handleResolvedDrawing(drw, alt, meta);
    }

    if (this.opts.resolveLocalImageMeta) {
      const found =
        this.opts.resolveLocalImageMeta(dest) ??
        (unescaped ? this.opts.resolveLocalImageMeta(unescaped) : null);
      if (
        !found ||
        !SUPPORTED_IMPORT_IMAGE_MEDIA_TYPES.has(found.mediaType) ||
        found.byteSize <= 0
      ) {
        this.addWarning(
          "image_unavailable",
          `referenced local image "${dest}" was missing or unsupported`,
        );
        return this.unavailableImageParagraph(alt);
      }
      const placeholder = this.recordImageRef(
        "local",
        found.resolvedSourceRef,
        alt,
        found.mediaType,
        found.byteSize,
      );
      return this.makeImageBlock(placeholder, alt);
    }

    if (this.opts.resolveLocalImage) {
      const found =
        this.opts.resolveLocalImage(dest) ??
        (unescaped ? this.opts.resolveLocalImage(unescaped) : null);
      if (
        !found ||
        !SUPPORTED_IMPORT_IMAGE_MEDIA_TYPES.has(found.mediaType) ||
        found.data.byteLength === 0
      ) {
        this.addWarning(
          "image_unavailable",
          `referenced local image "${dest}" was missing or unsupported`,
        );
        return this.unavailableImageParagraph(alt);
      }
      const placeholder = this.recordImageRef(
        "local",
        found.resolvedSourceRef,
        alt,
        found.mediaType,
        found.data.byteLength,
        found.data,
      );
      return this.makeImageBlock(placeholder, alt);
    }

    const sourceRef = unescaped ?? dest;
    this.addWarning(
      "image_unavailable",
      `local relative image "${sourceRef}" has no file bytes in single-file Markdown upload`,
    );
    const placeholder = this.recordImageRef("local", sourceRef, alt, "", 0);
    return this.makeImageBlock(placeholder, alt);
  }

  private handleResolvedDrawing(
    drw: ResolvedLocalDrawing,
    alt: string,
    meta: DrawingCommentMeta | null,
  ): KDocNodeLike {
    if (!drw.valid) {
      this.addWarning(
        "image_unavailable",
        drw.reason?.trim() ||
          "paired drawing resource failed validation and was degraded",
      );
      const rawLabel = alt.trim() || meta?.title?.trim() || "";
      const label = rawLabel ? `画板不可用: ${rawLabel}` : "画板不可用";
      return {
        type: "paragraph",
        id: this.ids.nextBlockId(),
        content: [{ type: "text", text: `[${label}]` }],
      };
    }

    let title = alt.trim() || meta?.title?.trim() || drw.title?.trim() || "";
    if (runeLength(title) > MAX_DRAWING_TITLE_RUNES) {
      title = truncateRunes(title, MAX_DRAWING_TITLE_RUNES).trim();
    }
    const placeholderId = deterministicPlaceholderDrawingId(drw.sourceSvgPath);
    if (!this.seenDrawingByKey.has(placeholderId)) {
      this.seenDrawingByKey.add(placeholderId);
      this.doc.drawings.push({
        placeholderDrawingId: placeholderId,
        sourceSvgPath: drw.sourceSvgPath,
        sourceSchemaPath: drw.sourceSchemaPath,
        title,
        widthPx: drw.widthPx,
        heightPx: drw.heightPx,
        svgBytes: drw.svgBytes,
        schemaBytes: drw.schemaBytes,
      });
    }

    const attrs: Record<string, unknown> = {
      drawingId: placeholderId,
      version: 1,
    };
    if (title) attrs.title = title;
    if (meta) {
      if (
        typeof meta.width === "number" &&
        Number.isSafeInteger(meta.width) &&
        meta.width >= 1 &&
        meta.width <= 2000
      ) {
        attrs.width = meta.width;
      }
      if (
        meta.align === "left" ||
        meta.align === "center" ||
        meta.align === "right"
      ) {
        attrs.align = meta.align;
      }
    }
    return {
      type: "drawingBlock",
      id: this.ids.nextBlockId(),
      attrs,
    };
  }

  private recordImageRef(
    kind: ImportImageKind,
    sourceRef: string,
    altText: string,
    mediaType: string,
    byteSize: number,
    data?: Uint8Array,
  ): string {
    const placeholderId = deterministicPlaceholderAssetId(kind, sourceRef);
    if (this.doc.images.length >= MAX_IMPORT_IMAGES) return placeholderId;
    if (this.seenImgByKey.has(placeholderId)) return placeholderId;
    const ref: ImportImageRef = {
      kind,
      sourceRef,
      placeholderAssetId: placeholderId,
      altText: clampTrimmedString(altText, 2000),
      mediaType: clampTrimmedString(mediaType, 255),
    };
    if (byteSize > 0 || (data && data.byteLength > 0)) {
      ref.byteSize = byteSize;
    }
    this.seenImgByKey.add(placeholderId);
    this.doc.images.push(ref);
    if (data && data.byteLength > 0) {
      this.doc.imageBytes[placeholderId] = data;
    }
    return placeholderId;
  }

  private recordDirectAssetRef(
    sourceRef: string,
    assetId: string,
    altText: string,
  ): void {
    if (this.doc.images.length >= MAX_IMPORT_IMAGES) return;
    if (this.seenImgByKey.has(assetId)) return;
    this.seenImgByKey.add(assetId);
    this.doc.images.push({
      kind: "local",
      sourceRef,
      placeholderAssetId: assetId,
      altText: clampTrimmedString(altText, 2000),
      mediaType: "",
    });
  }

  private makeImageBlock(assetId: string, altText: string): KDocNodeLike {
    const attrs: Record<string, unknown> = { assetId };
    if (altText) attrs.altText = altText;
    return { type: "image", id: this.ids.nextBlockId(), attrs };
  }

  private unavailableImageParagraph(alt: string): KDocNodeLike {
    const label = alt.trim() ? `图片不可用: ${alt.trim()}` : "图片不可用";
    return {
      type: "paragraph",
      id: this.ids.nextBlockId(),
      content: [{ type: "text", text: `[${label}]` }],
    };
  }

  private registerHeadingAnchor(blockId: string, plain: string): void {
    if (!blockId) return;
    this.doc.headingSlugToBlock[blockId] = blockId;
    const slug = githubHeadingSlug(plain);
    if (!slug) return;
    const count = this.headingSlugSeen.get(slug) ?? 0;
    this.headingSlugSeen.set(slug, count + 1);
    const key = count === 0 ? slug : `${slug}-${count}`;
    this.doc.headingSlugToBlock[key] = blockId;
  }
}

function detectAndStripGfmAlert(
  para: KDocNodeLike,
): { kind: string; updated: KDocNodeLike | null } | null {
  const inlines = para.content ?? [];
  if (inlines.length === 0) return null;
  const first = inlines[0];
  if (first.type !== "text" || typeof first.text !== "string") return null;
  const m = ALERT_PREFIX_RE.exec(first.text);
  if (!m) return null;
  const tag = m[1].toUpperCase();
  const kind =
    tag === "NOTE" || tag === "IMPORTANT"
      ? "info"
      : tag === "TIP"
        ? "tip"
        : tag === "WARNING"
          ? "warning"
          : tag === "CAUTION"
            ? "danger"
            : "";
  if (!kind) return null;

  const restText = first.text.slice(m[0].length);
  const newInlines: KDocNodeLike[] = [];
  if (restText) {
    newInlines.push({ ...first, text: restText });
  }
  let startIdx = 1;
  if (!restText && inlines.length > 1 && inlines[1].type === "hardBreak") {
    startIdx = 2;
  }
  newInlines.push(...inlines.slice(startIdx));
  if (newInlines.length === 0) return { kind, updated: null };
  return { kind, updated: { ...para, content: newInlines } };
}

function extractTaskCheckboxFromRange(
  tokens: readonly Token[],
  start: number,
  end: number,
): { checked: boolean } | null {
  let i = start;
  while (i < end) {
    if (
      tokens[i].type === "paragraph_open" &&
      tokens[i + 1]?.type === "inline"
    ) {
      const children = tokens[i + 1].children ?? [];
      const first = children[0];
      if (first?.type === "text") {
        const m = TASK_PREFIX_RE.exec(first.content);
        if (m) return { checked: m[1].toLowerCase() === "x" };
      }
      const closeIdx = findMatchingClose(
        tokens,
        i,
        "paragraph_open",
        "paragraph_close",
      );
      i = closeIdx + 1;
      continue;
    }
    if (
      tokens[i].type === "bullet_list_open" ||
      tokens[i].type === "ordered_list_open"
    ) {
      const closeIdx = findMatchingClose(
        tokens,
        i,
        tokens[i].type,
        tokens[i].type === "ordered_list_open"
          ? "ordered_list_close"
          : "bullet_list_close",
      );
      i = closeIdx + 1;
      continue;
    }
    i += 1;
  }
  return null;
}

function stripTaskPrefixInTokens(
  tokens: readonly Token[],
  start: number,
  end: number,
): Token[] {
  const sliced = tokens.slice(start, end);
  let stripped = false;
  return sliced.map((tok, idx) => {
    if (
      stripped ||
      tok.type !== "inline" ||
      sliced[idx - 1]?.type !== "paragraph_open" ||
      !tok.children?.length
    ) {
      return tok;
    }
    const first = tok.children[0];
    if (first.type !== "text") return tok;
    const m = TASK_PREFIX_RE.exec(first.content);
    if (!m) return tok;
    stripped = true;
    const rest = first.content.slice(m[0].length);
    const clonedFirst = Object.assign(
      Object.create(Object.getPrototypeOf(first)),
      first,
      { content: rest },
    ) as Token;
    const nextChildren = rest
      ? [clonedFirst, ...tok.children.slice(1)]
      : tok.children.slice(1);
    return Object.assign(Object.create(Object.getPrototypeOf(tok)), tok, {
      children: nextChildren,
    }) as Token;
  });
}

function ensureContiguousDocumentLinkOccurrences(
  doc: KDocDocumentLike,
  ids: BlockIdAllocator,
): void {
  const seen = new Set<string>();
  const walk = (node: NormalizableNode | NormalizableDocument) => {
    const content = node.content;
    if (!Array.isArray(content)) return;
    let prevOcc = "";
    let prevTarget = "";
    for (const child of content) {
      if (!child || typeof child !== "object") {
        prevOcc = "";
        prevTarget = "";
        continue;
      }
      if (child.type === "text") {
        const marks = child.marks;
        let activeOcc = "";
        let activeTarget = "";
        if (Array.isArray(marks)) {
          for (let i = 0; i < marks.length; i += 1) {
            const mk = marks[i];
            if (!mk || mk.type !== "documentLink" || !mk.attrs) continue;
            let occ =
              typeof mk.attrs.occurrenceId === "string"
                ? mk.attrs.occurrenceId
                : "";
            const docId =
              typeof mk.attrs.documentId === "string"
                ? mk.attrs.documentId
                : "";
            const blkId =
              typeof mk.attrs.blockId === "string" ? mk.attrs.blockId : "";
            const target = `${docId}#${blkId}`;
            if (
              !occ ||
              (seen.has(occ) && (prevOcc !== occ || prevTarget !== target))
            ) {
              occ = ids.nextOccurrenceId();
              marks[i] = { ...mk, attrs: { ...mk.attrs, occurrenceId: occ } };
            }
            seen.add(occ);
            activeOcc = occ;
            activeTarget = target;
          }
        }
        prevOcc = activeOcc;
        prevTarget = activeTarget;
        continue;
      }
      prevOcc = "";
      prevTarget = "";
      walk(child);
    }
  };
  walk(doc);
}

function resolveAnchorSlug(
  slugMap: Record<string, string>,
  rawFrag: string,
): string | null {
  if (!rawFrag) return null;
  if (Object.hasOwn(slugMap, rawFrag)) return slugMap[rawFrag];
  try {
    const decoded = decodeURIComponent(rawFrag);
    if (decoded) {
      if (Object.hasOwn(slugMap, decoded)) return slugMap[decoded];
      const lowerDecoded = decoded.toLowerCase();
      if (Object.hasOwn(slugMap, lowerDecoded)) return slugMap[lowerDecoded];
    }
  } catch {
    // ignore malformed escape
  }
  const lower = rawFrag.toLowerCase();
  if (Object.hasOwn(slugMap, lower)) return slugMap[lower];
  return null;
}

function walkPendingLinks(
  node: NormalizableNode | NormalizableDocument,
  resolve: (rawHref: string, occId: string) => KDocMarkLike | null,
): void {
  if (!Array.isArray(node.content)) return;
  for (const child of node.content) {
    if (!child || typeof child !== "object") continue;
    if (child.type === "text") {
      if (!Array.isArray(child.marks)) continue;
      const nextMarks: KDocMarkLike[] = [];
      for (const mk of child.marks) {
        if (mk.type === "__pendingLink") {
          const rawHref =
            typeof mk.attrs?.rawHref === "string" ? mk.attrs.rawHref : "";
          const occId =
            typeof mk.attrs?.occurrenceId === "string"
              ? mk.attrs.occurrenceId
              : "";
          const replacement = resolve(rawHref, occId);
          if (replacement) nextMarks.push(replacement);
          continue;
        }
        nextMarks.push(mk);
      }
      if (nextMarks.length === 0) delete child.marks;
      else child.marks = nextMarks;
      continue;
    }
    walkPendingLinks(child, resolve);
  }
}

function resolveSingleDocLinks(
  builder: KDocBuilder,
  doc: MarkdownToKdocResult,
): void {
  walkPendingLinks(doc.document, (rawHref) => {
    if (rawHref.startsWith("#")) {
      const frag = rawHref.slice(1);
      const targetId = resolveAnchorSlug(doc.headingSlugToBlock, frag);
      if (targetId) {
        return { type: "link", attrs: { href: `#${targetId}` } };
      }
      if (isSafeKDocLinkHref(rawHref)) {
        return { type: "link", attrs: { href: rawHref } };
      }
      builder.addWarning(
        "link_target_unresolved",
        `anchor link "${rawHref}" could not be resolved`,
      );
      return null;
    }
    doc.linkStats.relativeTotal += 1;
    doc.linkStats.unresolved += 1;
    builder.addWarning(
      "link_target_unresolved",
      `relative link "${rawHref}" cannot be resolved in single-file upload`,
    );
    return null;
  });
}

export function markdownToKdoc(
  markdown: string,
  options: MarkdownToKdocOptions = {},
): MarkdownToKdocResult {
  const rawBytes = utf8Bytes(markdown);
  const res: MarkdownToKdocResult = {
    suggestedTitle: "",
    explicitTitle: "",
    document: {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [],
    },
    images: [],
    imageBytes: {},
    drawings: [],
    warnings: [],
    linkStats: {
      external: 0,
      relativeTotal: 0,
      resolved: 0,
      unresolved: 0,
    },
    headingSlugToBlock: {},
    sourceSha256: sha256Hex(rawBytes),
    byteSize: rawBytes.byteLength,
  };

  const ids = new BlockIdAllocator();
  const builder = new KDocBuilder(options, res, ids);
  const normalized = normalizeMarkdownNewlines(markdown);
  const fm = extractYamlFrontmatter(normalized);
  if (fm.found) {
    builder.addWarning(
      "front_matter_removed",
      "YAML frontmatter was removed during import",
    );
  }

  const tokens = defaultMd.parse(fm.body, {});
  res.document.content = builder.convertBlocks(tokens, 0, tokens.length, true);

  const normStats = normalizeKDocNesting(res.document, ids);
  if (normStats.flattenedNestedTables > 0) {
    builder.addWarning(
      "table_merged_cells_flattened",
      "nested table was flattened to satisfy KDoc nesting rules",
    );
  }
  if (
    normStats.flattenedNestedTabs > 0 ||
    normStats.flattenedNestedColumns > 0 ||
    normStats.flattenedColumnsInTable > 0 ||
    normStats.flattenedOverDepth > 0
  ) {
    builder.addWarning(
      "style_ignored",
      "overly deep nested containers were flattened to satisfy KDoc nesting rules",
    );
  }

  normalizeKDocArrays(res.document);
  ensureContiguousDocumentLinkOccurrences(res.document, ids);

  if (!options.deferLinks) {
    resolveSingleDocLinks(builder, res);
  }

  let explicitTitle = fm.title.trim();
  if (
    !explicitTitle &&
    builder.topLevelH1Count === 1 &&
    builder.leadingTopLevelH1
  ) {
    explicitTitle = builder.leadingTopLevelH1;
  }
  if (explicitTitle) {
    res.explicitTitle = clampTitle(explicitTitle, "");
  }
  const fallbackTitle =
    res.explicitTitle ||
    (options.fileName ? titleFromFilename(options.fileName) : "");
  res.suggestedTitle = clampTitle(fallbackTitle, "Untitled Document");

  return res;
}

export function parseMarkdownBlocks(markdown: string): KDocNodeLike[] {
  return markdownToKdoc(markdown).document.content;
}
