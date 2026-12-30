import { Node } from "@tiptap/core";
import type { DOMOutputSpec, Node as ProseMirrorNode } from "@tiptap/pm/model";
import type { EditorView } from "@tiptap/pm/view";
import {
  isSafeRenderImageSrc,
  type KdocImageSourceMode,
  type KdocImageSrcPolicy,
  type KdocResourceAdapter,
  type KdocUiLabels,
} from "@jacktea/kdoc-renderer";
import type { AttachmentDisplayRef } from "../attachmentDisplay.ts";
import {
  AttachmentNodeView,
  type AttachmentActions,
} from "../attachmentNodeView.ts";
import { DrawingBlockNodeView } from "../drawingNodeView.ts";
import type { ImageDisplayRef } from "../imageDisplay.ts";
import { ImageNodeView } from "../imageNodeView.ts";
import type { KdocPreviewHostRef } from "../kdocPreview.ts";
import {
  ApiRefNodeView,
  DocumentIncludeNodeView,
  DocumentRefNodeView,
  SnippetRefNodeView,
} from "../kdocRefNodeViews.ts";
import { InlineMathNodeView, MathBlockNodeView } from "../mathNodeView.ts";
import { MermaidBlockNodeView } from "../mermaidNodeView.ts";
import { attrs, KDOC_ID, leaves } from "./helpers.ts";
import type { EditorBlockRestriction, EditorHostHooks } from "./types.ts";

export interface MediaAndRefNodesOptions {
  restriction?: EditorBlockRestriction;
  hostHooks?: EditorHostHooks;
  previewHost?: KdocPreviewHostRef;
  effectiveImageDisplay?: ImageDisplayRef;
  attachmentDisplay?: AttachmentDisplayRef;
  attachmentActions?: { current: AttachmentActions | null };
  resourceAdapter?: KdocResourceAdapter | null;
  effectiveImageSourceMode: KdocImageSourceMode;
  currentImageSrcPolicy: () => KdocImageSrcPolicy;
  effectiveIncludeHeadingsRef: { current: boolean };
  effectiveLabelsRef: { current: KdocUiLabels };
}

export function createInlineRefNodes(restriction?: EditorBlockRestriction) {
  return [
    ...(restriction?.allowMention === false
      ? []
      : [
          Node.create({
            name: "mention",
            group: "inline",
            inline: true,
            atom: true,
            addAttributes: () => attrs(["userId"]),
            renderHTML: ({ node }) => [
              "span",
              { class: "kdoc-mention", title: node.attrs.userId },
              "@",
            ],
          }),
        ]),
    Node.create({
      name: "inlineMath",
      group: "inline",
      inline: true,
      atom: true,
      selectable: true,
      addAttributes: () => attrs(["latex"], { latex: "" }),
      parseHTML: () => [
        {
          tag: "span[data-type='inlineMath']",
          getAttrs: (element) => {
            const latex =
              (element as HTMLElement).getAttribute("data-latex") ?? "";
            return latex ? { latex } : false;
          },
        },
        {
          tag: "span.kdoc-math-inline[data-latex]",
          getAttrs: (element) => {
            const latex =
              (element as HTMLElement).getAttribute("data-latex") ?? "";
            return latex ? { latex } : false;
          },
        },
      ],
      addNodeView: () => (props) => new InlineMathNodeView(props),
      renderHTML: ({ node }) => {
        const latex =
          typeof node.attrs.latex === "string" ? node.attrs.latex : "";
        return [
          "span",
          {
            class: "kdoc-math-inline",
            "data-latex": latex,
          },
          latex ? `$${latex}$` : "$...$",
        ];
      },
    }),
  ];
}

export function createMediaAndRefNodes(options: MediaAndRefNodesOptions) {
  const {
    restriction,
    hostHooks,
    previewHost,
    effectiveImageDisplay,
    attachmentDisplay,
    attachmentActions,
    resourceAdapter,
    effectiveImageSourceMode,
    currentImageSrcPolicy,
    effectiveIncludeHeadingsRef,
    effectiveLabelsRef,
  } = options;
  const leafEntries = Object.entries(leaves).filter(
    ([name]) => !restriction?.leaves || restriction.leaves.includes(name),
  );
  return leafEntries.map(([name, properties]) =>
    Node.create({
      name,
      group: "block",
      atom: true,
      selectable: true,
      addAttributes: () =>
        attrs(
          [
            "id",
            ...properties,
            ...(name === "image" &&
            effectiveImageSourceMode === "external-allowed"
              ? ["src"]
              : []),
          ],
          name === "mathBlock"
            ? { id: null, latex: "", align: null }
            : name === "mermaidBlock"
              ? { id: null, code: "", align: null }
              : name === "drawingBlock"
                ? {
                    id: null,
                    drawingId: "",
                    version: 1,
                    title: null,
                    width: null,
                    align: null,
                  }
                : name === "image" &&
                    effectiveImageSourceMode === "external-allowed"
                  ? { id: null, assetId: null, src: null }
                  : name === "documentInclude"
                    ? {
                        id: null,
                        documentId: "",
                        blockId: null,
                        revision: null,
                        headingOffset: null,
                      }
                    : { id: null },
        ),
      ...(name === "mathBlock"
        ? {
            parseHTML: () => [
              {
                tag: "div[data-type='mathBlock']",
                getAttrs: (element) => {
                  const el = element as HTMLElement;
                  const latex = el.getAttribute("data-latex") ?? "";
                  const align = el.getAttribute("data-math-align");
                  return {
                    latex,
                    align:
                      align === "left" ||
                      align === "center" ||
                      align === "right"
                        ? align
                        : null,
                  };
                },
              },
              {
                tag: "div.kdoc-math-block[data-latex]",
                getAttrs: (element) => {
                  const el = element as HTMLElement;
                  const latex = el.getAttribute("data-latex") ?? "";
                  const align = el.getAttribute("data-math-align");
                  return {
                    latex,
                    align:
                      align === "left" ||
                      align === "center" ||
                      align === "right"
                        ? align
                        : null,
                  };
                },
              },
            ],
            addNodeView: () => (props) => new MathBlockNodeView(props),
          }
        : {}),
      ...(name === "drawingBlock"
        ? {
            parseHTML: () => [
              {
                tag: "figure[data-node='drawingBlock'][data-drawing-id]",
                getAttrs: (element) => {
                  const el = element as HTMLElement;
                  const drawingId = el.getAttribute("data-drawing-id") ?? "";
                  const version = Number.parseInt(
                    el.getAttribute("data-drawing-version") ?? "",
                    10,
                  );
                  if (
                    !KDOC_ID.test(drawingId) ||
                    !Number.isSafeInteger(version) ||
                    version < 1
                  ) {
                    return false;
                  }
                  const title = el.getAttribute("data-drawing-title");
                  const width = Number.parseInt(
                    el.getAttribute("data-drawing-width") ?? "",
                    10,
                  );
                  const align = el.getAttribute("data-drawing-align");
                  return {
                    drawingId,
                    version,
                    ...(title ? { title: title.slice(0, 200) } : {}),
                    ...(Number.isSafeInteger(width) &&
                    width >= 1 &&
                    width <= 2000
                      ? { width }
                      : {}),
                    ...(align === "left" ||
                    align === "center" ||
                    align === "right"
                      ? { align }
                      : {}),
                  };
                },
              },
            ],
            addNodeView: () => (props) =>
              new DrawingBlockNodeView(props, previewHost, hostHooks),
          }
        : {}),
      ...(name === "mermaidBlock"
        ? {
            parseHTML: () => [
              {
                tag: "div[data-type='mermaidBlock']",
                getAttrs: (element) => {
                  const el = element as HTMLElement;
                  const code = el.getAttribute("data-mermaid-code") ?? "";
                  const align = el.getAttribute("data-mermaid-align");
                  return {
                    code,
                    align:
                      align === "left" ||
                      align === "center" ||
                      align === "right"
                        ? align
                        : null,
                  };
                },
              },
              {
                tag: "div.kdoc-mermaid-block[data-mermaid-code]",
                getAttrs: (element) => {
                  const el = element as HTMLElement;
                  const code = el.getAttribute("data-mermaid-code") ?? "";
                  const align = el.getAttribute("data-mermaid-align");
                  return {
                    code,
                    align:
                      align === "left" ||
                      align === "center" ||
                      align === "right"
                        ? align
                        : null,
                  };
                },
              },
            ],
            addNodeView: () => (props) => new MermaidBlockNodeView(props),
          }
        : {}),
      ...(name === "image"
        ? {
            parseHTML: () => [
              {
                tag: "img[data-asset-id]",
                getAttrs: (element) => {
                  const el = element as HTMLElement;
                  const assetId = (
                    el.getAttribute("data-asset-id") ?? ""
                  ).trim();
                  if (!KDOC_ID.test(assetId)) return false;
                  const altRaw = el.getAttribute("alt");
                  const altText =
                    altRaw !== null ? altRaw.slice(0, 2000) : undefined;
                  return {
                    assetId,
                    ...(altText !== undefined ? { altText } : {}),
                  };
                },
              },
            ],
          }
        : {}),
      ...(name === "image" && effectiveImageDisplay
        ? {
            addNodeView:
              () =>
              (props: {
                node: ProseMirrorNode;
                view: { editable: boolean };
                getPos?: () => number | undefined;
              }) =>
                new ImageNodeView(
                  props as ConstructorParameters<typeof ImageNodeView>[0],
                  effectiveImageDisplay,
                ),
          }
        : {}),
      ...(name === "attachment" && attachmentDisplay
        ? {
            addNodeView:
              () =>
              (props: { node: ProseMirrorNode; view: { editable: boolean } }) =>
                new AttachmentNodeView(
                  props,
                  attachmentDisplay,
                  attachmentActions ?? { current: null },
                ),
          }
        : {}),
      ...(name === "snippetRef" && previewHost
        ? {
            addNodeView:
              () =>
              (props: {
                node: ProseMirrorNode;
                view: EditorView;
                getPos?: () => number | undefined;
              }) =>
                new SnippetRefNodeView(props, previewHost),
          }
        : {}),
      ...(name === "documentRef" && previewHost
        ? {
            addNodeView:
              () =>
              (props: {
                node: ProseMirrorNode;
                view: EditorView;
                getPos?: () => number | undefined;
              }) =>
                new DocumentRefNodeView(props, previewHost),
          }
        : {}),
      ...(name === "documentInclude" && previewHost
        ? {
            addNodeView:
              () =>
              (props: {
                node: ProseMirrorNode;
                view: EditorView;
                getPos?: () => number | undefined;
              }) =>
                new DocumentIncludeNodeView(props, previewHost, {
                  resourceAdapter,
                  imageSourceMode: effectiveImageSourceMode,
                  getImageSrcPolicy: currentImageSrcPolicy,
                  includeEmbeddedHeadingsRef: effectiveIncludeHeadingsRef,
                }),
          }
        : {}),
      ...(name === "apiRef" && previewHost
        ? {
            addNodeView:
              () => (props: { node: ProseMirrorNode; view: EditorView }) =>
                new ApiRefNodeView(props, previewHost),
          }
        : {}),
      renderHTML: ({ node }) => {
        const blockId = node.attrs.id;
        const missing = (text: string): DOMOutputSpec => [
          "div",
          {
            class: "kdoc-missing",
            "data-block-id": blockId,
            "data-node": name,
            contenteditable: "false",
          },
          text,
        ];
        const uiLabels = effectiveLabelsRef.current;
        if (name === "image") {
          const safeSrc =
            effectiveImageSourceMode === "external-allowed" &&
            typeof node.attrs.src === "string"
              ? isSafeRenderImageSrc(node.attrs.src, {
                  allowRelative: true,
                  ...currentImageSrcPolicy(),
                })
              : null;
          if (safeSrc) {
            const alt =
              typeof node.attrs.altText === "string" ? node.attrs.altText : "";
            const align =
              node.attrs.align === "center" || node.attrs.align === "right"
                ? node.attrs.align
                : "left";
            const sizeCss = [
              ...(typeof node.attrs.width === "number"
                ? [`width: ${node.attrs.width}px`]
                : []),
              ...(typeof node.attrs.height === "number"
                ? [`height: ${node.attrs.height}px`]
                : []),
            ].join("; ");
            return [
              "figure",
              {
                class: "kdoc-image",
                "data-block-id": blockId,
                "data-node": name,
                contenteditable: "false",
                ...(align !== "left" ? { style: `text-align: ${align}` } : {}),
              },
              [
                "img",
                {
                  class: "kdoc-image-img",
                  src: safeSrc,
                  alt,
                  loading: "lazy",
                  ...(sizeCss ? { style: sizeCss } : {}),
                },
              ],
              ...(alt
                ? [
                    [
                      "figcaption",
                      { class: "kdoc-image-caption" },
                      alt,
                    ] as DOMOutputSpec,
                  ]
                : []),
            ];
          }
          return missing(uiLabels.missingImage);
        }
        if (name === "attachment") return missing(uiLabels.missingAttachment);
        if (name === "apiRef") return missing(uiLabels.apiRefUnavailable);
        if (name === "snippetRef")
          return [
            "div",
            {
              class: "kdoc-snippet",
              "data-block-id": blockId,
              "data-node": name,
              contenteditable: "false",
            },
            ["div", { class: "kdoc-snippet-label" }, uiLabels.snippetLabel],
            [
              "div",
              { class: "kdoc-snippet-body" },
              missing(uiLabels.missingSnippet),
            ],
          ];
        if (name === "documentInclude") {
          const docId =
            typeof node.attrs.documentId === "string"
              ? node.attrs.documentId
              : "";
          const incBlockId =
            typeof node.attrs.blockId === "string" ? node.attrs.blockId : "";
          const rev =
            typeof node.attrs.revision === "number"
              ? node.attrs.revision
              : null;
          const offset =
            typeof node.attrs.headingOffset === "number"
              ? node.attrs.headingOffset
              : null;
          return [
            "div",
            {
              class: "kdoc-missing kdoc-document-include",
              "data-block-id": blockId,
              "data-node": name,
              "data-document-id": docId,
              ...(incBlockId ? { "data-include-block-id": incBlockId } : {}),
              ...(rev !== null ? { "data-revision": String(rev) } : {}),
              ...(offset !== null
                ? { "data-heading-offset": String(offset) }
                : {}),
              contenteditable: "false",
            },
            docId || uiLabels.relatedDocument,
          ];
        }
        if (name === "documentRef") {
          const title = String(node.attrs.documentId ?? "");
          return [
            "a",
            {
              class: "kdoc-ref-card",
              "data-block-id": blockId,
              "data-node": name,
              href: "#",
              contenteditable: "false",
            },
            ["span", { class: "kdoc-ref-badge" }, uiLabels.relatedDocument],
            [
              "span",
              { class: "kdoc-ref-title" },
              title || uiLabels.relatedDocument,
            ],
            ["span", { class: "kdoc-ref-arrow", "aria-hidden": "true" }, "→"],
          ];
        }
        if (name === "mathBlock") {
          const latex =
            typeof node.attrs.latex === "string" ? node.attrs.latex : "";
          const align =
            node.attrs.align === "left" ||
            node.attrs.align === "center" ||
            node.attrs.align === "right"
              ? node.attrs.align
              : "center";
          return [
            "div",
            {
              class: "kdoc-math-block",
              "data-block-id": blockId,
              "data-node": name,
              "data-math-align": align,
              "data-latex": latex,
              contenteditable: "false",
            },
            latex || uiLabels.emptyFormula,
          ];
        }
        if (name === "drawingBlock") {
          const drawingId =
            typeof node.attrs.drawingId === "string"
              ? node.attrs.drawingId
              : "";
          const version =
            typeof node.attrs.version === "number" ? node.attrs.version : 1;
          const title =
            typeof node.attrs.title === "string" ? node.attrs.title : "";
          const width =
            typeof node.attrs.width === "number" ? node.attrs.width : null;
          const align =
            node.attrs.align === "left" ||
            node.attrs.align === "center" ||
            node.attrs.align === "right"
              ? node.attrs.align
              : "center";
          return [
            "figure",
            {
              class: "kdoc-drawing",
              "data-block-id": blockId,
              "data-node": name,
              "data-drawing-id": drawingId,
              "data-drawing-version": String(version),
              "data-drawing-align": align,
              ...(title ? { "data-drawing-title": title } : {}),
              ...(width !== null
                ? { "data-drawing-width": String(width) }
                : {}),
              contenteditable: "false",
            },
            ["div", { class: "kdoc-missing" }, uiLabels.missingDrawing],
          ];
        }
        if (name === "mermaidBlock") {
          const code =
            typeof node.attrs.code === "string" ? node.attrs.code : "";
          const align =
            node.attrs.align === "left" ||
            node.attrs.align === "center" ||
            node.attrs.align === "right"
              ? node.attrs.align
              : "center";
          return [
            "div",
            {
              class: "kdoc-mermaid-block",
              "data-block-id": blockId,
              "data-node": name,
              "data-mermaid-align": align,
              "data-mermaid-code": code,
              contenteditable: "false",
            },
            code || "空图表",
          ];
        }
        const resourceId = String(node.attrs.resourceId ?? "");
        const provider = String(node.attrs.provider ?? "");
        const href =
          provider === "youtube" && /^[A-Za-z0-9_-]{11}$/.test(resourceId)
            ? `https://www.youtube.com/watch?v=${resourceId}`
            : provider === "vimeo" && /^[1-9][0-9]{0,11}$/.test(resourceId)
              ? `https://vimeo.com/${resourceId}`
              : null;
        if (!href) return missing("此嵌入内容暂不支持。");
        const label =
          provider === "youtube"
            ? "YouTube"
            : provider === "vimeo"
              ? "Vimeo"
              : provider;
        return [
          "a",
          {
            class: "kdoc-ref-card",
            "data-block-id": blockId,
            "data-node": name,
            href,
            target: "_blank",
            rel: "noopener noreferrer",
            contenteditable: "false",
          },
          ["span", { class: "kdoc-ref-badge" }, "外部内容"],
          ["span", { class: "kdoc-ref-title" }, `在 ${label} 上查看`],
          ["span", { class: "kdoc-ref-arrow", "aria-hidden": "true" }, "↗"],
        ];
      },
    }),
  );
}
