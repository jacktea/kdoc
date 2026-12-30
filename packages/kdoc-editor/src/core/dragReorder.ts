// 块拖拽排序（P2-T027）。能力吸收自 air-editor 的 dragHandler.ts +
// drag-handle-plugin.ts，但实现收敛为最小可靠面：
// - 拖拽范围：handle 所在块为锚；当前选区若完整覆盖多个顶层块则整体随行
//   （air-editor 的 NodeRangeSelection 多块语义的简化版——只搬完整块）。
// - 载荷：view.dragging = { slice, move: true } 走 ProseMirror 原生移动
//   （同一事务 delete+insert，块 ID 随节点对象保留，undo 一步还原）。
// - 放行：handleDrop 只放行 view.dragging 存在的内部拖拽；外部文件/元素
//   拖放保持拦截（P2-T025 的安全边界不变）。
// 不吸收：air-editor 的 Yjs 位置映射（Phase 9 前,无协同）、floating-ui
// 定位手柄（DocFabric 手柄是 React 渲染）、elementsFromPoint 命中探测
// （原生 DnD 自带落点语义）。
import type { Editor } from "@tiptap/core";
import type { Slice } from "@tiptap/pm/model";
import { Plugin, type EditorState, type Transaction } from "@tiptap/pm/state";
import { getSharedPluginKey } from "./pluginKeyRegistry.ts";
import { dropPoint as pmDropPoint } from "@tiptap/pm/transform";
import { Decoration, DecorationSet, type EditorView } from "@tiptap/pm/view";
import type { KdocStructureConstraint } from "@jacktea/kdoc-tiptap/permissions";
import {
  BLOCK_PERMISSION_MOVE_META,
  canInsertAtPos,
  canMoveBlockAt,
  type BlockPermissionMoveMeta,
} from "./blockPermission.ts";
import { safeNodeAt } from "./blockRail.ts";
import { isDomNodeVisibleInEditor } from "./domVisibility.ts";
import { newBlockId, type EditorBlockRestriction } from "./extensions.ts";
import {
  canInsertNodesAt,
  isNonEmptyContainerParent,
} from "./nestingPolicy.ts";

export interface DragBlockRange {
  from: number;
  to: number;
  /** 参与拖拽的同级块数（UI 提示用）。 */
  blocks: number;
}

/**
 * 计算任意深度容器内的同级拖拽范围。anchorPos 是手柄所在块的起点（或块内偏移）；
 * 仅当当前选区把同一父容器内若干同级块完整包住（selection.from ≤ 块 start 且
 * selection.to ≥ 块 end）且锚块在其中时，扩成多块范围——部分覆盖的块不搬，
 * 避免"看见一半拖走一半"。
 */
export function dragBlockRange(
  doc: EditorState["doc"],
  selectionFrom: number,
  selectionTo: number,
  anchorPos: number,
): DragBlockRange | null {
  const clamped = Math.max(0, Math.min(anchorPos, doc.content.size));
  const $anchor = doc.resolve(clamped);
  let containerDepth = $anchor.depth;
  const atPos = safeNodeAt(doc, clamped);
  if (!atPos || !atPos.isBlock || atPos.isText) {
    while (containerDepth > 0 && $anchor.node(containerDepth).isTextblock) {
      containerDepth -= 1;
    }
  }
  const parent = $anchor.node(containerDepth);
  const parentStart = containerDepth === 0 ? 0 : $anchor.start(containerDepth);

  const blocks: { start: number; end: number }[] = [];
  parent.forEach((node, offset) => {
    const start = parentStart + offset;
    blocks.push({ start, end: start + node.nodeSize });
  });
  const anchor = blocks.find((b) => clamped >= b.start && clamped < b.end);
  if (!anchor) return null;
  const fullyCovered = blocks.filter(
    (b) => selectionFrom <= b.start && selectionTo >= b.end,
  );
  const coveringAnchor =
    fullyCovered.length > 1 &&
    fullyCovered.some((b) => b.start === anchor.start && b.end === anchor.end);
  if (!coveringAnchor) return { from: anchor.start, to: anchor.end, blocks: 1 };
  const from = fullyCovered[0].start;
  const to = fullyCovered[fullyCovered.length - 1].end;
  return { from, to, blocks: fullyCovered.length };
}

/**
 * 规划任意深度内部块拖拽移动事务（纯逻辑，DOM-less 可测）：
 * - 拒绝拖回自身区间；
 * - 经 nestingPolicy 校验落点：禁止将包含 table 的块拖入 table、包含 tabs 的块拖入
 *   tabs，或拖放后导致结构容器深度超过 3；
 * - 若从容器拖出最后一个子块，在源容器原位保留带新 blockId 的空段落，保证 `block+` 不变。
 */
export function planBlockDragMove(
  state: EditorState,
  from: number,
  to: number,
  slice: Slice,
  dropPoint: number,
  paragraphId: () => string = newBlockId,
  structureConstraint?: KdocStructureConstraint,
  restriction?: EditorBlockRestriction,
): Transaction | null {
  if (from < 0 || to <= from || to > state.doc.content.size) return null;
  if (dropPoint >= from && dropPoint <= to) return null;
  if (slice.content.size === 0) return null;
  if (!canMoveBlockAt(state, from)) return null;
  if (
    !canInsertNodesAt(
      state,
      dropPoint,
      slice.content,
      restriction,
      structureConstraint,
      {
        source: "drop",
      },
    )
  ) {
    return null;
  }

  const $from = state.doc.resolve(from);
  const parent = $from.parent;
  const parentStart = $from.depth === 0 ? 0 : $from.start($from.depth);
  const parentEnd =
    $from.depth === 0 ? state.doc.content.size : $from.end($from.depth);
  const removesWholeParentContent =
    from === parentStart &&
    to === parentEnd &&
    isNonEmptyContainerParent(parent.type.name, state.schema);

  const sourceBlockIds: string[] = [];
  state.doc.nodesBetween(from, to, (node, pos) => {
    if (pos < from || pos + node.nodeSize > to || !node.isBlock) return true;
    const id = typeof node.attrs?.id === "string" ? node.attrs.id : "";
    if (id) sourceBlockIds.push(id);
    return false;
  });
  const sourceParentId =
    $from.depth > 0 && typeof parent.attrs?.id === "string"
      ? parent.attrs.id
      : null;
  const $drop = state.doc.resolve(
    Math.max(0, Math.min(dropPoint, state.doc.content.size)),
  );
  const targetParent = $drop.parent;
  const targetParentId =
    $drop.depth > 0 && typeof targetParent.attrs?.id === "string"
      ? targetParent.attrs.id
      : null;

  const tr = state.tr;
  if (dropPoint > to) {
    tr.replace(dropPoint, dropPoint, slice);
    if (removesWholeParentContent && state.schema.nodes.paragraph) {
      tr.replaceWith(
        from,
        to,
        state.schema.nodes.paragraph.create({ id: paragraphId() }),
      );
    } else {
      tr.delete(from, to);
    }
  } else {
    if (removesWholeParentContent && state.schema.nodes.paragraph) {
      tr.replaceWith(
        from,
        to,
        state.schema.nodes.paragraph.create({ id: paragraphId() }),
      );
    } else {
      tr.delete(from, to);
    }
    const mapped = tr.mapping.map(dropPoint);
    tr.replace(mapped, mapped, slice);
  }
  const moveMeta: BlockPermissionMoveMeta = {
    kind: "move",
    sourceBlockId: sourceBlockIds[0] ?? null,
    sourceBlockIds,
    sourceParentId,
    targetParentId,
    targetIndex: $drop.index(),
  };
  tr.setMeta(BLOCK_PERMISSION_MOVE_META, moveMeta);
  return tr;
}

/**
 * view.dragging 载荷：PM 的 Dragging 形状（slice/move）加上我们的源范围——
 * PM 原生 drop 的 move 分支是 deleteSelection()（面向"拖选区"语义），对自
 * 挂的块 slice 会删错范围；因此 handleDrop 里由我们按源范围自行执行
 * delete+insert（单事务，ID 随节点对象保留）。
 */
export interface BlockDragPayload {
  slice: Slice;
  move: true;
  from: number;
  to: number;
}

/**
 * 构造拖拽载荷并挂到事件上。返回 null 表示范围不可用（调用方不进入拖拽）。
 * setDragImage 仅在受信任事件里合法：合成事件（自动化/测试）会抛
 * InvalidStateError，捕获后不影响载荷挂载。
 */
export function beginBlockDrag(
  editor: Editor,
  range: DragBlockRange,
  event: DragEvent,
): BlockDragPayload | null {
  const slice = editor.state.doc.slice(range.from, range.to);
  const payload: BlockDragPayload = {
    slice,
    move: true,
    from: range.from,
    to: range.to,
  };
  editor.view.dragging = payload;
  if (event.dataTransfer) {
    event.dataTransfer.effectAllowed = "move";
    // 内容不外泄（不写 text/uri-list 等可被外部消费的数据）。
    event.dataTransfer.setData("application/x-docfabric-blocks", "1");
    try {
      const dom = editor.view.nodeDOM(range.from);
      if (dom instanceof HTMLElement)
        event.dataTransfer.setDragImage(dom, 20, 12);
    } catch {
      // 合成事件（自动化/测试）：setDragImage 非法，载荷已挂载即可。
    }
  }
  return payload;
}

/** 拖拽结束清理（dragEnd/drop 后调用；PM 在成功 drop 后自行清空）。 */
export function endBlockDrag(editor: Editor): void {
  editor.view.dragging = null;
  setBlockDropIndicator(editor.view, null);
}

/** 宿主接管顶层块拖拽重排时收到的结构化落点事件。 */
export interface TopBlockDragDropEvent {
  sourceBlockIds: string[];
  sourceIndex: number;
  targetBlockId: string | null;
  targetIndex: number;
  placement: "before" | "after";
}

export interface TopBlockDropCandidate {
  index: number;
  pos: number;
  nodeSize: number;
  blockId: string | null;
  top: number;
  bottom: number;
}

export interface ResolvedTopBlockDrop {
  targetIndex: number;
  targetPos: number;
  targetNodeSize: number;
  targetBlockId: string | null;
  placement: "before" | "after";
  dropPos: number;
}

export interface BlockDropIndicatorState {
  pos: number;
  nodeSize: number;
  placement: "before" | "after";
}

/** 解析顶层拖拽源区间对应的起止块序号与 blockId 列表（仅在顶层边界有效）。 */
export function resolveSourceTopBlockRange(
  doc: EditorState["doc"],
  from: number,
  to: number,
): {
  sourceStartIndex: number;
  sourceEndIndex: number;
  sourceBlockIds: string[];
} | null {
  if (from < 0 || to <= from || to > doc.content.size) return null;
  try {
    if (doc.resolve(from).depth !== 0) return null;
  } catch {
    return null;
  }
  let sourceStartIndex = -1;
  let sourceEndIndex = -1;
  const sourceBlockIds: string[] = [];
  doc.forEach((child, offset, index) => {
    const end = offset + child.nodeSize;
    if (offset >= from && end <= to) {
      if (sourceStartIndex === -1) sourceStartIndex = index;
      sourceEndIndex = index;
      const id = typeof child.attrs?.id === "string" ? child.attrs.id : "";
      if (id) sourceBlockIds.push(id);
    }
  });
  if (sourceStartIndex === -1 || sourceEndIndex === -1) return null;
  return { sourceStartIndex, sourceEndIndex, sourceBlockIds };
}

/** 收集当前视图中所有可见的顶层块矩形候选项。 */
export function collectVisibleTopBlockCandidates(
  view: EditorView,
): TopBlockDropCandidate[] {
  const candidates: TopBlockDropCandidate[] = [];
  view.state.doc.forEach((node, offset, index) => {
    const dom = view.nodeDOM(offset);
    if (
      !(dom instanceof HTMLElement) ||
      !isDomNodeVisibleInEditor(dom, view.dom)
    ) {
      return;
    }
    const rect = dom.getBoundingClientRect();
    candidates.push({
      index,
      pos: offset,
      nodeSize: node.nodeSize,
      blockId: typeof node.attrs?.id === "string" ? node.attrs.id : null,
      top: rect.top,
      bottom: rect.bottom,
    });
  });
  return candidates;
}

/** 按顶层块垂直中线计算精确落点；若落回源区间导致顺序无变化则返回 null。 */
export function resolveTopBlockDropTarget(
  candidates: readonly TopBlockDropCandidate[],
  clientY: number,
  sourceStartIndex: number,
  sourceEndIndex: number,
): ResolvedTopBlockDrop | null {
  if (candidates.length === 0) return null;
  let chosen: TopBlockDropCandidate = candidates[candidates.length - 1]!;
  let placement: "before" | "after" = "after";
  for (const candidate of candidates) {
    const midY = (candidate.top + candidate.bottom) / 2;
    if (clientY < midY) {
      chosen = candidate;
      placement = "before";
      break;
    }
  }
  const insertSlot = placement === "before" ? chosen.index : chosen.index + 1;
  if (insertSlot >= sourceStartIndex && insertSlot <= sourceEndIndex + 1) {
    return null;
  }
  return {
    targetIndex: chosen.index,
    targetPos: chosen.pos,
    targetNodeSize: chosen.nodeSize,
    targetBlockId: chosen.blockId,
    placement,
    dropPos: placement === "before" ? chosen.pos : chosen.pos + chosen.nodeSize,
  };
}

export interface SiblingDropCandidate {
  pos: number;
  nodeSize: number;
  top: number;
  bottom: number;
}

export interface ResolvedBlockDropTarget {
  targetPos: number;
  targetNodeSize: number;
  placement: "before" | "after";
  dropPos: number;
}

/** 按同级块垂直中线计算精确落点；若落回源区间导致顺序无变化则返回 null。 */
export function resolveSiblingDropCandidate(
  candidates: readonly SiblingDropCandidate[],
  clientY: number,
  sourceFrom: number,
  sourceTo: number,
): ResolvedBlockDropTarget | null {
  if (candidates.length === 0) return null;
  let chosen: SiblingDropCandidate = candidates[candidates.length - 1]!;
  let placement: "before" | "after" = "after";
  for (const candidate of candidates) {
    const midY = (candidate.top + candidate.bottom) / 2;
    if (clientY < midY) {
      chosen = candidate;
      placement = "before";
      break;
    }
  }
  const dropPos =
    placement === "before" ? chosen.pos : chosen.pos + chosen.nodeSize;
  if (dropPos >= sourceFrom && dropPos <= sourceTo) {
    return null;
  }
  return {
    targetPos: chosen.pos,
    targetNodeSize: chosen.nodeSize,
    placement,
    dropPos,
  };
}

/**
 * 解析任意深度原生/嵌套块拖拽落点（dragover 提示线与 drop 执行共用同一套探测与门禁）：
 * - 智能探测 X 坐标（兼容左 gutter 及缩进卡片）；
 * - 经 permissions + restriction + structureConstraint 严格拦截只读或非法位置，
 *   确保“线在哪、松手就落在哪”，且不展示误导提示线。
 */
export function resolveNestedBlockDropTarget(
  view: EditorView,
  dragging: BlockDragPayload,
  clientX: number,
  clientY: number,
  options?: {
    restriction?: EditorBlockRestriction;
    structureConstraint?: KdocStructureConstraint;
  },
): ResolvedBlockDropTarget | null {
  if (!canMoveBlockAt(view.state, dragging.from)) return null;
  const viewRect = view.dom.getBoundingClientRect();
  let probeX = Math.min(
    Math.max(clientX, viewRect.left + 24),
    Math.max(viewRect.left + 24, viewRect.right - 24),
  );
  let adjustedByContainer = false;
  try {
    const $srcFrom = view.state.doc.resolve(
      Math.max(0, Math.min(dragging.from, view.state.doc.content.size)),
    );
    if ($srcFrom.depth > 0) {
      const parentDom = view.nodeDOM($srcFrom.before($srcFrom.depth));
      if (
        parentDom instanceof HTMLElement &&
        isDomNodeVisibleInEditor(parentDom, view.dom)
      ) {
        const r = parentDom.getBoundingClientRect();
        if (clientY >= r.top && clientY <= r.bottom && probeX < r.left + 24) {
          probeX = r.left + Math.min(48, Math.max(16, r.width / 3));
          adjustedByContainer = true;
        }
      }
    }
  } catch {
    // 忽略过期位置
  }
  if (!adjustedByContainer) {
    const topCandidates = collectVisibleTopBlockCandidates(view);
    const hitTop = topCandidates.find(
      (c) => clientY >= c.top && clientY <= c.bottom,
    );
    if (hitTop) {
      const dom = view.nodeDOM(hitTop.pos);
      if (
        dom instanceof HTMLElement &&
        isDomNodeVisibleInEditor(dom, view.dom)
      ) {
        const r = dom.getBoundingClientRect();
        if (probeX < r.left + 24) {
          probeX = r.left + Math.min(48, Math.max(16, r.width / 3));
        }
      }
    }
  }

  const drop = view.posAtCoords({ left: probeX, top: clientY });
  if (!drop) return null;
  const rawDropPoint = pmDropPoint(view.state.doc, drop.pos, dragging.slice);
  if (rawDropPoint === null) return null;

  const $raw = view.state.doc.resolve(
    Math.max(0, Math.min(rawDropPoint, view.state.doc.content.size)),
  );
  const parent = $raw.parent;
  const parentStart = $raw.depth === 0 ? 0 : $raw.start($raw.depth);
  const siblings: SiblingDropCandidate[] = [];
  parent.forEach((child, offset) => {
    const pos = parentStart + offset;
    const dom = view.nodeDOM(pos);
    if (
      !(dom instanceof HTMLElement) ||
      !isDomNodeVisibleInEditor(dom, view.dom)
    ) {
      return;
    }
    const rect = dom.getBoundingClientRect();
    siblings.push({
      pos,
      nodeSize: child.nodeSize,
      top: rect.top,
      bottom: rect.bottom,
    });
  });

  const resolved = resolveSiblingDropCandidate(
    siblings,
    clientY,
    dragging.from,
    dragging.to,
  );
  if (!resolved) return null;
  if (!canInsertAtPos(view.state, resolved.targetPos, resolved.placement)) {
    return null;
  }
  if (
    !canInsertNodesAt(
      view.state,
      resolved.dropPos,
      dragging.slice.content,
      options?.restriction,
      options?.structureConstraint,
      { source: "drop" },
    )
  ) {
    return null;
  }
  return resolved;
}

export const blockDropIndicatorPluginKey =
  getSharedPluginKey<BlockDropIndicatorState | null>("kdocBlockDropIndicator");

/** 更新顶层拖拽落点 2px 指示线装饰；状态未变时不触发多余事务。 */
export function setBlockDropIndicator(
  view: EditorView | null | undefined,
  next: BlockDropIndicatorState | null,
): void {
  if (!view || view.isDestroyed) return;
  const current = blockDropIndicatorPluginKey.getState(view.state) ?? null;
  if (
    current === next ||
    (current &&
      next &&
      current.pos === next.pos &&
      current.nodeSize === next.nodeSize &&
      current.placement === next.placement)
  ) {
    return;
  }
  view.dispatch(view.state.tr.setMeta(blockDropIndicatorPluginKey, next));
}

export function createBlockDropIndicatorPlugin(): Plugin<BlockDropIndicatorState | null> {
  return new Plugin<BlockDropIndicatorState | null>({
    key: blockDropIndicatorPluginKey,
    state: {
      init: () => null,
      apply(tr, prev) {
        const meta = tr.getMeta(blockDropIndicatorPluginKey) as
          BlockDropIndicatorState | null | undefined;
        if (meta !== undefined) return meta;
        if (tr.docChanged) return null;
        return prev;
      },
    },
    props: {
      decorations(state) {
        const indicator = blockDropIndicatorPluginKey.getState(state);
        if (!indicator) return DecorationSet.empty;
        const end = indicator.pos + indicator.nodeSize;
        if (indicator.pos < 0 || end > state.doc.content.size) {
          return DecorationSet.empty;
        }
        return DecorationSet.create(state.doc, [
          Decoration.node(indicator.pos, end, {
            class:
              indicator.placement === "before"
                ? "kdoc-drop-target-before"
                : "kdoc-drop-target-after",
          }),
        ]);
      },
    },
  });
}
