import { base64ToBytes, createBrowserImageRasterizer } from "./rasterizer.ts";
import type {
  HostImageRasterizer,
  PreRasterizedEntry,
  RasterTask,
  RoundTripAnalyzeResult,
  RoundTripExportResult,
} from "./types.ts";

export interface KdocCodecsClientOptions {
  workerUrl?: string | URL;
  wasmUrl?: string;
  imageRasterizer?: HostImageRasterizer;
}

interface PendingCall {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
}

export class KdocCodecsClient {
  private readonly worker: Worker;
  private readonly wasmUrl: string | undefined;
  private readonly rasterizer: HostImageRasterizer;
  private readonly pending = new Map<number, PendingCall>();
  private nextId = 1;

  constructor(options: KdocCodecsClientOptions = {}) {
    this.worker = options.workerUrl
      ? new Worker(options.workerUrl, { type: "module" })
      : new Worker(new URL("./codecs.worker.js", import.meta.url), {
          type: "module",
        });
    this.wasmUrl = options.wasmUrl;
    this.rasterizer = options.imageRasterizer ?? createBrowserImageRasterizer();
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
        entry.reject(new Error(error ?? "WASM worker error"));
      }
    };
    this.worker.onerror = (event) => {
      const err = new Error(event.message || "kdoc-codecs-wasm worker crashed");
      for (const entry of this.pending.values()) entry.reject(err);
      this.pending.clear();
    };
  }

  private call<T>(method: string, ...args: unknown[]): Promise<T> {
    const id = this.nextId;
    this.nextId += 1;
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, {
        resolve: resolve as (v: unknown) => void,
        reject,
      });
      this.worker.postMessage({
        id,
        method,
        args,
        ...(this.wasmUrl ? { wasmUrl: this.wasmUrl } : {}),
      });
    });
  }

  private async rasterizeTasks(
    tasks: RasterTask[],
  ): Promise<PreRasterizedEntry[]> {
    if (tasks.length === 0) return [];
    const unique = new Map<string, RasterTask>();
    for (const t of tasks) {
      if (!unique.has(t.sha256) || t.kind === "svg_to_png") {
        unique.set(t.sha256, t);
      }
    }
    const entries: PreRasterizedEntry[] = [];
    for (const task of unique.values()) {
      entries.push(await this.rasterizer.rasterizeTask(task));
    }
    return entries;
  }

  packDfpkg(input: Record<string, unknown>): Promise<Uint8Array> {
    return this.call<Uint8Array>("packDfpkg", JSON.stringify(input));
  }

  inspectDfpkg(dfpkgBytes: Uint8Array): Promise<Record<string, unknown>> {
    return this.call("inspectDfpkg", dfpkgBytes);
  }

  async exportDocx(payload: Record<string, unknown>): Promise<Uint8Array> {
    const json = JSON.stringify(payload);
    const tasks = await this.call<RasterTask[]>(
      "collectPayloadRasterTasks",
      json,
    );
    const entries = await this.rasterizeTasks(tasks);
    return this.call<Uint8Array>(
      "exportDocx",
      json,
      entries.length > 0 ? JSON.stringify(entries) : undefined,
    );
  }

  parseDocx(docxBytes: Uint8Array): Promise<Record<string, unknown>> {
    return this.call("parseDocx", docxBytes);
  }

  async exportDocxRoundtrip(
    request: Record<string, unknown>,
  ): Promise<RoundTripExportResult> {
    const json = JSON.stringify(request);
    const tasks = await this.call<RasterTask[]>(
      "collectPayloadRasterTasks",
      json,
    );
    const entries = await this.rasterizeTasks(tasks);
    const raw = await this.call<{
      docxBase64: string;
      snapshot: Record<string, unknown>;
      filename: string;
    }>(
      "exportDocxRoundtrip",
      json,
      entries.length > 0 ? JSON.stringify(entries) : undefined,
    );
    return {
      docxBytes: base64ToBytes(raw.docxBase64),
      snapshot: raw.snapshot,
      filename: raw.filename,
    };
  }

  async analyzeDocxRoundtrip(
    docxBytes: Uint8Array,
    opts: Record<string, unknown>,
  ): Promise<RoundTripAnalyzeResult> {
    const tasks = await this.call<RasterTask[]>(
      "collectDocxMediaTasks",
      docxBytes,
    );
    const entries = await this.rasterizeTasks(tasks);
    const mergedOpts = {
      ...opts,
      ...(entries.length > 0 ? { preRasterized: entries } : {}),
    };
    return this.call<RoundTripAnalyzeResult>(
      "analyzeDocxRoundtrip",
      docxBytes,
      JSON.stringify(mergedOpts),
    );
  }

  applyDocxRoundtripDecisions(
    input: Record<string, unknown>,
  ): Promise<Record<string, unknown>> {
    return this.call("applyDocxRoundtripDecisions", JSON.stringify(input));
  }

  exportEpub(payload: Record<string, unknown>): Promise<Uint8Array> {
    return this.call<Uint8Array>("exportEpub", JSON.stringify(payload));
  }

  async importReqif(reqifBytes: Uint8Array): Promise<Record<string, unknown>> {
    const tasks = await this.call<RasterTask[]>(
      "collectReqifMediaTasks",
      reqifBytes,
    );
    const entries = await this.rasterizeTasks(tasks);
    return this.call(
      "importReqif",
      reqifBytes,
      entries.length > 0 ? JSON.stringify(entries) : undefined,
    );
  }

  importConfluence(
    xhtmlBytes: Uint8Array,
    fileName = "page.html",
  ): Promise<Record<string, unknown>> {
    return this.call("importConfluence", xhtmlBytes, fileName);
  }

  importNotionMarkdown(
    mdBytes: Uint8Array,
    fileName = "page.md",
  ): Promise<Record<string, unknown>> {
    return this.call("importNotionMarkdown", mdBytes, fileName);
  }

  importNotionArchive(zipBytes: Uint8Array): Promise<Record<string, unknown>> {
    return this.call("importNotionArchive", zipBytes);
  }

  importOpenApi(
    specBytes: Uint8Array,
    apiDefinitionId = "openapi-spec",
  ): Promise<Record<string, unknown>> {
    return this.call("importOpenApi", specBytes, apiDefinitionId);
  }

  terminate(): void {
    this.worker.terminate();
  }
}

export function createKdocCodecsClient(
  options: KdocCodecsClientOptions = {},
): KdocCodecsClient {
  return new KdocCodecsClient(options);
}

/**
 * Connects `analyzeDocxRoundtrip` output directly onto a `<kdoc-diff>` element.
 */
export function bindRoundtripToKdocDiff(
  diffElement: HTMLElement & {
    base?: unknown;
    left?: unknown;
    right?: unknown;
    readonlyBlockIds?: readonly string[];
  },
  result: RoundTripAnalyzeResult,
): void {
  diffElement.base = result.kdocDiff.base;
  diffElement.left = result.kdocDiff.left;
  diffElement.right = result.kdocDiff.right;
  diffElement.readonlyBlockIds = result.kdocDiff.readonlyBlockIds;
}
