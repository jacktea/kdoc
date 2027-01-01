import type {
  HostImageRasterizer,
  PreRasterizedEntry,
  RasterTask,
} from "./types.ts";

const MAX_SVG_RASTER_EDGE = 1200;

export function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
}

export function base64ToBytes(b64: string): Uint8Array {
  const binary = atob(b64);
  const out = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    out[i] = binary.charCodeAt(i);
  }
  return out;
}

function clampSize(width: number, height: number): [number, number] {
  let w = Math.max(1, Math.round(width || 16));
  let h = Math.max(1, Math.round(height || 16));
  if (w > MAX_SVG_RASTER_EDGE || h > MAX_SVG_RASTER_EDGE) {
    const scale = MAX_SVG_RASTER_EDGE / Math.max(w, h);
    w = Math.max(1, Math.round(w * scale));
    h = Math.max(1, Math.round(h * scale));
  }
  return [w, h];
}

function premultiplyRgba(straight: Uint8ClampedArray): Uint8Array {
  const out = new Uint8Array(straight.length);
  for (let i = 0; i < straight.length; i += 4) {
    const a = straight[i + 3];
    if (a === 255) {
      out[i] = straight[i];
      out[i + 1] = straight[i + 1];
      out[i + 2] = straight[i + 2];
      out[i + 3] = 255;
    } else if (a === 0) {
      out[i] = 0;
      out[i + 1] = 0;
      out[i + 2] = 0;
      out[i + 3] = 0;
    } else {
      out[i] = Math.round((straight[i] * a) / 255);
      out[i + 1] = Math.round((straight[i + 1] * a) / 255);
      out[i + 2] = Math.round((straight[i + 2] * a) / 255);
      out[i + 3] = a;
    }
  }
  return out;
}

function parseSvgDimensions(svgBytes: Uint8Array): [number, number] {
  const text = new TextDecoder().decode(svgBytes.subarray(0, 2048));
  const wMatch = /\bwidth=["']([0-9.]+)(?:px)?["']/i.exec(text);
  const hMatch = /\bheight=["']([0-9.]+)(?:px)?["']/i.exec(text);
  if (wMatch && hMatch) {
    return clampSize(parseFloat(wMatch[1]), parseFloat(hMatch[1]));
  }
  const vbMatch =
    /\bviewBox=["'][0-9.+-]+[,\s]+[0-9.+-]+[,\s]+([0-9.]+)[,\s]+([0-9.]+)["']/i.exec(
      text,
    );
  if (vbMatch) {
    return clampSize(parseFloat(vbMatch[1]), parseFloat(vbMatch[2]));
  }
  return [256, 256];
}

async function decodeViaHtmlImage(
  blob: Blob,
  fallbackW: number,
  fallbackH: number,
): Promise<{
  width: number;
  height: number;
  rgba: Uint8Array;
  png: Uint8Array;
}> {
  if (typeof Image === "undefined" || typeof URL === "undefined") {
    throw new Error(
      "HTMLImageElement SVG fallback unavailable in this context",
    );
  }
  const url = URL.createObjectURL(blob);
  try {
    const img = await new Promise<HTMLImageElement>((resolve, reject) => {
      const el = new Image();
      el.onload = () => resolve(el);
      el.onerror = () => reject(new Error("failed to decode SVG via <img>"));
      el.src = url;
    });
    const [w, h] = clampSize(
      img.naturalWidth || fallbackW,
      img.naturalHeight || fallbackH,
    );
    const canvas = new OffscreenCanvas(w, h);
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("2D OffscreenCanvas context unavailable");
    ctx.drawImage(img, 0, 0, w, h);
    const imageData = ctx.getImageData(0, 0, w, h);
    const rgba = premultiplyRgba(imageData.data);
    const pngBlob = await canvas.convertToBlob({ type: "image/png" });
    const png = new Uint8Array(await pngBlob.arrayBuffer());
    return { width: w, height: h, rgba, png };
  } finally {
    URL.revokeObjectURL(url);
  }
}

/**
 * Browser host `ImageRasterizer` backed by `createImageBitmap` + `OffscreenCanvas`
 * (with main-thread `HTMLImageElement` fallback for SVG blobs when needed).
 */
export function createBrowserImageRasterizer(): HostImageRasterizer {
  const cache = new Map<string, PreRasterizedEntry>();

  return {
    async rasterizeTask(task: RasterTask): Promise<PreRasterizedEntry> {
      const cached = cache.get(task.sha256);
      if (
        cached &&
        (task.kind === "svg_to_png" ? cached.pngBase64 : cached.rgbaBase64)
      ) {
        return cached;
      }

      const raw = base64ToBytes(task.dataBase64);
      const isSvg =
        task.kind === "svg_to_png" ||
        task.kind === "svg_to_rgba" ||
        task.mediaType.toLowerCase().includes("svg");
      const mediaType = isSvg ? "image/svg+xml" : task.mediaType || "image/png";
      const blob = new Blob([raw.slice()], { type: mediaType });

      let width: number;
      let height: number;
      let rgba: Uint8Array;
      let png: Uint8Array | undefined;

      try {
        if (typeof createImageBitmap !== "function") {
          throw new Error("createImageBitmap unavailable");
        }
        const bitmap = await createImageBitmap(blob);
        try {
          const fallback = isSvg
            ? parseSvgDimensions(raw)
            : [bitmap.width, bitmap.height];
          [width, height] = clampSize(
            bitmap.width || fallback[0],
            bitmap.height || fallback[1],
          );
          const canvas = new OffscreenCanvas(width, height);
          const ctx = canvas.getContext("2d");
          if (!ctx) throw new Error("2D OffscreenCanvas context unavailable");
          ctx.drawImage(bitmap, 0, 0, width, height);
          rgba = premultiplyRgba(ctx.getImageData(0, 0, width, height).data);
          if (isSvg) {
            const pngBlob = await canvas.convertToBlob({ type: "image/png" });
            png = new Uint8Array(await pngBlob.arrayBuffer());
          }
        } finally {
          bitmap.close();
        }
      } catch (err) {
        if (!isSvg) {
          throw err;
        }
        const [fw, fh] = parseSvgDimensions(raw);
        const decoded = await decodeViaHtmlImage(blob, fw, fh);
        width = decoded.width;
        height = decoded.height;
        rgba = decoded.rgba;
        png = decoded.png;
      }

      const entry: PreRasterizedEntry = {
        sha256: task.sha256,
        width,
        height,
        rgbaBase64: bytesToBase64(rgba),
        ...(png ? { pngBase64: bytesToBase64(png) } : {}),
      };
      cache.set(task.sha256, entry);
      return entry;
    },
  };
}
