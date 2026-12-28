# `@jacktea/kdoc-editor`

Self-contained KDoc rich-text editor with block-style and classic toolbar modes, a Custom Block SDK, and React, Vanilla DOM, and Shadow DOM Web Component entry points. KDoc V1 is the persistent format; the editor handles KDoc, Tiptap JSON, and sanitized HTML inputs.

## Install

```bash
pnpm add @jacktea/kdoc-editor
```

`react` and `react-dom` (`>=18.2.0 <20`) are required peer dependencies. The vanilla and Web Component entries mount the same React-based editor shell, so React must be installed even when not writing JSX directly.

## Entry Points

| Entry                                | Contents                                                                                                                                          |
| ------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------- |
| `@jacktea/kdoc-editor`               | `KdocEditor`, public editor types, and resource adapter factories                                                                                 |
| `@jacktea/kdoc-editor/vanilla`       | `mountKdocEditor(target, options)` returning a `KdocEditorInstance`                                                                               |
| `@jacktea/kdoc-editor/web-component` | `<kdoc-editor>` custom element (`KdocEditorElement`, `defineKdocEditorElement`) with Shadow DOM styles                                            |
| `@jacktea/kdoc-editor/core`          | Framework-agnostic engine: value codecs, extensions, commands, custom block registry, permission/config helpers, node views, and resource helpers |
| `@jacktea/kdoc-editor/react`         | Editor shells, hooks, and reusable UI widgets for host composition                                                                                |
| `@jacktea/kdoc-editor/styles.css`    | Compiled self-contained stylesheet (KaTeX + renderer + theme + editor)                                                                            |
| `@jacktea/kdoc-editor/theme.css`     | Theme tokens only, for hosts that already load renderer/editor layout separately                                                                  |

## React Usage

```tsx
import "@jacktea/kdoc-editor/styles.css";
import { KdocEditor } from "@jacktea/kdoc-editor";

export function Example() {
  return (
    <KdocEditor
      defaultValue="<p>Hello KDoc</p>"
      valueFormat="html"
      variant="classic"
      theme="auto"
      locale="en"
      onValueChange={({ kdoc, html }) => {
        console.log(kdoc, html);
      }}
    />
  );
}
```

### Common Props

| Prop                                                              | Description                                                                                                                    |
| ----------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------ |
| `value` / `defaultValue`                                          | Controlled value or uncontrolled initial content (`KDocDocument`, Tiptap JSON, or HTML string)                                 |
| `valueFormat`                                                     | `"kdoc" \| "tiptap" \| "html"`; omitted values are auto-detected by structure, so pass `"html"` for HTML strings               |
| `onChange`                                                        | Callback with editor JSON content                                                                                              |
| `onValueChange`                                                   | Callback with `{ kdoc, tiptap, html }`                                                                                         |
| `onKdocChange` / `onHtmlChange`                                   | Format-specific callbacks                                                                                                      |
| `onImportWarnings`                                                | Receives structured HTML import warnings                                                                                       |
| `editable` / `mode`                                               | Editable toggle and `"edit" \| "preview"` mode                                                                                 |
| `variant` / `preset`                                              | `"block"` (default) or `"classic"`; classic preset `"classic-standard"` (default) or `"classic-full"`                          |
| `theme` / `isolateTheme`                                          | `"light" \| "dark" \| "auto"`; omit `theme` to inherit host tokens                                                             |
| `locale`                                                          | UI label locale (default Chinese; e.g. `"en"` or `"zh-CN"`)                                                                    |
| `chrome`                                                          | Toggle block rail/menu/toolbar, table guides, slash menu, selection bubble, drag, upload overlay, image lightbox/crop, and TOC |
| `resourceAdapter` / `imageSourceMode`                             | Unified resource adapter or source policy (`asset-only` vs `external-allowed`)                                                 |
| `imageDisplay` / `attachmentDisplay` / `previewHost`              | Legacy host capability slots; can replace or complement `resourceAdapter`                                                      |
| `uploadImage` / `importExternalImage`                             | Direct upload and external-image import callbacks                                                                              |
| `onRequestAsset` / `onRequestDocumentRef` / `onRequestSnippetRef` | Host picker requests; editor preserves insert anchors                                                                          |
| `customBlocks`                                                    | Custom block definitions with React render slots                                                                               |
| `blockPermissions` / `structureConstraint`                        | Runtime block-level permissions and host structure rules                                                                       |
| `resetKey`                                                        | Change to rebuild the editor when the host reloads content                                                                     |

A `ref` exposes a `KdocEditorHandle` with `getKdoc()`, `getValue()`, `getHtml()`, `getHtmlAsync()`, `setValue()`, `setHtml()`, `focus()`, undo/redo/history helpers, image/snippet/document insertion helpers, `replaceDocument()`, `scrollToBlock()`, and `setBlockPermissions()`.

## Vanilla DOM

```ts
import "@jacktea/kdoc-editor/styles.css";
import { mountKdocEditor } from "@jacktea/kdoc-editor/vanilla";

const editor = mountKdocEditor("#editor", {
  value: "<p>Hello</p>",
  valueFormat: "html",
  variant: "block",
  onValueChange: ({ kdoc }) => console.log(kdoc),
});

editor.setVariant("classic");
editor.insertImage("asset-1", "Diagram");
console.log(editor.getKdoc());
editor.destroy();
```

`mountKdocEditor` accepts a selector or `HTMLElement` and returns an instance with `getJSON`, `getKdoc`, `getHtml`, `getHtmlAsync`, `getValue`, `setValue`, `setHtml`, `setVariant`, `setReadOnly`, `insertImage`, `insertExternalImage`, `replaceDocument`, `scrollToBlock`, `update`, `focus`, undo/redo helpers, `setBlockPermissions`, and `destroy`.

## Shadow DOM Web Component

```html
<script type="module">
  import "@jacktea/kdoc-editor/web-component";

  const el = document.querySelector("kdoc-editor");
  el.addEventListener("kdoc-change", (event) => {
    console.log(event.detail.kdoc);
  });
  el.addEventListener("kdoc-ready", () => {
    console.log(el.getKdoc());
  });
</script>

<kdoc-editor variant="classic" theme="light" value-format="html">
  &lt;p&gt;Hello KDoc&lt;/p&gt;
</kdoc-editor>
```

The element renders inside an open `ShadowRoot` with embedded styles and auto-registers on import (`defineKdocEditorElement(tagName?)` supports a custom tag name). Observed attributes include `value`, `value-format`, `input-format`, `variant`, `preset`, `readonly`, `theme`, `isolate-theme`, `locale`, `aria-label`, `empty-hint`, `image-source-mode`, `allow-loopback-http`, `allowed-image-schemes`, `sticky-header`, and `include-embedded-headings`. It emits composed `CustomEvent`s: `kdoc-ready`, `kdoc-change`, `kdoc-import-warnings`, `kdoc-permission-denied`, `kdoc-blocks-created`, `kdoc-section-inserted`, `kdoc-section-updated`, and `kdoc-section-deleted`. Convenience methods mirror the React handle (`getKdoc`, `getValue`, `getHtml`, `setValue`, `setHtml`, `undo`, `redo`, `setBlockPermissions`, etc.).

## Custom Blocks

Register business blocks through `customBlocks`. Each definition declares a unique `name`, `kind` (`"container"` or `"leaf"`), `placement` (`"root-only"`, `"body"`, or `"any"`), attributes, optional insert/handle/menu metadata, and lossless conversion callbacks to/from standard KDoc V1. React definitions can provide `renderHeader`, `renderFooter`, `renderLeaf`, `getMenuItems`, and `renderMenu`.

```tsx
import {
  KdocEditor,
  type KdocReactCustomBlockDefinition,
} from "@jacktea/kdoc-editor";

const requirementBlock: KdocReactCustomBlockDefinition = {
  name: "sampleRequirement",
  kind: "leaf",
  placement: "root-only",
  attrs: {
    code: { default: "REQ-001" },
    title: { default: "Requirement" },
  },
  handle: { label: "Requirement", tone: "emerald" },
  insertable: {
    label: "Requirement block",
    createDefault: (newId) => ({
      type: "sampleRequirement",
      attrs: { id: newId(), code: "REQ-002", title: "New requirement" },
    }),
  },
  toKdoc: (node) => {
    const attrs = (node.attrs ?? {}) as Record<string, unknown>;
    return {
      type: "paragraph",
      id: typeof attrs.id === "string" ? attrs.id : "req-fallback",
      content: [
        {
          type: "text",
          text: `[${String(attrs.code ?? "REQ")}] ${String(attrs.title ?? "")}`.trim(),
        },
      ],
    };
  },
  renderLeaf: ({ attrs }) => (
    <div className="my-requirement">
      <strong>{String(attrs.code)}</strong> {String(attrs.title)}
    </div>
  ),
};

export function Example() {
  return <KdocEditor customBlocks={[requirementBlock]} />;
}
```

`@jacktea/kdoc-editor/core` also exports `validateCustomBlockDefinitions`, `CustomBlockNodeView`, and the Tiptap ↔ KDoc custom block converters. Top-level/section/custom block lifecycle callbacks (`onTopBlockInserted`, `onTopBlockUpdated`, `onTopBlockDeleted`, `onSectionInserted`, etc.) help hosts persist structural changes; `customBlockDataVersion` triggers partial refreshes without rebuilding the editor.

## Permissions and Host Services

- `blockPermissions` uses the same six-bit model as `@jacktea/kdoc-tiptap/permissions` (`edit`, `delete`, `move`, `insertBefore`, `insertAfter`, `insertChild`) with static overrides, dynamic resolvers, and `newBlockPolicy`. `structureConstraint` can reject inserts/conversions or validate the whole structure; `onPermissionDenied` receives blocked transactions.
- Optional capabilities degrade cleanly when unconfigured: image/attachment display, preview host, snippet approval lists, document/snippet pickers, AI authoring, annotations, attachment download actions, and block header/footer chrome slots (`blockChrome`, `renderBlockHeader`, `renderBlockFooter`).
- Images default to `external-allowed` in standalone use; passing `imageDisplay` or `previewHost` switches the default to `asset-only`. Override explicitly with `imageSourceMode` when needed.

## Styling and Theme

- `styles.css` bundles KaTeX CSS/fonts, renderer layout, theme tokens, and editor chrome; `theme.css` exposes only the token layer. All styling is plain CSS with `--kdoc-editor-*` variables falling back to `--console-*`; no Tailwind CSS is required.
- `theme` omitted inherits host dark/light tokens; `theme="light" | "dark" | "auto"` pins polarity, and `isolateTheme` forces built-in light tokens when embedding a light editor inside a dark host. `<kdoc-editor>` defaults its `theme` attribute to `"light"`.
- Source partials live in `src/core/styles/01-primitives.css` through `06-classic-shell.css`, with tokens in `src/core/theme.css`. Regenerate `src/core/styles.css` and `src/web-component/shadowCss.ts` after editing CSS partials:

```bash
pnpm --dir packages/kdoc-editor run generate:styles
pnpm --dir packages/kdoc-editor run check:styles
```

- In editable block mode, the shell reserves `--kdoc-editor-rail-gutter` (64px, 52px at `<=640px`) and `--kdoc-editor-rail-top-gutter` (40px) on `.editor-body` for block handles. Override these variables (or place the editor inside `.editor-page`, which resets them to `0px`) if the host provides its own gutter.

## Verification

```bash
pnpm --dir packages/kdoc-editor test
pnpm --dir packages/kdoc-editor lint
pnpm --dir packages/kdoc-editor build
```

Tests cover React/Vanilla/Web Component shells, input/output formats, HTML import warnings, custom block conversion, block permissions, theme/style generation sync, and Shadow DOM behavior.
