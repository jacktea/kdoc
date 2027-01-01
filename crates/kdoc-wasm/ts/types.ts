export type RasterTaskKind = "decode_rgba" | "svg_to_rgba" | "svg_to_png";

export interface RasterTask {
  sha256: string;
  mediaType: string;
  kind: RasterTaskKind;
  dataBase64: string;
}

export interface PreRasterizedEntry {
  sha256: string;
  width: number;
  height: number;
  rgbaBase64?: string;
  pngBase64?: string;
}

export interface HostImageRasterizer {
  rasterizeTask(task: RasterTask): Promise<PreRasterizedEntry>;
}

export type FontGroup = "latin" | "math" | "cjk";

export type FontCacheBackend = "cache-storage" | "opfs" | "memory";

export interface FontSpec {
  id: string;
  group: FontGroup;
  family: string;
  url: string;
}

export interface LoadedFontResult {
  spec: FontSpec;
  bytes: Uint8Array;
  cacheHit: boolean;
  storage: FontCacheBackend;
}

export interface KdocDiffSideBinding {
  label: string;
  blocks: Record<string, unknown>[];
}

export interface KdocDiffBinding {
  base: KdocDiffSideBinding;
  left: KdocDiffSideBinding;
  right: KdocDiffSideBinding;
  readonlyBlockIds: string[];
}

export interface RoundTripAnalyzeResult {
  report: Record<string, unknown>;
  kdocDiff: KdocDiffBinding;
}

export interface RoundTripExportResult {
  docxBytes: Uint8Array;
  snapshot: Record<string, unknown>;
  filename: string;
}

export interface TypstPdfCompileMeta {
  pageCount: number;
  warnings: Record<string, unknown>[];
  compilerDiagnostics: Record<string, unknown>[];
  degradations: Record<string, unknown>[];
  usesNativeMitex: boolean;
}

export interface TypstPdfCompileResult {
  pdf: Uint8Array;
  meta: TypstPdfCompileMeta;
  compileMs: number;
  loadedFonts: {
    id: string;
    family: string;
    cacheHit: boolean;
    storage: FontCacheBackend;
  }[];
}
