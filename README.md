# kdoc

English | [简体中文](./README.zh-CN.md)

**kdoc** is a structured document format specification, a pure-Go validation and multi-format conversion toolkit (`github.com/jacktea/kdoc`), and a suite of modular TypeScript/React SDK packages (`@jacktea/kdoc-*`) for authoring, rendering, diffing, and merging rich technical documents.

## Features

- **Strict, Editor-Independent Document Model**: KDoc V1 JSON Schema with closed node/mark definitions, stable block IDs, document links/includes, and cross-language validation parity between Go and TypeScript.
- **Dual-Mode Rich-Text Editor (`@jacktea/kdoc-editor`)**: Supports both modern block-style editing (handles, drag reordering, slash menu, selection bubble) and classic toolbar mode (`variant="classic"`), plus a Custom Block SDK that maps business blocks losslessly to standard KDoc V1 on export.
- **Semantic Document Diff & Merge (`@jacktea/kdoc-diff`)**: Unified, split, and Markdown source diff views with block-level interactive merge, outline navigation, and change stepping.
- **Cross-Framework Embedding**: Ship React components, framework-agnostic imperative mounts (`vanilla`), and Shadow DOM Web Components (`<kdoc-editor>`, `<kdoc-diff>`). Styles and KaTeX `.woff2` fonts are self-contained with no Tailwind CSS requirement.
- **Pure-Go Core & Format Codecs (`CGO_ENABLED=0`)**: Validation, migration, index extraction, copy-on-write block patching, permission enforcement, and codecs for Markdown, DOCX, Word round-trip diffing, Typst PDF, EPUB, OMG ReqIF 1.2, and `.dfpkg` archives.

## Packages

### TypeScript / npm (`@jacktea/kdoc-*`)

| Package                  | Description                                                                          |
| ------------------------ | ------------------------------------------------------------------------------------ |
| `@jacktea/kdoc-markdown` | Shared Markdown syntax primitives and container serializers for KDoc documents       |
| `@jacktea/kdoc-tiptap`   | KDoc ↔ Tiptap adapters, validation, permissions/compose helpers, and `schema.json`   |
| `@jacktea/kdoc-renderer` | HTML/Markdown renderer, HTML codec, resource adapters, and self-contained KaTeX UI   |
| `@jacktea/kdoc-diff`     | Semantic multi-view document diff & merge (React, Vanilla, Web Component)            |
| `@jacktea/kdoc-editor`   | Dual-mode rich-text editor & Custom Block SDK (React, Vanilla, Web Component)        |
| `@jacktea/kdoc-collab`   | Optional Yjs CRDT real-time collaboration adapter ([guide](./docs/collaboration.md)) |

### Go Module (`github.com/jacktea/kdoc`)

| Package                  | Description                                                                 |
| ------------------------ | --------------------------------------------------------------------------- |
| `kdoc`                   | Validator, migrator, index extractor, block patcher, permissions, and rules |
| `transfer`               | Shared export/import bundle model, heading numbering, and safety guards     |
| `transfer/markdown`      | Bidirectional KDoc ↔ Markdown conversion (single file and ZIP)              |
| `transfer/docx`          | KDoc ↔ OOXML `.docx` import and export (styles, tables, OMML math)          |
| `transfer/docxroundtrip` | Word round-trip export, streaming parser, fingerprinting, and alignment     |
| `transfer/typst`         | KDoc → PDF typesetting engine via Typst CLI (`mitex` math support)          |
| `transfer/epub`          | KDoc → EPUB ebook exporter                                                  |
| `transfer/reqif`         | OMG ReqIF 1.2 (`.reqif` / `.reqifz`) codec and three-way diff               |
| `transfer/nativepkg`     | Streaming `.dfpkg` archive encoder, decoder, and integrity verifier         |
| `transfer/pkgschema`     | JSON Schema validator for `.dfpkg` archive manifests and resources          |

## Quick Start

### Frontend (TypeScript / React)

```bash
pnpm add @jacktea/kdoc-editor @jacktea/kdoc-diff @jacktea/kdoc-renderer @jacktea/kdoc-tiptap
```

Each package ships self-contained CSS (including fonts and renderer layout). Import the stylesheets for the packages you use:

```tsx
import "@jacktea/kdoc-renderer/styles.css";
import "@jacktea/kdoc-diff/styles.css";
import "@jacktea/kdoc-editor/styles.css";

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
      <KdocEditor
        defaultValue={doc}
        variant="block"
        onKdocChange={(next) => console.log(next)}
      />
      <KdocDiffView
        left={{ label: "Before", format: "kdoc", content: doc }}
        right={{ label: "After", format: "kdoc", content: doc }}
      />
      <div className="kdoc-body" dangerouslySetInnerHTML={{ __html: html }} />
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

Common Go core entry points:

- `kdoc.NewFormal().Validate(doc)` — full write/authoring validation; `ValidateIntegrity` checks stored content compatibility; `ValidateStructure` checks schema shape only.
- `kdoc.NewMigrator(kdoc.FormalSchemaResource()).Migrate(doc)` — validates version dispatch and returns a deep-copied V1 document.
- `kdoc.ExtractIndex(doc)` — plain text, headings, document links, asset and drawing references.
- `kdoc.ApplyBlockOps(doc, ops, parser)` — copy-on-write block insert/replace/delete/move operations.
- `kdoc.ResolveBlockPermissions` / `ValidateBlockPermissionChanges` — shared block permission policy and change validation.

## Documentation

- [Interactive Docs & Online Playground](./docs/playground.md) — full-featured static sandbox (JSON diagnostics, 3-Way merge, block permissions, custom blocks, format conversion & RAG chunker, searchable docs hub) and GitHub Pages deployment.
- [Product roadmap](./ROADMAP.md) — milestone plan, dependency graph, and tracked GitHub issues.
- [ADR-0001: Licensing and release governance](./docs/adr/0001-licensing-and-release-governance.md) — `AGPL-3.0-only` decision, lockstep SemVer, LTS compatibility window, and dependency license audit.
- [`kdoc` CLI guide](./docs/cli.md) — unified command-line tool, exit codes, piping, and CI examples.
- [`kdoc mcp` Server & RAG chunking guide](./docs/mcp.md) — official stdio MCP Server, client configs, security boundaries, and Go/TS chunking examples.
- [KDoc V1 specification](./schema/kdoc/README.md) — node contract, marks, validation layers, and examples.
- [KDoc migration boundary](./schema/kdoc/MIGRATION.md) — version dispatch and lossless current-version processing.
- [`.dfpkg` package contract](./schema/dfpkg/README.md) — archive payload schemas and validation entry points.
- [Real-time collaboration (`@jacktea/kdoc-collab`)](./docs/collaboration.md) — optional Yjs CRDT adapter, deterministic block ID repair, invariant guards, and presence/cursor integration.
- Package guides: [markdown](./packages/kdoc-markdown/README.md), [tiptap](./packages/kdoc-tiptap/README.md), [renderer](./packages/kdoc-renderer/README.md), [diff](./packages/kdoc-diff/README.md), [editor](./packages/kdoc-editor/README.md), [collab](./packages/kdoc-collab/README.md).

## Development

Requires Go `1.27+`, Node.js `24+`, and `pnpm` (`12.21.0`).

```bash
pnpm install          # Install workspace dependencies
pnpm dev:playground   # Launch the interactive playground on http://localhost:5190
pnpm codegen          # Regenerate embedded Go/TS validators, KaTeX assets, and CSS
pnpm build            # Build all 6 packages and the playground
pnpm test             # Run package builds, Go tests, TS tests, and contract checks
pnpm verify           # Run build, lint, Go/TS tests, contract checks, and pack smoke
```

Useful targeted commands:

```bash
pnpm test:go          # Go vet and tests
pnpm test:ts          # Package unit tests
pnpm test:contracts   # TS/Go schema, validation, migration, and .dfpkg parity
pnpm pack:sdk         # Pack the 6 SDK packages into offline tarballs
```

## Repository Structure

```text
schema/       Canonical JSON Schemas (KDoc V1, .dfpkg), fixtures, and migration cases
kdoc/         Go core library (validation, migration, extraction, patching, permissions)
transfer/     Go format codecs (Markdown, DOCX, Typst, EPUB, ReqIF, .dfpkg)
cmd/          Unified kdoc CLI (cmd/kdoc) and cross-language contract matrix tools
packages/     The 6 @jacktea/kdoc-* TypeScript SDK packages
playground/   Standalone React + Vite interactive demo
scripts/      Codegen, style compilation, contract checks, and packaging scripts
```

## License

Licensed under [AGPL-3.0-only](./LICENSE) (strong copyleft; commercial dual-licensing inquiries may be arranged separately in the future). All 6 `@jacktea/kdoc-*` packages and the `github.com/jacktea/kdoc` Go module share lockstep SemVer versions, with KDoc V1 Schema backward compatibility during `0.x`, a 1-minor deprecation window from `1.0.0`, and target LTS floors of Node.js `>=20.19.0` and Go `1.24` (see [ADR-0001](./docs/adr/0001-licensing-and-release-governance.md)).
