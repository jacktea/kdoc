import type { Editor, JSONContent } from "@tiptap/core";
import { TextSelection } from "@tiptap/pm/state";
import type { KdocCustomBlockDefinition } from "../customBlock.ts";
import {
  DEFAULT_TABLE_COL_WIDTH,
  isContractWidth,
  isUnsetOrPartialColwidth,
} from "../tableDisplay.ts";
import { displayOnlyCellAttrs, newBlockId } from "./helpers.ts";

function omitUndefinedAttrs(
  attrs: Record<string, unknown>,
  alreadyCopied: boolean,
): Record<string, unknown> {
  let copy = alreadyCopied ? attrs : null;
  for (const key of Object.keys(attrs)) {
    if (attrs[key] === undefined) {
      if (!copy) copy = { ...attrs };
      delete copy[key];
    }
  }
  return copy ?? attrs;
}

/**
 * 编辑器 JSON → KDoc 送检 JSON 的唯一保存边界单遍归一化：
 * 剥离编辑器运行态缺省/未设置表示（colspan=1、rowspan=1、未定宽 colwidth、
 * 透明度 100、空 textStyle、左对齐/0 缩进等），保留显式 `altText: null` 与
 * 非法值交由适配器 Fail-Closed 校验。
 * `editor.getJSON()` 与存活 ProseMirror 文档共享 attrs 对象，故所有改动均
 * 先拷贝 attrs。
 */
function normalizeKdocInputInPlace(value: JSONContent): JSONContent {
  if (Array.isArray(value.content)) {
    value.content = value.content.map(normalizeKdocInputInPlace);
  } else if ("content" in value && value.content === undefined) {
    delete value.content;
  }
  const type = value.type;
  let copiedAttrs = false;
  if ((type === "tableCell" || type === "tableHeader") && value.attrs) {
    const attrs: Record<string, unknown> = { ...value.attrs };
    if (attrs.colspan === displayOnlyCellAttrs.colspan) delete attrs.colspan;
    if (attrs.rowspan === displayOnlyCellAttrs.rowspan) delete attrs.rowspan;
    if (
      attrs.colwidth === displayOnlyCellAttrs.colwidth ||
      isUnsetOrPartialColwidth(attrs.colwidth)
    )
      delete attrs.colwidth;
    if (attrs.backgroundColor === null || attrs.backgroundColor === undefined)
      delete attrs.backgroundColor;
    if (
      attrs.backgroundOpacity === null ||
      attrs.backgroundOpacity === undefined ||
      attrs.backgroundOpacity === 100
    )
      delete attrs.backgroundOpacity;
    for (const key of [
      "borderStyle",
      "borderWidth",
      "borderColor",
      "borderOpacity",
      "align",
    ] as const) {
      if (
        attrs[key] === null ||
        attrs[key] === undefined ||
        (key === "borderOpacity" && attrs[key] === 100)
      )
        delete attrs[key];
    }
    value.attrs = attrs;
    copiedAttrs = true;
  }
  if (type === "table" && value.attrs) {
    const attrs: Record<string, unknown> = { ...value.attrs };
    for (const key of [
      "borderStyle",
      "borderWidth",
      "borderColor",
      "borderOpacity",
      "align",
    ] as const) {
      if (
        attrs[key] === null ||
        attrs[key] === undefined ||
        (key === "borderOpacity" && attrs[key] === 100)
      )
        delete attrs[key];
    }
    omitUndefinedAttrs(attrs, true);
    if (Object.keys(attrs).length) value.attrs = attrs;
    else delete value.attrs;
    copiedAttrs = true;
  }
  if (Array.isArray(value.marks)) {
    const marks: JSONContent["marks"] = [];
    for (const mark of value.marks) {
      if (!mark) continue;
      if (mark.type === "textStyle") {
        const attrs = Object.fromEntries(
          Object.entries(mark.attrs ?? {}).filter(
            ([, v]) => v !== null && v !== undefined,
          ),
        );
        if (Object.keys(attrs).length) marks.push({ ...mark, attrs });
        continue;
      }
      if (mark.type === "documentLink" && mark.attrs) {
        let attrs = mark.attrs;
        let copied = false;
        if (attrs.blockId === null) {
          attrs = { ...attrs };
          delete attrs.blockId;
          copied = true;
        }
        const cleaned = omitUndefinedAttrs(attrs, copied);
        marks.push(cleaned === mark.attrs ? mark : { ...mark, attrs: cleaned });
        continue;
      }
      if (mark.type === "highlight" && mark.attrs) {
        const attrs = Object.fromEntries(
          Object.entries(mark.attrs).filter(
            ([key, v]) =>
              v !== null &&
              v !== undefined &&
              !(key === "opacity" && v === 100),
          ),
        );
        marks.push(
          Object.keys(attrs).length
            ? { ...mark, attrs }
            : ({ type: "highlight" } as NonNullable<
                JSONContent["marks"]
              >[number]),
        );
        continue;
      }
      if (mark.attrs) {
        const cleaned = omitUndefinedAttrs(mark.attrs, false);
        marks.push(cleaned === mark.attrs ? mark : { ...mark, attrs: cleaned });
      } else {
        marks.push(mark);
      }
    }
    value.marks = marks;
  } else if ("marks" in value && value.marks === undefined) {
    delete value.marks;
  }
  if ("text" in value && value.text === undefined) {
    delete value.text;
  }

  if ((type === "paragraph" || type === "heading") && value.attrs) {
    const attrs: Record<string, unknown> = { ...value.attrs };
    if (attrs.align === null || attrs.align === undefined) delete attrs.align;
    if (
      attrs.indent === null ||
      attrs.indent === undefined ||
      attrs.indent === 0
    )
      delete attrs.indent;
    if (type === "heading") {
      if (attrs.numbering !== true) delete attrs.numbering;
      if (
        attrs.numberingStart === null ||
        attrs.numberingStart === undefined ||
        attrs.numbering !== true
      )
        delete attrs.numberingStart;
    }
    value.attrs = attrs;
    copiedAttrs = true;
  }
  if (type === "image" && value.attrs) {
    const attrs: Record<string, unknown> = { ...value.attrs };
    for (const key of ["width", "height", "align", "src", "assetId"] as const)
      if (attrs[key] === null || attrs[key] === undefined) delete attrs[key];
    // 保留显式 altText: null 以供 Fail-Closed 校验，仅剥离 PM 默认 undefined。
    if (attrs.altText === undefined) delete attrs.altText;
    value.attrs = attrs;
    copiedAttrs = true;
  }
  if (type === "mathBlock" && value.attrs) {
    const attrs: Record<string, unknown> = { ...value.attrs };
    if (attrs.align === null || attrs.align === undefined) delete attrs.align;
    if (typeof attrs.latex !== "string") attrs.latex = "";
    value.attrs = attrs;
    copiedAttrs = true;
  }
  if (type === "mermaidBlock" && value.attrs) {
    const attrs: Record<string, unknown> = { ...value.attrs };
    if (attrs.align === null || attrs.align === undefined) delete attrs.align;
    if (typeof attrs.code !== "string") attrs.code = "";
    value.attrs = attrs;
    copiedAttrs = true;
  }
  if (type === "drawingBlock" && value.attrs) {
    const attrs: Record<string, unknown> = { ...value.attrs };
    for (const key of ["title", "width", "align"] as const) {
      if (attrs[key] === null || attrs[key] === undefined) delete attrs[key];
    }
    if (attrs.title === "") delete attrs.title;
    value.attrs = attrs;
    copiedAttrs = true;
  }
  if (type === "codeBlock" && value.attrs) {
    const attrs: Record<string, unknown> = { ...value.attrs };
    if (
      attrs.language === null ||
      attrs.language === undefined ||
      attrs.language === ""
    )
      delete attrs.language;
    if (attrs.wrap === false || attrs.wrap === null || attrs.wrap === undefined)
      delete attrs.wrap;
    if (typeof attrs.title !== "string" || attrs.title.trim() === "")
      delete attrs.title;
    if (
      attrs.collapsed === false ||
      attrs.collapsed === null ||
      attrs.collapsed === undefined
    )
      delete attrs.collapsed;
    if (
      typeof attrs.height !== "number" ||
      !Number.isInteger(attrs.height) ||
      attrs.height < 80 ||
      attrs.height > 2000
    )
      delete attrs.height;
    if (
      attrs.showLineNumbers === false ||
      attrs.showLineNumbers === null ||
      attrs.showLineNumbers === undefined
    )
      delete attrs.showLineNumbers;
    if (
      attrs.highlightLines === null ||
      attrs.highlightLines === undefined ||
      (Array.isArray(attrs.highlightLines) && attrs.highlightLines.length === 0)
    )
      delete attrs.highlightLines;
    value.attrs = attrs;
    copiedAttrs = true;
  }
  if (type === "columns" && value.attrs) {
    const attrs: Record<string, unknown> = { ...value.attrs };
    if (attrs.gap === null || attrs.gap === undefined) delete attrs.gap;
    value.attrs = attrs;
    copiedAttrs = true;
  }
  if (type === "column" && value.attrs) {
    const attrs: Record<string, unknown> = { ...value.attrs };
    if (attrs.width === null || attrs.width === undefined) delete attrs.width;
    value.attrs = attrs;
    copiedAttrs = true;
  }
  if (type === "documentInclude" && value.attrs) {
    const attrs: Record<string, unknown> = { ...value.attrs };
    for (const key of ["blockId", "revision", "headingOffset"] as const) {
      if (attrs[key] === null || attrs[key] === undefined) delete attrs[key];
    }
    value.attrs = attrs;
    copiedAttrs = true;
  }
  if (value.attrs) {
    value.attrs = omitUndefinedAttrs(value.attrs, copiedAttrs);
  } else if ("attrs" in value && value.attrs === undefined) {
    delete value.attrs;
  }
  return value;
}

/**
 * 保存边界：任意编辑器形态 JSON（state.doc.toJSON() 等）→ KDoc 送检 JSON。
 * 与 `editorJSON` 共享同一单遍归一化逻辑（复用避免分叉与包体膨胀）。
 */
export const toKdocInput = (json: JSONContent) => {
  const cloned = JSON.parse(JSON.stringify(json)) as JSONContent;
  return normalizeKdocInputInPlace(cloned);
};

export const editorJSON = (editor: Editor) =>
  normalizeKdocInputInPlace(editor.getJSON() as JSONContent);

export function contentForEditor(content: JSONContent): JSONContent {
  return content.content?.length
    ? content
    : {
        type: "doc",
        content: [{ type: "paragraph", attrs: { id: newBlockId() } }],
      };
}

export const insertKinds = [
  ["paragraph", "正文文本"],
  ["heading-1", "标题 1"],
  ["heading-2", "标题 2"],
  ["heading-3", "标题 3"],
  ["heading-4", "标题 4"],
  ["bulletList", "无序列表"],
  ["orderedList", "有序列表"],
  ["taskList", "任务列表"],
  ["blockquote", "引用"],
  ["codeBlock", "代码块"],
  ["callout", "提示 Callout"],
  ["table", "表格"],
  ["inlineMath", "行内公式 (LaTeX)"],
  ["mathBlock", "块级公式 (LaTeX)"],
  ["mermaidBlock", "Mermaid 图表"],
  ["drawingBlock", "画板"],
  ["image", "图片引用 (Asset)"],
  ["image-upload", "上传图片…"],
  ["attachment", "附件 (Asset)"],
  ["steps", "步骤条 Steps"],
  ["tabs", "标签页 Tabs"],
  ["details", "折叠块 Details"],
  ["columns", "分栏布局"],
  ["snippetRef", "复用内容 (Snippet)"],
  ["horizontalRule", "分隔线"],
] as const;

export function createColumnsContent(
  count = 2,
  widths?: readonly (number | null)[],
): JSONContent {
  const colCount = Math.max(2, Math.min(6, Math.round(count)));
  const p = (): JSONContent => ({
    type: "paragraph",
    attrs: { id: newBlockId() },
    content: [],
  });
  return {
    type: "columns",
    attrs: { id: newBlockId() },
    content: Array.from({ length: colCount }, (_, index) => {
      const w = widths?.[index];
      return {
        type: "column",
        attrs: {
          id: newBlockId(),
          ...(typeof w === "number" && Number.isInteger(w) && w >= 10 && w <= 90
            ? { width: w }
            : {}),
        },
        content: [p()],
      };
    }),
  };
}

export function createTableContent(
  rows = 2,
  cols = 2,
  colWidths?: readonly number[] | number,
): JSONContent {
  const colCount = Math.max(1, cols);
  const resolvedWidths = Array.from({ length: colCount }, (_, index) => {
    const candidate = Array.isArray(colWidths)
      ? colWidths[index]
      : typeof colWidths === "number"
        ? colWidths
        : DEFAULT_TABLE_COL_WIDTH;
    return isContractWidth(candidate) ? candidate : DEFAULT_TABLE_COL_WIDTH;
  });
  const p = (): JSONContent => ({
    type: "paragraph",
    attrs: { id: newBlockId() },
    content: [],
  });
  return {
    type: "table",
    attrs: { id: newBlockId() },
    content: Array.from({ length: Math.max(1, rows) }, () => ({
      type: "tableRow",
      attrs: { id: newBlockId() },
      content: Array.from({ length: colCount }, (_, colIndex) => ({
        type: "tableCell",
        attrs: { id: newBlockId(), colwidth: [resolvedWidths[colIndex]] },
        content: [p()],
      })),
    })),
  };
}

export function blockContent(
  kind: string,
  customBlocks?: readonly KdocCustomBlockDefinition[],
): JSONContent {
  const customDef = customBlocks?.find((def) => def.name === kind);
  if (customDef?.insertable) {
    return customDef.insertable.createDefault(newBlockId);
  }
  const p = (): JSONContent => ({
    type: "paragraph",
    attrs: { id: newBlockId() },
    content: [],
  });
  const columnsMatch = /^columns(?:-([2-6]))?$/.exec(kind);
  if (columnsMatch) {
    const colCount = columnsMatch[1] ? Number(columnsMatch[1]) : 2;
    return createColumnsContent(colCount);
  }
  const headingLevel = /^heading-(\d)$/.exec(kind)?.[1];
  const type = headingLevel ? "heading" : kind;
  const level = headingLevel
    ? Number(headingLevel)
    : kind === "heading"
      ? 2
      : undefined;
  const base = {
    type,
    attrs: { id: newBlockId(), ...(level ? { level } : {}) },
  };
  if (["bulletList", "orderedList", "taskList"].includes(kind))
    return {
      ...base,
      attrs: { ...base.attrs, ...(kind === "orderedList" ? { start: 1 } : {}) },
      content: [
        {
          type: kind === "taskList" ? "taskItem" : "listItem",
          attrs: {
            id: newBlockId(),
            ...(kind === "taskList" ? { checked: false } : {}),
          },
          content: [p()],
        },
      ],
    };
  if (kind === "table") return createTableContent(2, 2);
  if (kind === "blockquote" || kind === "callout")
    return {
      ...base,
      attrs: { ...base.attrs, ...(kind === "callout" ? { kind: "info" } : {}) },
      content: [p()],
    };
  if (kind === "mathBlock")
    return {
      ...base,
      attrs: { ...base.attrs, latex: "" },
    };
  if (kind === "mermaidBlock")
    return {
      ...base,
      attrs: { ...base.attrs, code: "" },
    };
  if (kind === "image")
    return {
      ...base,
      attrs: { ...base.attrs, assetId: "ast_preview", altText: "" },
    };
  if (kind === "snippetRef")
    return {
      ...base,
      attrs: { ...base.attrs, snippetId: "snp_reusable", revision: 1 },
    };
  if (kind === "steps")
    return {
      ...base,
      content: [1, 2].map(() => ({
        type: "step",
        attrs: { id: newBlockId() },
        content: [p()],
      })),
    };
  if (kind === "tabs")
    return {
      ...base,
      content: [1, 2].map((index) => ({
        type: "tab",
        attrs: { id: newBlockId(), label: `标签 ${index}` },
        content: [p()],
      })),
    };
  if (kind === "details")
    return {
      ...base,
      attrs: { ...base.attrs, summary: "详情" },
      content: [p()],
    };
  if (kind === "section")
    return {
      ...base,
      content: [p()],
    };
  return {
    ...base,
    ...(type !== "horizontalRule" ? { content: [] } : {}),
  };
}

export function selectBlock(editor: Editor, pos: number) {
  editor.view.dispatch(
    editor.state.tr.setSelection(
      TextSelection.near(editor.state.doc.resolve(pos)),
    ),
  );
  editor.commands.focus();
}
