import init, { TypstPdfEngine } from "../kdoc-typst-wasm/kdoc_typst_wasm.js";

type WorkerRequest = {
  id: number;
  method: string;
  args: unknown[];
  wasmUrl?: string;
};

let initPromise: Promise<TypstPdfEngine> | null = null;

async function ensureEngine(wasmUrl?: string): Promise<TypstPdfEngine> {
  if (!initPromise) {
    initPromise = (wasmUrl ? init({ module_or_path: wasmUrl }) : init()).then(
      () => new TypstPdfEngine(),
    );
  }
  return initPromise;
}

self.onmessage = async (event: MessageEvent<WorkerRequest>) => {
  const { id, method, args, wasmUrl } = event.data;
  try {
    const engine = await ensureEngine(wasmUrl);
    let result: unknown;
    switch (method) {
      case "registerFont":
        result = engine.registerFont(args[0] as Uint8Array);
        break;
      case "clearFonts":
        engine.clearFonts();
        result = undefined;
        break;
      case "fontCount":
        result = engine.fontCount();
        break;
      case "loadedFontFamilies":
        result = JSON.parse(engine.loadedFontFamilies());
        break;
      case "compileKdocToPdf": {
        const started = performance.now();
        const raw = engine.compileKdocToPdf(
          args[0] as string,
          (args[1] as string | undefined) ?? undefined,
        ) as { pdf: Uint8Array; metaJson: string };
        const compileMs = performance.now() - started;
        result = {
          pdf: raw.pdf,
          meta: JSON.parse(raw.metaJson),
          compileMs,
        };
        break;
      }
      case "compileTypstSourceToPdf": {
        const started = performance.now();
        const raw = engine.compileTypstSourceToPdf(
          args[0] as string,
          (args[1] as string | undefined) ?? undefined,
          (args[2] as string | undefined) ?? undefined,
        ) as { pdf: Uint8Array; metaJson: string };
        const compileMs = performance.now() - started;
        result = {
          pdf: raw.pdf,
          meta: JSON.parse(raw.metaJson),
          compileMs,
        };
        break;
      }
      default:
        throw new Error(`Unknown kdoc-typst-wasm method: ${method}`);
    }
    const transfer =
      result &&
      typeof result === "object" &&
      "pdf" in result &&
      (result as { pdf: unknown }).pdf instanceof Uint8Array
        ? [(result as { pdf: Uint8Array }).pdf.buffer]
        : undefined;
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
