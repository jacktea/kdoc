import { Node, type Editor } from "@tiptap/core";
import type { Node as ProseMirrorNode } from "@tiptap/pm/model";
import type {
  DOMOutputSpec,
  StyleParseRule,
  TagParseRule,
} from "@tiptap/pm/model";
import type { Transaction } from "@tiptap/pm/state";
import type { EditorView } from "@tiptap/pm/view";
import { CALLOUT_LABELS } from "@jacktea/kdoc-renderer";
import { INDENT_STEP_EM } from "../blockFormat.ts";
import { borderCss } from "../border.ts";
import { CalloutNodeView } from "../calloutNodeView.ts";
import { normalizeSafeHref } from "../clipboardPaste.ts";
import { CodeBlockNodeView } from "../codeBlockNodeView.ts";
import { ColumnsNodeView } from "../columnsNodeView.ts";
import { DetailsNodeView } from "../detailsNodeView.ts";
import { shortId } from "../shortId.ts";
import { resolvedTableColumnWidths } from "../tableColumnResize.ts";
import {
  cellBackgroundStyle,
  cellWidthStyle,
  tableWidthStyle,
} from "../tableDisplay.ts";
import { TableNodeView } from "../tableNodeView.ts";
import { TabsNodeView } from "../tabsNodeView.ts";
import { TaskItemNodeView } from "../taskItem.ts";
import type { ContainerNodeRenderContext, ContainerNodeSpec } from "./types.ts";

export const KDOC_ID = /^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/;

export const newBlockId = () => `b_${shortId()}`;

export const attrs = (
  names: string[],
  defaults: Record<string, unknown> = {},
) =>
  Object.fromEntries(
    names.map((name) => [
      name,
      // 显式关闭 Tiptap 默认从同名 DOM 属性自动解析（fromString），避免外部
      // HTML 粘贴注入任意 id / 越界 attrs，也防止覆盖 parseRulesFor 的封闭解析。
      { default: defaults[name], rendered: false, parseHTML: () => null },
    ]),
  );

/**
 * P2-T029 文字格式：textStyle mark 的封闭取值。合同允许任意 6 位 hex 与
 * 10..72 整数像素；编辑器只提供受控色板/字号预设（不使用系统自由拾色器）。
 */
export const fontSizeOptions = [12, 14, 16, 20, 24, 28, 32] as const;

export interface TextStylePatch {
  color?: string | null;
  fontSize?: number | null;
}

const mergeTextStyleAttrs = (
  existingAttrs: Record<string, unknown> | undefined,
  patch: TextStylePatch,
): { color: string | null; fontSize: number | null } | null => {
  const color =
    patch.color !== undefined
      ? patch.color
      : typeof existingAttrs?.color === "string"
        ? existingAttrs.color
        : null;
  const fontSize =
    patch.fontSize !== undefined
      ? patch.fontSize
      : typeof existingAttrs?.fontSize === "number"
        ? existingAttrs.fontSize
        : null;
  if (color === null && fontSize === null) return null;
  return { color, fontSize };
};

/**
 * 局部更新选区上的 textStyle mark（color / fontSize）。
 * 传 `null` 会显式清除该字段（保留另一字段）；若两个字段都为空则直接移除 mark。
 */
export const applyTextStyle = (
  editor: Editor,
  patch: TextStylePatch,
  options: { focus?: boolean } = {},
): boolean => {
  if (!editor.isEditable) return false;
  const chain = editor.chain();
  if (options.focus !== false) chain.focus();
  return chain
    .command(({ tr, state, dispatch }) => {
      const type = state.schema.marks.textStyle;
      if (!type) return false;
      const { selection } = tr;
      if (selection.empty) {
        if (!selection.$from.parent.type.allowsMarkType(type)) return false;
        const currentMarks = state.storedMarks ?? selection.$from.marks();
        const existing = currentMarks.find((mark) => mark.type === type);
        const nextAttrs = mergeTextStyleAttrs(existing?.attrs, patch);
        if (nextAttrs === null) {
          if (dispatch) tr.removeStoredMark(type);
          return true;
        }
        if (
          !existing &&
          currentMarks.some((mark) => mark.type.excludes(type))
        ) {
          return false;
        }
        if (dispatch) tr.addStoredMark(type.create(nextAttrs));
        return true;
      }

      let applied = false;
      for (const range of selection.ranges) {
        const from = range.$from.pos;
        const to = range.$to.pos;
        state.doc.nodesBetween(from, to, (node, pos, parent) => {
          if (!node.isInline) return true;
          if (parent && !parent.type.allowsMarkType(type)) return false;
          const trimmedFrom = Math.max(pos, from);
          const trimmedTo = Math.min(pos + node.nodeSize, to);
          const existing = node.marks.find((mark) => mark.type === type);
          const nextAttrs = mergeTextStyleAttrs(existing?.attrs, patch);
          if (nextAttrs === null) {
            if (existing) {
              applied = true;
              if (dispatch) tr.removeMark(trimmedFrom, trimmedTo, type);
            }
            return false;
          }
          if (
            !existing &&
            node.marks.some((other) => other.type.excludes(type))
          ) {
            return false;
          }
          applied = true;
          if (dispatch)
            tr.addMark(trimmedFrom, trimmedTo, type.create(nextAttrs));
          return false;
        });
      }
      return applied;
    })
    .run();
};

/** KDoc 叶子引用节点的精确属性；image 另允许 P2-T030 显示 attrs。 */
export const leaves: Record<string, string[]> = {
  image: ["assetId", "altText", "width", "height", "align"],
  attachment: ["assetId"],
  snippetRef: ["snippetId", "revision"],
  documentRef: ["documentId", "blockId"],
  documentInclude: ["documentId", "blockId", "revision", "headingOffset"],
  apiRef: ["apiDefinitionId", "operationId"],
  embed: ["provider", "resourceId"],
  mathBlock: ["latex", "align"],
  mermaidBlock: ["code", "align"],
  drawingBlock: ["drawingId", "version", "title", "width", "align"],
};

// P2-T024: prosemirror-tables 1.8.5 的 computeMap/findWidth 直接读取
// cellNode.attrs.colspan/rowspan，故编辑器 schema 需给单元格携带这些属性。
export const displayOnlyCellAttrs: Record<string, unknown> = {
  colspan: 1,
  rowspan: 1,
  colwidth: null,
  backgroundColor: null,
  backgroundOpacity: null,
  borderStyle: null,
  borderWidth: null,
  borderColor: null,
  borderOpacity: null,
  align: null,
};

/** P2-T033：表格整体外框 attrs（旧表格没有 attrs 键，保存边界剥空）。 */
export const tableBorderAttrs: Record<string, unknown> = {
  borderStyle: null,
  borderWidth: null,
  borderColor: null,
  borderOpacity: null,
};

export const internalContainerNodes = new Set([
  "listItem",
  "taskItem",
  "tableRow",
  "tableCell",
  "tableHeader",
  "step",
  "tab",
  "column",
]);

/** 粘贴 HTML 时只接受 KDoc 已注册的标签；属性按合同封闭解析。 */
export const cellParseAttrs = (element: HTMLElement) => {
  const span = (name: string) => {
    const value = Number.parseInt(element.getAttribute(name) ?? "", 10);
    return Number.isSafeInteger(value) && value >= 1 && value <= 1000
      ? value
      : 1;
  };
  return { colspan: span("colspan"), rowspan: span("rowspan") };
};

export const parseRulesFor = (name: string): TagParseRule[] => {
  switch (name) {
    case "paragraph":
      return [{ tag: "p" }];
    case "heading":
      return [
        { tag: "span.kdoc-heading-number", ignore: true },
        ...[1, 2, 3, 4, 5, 6].map((level) => ({
          tag: `h${level}`,
          getAttrs: (element: HTMLElement | string) => {
            if (typeof element === "string") return { level };
            const numbering =
              element.getAttribute("data-heading-numbering") === "true";
            const rawStart = Number.parseInt(
              element.getAttribute("data-heading-numbering-start") ?? "",
              10,
            );
            const numberingStart =
              numbering &&
              Number.isSafeInteger(rawStart) &&
              rawStart >= 1 &&
              rawStart <= 9_007_199_254_740_991
                ? rawStart
                : null;
            return {
              level,
              ...(numbering ? { numbering: true } : {}),
              ...(numberingStart !== null ? { numberingStart } : {}),
            };
          },
        })),
      ];
    case "blockquote":
      return [{ tag: "blockquote" }];
    case "codeBlock":
      return [
        { tag: "figcaption.kdoc-code-bar", ignore: true },
        {
          tag: "pre",
          preserveWhitespace: "full",
          getAttrs: (element) => {
            const html = element as HTMLElement;
            const language = /(?:^|\s)language-([A-Za-z0-9_+.#-]{1,64})/.exec(
              html.querySelector("code")?.getAttribute("class") ?? "",
            )?.[1];
            const figure =
              typeof html.closest === "function"
                ? html.closest(".kdoc-code")
                : null;
            const wrap =
              html.getAttribute("data-wrap") === "true" ||
              figure?.getAttribute("data-wrap") === "true";
            const collapsed =
              html.getAttribute("data-collapsed") === "true" ||
              figure?.getAttribute("data-collapsed") === "true";
            const rawTitle =
              figure?.getAttribute("data-title") ??
              figure?.querySelector(".kdoc-code-title")?.textContent ??
              "";
            const title = rawTitle.trim().slice(0, 200);
            const rawHeightAttr =
              figure?.getAttribute("data-height") ??
              html.getAttribute("data-height") ??
              "";
            const rawStyleHeight = /(?:^|;)\s*height\s*:\s*(\d+)\s*px/i.exec(
              html.getAttribute("style") ?? "",
            )?.[1];
            const parsedHeight = Number.parseInt(
              rawHeightAttr || rawStyleHeight || "",
              10,
            );
            const height =
              Number.isInteger(parsedHeight) &&
              parsedHeight >= 80 &&
              parsedHeight <= 2000
                ? parsedHeight
                : undefined;
            return {
              ...(language ? { language } : {}),
              ...(wrap ? { wrap: true } : {}),
              ...(title ? { title } : {}),
              ...(collapsed ? { collapsed: true } : {}),
              ...(height !== undefined ? { height } : {}),
            };
          },
        },
      ];
    case "bulletList":
      return [{ tag: "ul:not([data-type='taskList'])" }];
    case "orderedList":
      return [
        {
          tag: "ol",
          getAttrs: (element) => {
            const start = Number.parseInt(
              (element as HTMLElement).getAttribute("start") ?? "",
              10,
            );
            return {
              start: Number.isSafeInteger(start) && start >= 1 ? start : 1,
            };
          },
        },
      ];
    case "listItem":
      return [{ tag: "li:not([data-type='taskItem'])" }];
    case "taskList":
      return [{ tag: "ul[data-type='taskList']" }];
    case "taskItem":
      return [
        {
          tag: "li[data-type='taskItem']",
          getAttrs: (element) => {
            const html = element as HTMLElement;
            const checkbox = html.querySelector<HTMLInputElement>(
              "input[type='checkbox']",
            );
            return {
              checked:
                html.getAttribute("data-checked") === "true" ||
                checkbox?.checked === true,
            };
          },
        },
      ];
    case "table":
      return [{ tag: "table" }];
    case "tableRow":
      return [{ tag: "tr" }];
    case "tableCell":
      return [{ tag: "td", getAttrs: cellParseAttrs }];
    case "tableHeader":
      return [{ tag: "th", getAttrs: cellParseAttrs }];
    case "callout":
      return [
        { tag: "div.kdoc-callout-title", ignore: true },
        {
          tag: "aside",
          getAttrs: (element) => {
            const kind = (element as HTMLElement).getAttribute("data-kind");
            return {
              kind:
                kind && ["info", "tip", "warning", "danger"].includes(kind)
                  ? kind
                  : "info",
            };
          },
        },
      ];
    case "columns":
      return [
        {
          tag: "div.kdoc-columns",
          getAttrs: (element) => {
            if (typeof element === "string") return {};
            const rawGap = Number.parseInt(
              element.getAttribute("data-gap") ?? "",
              10,
            );
            return Number.isInteger(rawGap) && rawGap >= 0 && rawGap <= 64
              ? { gap: rawGap }
              : {};
          },
        },
      ];
    case "column":
      return [
        {
          tag: "div.kdoc-column",
          getAttrs: (element) => {
            if (typeof element === "string") return {};
            const rawWidth = Number.parseInt(
              element.getAttribute("data-column-width") ?? "",
              10,
            );
            return Number.isInteger(rawWidth) &&
              rawWidth >= 10 &&
              rawWidth <= 90
              ? { width: rawWidth }
              : {};
          },
        },
      ];
    default:
      return [];
  }
};

export const parseRulesForMark = (
  name: string,
): (TagParseRule | StyleParseRule)[] => {
  switch (name) {
    case "bold":
      return [
        { tag: "strong" },
        { tag: "b" },
        {
          style: "font-weight",
          getAttrs: (value) =>
            /^(?:bold|bolder|[6-9]00)$/.test(String(value)) ? null : false,
        },
      ];
    case "italic":
      return [
        { tag: "em" },
        { tag: "i" },
        {
          style: "font-style",
          getAttrs: (value) => (String(value) === "italic" ? null : false),
        },
      ];
    case "underline":
      return [
        { tag: "u" },
        { tag: "ins" },
        {
          style: "text-decoration",
          getAttrs: (value) => (/underline/.test(String(value)) ? null : false),
        },
      ];
    case "strike":
      return [
        { tag: "s" },
        { tag: "strike" },
        { tag: "del" },
        {
          style: "text-decoration",
          getAttrs: (value) =>
            /line-through/.test(String(value)) ? null : false,
        },
      ];
    case "code":
      return [{ tag: "code" }];
    case "sub":
      return [{ tag: "sub" }];
    case "sup":
      return [{ tag: "sup" }];
    case "highlight":
      return [{ tag: "mark" }];
    case "link":
      return [
        {
          tag: "a[href]",
          getAttrs: (element) => {
            const href = normalizeSafeHref(
              (element as HTMLElement).getAttribute("href") ?? "",
            );
            return href ? { href } : false;
          },
        },
      ];
    default:
      return [];
  }
};

/**
 * Structural edits that can introduce a missing/duplicate block ID:
 * split (non-zero open depths), block paste/insert (block children),
 * replace-around (node markup changes) and explicit `id` attribute steps.
 * Plain text insertion/deletion and mark changes are excluded.
 */
export function transactionTouchesBlockStructure(
  transaction: Transaction,
): boolean {
  for (const step of transaction.steps) {
    const slice = (
      step as {
        slice?: {
          openStart?: number;
          openEnd?: number;
          content?: {
            childCount: number;
            child(index: number): { isBlock: boolean };
          };
        };
      }
    ).slice;
    if (slice) {
      if ((slice.openStart ?? 0) > 0 || (slice.openEnd ?? 0) > 0) return true;
      const content = slice.content;
      if (content && content.childCount > 0) {
        if (content.child(0).isBlock) return true;
      }
      continue;
    }
    if ((step as { attr?: unknown }).attr === "id") return true;
  }
  return false;
}

const CONTAINER_CLASS_NAMES: Record<string, string> = {
  paragraph: "kdoc-p",
  blockquote: "kdoc-blockquote",
  codeBlock: "kdoc-code",
  bulletList: "kdoc-list",
  orderedList: "kdoc-list kdoc-list-ordered",
  listItem: "kdoc-list-item",
  taskList: "kdoc-tasklist",
  taskItem: "kdoc-task",
  table: "kdoc-table",
  tableRow: "kdoc-tr",
  tableCell: "kdoc-td",
  tableHeader: "kdoc-th",
  callout: "kdoc-callout",
  steps: "kdoc-steps",
  step: "kdoc-step",
  tabs: "kdoc-tabs",
  tab: "kdoc-tab",
  details: "kdoc-details",
  columns: "kdoc-columns",
  column: "kdoc-column",
};

/** 构造标准容器节点（基础块 / 布局容器 / 表格共享同一封闭解析与渲染契约）。 */
export function createContainerNode(
  name: string,
  spec: ContainerNodeSpec,
  ctx: ContainerNodeRenderContext,
) {
  const { effectiveLabelsRef, hostHooks } = ctx;
  return Node.create({
    name,
    group: internalContainerNodes.has(name) ? undefined : "block",
    content: spec.content,
    code: name === "codeBlock",
    marks: name === "codeBlock" ? "" : undefined,
    defining: name !== "paragraph",
    isolating: ["tableCell", "tableHeader", "column"].includes(name),
    addAttributes: () =>
      attrs(["id", ...(spec.attrs ?? [])], { id: null, ...spec.defaults }),
    parseHTML: () => parseRulesFor(name),
    ...(name === "taskItem"
      ? {
          addNodeView: () => (props: { node: ProseMirrorNode }) =>
            new TaskItemNodeView(
              props as ConstructorParameters<typeof TaskItemNodeView>[0],
            ),
        }
      : {}),
    ...(name === "tabs"
      ? {
          addNodeView:
            () =>
            (props: {
              node: ProseMirrorNode;
              view: EditorView;
              getPos: () => number | undefined;
            }) =>
              new TabsNodeView(props),
        }
      : {}),
    ...(name === "columns"
      ? {
          addNodeView:
            () =>
            (props: {
              node: ProseMirrorNode;
              view: EditorView;
              getPos: () => number | undefined;
            }) =>
              new ColumnsNodeView(props),
        }
      : {}),
    ...(name === "details"
      ? {
          addNodeView:
            () =>
            (props: {
              node: ProseMirrorNode;
              view: EditorView;
              getPos: () => number | undefined;
            }) =>
              new DetailsNodeView(props),
        }
      : {}),
    ...(name === "callout"
      ? {
          addNodeView: () => (props: { node: ProseMirrorNode }) =>
            new CalloutNodeView({
              node: props.node,
              labelsRef: effectiveLabelsRef,
            }),
        }
      : {}),
    ...(name === "codeBlock"
      ? {
          addNodeView:
            () =>
            (props: {
              node: ProseMirrorNode;
              view: EditorView;
              getPos: () => number | undefined;
            }) =>
              new CodeBlockNodeView({
                ...props,
                onRequestBlockAnnotation: hostHooks?.onRequestBlockAnnotation,
              }),
        }
      : {}),
    ...(name === "table"
      ? {
          addNodeView: () => (props) => new TableNodeView(props),
        }
      : {}),
    renderHTML: ({ node }) => {
      const tag = name === "heading" ? `h${node.attrs.level}` : spec.tag;
      const tableWidthCss =
        name === "table"
          ? (() => {
              const cols = resolvedTableColumnWidths(node);
              return cols ? tableWidthStyle(cols) : null;
            })()
          : null;
      const style = [
        ...(typeof node.attrs.align === "string"
          ? [`text-align: ${node.attrs.align}`]
          : []),
        ...(typeof node.attrs.indent === "number"
          ? [`margin-left: ${node.attrs.indent * INDENT_STEP_EM}em`]
          : []),
        ...(name === "tableCell" || name === "tableHeader"
          ? [
              cellWidthStyle(node.attrs.colwidth),
              cellBackgroundStyle(
                node.attrs.backgroundColor,
                node.attrs.backgroundOpacity,
              ),
              borderCss(node.attrs),
            ].filter((entry): entry is string => entry !== null)
          : []),
        ...(name === "table"
          ? [tableWidthCss, borderCss(node.attrs)]
          : []
        ).filter((entry): entry is string => entry !== null),
      ].join("; ");
      const className =
        name === "heading"
          ? `kdoc-heading kdoc-h${node.attrs.level}`
          : (CONTAINER_CLASS_NAMES[name] ?? `kdoc-${name}`);
      const html = {
        class: className,
        "data-block-id": node.attrs.id,
        "data-kind": node.attrs.kind,
        "data-node": name,
        ...(name === "column" &&
        typeof node.attrs.width === "number" &&
        Number.isFinite(node.attrs.width)
          ? { "data-column-width": String(Math.round(node.attrs.width)) }
          : {}),
        ...(tableWidthCss ? { "data-table-sized": "true" } : {}),
        ...(style ? { style } : {}),
        ...(name === "orderedList" ? { start: node.attrs.start } : {}),
        ...(name === "heading" && node.attrs.numbering === true
          ? {
              "data-heading-numbering": "true",
              ...(typeof node.attrs.numberingStart === "number" &&
              Number.isSafeInteger(node.attrs.numberingStart) &&
              node.attrs.numberingStart >= 1
                ? {
                    "data-heading-numbering-start": String(
                      node.attrs.numberingStart,
                    ),
                  }
                : {}),
            }
          : {}),
        ...(name === "tableHeader" ? { scope: "col" } : {}),
        ...(name === "tableCell" || name === "tableHeader"
          ? {
              ...(typeof node.attrs.colspan === "number" &&
              node.attrs.colspan > 1
                ? { colspan: node.attrs.colspan }
                : {}),
              ...(typeof node.attrs.rowspan === "number" &&
              node.attrs.rowspan > 1
                ? { rowspan: node.attrs.rowspan }
                : {}),
            }
          : {}),
      };
      if (name === "taskItem") {
        const checked = node.attrs.checked === true;
        const uiLabels = effectiveLabelsRef.current;
        return [
          "li",
          { ...html, "data-checked": checked ? "true" : "false" },
          [
            "input",
            {
              type: "checkbox",
              class: "kdoc-task-checkbox",
              disabled: "",
              ...(checked ? { checked: "" } : {}),
              "aria-label": checked ? uiLabels.taskDone : uiLabels.taskOpen,
            },
          ],
          ["div", { class: "kdoc-task-body" }, 0],
        ];
      }
      if (name === "codeBlock") {
        const language =
          typeof node.attrs.language === "string" ? node.attrs.language : "";
        const wrap = node.attrs.wrap === true;
        const collapsed = node.attrs.collapsed === true;
        const title =
          typeof node.attrs.title === "string"
            ? node.attrs.title.slice(0, 200)
            : "";
        const height =
          typeof node.attrs.height === "number" &&
          Number.isInteger(node.attrs.height) &&
          node.attrs.height >= 80 &&
          node.attrs.height <= 2000
            ? node.attrs.height
            : undefined;
        const uiLabels = effectiveLabelsRef.current;
        const wrapLabel = wrap ? uiLabels.unwrapCode : uiLabels.wrapCode;
        const collapseLabel = collapsed
          ? uiLabels.expandCode
          : uiLabels.collapseCode;
        const leftChildren: DOMOutputSpec[] = [
          [
            "button",
            {
              type: "button",
              class: "kdoc-code-btn kdoc-code-collapse-btn",
              "data-collapse-code": "",
              "aria-expanded": collapsed ? "false" : "true",
              "aria-label": collapseLabel,
            },
          ],
        ];
        if (title) {
          leftChildren.push(["span", { class: "kdoc-code-title" }, title]);
        }
        return [
          "figure",
          {
            ...html,
            ...(language ? { "data-language": language } : {}),
            ...(wrap ? { "data-wrap": "true" } : {}),
            ...(collapsed ? { "data-collapsed": "true" } : {}),
            ...(title ? { "data-title": title } : {}),
            ...(height !== undefined ? { "data-height": String(height) } : {}),
          },
          [
            "figcaption",
            { class: "kdoc-code-bar", contenteditable: "false" },
            ["div", { class: "kdoc-code-bar-left" }, ...leftChildren],
            [
              "div",
              { class: "kdoc-code-actions" },
              [
                "span",
                { class: "kdoc-code-lang" },
                language || uiLabels.codeFallback,
              ],
              ["span", { class: "kdoc-code-sep", "aria-hidden": "true" }],
              [
                "button",
                {
                  type: "button",
                  class: "kdoc-code-btn kdoc-wrap",
                  "data-wrap-code": "",
                  "aria-pressed": wrap ? "true" : "false",
                  "aria-label": wrapLabel,
                },
              ],
              [
                "button",
                {
                  type: "button",
                  class: "kdoc-code-btn kdoc-copy",
                  "data-copy-code": "",
                  "aria-label": uiLabels.copyCodeAria,
                },
              ],
            ],
          ],
          [
            "pre",
            {
              class: "kdoc-code-scroll",
              tabindex: "0",
              ...(height !== undefined ? { style: `height: ${height}px` } : {}),
            },
            ["code", { class: "kdoc-code-text" }, 0],
          ],
        ];
      }
      if (name === "callout") {
        const kind =
          typeof node.attrs.kind === "string" && CALLOUT_LABELS[node.attrs.kind]
            ? node.attrs.kind
            : "info";
        const uiLabels = effectiveLabelsRef.current;
        const calloutTitle = uiLabels.callouts[kind] ?? CALLOUT_LABELS[kind];
        return [
          "aside",
          { ...html, "data-kind": kind },
          [
            "div",
            { class: "kdoc-callout-title", contenteditable: "false" },
            calloutTitle,
          ],
          ["div", { class: "kdoc-callout-body" }, 0],
        ];
      }
      if (name === "tab") {
        const label =
          typeof node.attrs.label === "string" ? node.attrs.label : "";
        return [
          "section",
          html,
          ["h3", { class: "kdoc-tab-label" }, label],
          ["div", { class: "kdoc-tab-body" }, 0],
        ];
      }
      if (name === "tabs") {
        const buttons: DOMOutputSpec[] = [];
        node.forEach((child, _offset, index) => {
          const label =
            typeof child.attrs.label === "string" ? child.attrs.label : "";
          const selected = index === 0;
          buttons.push([
            "button",
            {
              type: "button",
              class: "kdoc-tab-btn",
              role: "tab",
              "data-kdoc-tab": String(index),
              "aria-selected": selected ? "true" : "false",
              ...(selected ? {} : { tabindex: "-1" }),
            },
            label,
          ] as DOMOutputSpec);
        });
        return [
          "div",
          html,
          [
            "div",
            {
              class: "kdoc-tabs-bar",
              role: "tablist",
              contenteditable: "false",
            },
            ...buttons,
          ],
          ["div", { class: "kdoc-tabs-panels" }, 0],
        ];
      }
      if (name === "details") {
        const summary =
          typeof node.attrs.summary === "string"
            ? node.attrs.summary
            : effectiveLabelsRef.current.detailsFallback;
        return [
          "details",
          html,
          ["summary", { class: "kdoc-details-summary" }, summary],
          ["div", { class: "kdoc-details-body" }, 0],
        ];
      }
      if (name === "table") {
        return [
          "div",
          { class: "kdoc-table-scroll", tabindex: "0" },
          ["table", html, ["tbody", 0]],
        ];
      }
      return [tag, html, 0];
    },
  });
}

export function filterContainerEntries(
  specs: Record<string, ContainerNodeSpec>,
  restriction?: { containers?: readonly string[] },
): Array<[string, ContainerNodeSpec]> {
  return Object.entries(specs).filter(
    ([name]) =>
      !restriction?.containers || restriction.containers.includes(name),
  );
}
