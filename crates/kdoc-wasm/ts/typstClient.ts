import { KdocTypstFontLoader, detectRequiredFontGroups } from "./fontLoader.ts";
import type {
  FontCacheBackend,
  FontSpec,
  TypstPdfCompileMeta,
  TypstPdfCompileResult,
} from "./types.ts";

const MAX_THEME_FONT_COUNT = 8;

export interface KdocTypstClientOptions {
  workerUrl?: string | URL;
  wasmUrl?: string;
  fontSpecs?: readonly FontSpec[];
  fontStorage?: FontCacheBackend;
}

interface PendingCall {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
}

export class KdocTypstClient {
  private readonly worker: Worker;
  private readonly wasmUrl: string | undefined;
  private readonly fontSpecs: readonly FontSpec[];
  private readonly fontLoader: KdocTypstFontLoader;
  private readonly registeredFontIds = new Set<string>();
  private readonly loadedMeta = new Map<
    string,
    { id: string; family: string; cacheHit: boolean; storage: FontCacheBackend }
  >();
  private readonly pending = new Map<number, PendingCall>();
  private nextId = 1;

  constructor(options: KdocTypstClientOptions = {}) {
    this.worker = options.workerUrl
      ? new Worker(options.workerUrl, { type: "module" })
      : new Worker(new URL("./typst.worker.js", import.meta.url), {
          type: "module",
        });
    this.wasmUrl = options.wasmUrl;
    this.fontSpecs = options.fontSpecs ?? [];
    this.fontLoader = new KdocTypstFontLoader(
      options.fontStorage ?? "cache-storage",
    );
    this.worker.onmessage = (event) => {
      const { id, ok, result, error } = event.data as {
        id: number;
        ok: boolean;
        result?: unknown;
        error?: string;
      };
      const entry = this.pending.get(id);
      if (!entry) return;
      this.pending.delete(id);
      if (ok) {
        entry.resolve(result);
      } else {
        entry.reject(new Error(error ?? "kdoc-typst-wasm worker error"));
      }
    };
    this.worker.onerror = (event) => {
      const err = new Error(event.message || "kdoc-typst-wasm worker crashed");
      for (const entry of this.pending.values()) entry.reject(err);
      this.pending.clear();
    };
  }

  private call<T>(
    method: string,
    args: unknown[],
    transfer?: Transferable[],
  ): Promise<T> {
    const id = this.nextId;
    this.nextId += 1;
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, {
        resolve: resolve as (v: unknown) => void,
        reject,
      });
      this.worker.postMessage(
        {
          id,
          method,
          args,
          ...(this.wasmUrl ? { wasmUrl: this.wasmUrl } : {}),
        },
        { transfer },
      );
    });
  }

  async ensureFontsForInput(input: unknown): Promise<
    {
      id: string;
      family: string;
      cacheHit: boolean;
      storage: FontCacheBackend;
    }[]
  > {
    if (this.fontSpecs.length === 0) return [];
    const groups = detectRequiredFontGroups(input);
    const needed = this.fontSpecs.filter(
      (s) => groups.has(s.group) && !this.registeredFontIds.has(s.id),
    );
    if (needed.length > 0) {
      const loaded = await this.fontLoader.loadForGroups(needed, groups);
      for (const item of loaded) {
        const copy = item.bytes.slice();
        await this.call<number>("registerFont", [copy], [copy.buffer]);
        this.registeredFontIds.add(item.spec.id);
        this.loadedMeta.set(item.spec.id, {
          id: item.spec.id,
          family: item.spec.family,
          cacheHit: item.cacheHit,
          storage: item.storage,
        });
      }
    }
    return [...this.loadedMeta.values()];
  }

  async compileKdocToPdf(
    input: Record<string, unknown>,
    options: Record<string, unknown> = {},
  ): Promise<TypstPdfCompileResult> {
    const loadedFonts = await this.ensureFontsForInput(input.body ?? input);
    const registeredFamilies = await this.call<string[]>(
      "loadedFontFamilies",
      [],
    );
    const registeredSet = new Set(registeredFamilies);
    const families: string[] = [];
    const pushUnique = (name: string): void => {
      if (
        name &&
        !families.includes(name) &&
        families.length < MAX_THEME_FONT_COUNT
      ) {
        families.push(name);
      }
    };
    let hasUnmatchedFont = false;
    for (const item of loadedFonts) {
      if (registeredSet.has(item.family)) {
        pushUnique(item.family);
      } else {
        hasUnmatchedFont = true;
      }
    }
    if (families.length === 0 || hasUnmatchedFont) {
      for (const fam of registeredFamilies) {
        pushUnique(fam);
      }
    }
    const existingTheme = (options.theme ?? {}) as Record<string, unknown>;
    const mergedOptions: Record<string, unknown> = {
      ...options,
      theme: {
        ...(families.length > 0 && !existingTheme.bodyFonts
          ? { bodyFonts: families }
          : {}),
        ...(families.length > 0 && !existingTheme.headingFonts
          ? { headingFonts: families }
          : {}),
        ...existingTheme,
      },
    };
    const raw = await this.call<{
      pdf: Uint8Array;
      meta: TypstPdfCompileMeta;
      compileMs: number;
    }>("compileKdocToPdf", [
      JSON.stringify(input),
      JSON.stringify(mergedOptions),
    ]);
    return {
      ...raw,
      loadedFonts,
    };
  }

  async compileTypstSourceToPdf(
    mainTypst: string,
    extraFiles?: { relPath: string; dataBase64: string }[],
    options?: Record<string, unknown>,
  ): Promise<TypstPdfCompileResult> {
    const loadedFonts = await this.ensureFontsForInput(mainTypst);
    const raw = await this.call<{
      pdf: Uint8Array;
      meta: TypstPdfCompileMeta;
      compileMs: number;
    }>("compileTypstSourceToPdf", [
      mainTypst,
      extraFiles ? JSON.stringify(extraFiles) : undefined,
      options ? JSON.stringify(options) : undefined,
    ]);
    return {
      ...raw,
      loadedFonts,
    };
  }

  async clearFontCache(): Promise<void> {
    await this.fontLoader.clear();
  }

  terminate(): void {
    this.worker.terminate();
  }
}

export function createKdocTypstClient(
  options: KdocTypstClientOptions = {},
): KdocTypstClient {
  return new KdocTypstClient(options);
}
