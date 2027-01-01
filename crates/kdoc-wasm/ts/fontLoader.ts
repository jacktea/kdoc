import type {
  FontCacheBackend,
  FontGroup,
  FontSpec,
  LoadedFontResult,
} from "./types.ts";

const CACHE_NAME = "kdoc-typst-fonts-v1";
const OPFS_DIR = "kdoc-typst-fonts";

function hasCjkChar(text: string): boolean {
  for (let i = 0; i < text.length; i += 1) {
    const code = text.codePointAt(i);
    if (code === undefined) continue;
    if (code > 0xffff) i += 1;
    if (
      (code >= 0x3000 && code <= 0x30ff) ||
      (code >= 0x3400 && code <= 0x4dbf) ||
      (code >= 0x4e00 && code <= 0x9fff) ||
      (code >= 0xac00 && code <= 0xd7af) ||
      (code >= 0xf900 && code <= 0xfaff)
    ) {
      return true;
    }
  }
  return false;
}

/**
 * Inspects a KDoc document tree (or raw text) to select only the font groups
 * actually needed for PDF compilation (avoiding unnecessary CJK downloads).
 */
export function detectRequiredFontGroups(input: unknown): Set<FontGroup> {
  const groups = new Set<FontGroup>(["latin"]);
  const visit = (node: unknown): void => {
    if (typeof node === "string") {
      if (hasCjkChar(node)) groups.add("cjk");
      return;
    }
    if (Array.isArray(node)) {
      for (const item of node) visit(item);
      return;
    }
    if (!node || typeof node !== "object") return;
    const obj = node as Record<string, unknown>;
    if (obj.type === "mathBlock" || obj.type === "inlineMath") {
      groups.add("math");
    }
    for (const val of Object.values(obj)) {
      visit(val);
    }
  };
  visit(input);
  return groups;
}

function safeFileKey(id: string): string {
  return id.replace(/[^a-zA-Z0-9._-]/g, "_");
}

async function readCacheStorage(url: string): Promise<Uint8Array | null> {
  if (typeof caches === "undefined") return null;
  try {
    const cache = await caches.open(CACHE_NAME);
    const resp = await cache.match(url);
    if (!resp) return null;
    return new Uint8Array(await resp.arrayBuffer());
  } catch {
    return null;
  }
}

async function writeCacheStorage(
  url: string,
  bytes: Uint8Array,
): Promise<boolean> {
  if (typeof caches === "undefined") return false;
  try {
    const cache = await caches.open(CACHE_NAME);
    await cache.put(
      url,
      new Response(bytes.slice(), {
        headers: { "content-type": "application/octet-stream" },
      }),
    );
    return true;
  } catch {
    return false;
  }
}

async function readOpfs(id: string): Promise<Uint8Array | null> {
  if (typeof navigator === "undefined" || !navigator.storage?.getDirectory) {
    return null;
  }
  try {
    const root = await navigator.storage.getDirectory();
    const dir = await root.getDirectoryHandle(OPFS_DIR, { create: true });
    const handle = await dir.getFileHandle(safeFileKey(id), { create: false });
    const file = await handle.getFile();
    return new Uint8Array(await file.arrayBuffer());
  } catch {
    return null;
  }
}

async function writeOpfs(id: string, bytes: Uint8Array): Promise<boolean> {
  if (typeof navigator === "undefined" || !navigator.storage?.getDirectory) {
    return false;
  }
  try {
    const root = await navigator.storage.getDirectory();
    const dir = await root.getDirectoryHandle(OPFS_DIR, { create: true });
    const handle = await dir.getFileHandle(safeFileKey(id), { create: true });
    const writable = await handle.createWritable();
    await writable.write(bytes.slice());
    await writable.close();
    return true;
  } catch {
    return false;
  }
}

/**
 * On-demand font loader persisting downloaded `.ttf`/`.otf`/`.ttc` assets in
 * `CacheStorage` or `OPFS`, with in-flight request deduplication.
 */
export class KdocTypstFontLoader {
  private readonly backend: FontCacheBackend;
  private readonly memory = new Map<string, Uint8Array>();
  private readonly inflight = new Map<string, Promise<LoadedFontResult>>();

  constructor(backend: FontCacheBackend = "cache-storage") {
    this.backend = backend;
  }

  async load(spec: FontSpec): Promise<LoadedFontResult> {
    const existing = this.inflight.get(spec.id);
    if (existing) return existing;

    const task = this.loadInner(spec).finally(() => {
      this.inflight.delete(spec.id);
    });
    this.inflight.set(spec.id, task);
    return task;
  }

  private async loadInner(spec: FontSpec): Promise<LoadedFontResult> {
    if (this.backend === "cache-storage") {
      const hit = await readCacheStorage(spec.url);
      if (hit && hit.byteLength > 0) {
        return { spec, bytes: hit, cacheHit: true, storage: "cache-storage" };
      }
    } else if (this.backend === "opfs") {
      const hit = await readOpfs(spec.id);
      if (hit && hit.byteLength > 0) {
        return { spec, bytes: hit, cacheHit: true, storage: "opfs" };
      }
    }

    const memHit = this.memory.get(spec.id);
    if (memHit && memHit.byteLength > 0) {
      return { spec, bytes: memHit, cacheHit: true, storage: "memory" };
    }

    const resp = await fetch(spec.url);
    if (!resp.ok) {
      throw new Error(
        `failed to fetch font ${spec.id} from ${spec.url}: HTTP ${resp.status}`,
      );
    }
    const bytes = new Uint8Array(await resp.arrayBuffer());

    let storage: FontCacheBackend = "memory";
    if (this.backend === "cache-storage") {
      storage = (await writeCacheStorage(spec.url, bytes))
        ? "cache-storage"
        : "memory";
    } else if (this.backend === "opfs") {
      storage = (await writeOpfs(spec.id, bytes)) ? "opfs" : "memory";
    }
    if (storage === "memory") {
      this.memory.set(spec.id, bytes);
    }
    return { spec, bytes, cacheHit: false, storage };
  }

  async loadForGroups(
    specs: readonly FontSpec[],
    groups: ReadonlySet<FontGroup>,
  ): Promise<LoadedFontResult[]> {
    const selected = specs.filter((s) => groups.has(s.group));
    return Promise.all(selected.map((s) => this.load(s)));
  }

  async clear(): Promise<void> {
    this.memory.clear();
    if (this.backend === "cache-storage" && typeof caches !== "undefined") {
      await caches.delete(CACHE_NAME);
    } else if (
      this.backend === "opfs" &&
      typeof navigator !== "undefined" &&
      navigator.storage?.getDirectory
    ) {
      try {
        const root = await navigator.storage.getDirectory();
        await root.removeEntry(OPFS_DIR, { recursive: true });
      } catch {
        // Directory may not exist yet.
      }
    }
  }
}
