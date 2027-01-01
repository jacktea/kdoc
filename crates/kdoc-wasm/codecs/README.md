# `@jacktea/kdoc-codecs-wasm`

Lazy-loaded WebAssembly Web Worker codecs for offline KDoc document operations in the browser:

- **Native Package** (`.dfpkg`) packing and inspection
- DOCX export & import
- Word Round-Trip Diff analysis (binds directly to `<kdoc-diff>`)
- EPUB export, ReqIF import, Confluence XHTML import, Notion Markdown/archive import, and OpenAPI 3.x import

Built without `resvg`, `usvg`, `image`, or `typst`. SVG rasterization and image decoding delegate to the browser host via `createImageBitmap` + `OffscreenCanvas` (producing `v2:canvas:<16hex>` perceptual hashes).

## Install

```bash
npm install @jacktea/kdoc-codecs-wasm
```

## Usage

```ts
import {
  bindRoundtripToKdocDiff,
  createKdocCodecsClient,
} from "@jacktea/kdoc-codecs-wasm";

const codecs = createKdocCodecsClient();
const dfpkgBytes = await codecs.packDfpkg({
  kind: "document",
  scope: "document",
  contentMode: "working_copy",
  documents: [],
});

// Connect Word Round-Trip analysis directly to <kdoc-diff>:
const analyzed = await codecs.analyzeDocxRoundtrip(docxBytes, {
  snapshot,
  scopeId: "spec-1",
  currentDocument,
  currentRevision: 1,
});
bindRoundtripToKdocDiff(diffElement, analyzed);

codecs.terminate();
```

If your bundler serves the Worker or `.wasm` binary from a custom path, pass `workerUrl` and/or `wasmUrl`:

```ts
const codecs = createKdocCodecsClient({
  workerUrl: "/assets/codecs.worker.js",
  wasmUrl: "/assets/kdoc_codecs_wasm_bg.wasm",
});
```

## License

`AGPL-3.0-only` — see `LICENSE`.
