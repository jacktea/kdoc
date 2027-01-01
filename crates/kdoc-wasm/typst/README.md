# `@jacktea/kdoc-typst-wasm`

Lazy-loaded WebAssembly PDF typesetting engine powered by embedded Typst `0.15.1` and native Rust MiTeX math translation, running inside a Web Worker.

No CJK or system fonts are bundled in the WASM binary. Instead, `KdocTypstFontLoader` scans the input document (`detectRequiredFontGroups`) to fetch only the required `latin` / `math` / `cjk` font assets on demand and persists them in `CacheStorage` or `OPFS`.

## Install

```bash
npm install @jacktea/kdoc-typst-wasm
```

## Usage

```ts
import { createKdocTypstClient } from "@jacktea/kdoc-typst-wasm";

const typst = createKdocTypstClient({
  fontStorage: "cache-storage", // or "opfs"
  fontSpecs: [
    {
      id: "latin-libertinus",
      group: "latin",
      family: "Libertinus Serif",
      url: "https://cdn.example.com/fonts/LibertinusSerif-Regular.otf",
    },
    {
      id: "math-newcm",
      group: "math",
      family: "New Computer Modern Math",
      url: "https://cdn.example.com/fonts/NewCMMath-Regular.otf",
    },
    {
      id: "cjk-noto",
      group: "cjk",
      family: "Noto Sans CJK SC",
      url: "https://cdn.example.com/fonts/NotoSansCJKsc-Regular.otf",
    },
  ],
});

const { pdf, meta, compileMs, loadedFonts } = await typst.compileKdocToPdf({
  documentId: "doc-1",
  locale: "zh-CN",
  title: "PDF Export",
  body: kdocDocument,
  assets: [],
});

typst.terminate();
```

If your bundler serves the Worker or `.wasm` binary from a custom path, pass `workerUrl` and/or `wasmUrl`.

## License

`AGPL-3.0-only` — see `LICENSE`.
