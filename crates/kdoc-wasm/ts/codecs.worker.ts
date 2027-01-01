import init, {
  analyzeDocxRoundtrip,
  applyDocxRoundtripDecisions,
  collectDocxMediaTasks,
  collectPayloadRasterTasks,
  collectReqifMediaTasks,
  exportDocx,
  exportDocxRoundtrip,
  exportEpub,
  importConfluence,
  importNotionArchive,
  importNotionMarkdown,
  importOpenApi,
  importReqif,
  inspectDfpkg,
  packDfpkg,
  parseDocx,
} from "../kdoc-codecs-wasm/kdoc_codecs_wasm.js";

type WorkerRequest = {
  id: number;
  method: string;
  args: unknown[];
  wasmUrl?: string;
};

let initPromise: Promise<void> | null = null;

async function ensureReady(wasmUrl?: string): Promise<void> {
  if (!initPromise) {
    initPromise = (wasmUrl ? init({ module_or_path: wasmUrl }) : init()).then(
      () => undefined,
    );
  }
  await initPromise;
}

self.onmessage = async (event: MessageEvent<WorkerRequest>) => {
  const { id, method, args, wasmUrl } = event.data;
  try {
    await ensureReady(wasmUrl);
    let result: unknown;
    switch (method) {
      case "packDfpkg":
        result = packDfpkg(args[0] as string);
        break;
      case "inspectDfpkg":
        result = JSON.parse(inspectDfpkg(args[0] as Uint8Array));
        break;
      case "collectPayloadRasterTasks":
        result = JSON.parse(collectPayloadRasterTasks(args[0] as string));
        break;
      case "exportDocx":
        result = exportDocx(
          args[0] as string,
          (args[1] as string | undefined) ?? undefined,
        );
        break;
      case "collectDocxMediaTasks":
        result = JSON.parse(collectDocxMediaTasks(args[0] as Uint8Array));
        break;
      case "parseDocx":
        result = JSON.parse(parseDocx(args[0] as Uint8Array));
        break;
      case "exportDocxRoundtrip":
        result = JSON.parse(
          exportDocxRoundtrip(
            args[0] as string,
            (args[1] as string | undefined) ?? undefined,
          ),
        );
        break;
      case "analyzeDocxRoundtrip":
        result = JSON.parse(
          analyzeDocxRoundtrip(args[0] as Uint8Array, args[1] as string),
        );
        break;
      case "applyDocxRoundtripDecisions":
        result = JSON.parse(applyDocxRoundtripDecisions(args[0] as string));
        break;
      case "exportEpub":
        result = exportEpub(args[0] as string);
        break;
      case "collectReqifMediaTasks":
        result = JSON.parse(collectReqifMediaTasks(args[0] as Uint8Array));
        break;
      case "importReqif":
        result = JSON.parse(
          importReqif(
            args[0] as Uint8Array,
            (args[1] as string | undefined) ?? undefined,
          ),
        );
        break;
      case "importConfluence":
        result = JSON.parse(
          importConfluence(args[0] as Uint8Array, args[1] as string),
        );
        break;
      case "importNotionMarkdown":
        result = JSON.parse(
          importNotionMarkdown(args[0] as Uint8Array, args[1] as string),
        );
        break;
      case "importNotionArchive":
        result = JSON.parse(importNotionArchive(args[0] as Uint8Array));
        break;
      case "importOpenApi":
        result = JSON.parse(
          importOpenApi(args[0] as Uint8Array, args[1] as string),
        );
        break;
      default:
        throw new Error(`Unknown kdoc-codecs-wasm method: ${method}`);
    }
    const transfer = result instanceof Uint8Array ? [result.buffer] : undefined;
    (self as unknown as Worker).postMessage(
      { id, ok: true, result },
      {
        transfer,
      },
    );
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    (self as unknown as Worker).postMessage({ id, ok: false, error: message });
  }
};
