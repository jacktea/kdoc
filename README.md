# kdoc

English | [简体中文](./README.zh-CN.md)

**kdoc** is a structured document format specification, pure-Go validation and multi-format conversion toolkit (`github.com/jacktea/kdoc`), and a suite of modular TypeScript/React SDK packages (`@jacktea/kdoc-*`) for authoring, rendering, diffing, and merging rich technical documents.

## Features

- **Strict, Editor-Independent Document Model**: KDoc V1 JSON Schema with closed node/mark definitions, stable block IDs, document links/includes, and cross-language validation parity between Go and TypeScript.
- **Dual-Mode Rich-Text Editor (`@jacktea/kdoc-editor`)**: Supports both modern block-style editing (handles, drag reordering, slash menu, selection bubble) and classic toolbar mode (`variant="classic"`), plus a Custom Block SDK that maps business blocks losslessly to standard KDoc V1 on export.
- **Semantic Document Diff & Merge (`@jacktea/kdoc-diff`)**: Unified, split, and Markdown source diff views with block-level interactive merge, outline navigation, and change stepping.
- **Cross-Framework Embedding**: Ship React components, framework-agnostic imperative mounts (`vanilla`), and Shadow DOM Web Components (`<kdoc-editor>`, `<kdoc-diff>`). Styles and KaTeX `.woff2` fonts are self-contained with zero Tailwind CSS requirement.
- **Pure-Go Core & Format Codecs (`CGO_ENABLED=0`)**: Validation, migration, index extraction, copy-on-write block patching, permission enforcement, and bidirectional codecs for Markdown, DOCX, Word round-trip diffing, Typst PDF, EPUB, OMG ReqIF 1.2, and `.dfpkg` archives.

## Packages

### TypeScript / npm (`@jacktea/kdoc-*`)

| Package                  | Description                                                                        |
| ------------------------ | ---------------------------------------------------------------------------------- |
| `@jacktea/kdoc-markdown` | Shared Markdown escaping, code-fence, mark-ordering, and container syntax helpers  |
| `@jacktea/kdoc-tiptap`   | KDoc ↔ Tiptap adapter, permission/composition helpers, and `./schema.json`         |
| `@jacktea/kdoc-renderer` | HTML/Markdown renderer, resource adapters, HTML codec, and self-contained KaTeX UI |
| `@jacktea/kdoc-diff`     | Semantic multi-view document diff & merge (React, Vanilla, Web Component)          |
| `@jacktea/kdoc-editor`   | Dual-mode rich-text editor & Custom Block SDK (React, Vanilla, Web Component)      |

### Go Module (`github.com/jacktea/kdoc`)

| Package                  | Description                                                             |
| ------------------------ | ----------------------------------------------------------------------- |
| `kdoc`                   | Validator, migrator, index extractor, block patcher, permissions, rules |
| `transfer`               | Shared export/import bundle model, heading numbering, and safety guards |
| `transfer/markdown`      | Bidirectional KDoc ↔ Markdown conversion (single file and ZIP)          |
| `transfer/docx`          | KDoc ↔ OOXML `.docx` import and export (styles, tables, OMML math)      |
| `transfer/docxroundtrip` | Word round-trip export, streaming parser, fingerprinting, and alignment |
| `transfer/typst`         | KDoc → PDF typesetting engine via Typst CLI (`mitex` math support)      |
| `transfer/epub`          | KDoc → EPUB ebook exporter                                              |
| `transfer/reqif`         | OMG ReqIF 1.2 (`.reqif` / `.reqifz`) codec and three-way diff           |
| `transfer/nativepkg`     | Streaming `.dfpkg` archive encoder, decoder, and integrity verifier     |
| `transfer/pkgschema`     | JSON Schema validator for `.dfpkg` archive manifests and resources      |

## Quick Start

### Frontend (TypeScript / React)

```bash
pnpm add @jacktea/kdoc-editor @jacktea/kdoc-diff @jacktea/kdoc-renderer @jacktea/kdoc-tiptap
```

```tsx
import "@jacktea/kdoc-renderer/styles.css";
import "@jacktea/kdoc-diff/styles.css";
import "@jacktea/kdoc-editor/styles.css";
import "@jacktea/kdoc-editor/theme.css";

import { KdocEditor } from "@jacktea/kdoc-editor";
import { KdocDiffView } from "@jacktea/kdoc-diff";
import { renderKdocHtml } from "@jacktea/kdoc-renderer";
import type { KDocDocument } from "@jacktea/kdoc-tiptap";

const doc: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "paragraph",
      id: "p-1",
      content: [{ type: "text", text: "Hello, KDoc!" }],
    },
  ],
};

const html = renderKdocHtml(doc.content);

export function Example() {
  return (
    <>
      <KdocEditor defaultValue={doc} variant="block" />
      <KdocDiffView
        left={{ label: "Before", format: "kdoc", content: doc }}
        right={{ label: "After", format: "kdoc", content: doc }}
      />
    </>
  );
}
```

### Go

```bash
go get github.com/jacktea/kdoc
```

```go
package main

import (
	"fmt"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer/markdown"
)

func main() {
	doc := kdoc.Document{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type":    "paragraph",
				"id":      "p-1",
				"content": []any{map[string]any{"type": "text", "text": "Hello, KDoc!"}},
			},
		},
	}

	verdict, issues := kdoc.NewFormal().Validate(doc)
	if verdict != kdoc.VerdictValid {
		panic(fmt.Sprintf("invalid document: %+v", issues))
	}

	md, err := markdown.RenderKDoc(doc, markdown.Options{})
	if err != nil {
		panic(err)
	}
	fmt.Println(md)
}
```

## Development

Requires Go `1.27+`, Node.js `24+`, and `pnpm` (`12.21.0`).

```bash
pnpm install          # Install workspace dependencies
pnpm dev:playground   # Launch the interactive playground on http://localhost:5190
pnpm codegen          # Regenerate embedded Go/TS validators, KaTeX assets, and CSS
pnpm build            # Build all 5 packages and the playground
pnpm verify           # Run build, lint, Go vet/tests, TS tests, parity checks, and pack smoke
```

## Repository Structure

```text
schema/       Canonical JSON Schemas and cross-language fixture matrices
kdoc/         Go core library (validation, migration, extraction, patching, permissions)
transfer/     Go format codecs (Markdown, DOCX, Typst, EPUB, ReqIF, .dfpkg)
cmd/          Cross-language validation CLI tools
packages/     The 5 @jacktea/kdoc-* TypeScript SDK packages
playground/   Standalone React + Vite interactive demo
scripts/      Codegen, style compilation, contract checks, and packaging scripts
```

## License

Licensed under [AGPL-3.0-only](./LICENSE).
