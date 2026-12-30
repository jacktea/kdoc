# `@jacktea/kdoc-diff`

Standalone semantic document diff and merge engine for KDoc V1, Tiptap JSON, and HTML. It provides a zero-DOM core, a framework-agnostic imperative mount, a Shadow DOM Web Component, and a thin React component.

## Install

```bash
pnpm add @jacktea/kdoc-diff
```

The root React entry requires React 18.2+ / 19 as an optional peer dependency. The `core`, `vanilla`, and `web-component` entries have no React runtime requirement; import `@jacktea/kdoc-diff/styles.css` for the self-contained stylesheet (includes KaTeX, renderer, and diff layout).

## Entry Points

| Entry                              | Contents                                                                                                                                                                                                                                         |
| ---------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `@jacktea/kdoc-diff`               | React `KdocDiffView` and public types; re-exports the core                                                                                                                                                                                       |
| `@jacktea/kdoc-diff/core`          | Zero-React, zero-DOM engine: `buildKdocDocumentDiff`, `buildKdocSourceDiff`, `mergeKdocDiff`, `normalizeDiffInput`, `renderBlockDiffHtml`, `renderSplitSideBlockHtml`, `renderSourceDiffHtml`, `kdocToMarkdown`, controller and resource helpers |
| `@jacktea/kdoc-diff/vanilla`       | `mountKdocDiff(target, options)` returning a handle with `update`, `setViewMode`, `setFullscreen`, `setDecision`, `setAllDecisions`, `getMergeDecisions`, `getStats`, `destroy`                                                                  |
| `@jacktea/kdoc-diff/web-component` | `<kdoc-diff>` custom element (`defineKdocDiffElement`, `KdocDiffElement`) with Shadow DOM isolation                                                                                                                                              |
| `@jacktea/kdoc-diff/styles.css`    | Self-contained stylesheet with `--kdoc-diff-*` tokens falling back to `--console-*` and built-in light/dark palettes                                                                                                                             |

## React Usage

```tsx
import "@jacktea/kdoc-diff/styles.css";
import { useState } from "react";
import { KdocDiffView } from "@jacktea/kdoc-diff";
import type { KDocDocument } from "@jacktea/kdoc-tiptap";

const before: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "paragraph",
      id: "p-1",
      content: [{ type: "text", text: "Old text" }],
    },
  ],
};

const after: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "paragraph",
      id: "p-1",
      content: [{ type: "text", text: "New text" }],
    },
  ],
};

export function Example() {
  const [mode, setMode] = useState<"unified" | "split" | "source">("unified");
  return (
    <KdocDiffView
      left={{ label: "Before", format: "kdoc", content: before }}
      right={{ label: "After", format: "kdoc", content: after }}
      viewMode={mode}
      onViewModeChange={(next) =>
        setMode(next as "unified" | "split" | "source")
      }
    />
  );
}
```

### Input Formats

Each side accepts one of:

- `{ label, format: "kdoc", content }`
- `{ label, format: "tiptap", content }`
- `{ label, format: "html", content }` — sanitized through `htmlToKdoc`; warnings are reported via `onImportWarnings`
- `{ label, format: "markdown", content }` — parsed through `markdownToKdoc` from `@jacktea/kdoc-markdown`; respects `imageSourceMode` and forwards normalized import warnings via `onImportWarnings`
- `{ label, blocks }` — backward-compatible block array input

`normalizeDiffInput` exposes the same normalization step for non-UI callers.

### View Modes and Merge

- `defaultViewMode`: `"unified"` (default), `"split"`, or `"source"` (Markdown source diff). Controlled `viewMode` / `onViewModeChange` are supported; hosts can add extra tabs with `headerExtraViews`.
- `mode`: `"review"` (default, read-only diff) or `"merge"`. In merge mode pass controlled `decisions` (`Record<anchorId, "left" | "right">`) and handle `onDecisionChange`. In React/Vanilla a default `"left"` choice applies to undecided blocks.
- After collecting decisions, produce a valid merged document with `mergeKdocDiff(left, right, diffResult, decisions)` from `@jacktea/kdoc-diff/core`. It validates the merged output against the KDoc V1 schema, deduplicates block IDs and `documentLink.occurrenceId`s, and never skips validation.
- Other useful options: `collapseUnchanged` (default `true`), `enableSimilarityMatch` (default `true`), `highlightedBlockId`, `locale` (`"zh"` / `"en"` or host labels), `theme` (`"light"` / `"dark"` / `"auto"`), fullscreen control (`fullscreenMode` / `isFullscreen` / `onFullscreenChange`).

## Vanilla and Web Component

```ts
import "@jacktea/kdoc-diff/styles.css";
import { mountKdocDiff } from "@jacktea/kdoc-diff/vanilla";

const handle = mountKdocDiff(document.querySelector("#diff")!, {
  left: { label: "Before", format: "kdoc", content: before },
  right: { label: "After", format: "kdoc", content: after },
  defaultViewMode: "split",
});

handle.update({ theme: "dark" });
handle.setViewMode("source");
console.log(handle.getStats());
handle.destroy();
```

```html
<script type="module">
  import "@jacktea/kdoc-diff/web-component";
  const el = document.createElement("kdoc-diff");
  el.left = { label: "Before", format: "kdoc", content: before };
  el.right = { label: "After", format: "kdoc", content: after };
  document.body.append(el);
</script>
```

`<kdoc-diff>` auto-registers when the `web-component` entry is imported (`defineKdocDiffElement(tagName?)` can register a custom tag name). It supports attributes such as `mode`, `view-mode`, `locale`, `theme`, `collapse-unchanged`, `fullscreen-mode`, `is-fullscreen`, `enable-similarity-match`, `empty-copy`, `image-source-mode`, and `allowed-image-schemes`, plus JS properties `left`, `right`, `resourceAdapter`, `resolveAssets`, `previewHost`, `highlightedBlockId`, `headerExtraViews`, and `decisions`. It emits composed events: `kdoc-diff-decision-change`, `kdoc-diff-mode-change`, `kdoc-diff-fullscreen-change`, and `kdoc-diff-import-warnings`.

## Diff Engine Guarantees

- **No editor runtime**: the package does not depend on `@tiptap/react` or `@tiptap/pm`; the core has no DOM dependency. `@jacktea/kdoc-markdown`, `@jacktea/kdoc-renderer`, and `@jacktea/kdoc-tiptap` are reused for serialization and validation.
- **Block-level semantic diff**: detects added/removed/modified/moved blocks, heading numbering/columns/table/code changes, similarity pairing, collapse groups, outline navigation and change stepping.
- **Source view**: deterministic Markdown rendering of both sides with line-level and inline highlights and collapsed unchanged hunks (configurable via `contextLines` / `collapseUnchanged`).
- **Resource resolution**: accepts `resourceAdapter` (`@jacktea/kdoc-renderer` host/external/inline strategies), legacy `resolveAssets` / `previewHost`, and `imageSourceMode` / `allowHttpImages` / `allowRelativeImages` / `allowSvgImages` policy options. Safe external image URLs and inline Base64 raster images are supported without configuration; unresolved resources degrade safely.

## Styling

The stylesheet is self-contained and does not require Tailwind CSS or host UI primitives. Override `--kdoc-diff-*` tokens for branding; `--console-*` tokens and `data-theme="dark"` / `data-mode="dark"` / `data-console-appearance="dark"` are supported. Shadow DOM surfaces embed the compiled CSS and KaTeX layout rules.

## Verification

```bash
pnpm --dir packages/kdoc-diff test
pnpm --dir packages/kdoc-diff lint
pnpm --dir packages/kdoc-diff build
```

Tests cover engine semantics, HTML and Markdown rendering, merge mode and decisions, React/Vanilla/Web Component entry points, style sync, input normalization, and performance hot paths.
