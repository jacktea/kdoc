// 文档底部常驻一行（2026-11-10 用户反馈）。
//
// 问题：最后一块是表格/图片/分隔线等非文本块时，正文下方没有可落点的空行，
// 用户无法在文档末尾继续输入。这里用 widget decoration 渲染一条"虚拟空行"：
// 不写入 KDoc、不触发保存，点击时才在文档末尾插入真正的段落（新块 ID 由
// 调用方注入的工厂生成）。最后一块本身就是空段落时无需显示。
import {
  NodeSelection,
  Plugin,
  TextSelection,
  type EditorState,
  type Transaction,
} from "@tiptap/pm/state";
import { Decoration, DecorationSet } from "@tiptap/pm/view";
import type { KdocStructureConstraint } from "@jacktea/kdoc-tiptap/permissions";
import {
  blockPermissionPluginKey,
  canInsertChildAt,
  resolveBlockPermissionAt,
} from "./blockPermission.ts";
import type { EditorBlockRestriction } from "./extensions.ts";

export interface TrailingLinePluginOptions {
  restriction?: EditorBlockRestriction;
  structureConstraint?: KdocStructureConstraint;
}

const isEmptyParagraph = (
  node:
    { type: { name: string }; content: { size: number } } | null | undefined,
): boolean =>
  Boolean(node && node.type.name === "paragraph" && node.content.size === 0);

function isParagraphAllowedByRestriction(
  restriction?: EditorBlockRestriction,
): boolean {
  const allowMap = restriction?.allowedChildTypesByParent;
  if (
    allowMap &&
    Object.hasOwn(allowMap, "doc") &&
    !allowMap.doc.includes("paragraph")
  ) {
    return false;
  }
  if (
    restriction?.containers &&
    !restriction.containers.includes("paragraph")
  ) {
    return false;
  }
  return true;
}

function isParagraphAllowedAtDocRoot(
  state: EditorState,
  restriction?: EditorBlockRestriction,
  structureConstraint?: KdocStructureConstraint,
): boolean {
  if (!state.schema.nodes.paragraph) return false;
  if (!isParagraphAllowedByRestriction(restriction)) return false;
  const activeConstraint =
    blockPermissionPluginKey.getState(state)?.structureConstraint ??
    structureConstraint;
  if (activeConstraint?.canInsertAt) {
    const decision = activeConstraint.canInsertAt({
      doc: state.doc,
      parentType: "doc",
      parentId: null,
      parentPos: null,
      index: state.doc.childCount,
      candidateType: "paragraph",
      source: "command",
    });
    if (
      decision === false ||
      (typeof decision === "object" &&
        decision !== null &&
        decision.allowed === false)
    ) {
      return false;
    }
  }
  return true;
}

function canAppendTrailingBlock(
  state: EditorState,
  restriction?: EditorBlockRestriction,
  structureConstraint?: KdocStructureConstraint,
): boolean {
  if (!isParagraphAllowedAtDocRoot(state, restriction, structureConstraint)) {
    return false;
  }
  if (!canInsertChildAt(state, null)) return false;
  const last = state.doc.lastChild;
  if (!last) return true;
  const lastPos = state.doc.content.size - last.nodeSize;
  if (lastPos < 0) return false;
  return resolveBlockPermissionAt(state, lastPos).insertAfter;
}

/**
 * 在事务末尾确保存在一个可操作的空段落块（若末尾已为空段落则不做修改）。
 * 只在文档最后追加节点，严格保持原有选区/操作焦点不跳走。
 */
export function ensureTrailingEditableBlock(
  tr: Transaction,
  newId: () => string,
  restriction?: EditorBlockRestriction,
): boolean {
  if (!isParagraphAllowedByRestriction(restriction)) return false;
  if (isEmptyParagraph(tr.doc.lastChild)) return false;
  const paragraph = tr.doc.type.schema.nodes.paragraph?.createAndFill({
    id: newId(),
  });
  if (!paragraph) return false;
  const prevSel = tr.selection;
  const insertPos = tr.doc.content.size;
  tr.insert(insertPos, paragraph);
  if (prevSel instanceof NodeSelection) {
    try {
      tr.setSelection(NodeSelection.create(tr.doc, prevSel.from));
    } catch {
      /* 选区失效时交由 PM 默认映射 */
    }
  } else if (
    prevSel instanceof TextSelection &&
    prevSel.from <= insertPos &&
    prevSel.to <= insertPos
  ) {
    try {
      tr.setSelection(
        TextSelection.create(tr.doc, prevSel.anchor, prevSel.head),
      );
    } catch {
      /* 保持 PM 默认映射 */
    }
  }
  return true;
}

export function trailingLinePlugin(
  newId: () => string,
  ensureOnEdit = false,
  options?: TrailingLinePluginOptions,
) {
  const restriction = options?.restriction;
  const structureConstraint = options?.structureConstraint;
  return new Plugin({
    appendTransaction: ensureOnEdit
      ? (transactions, oldState, newState) => {
          if (!transactions.some((t) => t.docChanged)) return null;
          if (transactions.some((t) => Boolean(t.getMeta("history$")))) {
            return null;
          }
          if (
            !canAppendTrailingBlock(newState, restriction, structureConstraint)
          ) {
            return null;
          }
          const last = newState.doc.lastChild;
          if (isEmptyParagraph(last)) return null;
          const removedTrailingEmpty =
            isEmptyParagraph(oldState.doc.lastChild) &&
            newState.doc.childCount < oldState.doc.childCount;
          if (removedTrailingEmpty && last?.type.name === "paragraph") {
            return null;
          }
          const tr = newState.tr;
          return ensureTrailingEditableBlock(tr, newId, restriction)
            ? tr
            : null;
        }
      : undefined,
    props: {
      decorations(state) {
        const { doc } = state;
        if (doc.childCount === 0) return null;
        const last = doc.lastChild;
        if (!last) return null;
        if (last.type.name === "paragraph" && last.content.size === 0)
          return null;
        if (!canAppendTrailingBlock(state, restriction, structureConstraint)) {
          return null;
        }
        const dom = document.createElement("div");
        dom.className = "kdoc-trailing-line";
        dom.setAttribute("data-kdoc-trailing-line", "");
        dom.setAttribute("aria-hidden", "true");
        dom.contentEditable = "false";
        return DecorationSet.create(doc, [
          Decoration.widget(doc.content.size, dom, { side: 1 }),
        ]);
      },
      handleDOMEvents: {
        mousedown(view, event) {
          const target = event.target as HTMLElement | null;
          if (!view.editable) return false;
          if (!target?.closest("[data-kdoc-trailing-line]")) return false;
          if (
            !canAppendTrailingBlock(
              view.state,
              restriction,
              structureConstraint,
            )
          ) {
            return false;
          }
          event.preventDefault();
          const paragraph = view.state.schema.nodes.paragraph?.createAndFill({
            id: newId(),
          });
          if (!paragraph) return true;
          const tr = view.state.tr.insert(
            view.state.doc.content.size,
            paragraph,
          );
          tr.setSelection(
            TextSelection.near(tr.doc.resolve(tr.doc.content.size)),
          );
          view.dispatch(tr.scrollIntoView());
          view.focus();
          return true;
        },
      },
    },
  });
}
