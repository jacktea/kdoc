// 粘贴用 Markdown → 受限 HTML（复用官方 @jacktea/kdoc-markdown 解析器）。
//
// 目的：让"从 Markdown 源复制纯文本粘贴"完整复用官方 `markdownToKdoc` 语义
// （标题、段落、强调、高亮、行内代码、链接、GFM Alert callout、引用、
// 代码块、Mermaid、数学公式、列表/任务列表、表格、:::columns 分栏、
// 水平线、安全图片与原始 HTML 剥离），再输出为仅含 KDoc 已注册标签的
// 受限 HTML 交由 ProseMirror schema 解析与 `nestingPolicy` 净化。
//
// 仅当文本明确带有 Markdown 块级/受支持结构标记时才转换，避免普通文本中的
// `*` / `_` / `#` 被误改写。

import {
  markdownToKdoc,
  markOrder,
  type ImportImageRef,
  type KDocMarkLike,
  type KDocNodeLike,
} from "@jacktea/kdoc-markdown";
import { DOMParser as PMDOMParser } from "@tiptap/pm/model";
import type { EditorState, Transaction } from "@tiptap/pm/state";
import type { KdocStructureConstraint } from "@jacktea/kdoc-tiptap/permissions";
import {
  normalizeSafeHref,
  planPasteSliceTransaction,
} from "./clipboardPaste.ts";
import { newBlockId, type EditorBlockRestriction } from "./extensions.ts";

const LIST_ITEM = /^(\s*)([-*+]|\d+\.)\s+(.*)$/;
const HEADING = /^\s*(#{1,6})\s+(.*?)\s*#*\s*$/;
const HR = /^\s*(?:-{3,}|\*{3,}|_{3,})\s*$/;
const COLUMNS_OPEN = /^\s*:::\s*columns(?:\{[^}]*\})?\s*$/;

export function escapeHtml(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

/** 文本是否带有可安全识别的 Markdown 块级结构。 */
export function looksLikeMarkdown(text: string): boolean {
  if (!text.trim()) return false;
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  if (text.includes("```")) return true;
  if (/(?:^|\n)\s*\$\$/.test(text)) return true;
  if (/(?:^|[^\\$])\$[^\s$\n](?:[^$\n]*?[^\s$\\])?\$(?!\d)/.test(text))
    return true;
  if (
    /!\[[^\]]*\]\((?:https?:\/\/|data:image\/|kdoc:\/\/asset\/|docfabric:\/\/asset\/)[^)\s]+\)/i.test(
      text,
    )
  )
    return true;
  if (/(?:^|[^=])==[^=\s](?:[^=\n]*?[^=\s])?==(?!=)/.test(text)) return true;
  if (lines.some((line) => HEADING.test(line))) return true;
  if (lines.some((line) => COLUMNS_OPEN.test(line))) return true;
  if (lines.some((line) => /^\s*>\s?/.test(line))) return true;
  if (lines.some((line) => LIST_ITEM.test(line))) return true;
  if (lines.some((line) => HR.test(line))) return true;
  for (let i = 0; i < lines.length - 1; i += 1) {
    if (isTableStart(lines, i)) return true;
  }
  return false;
}

function isTableStart(lines: string[], index: number): boolean {
  if (index + 1 >= lines.length) return false;
  const header = lines[index];
  const separator = lines[index + 1];
  if (!header.includes("|") || !separator.includes("|")) return false;
  const cells = splitRow(separator);
  return (
    cells.length > 0 &&
    cells.every((cell) => /^:?-{3,}:?$/.test(cell.replace(/\s+/g, "")))
  );
}

function splitRow(line: string): string[] {
  const trimmed = line.trim().replace(/^\|/, "").replace(/\|$/, "");
  const cells: string[] = [];
  let current = "";
  for (let i = 0; i < trimmed.length; i += 1) {
    const char = trimmed[i];
    if (char === "\\" && trimmed[i + 1] === "|") {
      current += "|";
      i += 1;
    } else if (char === "|") {
      cells.push(current);
      current = "";
    } else {
      current += char;
    }
  }
  cells.push(current);
  return cells.map((cell) => cell.trim());
}

/** 行内 Markdown → 受限 HTML。 */
export function inlineMarkdown(text: string): string {
  const segments = text.split(/(`[^`\n]*`)/g);
  return segments
    .map((segment) => {
      if (
        segment.startsWith("`") &&
        segment.endsWith("`") &&
        segment.length >= 2
      )
        return `<code>${escapeHtml(segment.slice(1, -1))}</code>`;
      const imageTags: string[] = [];
      const mathTags: string[] = [];
      let out = escapeHtml(segment);
      out = out.replace(
        /(^|[^\\$])\$([^\s$\n](?:[^$\n]*?[^\s$\\])?)\$(?!\d)/g,
        (match, lead: string, latexRaw: string) => {
          const decoded = latexRaw
            .replace(/&quot;/g, '"')
            .replace(/&gt;/g, ">")
            .replace(/&lt;/g, "<")
            .replace(/&amp;/g, "&");
          if (!decoded.trim()) return match;
          const idx = mathTags.length;
          mathTags.push(
            `<span data-type="inlineMath" data-latex="${escapeHtml(decoded)}"></span>`,
          );
          return `${lead}\uE002KDOC_MD_MATH:${idx}\uE003`;
        },
      );
      out = out.replace(
        /!\[([^\]]*)\]\(([^)\s]+)\)/g,
        (match, alt: string, url: string) => {
          const safe = /^data:image\//i.test(url)
            ? url
            : normalizeSafeHref(url);
          if (
            !safe ||
            (!safe.startsWith("http://") &&
              !safe.startsWith("https://") &&
              !safe.startsWith("data:image/"))
          ) {
            return match;
          }
          const idx = imageTags.length;
          imageTags.push(`<img src="${escapeHtml(safe)}" alt="${alt}">`);
          return `\uE002KDOC_MD_IMG:${idx}\uE003`;
        },
      );
      out = out.replace(
        /\[([^\]]+)\]\(([^)\s]+)\)/g,
        (match, label: string, href: string) => {
          const safe = normalizeSafeHref(href);
          return safe ? `<a href="${escapeHtml(safe)}">${label}</a>` : match;
        },
      );
      out = out.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
      out = out.replace(/__([^_]+)__/g, "<strong>$1</strong>");
      out = out.replace(/~~([^~]+)~~/g, "<s>$1</s>");
      out = out.replace(/(^|[^*])\*([^*\n]+)\*/g, "$1<em>$2</em>");
      out = out.replace(/(^|[^_\w])_([^_\n]+)_/g, "$1<em>$2</em>");
      if (imageTags.length > 0) {
        out = out.replace(
          /\uE002KDOC_MD_IMG:(\d+)\uE003/g,
          (_m, idx: string) => imageTags[Number(idx)] ?? "",
        );
      }
      if (mathTags.length > 0) {
        out = out.replace(
          /\uE002KDOC_MD_MATH:(\d+)\uE003/g,
          (_m, idx: string) => mathTags[Number(idx)] ?? "",
        );
      }
      return out;
    })
    .join("");
}

function wrapTextWithMarks(
  text: string,
  marks: readonly KDocMarkLike[] | undefined,
): string {
  let out = escapeHtml(text);
  if (!marks || marks.length === 0) return out;
  const ordered = [...marks].sort(
    (a, b) => markOrder(a.type) - markOrder(b.type),
  );
  for (const mark of ordered) {
    switch (mark.type) {
      case "code":
        out = `<code>${out}</code>`;
        break;
      case "bold":
        out = `<strong>${out}</strong>`;
        break;
      case "italic":
        out = `<em>${out}</em>`;
        break;
      case "strike":
        out = `<s>${out}</s>`;
        break;
      case "highlight":
        out = `<mark>${out}</mark>`;
        break;
      case "link": {
        const rawHref =
          typeof mark.attrs?.href === "string" ? mark.attrs.href : "";
        const safe = normalizeSafeHref(rawHref);
        if (safe) out = `<a href="${escapeHtml(safe)}">${out}</a>`;
        break;
      }
      default:
        break;
    }
  }
  return out;
}

function renderInlines(nodes: readonly KDocNodeLike[] | undefined): string {
  if (!nodes || nodes.length === 0) return "";
  return nodes
    .map((node) => {
      switch (node.type) {
        case "text":
          return wrapTextWithMarks(node.text ?? "", node.marks);
        case "hardBreak":
          return "<br>";
        case "inlineMath": {
          const latex =
            typeof node.attrs?.latex === "string" ? node.attrs.latex : "";
          return `<span data-type="inlineMath" data-latex="${escapeHtml(latex)}"></span>`;
        }
        default:
          return "";
      }
    })
    .join("");
}

function renderBlocks(
  nodes: readonly KDocNodeLike[],
  imageByPlaceholder: ReadonlyMap<string, ImportImageRef>,
): string {
  return nodes
    .map((node) => {
      switch (node.type) {
        case "paragraph":
          return `<p>${renderInlines(node.content)}</p>`;
        case "heading": {
          const rawLevel =
            typeof node.attrs?.level === "number" ? node.attrs.level : 1;
          const level = Math.min(6, Math.max(1, Math.trunc(rawLevel)));
          return `<h${level}>${renderInlines(node.content)}</h${level}>`;
        }
        case "blockquote":
          return `<blockquote>${renderBlocks(node.content ?? [], imageByPlaceholder)}</blockquote>`;
        case "callout": {
          const rawKind =
            typeof node.attrs?.kind === "string" ? node.attrs.kind : "info";
          const kind = ["info", "tip", "warning", "danger"].includes(rawKind)
            ? rawKind
            : "info";
          return `<aside data-kind="${kind}">${renderBlocks(node.content ?? [], imageByPlaceholder)}</aside>`;
        }
        case "columns": {
          const gap =
            typeof node.attrs?.gap === "number" &&
            Number.isInteger(node.attrs.gap) &&
            node.attrs.gap >= 0 &&
            node.attrs.gap <= 64
              ? ` data-gap="${node.attrs.gap}"`
              : "";
          return `<div class="kdoc-columns"${gap}>${renderBlocks(node.content ?? [], imageByPlaceholder)}</div>`;
        }
        case "column": {
          const width =
            typeof node.attrs?.width === "number" &&
            Number.isInteger(node.attrs.width) &&
            node.attrs.width >= 10 &&
            node.attrs.width <= 90
              ? ` data-column-width="${node.attrs.width}"`
              : "";
          return `<div class="kdoc-column"${width}>${renderBlocks(node.content ?? [], imageByPlaceholder)}</div>`;
        }
        case "bulletList":
          return `<ul>${renderBlocks(node.content ?? [], imageByPlaceholder)}</ul>`;
        case "orderedList": {
          const start =
            typeof node.attrs?.start === "number" &&
            Number.isSafeInteger(node.attrs.start) &&
            node.attrs.start > 1
              ? ` start="${node.attrs.start}"`
              : "";
          return `<ol${start}>${renderBlocks(node.content ?? [], imageByPlaceholder)}</ol>`;
        }
        case "listItem":
          return `<li>${renderBlocks(node.content ?? [], imageByPlaceholder)}</li>`;
        case "taskList":
          return `<ul data-type="taskList">${renderBlocks(node.content ?? [], imageByPlaceholder)}</ul>`;
        case "taskItem": {
          const checked = node.attrs?.checked === true ? "true" : "false";
          return `<li data-type="taskItem" data-checked="${checked}">${renderBlocks(node.content ?? [], imageByPlaceholder)}</li>`;
        }
        case "table":
          return `<table><tbody>${renderBlocks(node.content ?? [], imageByPlaceholder)}</tbody></table>`;
        case "tableRow":
          return `<tr>${renderBlocks(node.content ?? [], imageByPlaceholder)}</tr>`;
        case "tableHeader":
        case "tableCell": {
          const tag = node.type === "tableHeader" ? "th" : "td";
          const children = node.content ?? [];
          const inner =
            children.length === 1 && children[0]?.type === "paragraph"
              ? renderInlines(children[0].content)
              : renderBlocks(children, imageByPlaceholder);
          return `<${tag}>${inner}</${tag}>`;
        }
        case "codeBlock": {
          const language =
            typeof node.attrs?.language === "string" ? node.attrs.language : "";
          const code = (node.content ?? [])
            .map((c) => (c.type === "text" ? (c.text ?? "") : ""))
            .join("");
          return `<pre><code${language ? ` class="language-${escapeHtml(language)}"` : ""}>${escapeHtml(code)}</code></pre>`;
        }
        case "mermaidBlock": {
          const code =
            typeof node.attrs?.code === "string" ? node.attrs.code : "";
          return `<div data-type="mermaidBlock" data-mermaid-code="${escapeHtml(code)}"></div>`;
        }
        case "mathBlock": {
          const latex =
            typeof node.attrs?.latex === "string" ? node.attrs.latex : "";
          return `<div data-type="mathBlock" data-latex="${escapeHtml(latex)}"></div>`;
        }
        case "divider":
          return "<hr>";
        case "image": {
          const assetId =
            typeof node.attrs?.assetId === "string" ? node.attrs.assetId : "";
          const alt =
            typeof node.attrs?.altText === "string" ? node.attrs.altText : "";
          const ref = imageByPlaceholder.get(assetId);
          if (ref && ref.kind === "external") {
            const safe = normalizeSafeHref(ref.sourceRef);
            if (safe) {
              return `<img src="${escapeHtml(safe)}" alt="${escapeHtml(alt)}">`;
            }
          }
          if (
            assetId &&
            ref &&
            (ref.sourceRef.startsWith("kdoc://asset/") ||
              ref.sourceRef.startsWith("docfabric://asset/"))
          ) {
            return `<img data-asset-id="${escapeHtml(assetId)}" alt="${escapeHtml(alt)}">`;
          }
          return alt ? `<p>${escapeHtml(alt)}</p>` : "";
        }
        default:
          return "";
      }
    })
    .join("");
}

/**
 * Markdown 源文本 → 受限 HTML。复用 `@jacktea/kdoc-markdown` 的 `markdownToKdoc`。
 * 不是 Markdown 或没有可转换内容时返回 null。
 */
export function markdownToHtml(markdown: string): string | null {
  if (!looksLikeMarkdown(markdown)) return null;
  const parsed = markdownToKdoc(markdown);
  const imageByPlaceholder = new Map(
    parsed.images.map((ref) => [ref.placeholderAssetId, ref] as const),
  );
  const html = renderBlocks(parsed.document.content, imageByPlaceholder);
  return html.trim() ? html : null;
}

/**
 * 纯逻辑：在当前 `EditorState` 选区将 Markdown 文本转换并经 `nestingPolicy`
 * 净化（非法嵌套表格/标签页/超深引用自动展平），返回可直接提交的事务。
 */
export function planMarkdownPasteTransaction(
  state: EditorState,
  markdown: string,
  parseHtmlBody: (html: string) => globalThis.Node,
  allocateId: () => string = newBlockId,
  restriction?: EditorBlockRestriction,
  structureConstraint?: KdocStructureConstraint,
): { tr: Transaction; flattenedKinds: string[] } | null {
  const html = markdownToHtml(markdown);
  if (!html) return null;
  const dom = parseHtmlBody(html);
  const rawSlice = PMDOMParser.fromSchema(state.schema).parseSlice(dom, {
    preserveWhitespace: "full",
  });
  const planned = planPasteSliceTransaction(
    state,
    rawSlice,
    allocateId,
    restriction,
    structureConstraint,
  );
  if (planned.slice.content.size === 0) return null;
  return { tr: planned.tr, flattenedKinds: planned.flattenedKinds };
}
