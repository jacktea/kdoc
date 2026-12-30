// 编辑器内 AI 多块行内审阅模式（Suggestion / Track Changes）。
// 复用 `@jacktea/kdoc-diff/core`（两方 / 三方语义对比）与 `aiAuthoring.ts`
// 预览解析与渲染能力：未采纳前仅驻留 ProseMirror 插件视图层装饰，
// 保证 `getKdoc()` 与原始文档逐字节一致且零撤销栈污染。

import type { Editor, JSONContent } from "@tiptap/core";
import {
  areDiffNodesCanonicallyEqual,
  buildKdocDocumentDiff,
  buildKdocThreeWayDiff,
  inlineTextDiff,
  kdocBlockText,
  type InlineDiffSpan,
  type KdocBlockDiff,
  type KdocThreeWayBlockDiff,
} from "@jacktea/kdoc-diff/core";
import { kdocToTiptap, tiptapToKdoc } from "@jacktea/kdoc-tiptap";
import type { BlockPermissionConfig } from "@jacktea/kdoc-tiptap/permissions";
import { closeHistory } from "@tiptap/pm/history";
import type { Node as ProseMirrorNode, Schema } from "@tiptap/pm/model";
import { Plugin, type EditorState } from "@tiptap/pm/state";
import { getSharedPluginKey } from "./pluginKeyRegistry.ts";
import { Decoration, DecorationSet, type EditorView } from "@tiptap/pm/view";
import {
  parseKdocPreviewToNodes,
  renderKdocPreviewHtml,
} from "./aiAuthoring.ts";
import {
  BLOCK_PERMISSION_MOVE_META,
  canDeleteBlockAt,
  canEditBlockAt,
  canInsertAtPos,
  canMoveBlockAt,
  getBlockPermissionVersion,
  resolveBlockPermissionAt,
  type BlockPermissionMoveMeta,
} from "./blockPermission.ts";
import { newBlockId, toKdocInput } from "./extensions.ts";
import { shortId } from "./shortId.ts";

export type AiSuggestionKind = "modified" | "added" | "removed" | "moved";
export type AiSuggestionStatus = "pending" | "accepted" | "rejected";

export interface AiSuggestionItem {
  id: string;
  anchorId: string;
  kind: AiSuggestionKind;
  status: AiSuggestionStatus;
  targetBlockId: string | null;
  targetPos: number | null;
  targetIndex: number | null;
  insertAfterBlockId: string | null;
  insertAfterPos: number | null;
  moveToIndex: number | null;
  moveAfterBlockId: string | null;
  moved?: boolean;
  originalBlock: JSONContent | null;
  candidateBlock: JSONContent | null;
  candidateKdocBlock: Record<string, unknown> | null;
  baseBlock: JSONContent | null;
  hasConflict: boolean;
  inlineDiff: InlineDiffSpan[] | null;
  permissionBlocked: boolean;
  permissionReason: string | null;
}

export interface AiSuggestionReviewStats {
  total: number;
  pending: number;
  accepted: number;
  rejected: number;
  blocked: number;
  conflicts: number;
  modified: number;
  added: number;
  removed: number;
  moved: number;
}

export interface AiSuggestionReviewSession {
  id: string;
  mode: "two-way" | "three-way";
  items: AiSuggestionItem[];
  activeItemId: string | null;
  hasConflicts: boolean;
  conflictCount: number;
  stats: AiSuggestionReviewStats;
  sourceLabel?: string;
  candidateKdoc: Record<string, unknown>;
  baseKdoc?: Record<string, unknown> | null;
  createdAt: number;
}

export interface AiSuggestionReviewOptions {
  baseDoc?: unknown;
  sourceLabel?: string;
  sessionId?: string;
  locale?: string;
  enableSimilarityMatch?: boolean;
  similarityThreshold?: number;
  similarityWindow?: number;
  blockPermissions?: BlockPermissionConfig;
}

export interface AiSuggestionApplyResult {
  ok: boolean;
  appliedCount: number;
  skippedBlockedIds: string[];
  reason?: string;
}

export interface AiSuggestionReviewPluginOptions {
  onChange?: (session: AiSuggestionReviewSession | null) => void;
  onAcceptItem?: (itemId: string) => void;
  onRejectItem?: (itemId: string) => void;
  locale?: string;
}

interface ActionHandlers {
  onAccept?: (itemId: string) => void;
  onReject?: (itemId: string) => void;
}

const viewActionHandlers = new WeakMap<EditorView, ActionHandlers>();

export function registerAiSuggestionActionHandlers(
  editor: Editor | null | undefined,
  handlers: ActionHandlers,
): () => void {
  if (!editor || editor.isDestroyed || !editor.view) return () => {};
  viewActionHandlers.set(editor.view, handlers);
  const view = editor.view;
  return () => {
    if (viewActionHandlers.get(view) === handlers) {
      viewActionHandlers.delete(view);
    }
  };
}

export const aiSuggestionReviewKey =
  getSharedPluginKey<AiSuggestionReviewSession | null>("aiSuggestionReview");

function computeStats(
  items: readonly AiSuggestionItem[],
): AiSuggestionReviewStats {
  const stats: AiSuggestionReviewStats = {
    total: items.length,
    pending: 0,
    accepted: 0,
    rejected: 0,
    blocked: 0,
    conflicts: 0,
    modified: 0,
    added: 0,
    removed: 0,
    moved: 0,
  };
  for (const item of items) {
    stats[item.status] += 1;
    stats[item.kind] += 1;
    if (item.permissionBlocked && item.status === "pending") {
      stats.blocked += 1;
    }
    if (item.hasConflict) {
      stats.conflicts += 1;
    }
  }
  return stats;
}

function topLevelBlockOffsets(state: EditorState): Array<{
  index: number;
  pos: number;
  end: number;
  id: string | null;
  json: JSONContent;
}> {
  const out: Array<{
    index: number;
    pos: number;
    end: number;
    id: string | null;
    json: JSONContent;
  }> = [];
  let pos = 0;
  for (let i = 0; i < state.doc.childCount; i += 1) {
    const child = state.doc.child(i);
    const id = typeof child.attrs?.id === "string" ? child.attrs.id : null;
    out.push({
      index: i,
      pos,
      end: pos + child.nodeSize,
      id,
      json: child.toJSON() as JSONContent,
    });
    pos += child.nodeSize;
  }
  return out;
}

function extractCandidateRawContent(
  candidateKdoc: unknown,
): Array<Record<string, unknown>> {
  if (
    typeof candidateKdoc === "object" &&
    candidateKdoc !== null &&
    Array.isArray((candidateKdoc as { content?: unknown }).content)
  ) {
    return (candidateKdoc as { content: Array<Record<string, unknown>> })
      .content;
  }
  return [];
}

function computeInsertAfter(
  rightIndex: number | null,
  diffBlocks: readonly KdocBlockDiff[],
  leftOffsets: ReturnType<typeof topLevelBlockOffsets>,
): { insertAfterBlockId: string | null; insertAfterPos: number | null } {
  if (rightIndex === null) {
    return { insertAfterBlockId: null, insertAfterPos: null };
  }
  let bestLeftIdx = -1;
  for (const blk of diffBlocks) {
    if (
      blk.rightIndex !== null &&
      blk.rightIndex < rightIndex &&
      blk.leftIndex !== null &&
      blk.leftIndex > bestLeftIdx
    ) {
      bestLeftIdx = blk.leftIndex;
    }
  }
  if (bestLeftIdx >= 0 && bestLeftIdx < leftOffsets.length) {
    const anchor = leftOffsets[bestLeftIdx];
    return { insertAfterBlockId: anchor.id, insertAfterPos: anchor.end };
  }
  return { insertAfterBlockId: null, insertAfterPos: 0 };
}

function computeInsertAfterFromThreeWay(
  incomingIndex: number | null,
  blocks: readonly KdocThreeWayBlockDiff[],
  leftOffsets: ReturnType<typeof topLevelBlockOffsets>,
): { insertAfterBlockId: string | null; insertAfterPos: number | null } {
  if (incomingIndex === null) {
    return { insertAfterBlockId: null, insertAfterPos: null };
  }
  let bestCurIdx = -1;
  for (const blk of blocks) {
    if (
      blk.incomingIndex !== null &&
      blk.incomingIndex < incomingIndex &&
      blk.currentIndex !== null &&
      blk.currentIndex > bestCurIdx
    ) {
      bestCurIdx = blk.currentIndex;
    }
  }
  if (bestCurIdx >= 0 && bestCurIdx < leftOffsets.length) {
    const anchor = leftOffsets[bestCurIdx];
    return { insertAfterBlockId: anchor.id, insertAfterPos: anchor.end };
  }
  return { insertAfterBlockId: null, insertAfterPos: 0 };
}

const KDOC_ID = /^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/;

function collectUsedBlockIds(
  doc: ProseMirrorNode,
  excludeFrom: number,
  excludeTo: number,
): Set<string> {
  const used = new Set<string>();
  doc.descendants((node, pos) => {
    if (pos >= excludeFrom && pos < excludeTo) return false;
    const id = node.attrs?.id;
    if (typeof id === "string" && KDOC_ID.test(id)) {
      used.add(id);
    }
    return true;
  });
  return used;
}

function findTopLevelBlockById(
  doc: ProseMirrorNode,
  blockId: string | null,
): { node: ProseMirrorNode; pos: number; end: number; index: number } | null {
  if (!blockId) return null;
  let pos = 0;
  for (let i = 0; i < doc.childCount; i += 1) {
    const child = doc.child(i);
    if (child.attrs?.id === blockId) {
      return { node: child, pos, end: pos + child.nodeSize, index: i };
    }
    pos += child.nodeSize;
  }
  return null;
}

function resolveItemTarget(
  doc: ProseMirrorNode,
  item: AiSuggestionItem,
): { node: ProseMirrorNode; pos: number; end: number; index: number } | null {
  if (item.targetBlockId) {
    return findTopLevelBlockById(doc, item.targetBlockId);
  }
  if (item.targetPos !== null && item.targetPos >= 0) {
    const node = doc.nodeAt(item.targetPos);
    if (node && node.isBlock) {
      let pos = 0;
      for (let i = 0; i < doc.childCount; i += 1) {
        if (pos === item.targetPos) {
          return {
            node,
            pos,
            end: pos + node.nodeSize,
            index: i,
          };
        }
        pos += doc.child(i).nodeSize;
      }
    }
  }
  return null;
}

function resolveInsertPos(
  doc: ProseMirrorNode,
  item: AiSuggestionItem,
): number {
  if (item.insertAfterBlockId) {
    const anchor = findTopLevelBlockById(doc, item.insertAfterBlockId);
    if (anchor) return anchor.end;
  } else if (item.insertAfterBlockId === null && item.insertAfterPos === 0) {
    return 0;
  }
  if (item.insertAfterPos !== null) {
    return Math.max(0, Math.min(item.insertAfterPos, doc.content.size));
  }
  return doc.content.size;
}

function resolveMoveDest(
  doc: ProseMirrorNode,
  item: AiSuggestionItem,
  sourceIndex: number,
): { destPos: number; targetIndex: number } {
  if (item.moveAfterBlockId === null && item.moveToIndex === 0) {
    return { destPos: 0, targetIndex: 0 };
  }
  if (item.moveAfterBlockId) {
    const after = findTopLevelBlockById(doc, item.moveAfterBlockId);
    if (after) {
      const targetIndex =
        after.index < sourceIndex ? after.index + 1 : after.index;
      return { destPos: after.end, targetIndex };
    }
  }
  const clampedIdx = Math.max(
    0,
    Math.min(item.moveToIndex ?? doc.childCount - 1, doc.childCount - 1),
  );
  let pos = 0;
  for (let i = 0; i < doc.childCount; i += 1) {
    const child = doc.child(i);
    if (i === clampedIdx) {
      return {
        destPos: clampedIdx > sourceIndex ? pos + child.nodeSize : pos,
        targetIndex: clampedIdx,
      };
    }
    pos += child.nodeSize;
  }
  return {
    destPos: doc.content.size,
    targetIndex: Math.max(0, doc.childCount - 1),
  };
}

function parseCandidateNodes(
  schema: Schema,
  item: AiSuggestionItem,
  usedIds: Set<string>,
  preserveSourceId: { id: string; sourceType: string | null } | null,
): ProseMirrorNode[] | null {
  let kdocBlock = item.candidateKdocBlock;
  if (!kdocBlock && item.candidateBlock) {
    const converted = tiptapToKdoc(
      toKdocInput({ type: "doc", content: [item.candidateBlock] }),
    );
    if (converted.ok && Array.isArray(converted.value.content)) {
      kdocBlock = converted.value.content[0] as unknown as Record<
        string,
        unknown
      >;
    }
  }
  if (!kdocBlock) return null;
  return parseKdocPreviewToNodes(
    schema,
    {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [kdocBlock],
    },
    usedIds,
    preserveSourceId,
  );
}

function nextActiveItemId(
  items: readonly AiSuggestionItem[],
  currentActiveId: string | null,
): string | null {
  if (
    currentActiveId &&
    items.some(
      (item) => item.id === currentActiveId && item.status === "pending",
    )
  ) {
    return currentActiveId;
  }
  return items.find((item) => item.status === "pending")?.id ?? null;
}

function updateSessionItems(
  session: AiSuggestionReviewSession,
  items: AiSuggestionItem[],
): AiSuggestionReviewSession {
  const stats = computeStats(items);
  return {
    ...session,
    items,
    stats,
    hasConflicts: stats.conflicts > 0,
    conflictCount: stats.conflicts,
    activeItemId: nextActiveItemId(items, session.activeItemId),
  };
}

function remapSessionPositions(
  session: AiSuggestionReviewSession,
  tr: {
    mapping: { map: (pos: number, assoc?: number) => number };
    doc: ProseMirrorNode;
  },
): AiSuggestionReviewSession {
  const nextItems = session.items.map((item) => {
    const byId = item.targetBlockId
      ? findTopLevelBlockById(tr.doc, item.targetBlockId)
      : null;
    const targetPos = byId
      ? byId.pos
      : item.targetPos !== null
        ? Math.max(
            0,
            Math.min(tr.mapping.map(item.targetPos, 1), tr.doc.content.size),
          )
        : null;
    const targetIndex = byId ? byId.index : item.targetIndex;
    const afterById = item.insertAfterBlockId
      ? findTopLevelBlockById(tr.doc, item.insertAfterBlockId)
      : null;
    const insertAfterPos = afterById
      ? afterById.end
      : item.insertAfterPos !== null
        ? Math.max(
            0,
            Math.min(
              tr.mapping.map(item.insertAfterPos, 1),
              tr.doc.content.size,
            ),
          )
        : null;
    return {
      ...item,
      targetPos,
      targetIndex,
      insertAfterPos,
    };
  });
  return {
    ...session,
    items: nextItems,
  };
}

function evaluateItemPermission(
  state: EditorState,
  item: AiSuggestionItem,
): { blocked: boolean; reason: string | null } {
  const { doc } = state;
  if (item.kind === "modified") {
    const target = resolveItemTarget(doc, item);
    if (target) {
      const perm = resolveBlockPermissionAt(state, target.pos);
      if (!canEditBlockAt(state, target.pos) || !perm.edit) {
        return {
          blocked: true,
          reason: `块 '${item.targetBlockId ?? "目标块"}' 为只读，禁止修改`,
        };
      }
      if (item.moved && (!canMoveBlockAt(state, target.pos) || !perm.move)) {
        return {
          blocked: true,
          reason: `块 '${item.targetBlockId ?? "目标块"}' 禁止移动`,
        };
      }
    }
    return { blocked: false, reason: null };
  }
  if (item.kind === "removed") {
    const target = resolveItemTarget(doc, item);
    if (target && !canDeleteBlockAt(state, target.pos)) {
      return {
        blocked: true,
        reason: `块 '${item.targetBlockId ?? "目标块"}' 禁止删除`,
      };
    }
    return { blocked: false, reason: null };
  }
  if (item.kind === "moved") {
    const target = resolveItemTarget(doc, item);
    if (target && !canMoveBlockAt(state, target.pos)) {
      return {
        blocked: true,
        reason: `块 '${item.targetBlockId ?? "目标块"}' 禁止移动`,
      };
    }
    return { blocked: false, reason: null };
  }
  // item.kind === "added"
  if (item.insertAfterBlockId) {
    const anchor = findTopLevelBlockById(doc, item.insertAfterBlockId);
    if (anchor && !canInsertAtPos(state, anchor.pos, "after")) {
      return {
        blocked: true,
        reason: `禁止在块 '${item.insertAfterBlockId}' 之后插入新块`,
      };
    }
    return { blocked: false, reason: null };
  }
  if (item.insertAfterPos === 0 && doc.childCount > 0) {
    if (!canInsertAtPos(state, 0, "before")) {
      return {
        blocked: true,
        reason: "禁止在文档开头插入新块",
      };
    }
    return { blocked: false, reason: null };
  }
  const insertPos = resolveInsertPos(doc, item);
  if (!canInsertAtPos(state, insertPos, "after")) {
    return {
      blocked: true,
      reason: "目标位置禁止插入新块",
    };
  }
  return { blocked: false, reason: null };
}

function applyLivePermissions(
  state: EditorState,
  items: AiSuggestionItem[],
  preserveExistingLocks = true,
): AiSuggestionItem[] {
  return items.map((item) => {
    if (item.status !== "pending") return item;
    const live = evaluateItemPermission(state, item);
    if (live.blocked) {
      return {
        ...item,
        permissionBlocked: true,
        permissionReason: live.reason,
      };
    }
    if (
      preserveExistingLocks &&
      item.permissionBlocked &&
      item.permissionReason
    ) {
      return item;
    }
    return {
      ...item,
      permissionBlocked: false,
      permissionReason: null,
    };
  });
}

function blockIdOf(node: JSONContent | undefined | null): string | null {
  if (!node || typeof node !== "object") return null;
  if (typeof node.attrs?.id === "string" && node.attrs.id) {
    return node.attrs.id;
  }
  if (typeof (node as { id?: unknown }).id === "string") {
    return (node as { id: string }).id;
  }
  return null;
}

/**
 * 基于当前编辑器文档与候选 KDoc V1 文档构建纯数据审阅会话（不修改编辑器 state）。
 */
export function buildAiSuggestionReviewSession(
  state: EditorState,
  candidateKdoc: unknown,
  options: AiSuggestionReviewOptions = {},
): AiSuggestionReviewSession | null {
  const parsedCandidate = kdocToTiptap(candidateKdoc);
  if (!parsedCandidate.ok || !Array.isArray(parsedCandidate.value.content)) {
    return null;
  }
  const currentKdocRes = tiptapToKdoc(
    toKdocInput(state.doc.toJSON() as JSONContent),
  );
  if (!currentKdocRes.ok) {
    return null;
  }

  const candidateBlocks = parsedCandidate.value.content as JSONContent[];
  const candidateRawContent = extractCandidateRawContent(candidateKdoc);
  const leftOffsets = topLevelBlockOffsets(state);
  const currentBlocks = leftOffsets.map((entry) => entry.json);

  const hasBaseDoc = options.baseDoc !== undefined && options.baseDoc !== null;
  const items: AiSuggestionItem[] = [];
  let mode: "two-way" | "three-way" = "two-way";
  let baseKdoc: Record<string, unknown> | null = null;

  if (hasBaseDoc) {
    const parsedBase = kdocToTiptap(options.baseDoc);
    if (!parsedBase.ok || !Array.isArray(parsedBase.value.content)) {
      return null;
    }
    mode = "three-way";
    baseKdoc = options.baseDoc as Record<string, unknown>;
    const baseBlocks = parsedBase.value.content as JSONContent[];
    const threeWay = buildKdocThreeWayDiff(
      baseBlocks,
      currentBlocks,
      candidateBlocks,
      {
        enableSimilarityMatch: options.enableSimilarityMatch ?? true,
        ...(options.similarityThreshold !== undefined
          ? { similarityThreshold: options.similarityThreshold }
          : {}),
        ...(options.similarityWindow !== undefined
          ? { similarityWindow: options.similarityWindow }
          : {}),
        collapseUnchanged: false,
        ...(options.blockPermissions
          ? { blockPermissions: options.blockPermissions }
          : {}),
      },
    );

    for (const blk of threeWay.blocks) {
      if (blk.status === "unchanged" || blk.status === "converged") continue;
      if (blk.origin === "current") continue;

      let kind: AiSuggestionKind;
      let moved = false;
      const hasConflict = blk.status === "conflict";

      if (hasConflict) {
        if (blk.current && blk.incoming) {
          kind = "modified";
          moved = blk.moved;
        } else if (blk.current && !blk.incoming) {
          kind = "removed";
        } else {
          kind = "added";
        }
      } else if (blk.status === "added") {
        kind = "added";
      } else if (blk.status === "removed") {
        kind = "removed";
      } else if (
        blk.moved &&
        areDiffNodesCanonicallyEqual(blk.current, blk.incoming)
      ) {
        kind = "moved";
        moved = true;
      } else {
        kind = "modified";
        moved = blk.moved;
      }

      const leftEntry =
        blk.currentIndex !== null
          ? (leftOffsets[blk.currentIndex] ?? null)
          : null;
      const rawCandidate =
        blk.incomingIndex !== null
          ? (candidateRawContent[blk.incomingIndex] ?? null)
          : null;
      const originalBlock = leftEntry?.json ?? blk.current ?? null;
      const candidateBlock = blk.incoming ?? null;

      const { insertAfterBlockId, insertAfterPos } =
        kind === "added"
          ? computeInsertAfterFromThreeWay(
              blk.incomingIndex,
              threeWay.blocks,
              leftOffsets,
            )
          : { insertAfterBlockId: null, insertAfterPos: null };

      const moveAfterBlockId =
        moved && blk.incomingIndex !== null && blk.incomingIndex > 0
          ? blockIdOf(candidateBlocks[blk.incomingIndex - 1])
          : null;

      const inlineDiff =
        kind === "modified" && originalBlock && candidateBlock
          ? inlineTextDiff(
              kdocBlockText(originalBlock),
              kdocBlockText(candidateBlock),
            )
          : null;

      items.push({
        id: `sug-${blk.anchorId}`,
        anchorId: blk.anchorId,
        kind,
        status: "pending",
        targetBlockId: leftEntry?.id ?? blk.blockId,
        targetPos: leftEntry?.pos ?? null,
        targetIndex: leftEntry?.index ?? null,
        insertAfterBlockId,
        insertAfterPos,
        moveToIndex: moved ? (blk.incomingIndex ?? null) : null,
        moveAfterBlockId,
        ...(moved ? { moved: true } : {}),
        originalBlock,
        candidateBlock,
        candidateKdocBlock: rawCandidate,
        baseBlock: blk.base ?? null,
        hasConflict,
        inlineDiff,
        permissionBlocked: blk.readonlyLocked,
        permissionReason: blk.readonlyViolation?.message ?? null,
      });
    }
  } else {
    const diff = buildKdocDocumentDiff(currentBlocks, candidateBlocks, {
      enableSimilarityMatch: options.enableSimilarityMatch ?? true,
      ...(options.similarityThreshold !== undefined
        ? { similarityThreshold: options.similarityThreshold }
        : {}),
      ...(options.similarityWindow !== undefined
        ? { similarityWindow: options.similarityWindow }
        : {}),
      collapseUnchanged: false,
    });

    for (const blk of diff.blocks) {
      if (blk.status === "unchanged") continue;
      let kind: AiSuggestionKind;
      let moved = false;
      if (blk.status === "added") {
        kind = "added";
      } else if (blk.status === "removed") {
        kind = "removed";
      } else if (blk.status === "moved") {
        kind = "moved";
        moved = true;
      } else if (blk.status === "moved_and_modified") {
        kind = "modified";
        moved = true;
      } else {
        kind = "modified";
      }

      const leftEntry =
        blk.leftIndex !== null ? (leftOffsets[blk.leftIndex] ?? null) : null;
      const rawCandidate =
        blk.rightIndex !== null
          ? (candidateRawContent[blk.rightIndex] ?? null)
          : null;
      const originalBlock = leftEntry?.json ?? blk.left ?? null;
      const candidateBlock = blk.right ?? null;

      const { insertAfterBlockId, insertAfterPos } =
        kind === "added"
          ? computeInsertAfter(blk.rightIndex, diff.blocks, leftOffsets)
          : { insertAfterBlockId: null, insertAfterPos: null };

      const moveAfterBlockId =
        moved && blk.rightIndex !== null && blk.rightIndex > 0
          ? blockIdOf(candidateBlocks[blk.rightIndex - 1])
          : null;

      const inlineDiff =
        kind === "modified" && originalBlock && candidateBlock
          ? inlineTextDiff(
              kdocBlockText(originalBlock),
              kdocBlockText(candidateBlock),
            )
          : null;

      items.push({
        id: `sug-${blk.anchorId}`,
        anchorId: blk.anchorId,
        kind,
        status: "pending",
        targetBlockId: leftEntry?.id ?? blk.blockId,
        targetPos: leftEntry?.pos ?? null,
        targetIndex: leftEntry?.index ?? null,
        insertAfterBlockId,
        insertAfterPos,
        moveToIndex: moved ? (blk.rightIndex ?? null) : null,
        moveAfterBlockId,
        ...(moved ? { moved: true } : {}),
        originalBlock,
        candidateBlock,
        candidateKdocBlock: rawCandidate,
        baseBlock: null,
        hasConflict: false,
        inlineDiff,
        permissionBlocked: false,
        permissionReason: null,
      });
    }
  }

  const permittedItems = applyLivePermissions(state, items, true);
  const stats = computeStats(permittedItems);
  return {
    id: options.sessionId ?? `ai_rev_${shortId()}`,
    mode,
    items: permittedItems,
    activeItemId: permittedItems[0]?.id ?? null,
    hasConflicts: stats.conflicts > 0,
    conflictCount: stats.conflicts,
    stats,
    ...(options.sourceLabel ? { sourceLabel: options.sourceLabel } : {}),
    candidateKdoc: candidateKdoc as Record<string, unknown>,
    baseKdoc,
    createdAt: Date.now(),
  };
}

/**
 * 纯视图层 AI 多块行内审阅插件：不改写文档正文，不进入撤销历史。
 */
export const aiSuggestionReviewPlugin = (
  options?: AiSuggestionReviewPluginOptions,
) =>
  new Plugin<AiSuggestionReviewSession | null>({
    key: aiSuggestionReviewKey,
    state: {
      init: () => null,
      apply(tr, value, oldState, newState): AiSuggestionReviewSession | null {
        const meta = tr.getMeta(aiSuggestionReviewKey) as
          AiSuggestionReviewSession | null | undefined;
        if (meta !== undefined) {
          return meta;
        }
        if (!value) return value;
        const permChanged =
          getBlockPermissionVersion(oldState) !==
          getBlockPermissionVersion(newState);
        if (!tr.docChanged && !permChanged) {
          return value;
        }
        const remapped = tr.docChanged
          ? remapSessionPositions(value, tr)
          : value;
        if (!permChanged) return remapped;
        const refreshed = applyLivePermissions(newState, remapped.items, false);
        return updateSessionItems(remapped, refreshed);
      },
    },
    props: {
      decorations(state) {
        return aiSuggestionReviewDecorations(state, options);
      },
    },
    view() {
      return {
        update(view, prevState) {
          if (!options?.onChange) return;
          const prev = aiSuggestionReviewKey.getState(prevState) ?? null;
          const next = aiSuggestionReviewKey.getState(view.state) ?? null;
          if (prev !== next) {
            options.onChange(next);
          }
        },
      };
    },
  });

function buildCandidateHtml(
  item: AiSuggestionItem,
  locale?: string,
): string | null {
  let kdocBlock = item.candidateKdocBlock;
  if (!kdocBlock && item.candidateBlock) {
    const converted = tiptapToKdoc(
      toKdocInput({ type: "doc", content: [item.candidateBlock] }),
    );
    if (converted.ok && Array.isArray(converted.value.content)) {
      kdocBlock = converted.value.content[0] as unknown as Record<
        string,
        unknown
      >;
    }
  }
  if (!kdocBlock) return null;
  return renderKdocPreviewHtml(
    {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [kdocBlock],
    },
    locale ? { locale } : undefined,
  );
}

function acceptLabelOf(kind: AiSuggestionKind): string {
  switch (kind) {
    case "added":
      return "采纳新增";
    case "removed":
      return "采纳删除";
    case "moved":
      return "采纳移动";
    default:
      return "采纳";
  }
}

function kindBadgeLabel(item: AiSuggestionItem): string {
  if (item.hasConflict) return "三方冲突";
  switch (item.kind) {
    case "added":
      return "AI 新增";
    case "removed":
      return "AI 删除";
    case "moved":
      return "AI 移动";
    default:
      return item.moved ? "AI 修改并移动" : "AI 修改";
  }
}

function createSuggestionWidgetElement(
  item: AiSuggestionItem,
  isActive: boolean,
  view: EditorView | null | undefined,
  options?: AiSuggestionReviewPluginOptions,
): HTMLElement {
  const docRef =
    view?.dom?.ownerDocument ??
    (typeof document !== "undefined" ? document : null);
  if (!docRef) {
    throw new Error("Document is not available to render suggestion widget");
  }
  const root = docRef.createElement("div");
  const classes = [
    "kdoc-ai-suggestion-widget",
    `kdoc-ai-suggestion-${item.kind}`,
  ];
  if (isActive) classes.push("kdoc-ai-suggestion-active");
  if (item.permissionBlocked) classes.push("kdoc-ai-suggestion-blocked");
  if (item.hasConflict) classes.push("kdoc-ai-suggestion-conflict");
  root.className = classes.join(" ");
  root.setAttribute("contenteditable", "false");
  root.setAttribute("data-suggestion-id", item.id);
  root.setAttribute("data-suggestion-kind", item.kind);
  root.setAttribute("data-testid", `kdoc-ai-suggestion-${item.kind}`);
  if (isActive) root.setAttribute("data-suggestion-active", "true");
  if (item.permissionBlocked) {
    root.setAttribute("data-suggestion-blocked", "true");
  }
  if (item.hasConflict) {
    root.setAttribute("data-suggestion-conflict", "true");
  }

  const head = docRef.createElement("div");
  head.className = "kdoc-ai-suggestion-head";

  const badge = docRef.createElement("span");
  badge.className = "kdoc-ai-suggestion-badge";
  badge.textContent = kindBadgeLabel(item);
  head.appendChild(badge);

  if (item.kind === "moved" || item.moved) {
    const moveInfo = docRef.createElement("span");
    moveInfo.className = "kdoc-ai-suggestion-move-meta";
    const fromIdx = item.targetIndex !== null ? item.targetIndex + 1 : "?";
    const toIdx = item.moveToIndex !== null ? item.moveToIndex + 1 : "?";
    moveInfo.textContent = `位置 #${fromIdx} → #${toIdx}`;
    head.appendChild(moveInfo);
  }

  if (item.permissionBlocked) {
    const lockBadge = docRef.createElement("span");
    lockBadge.className = "kdoc-ai-suggestion-lock";
    lockBadge.textContent = item.permissionReason || "只读块，已锁定";
    head.appendChild(lockBadge);
  }

  const actions = docRef.createElement("div");
  actions.className = "kdoc-ai-suggestion-actions";

  const acceptBtn = docRef.createElement("button");
  acceptBtn.type = "button";
  acceptBtn.className = "kdoc-ai-suggestion-btn kdoc-ai-suggestion-btn-accept";
  acceptBtn.setAttribute("data-suggestion-id", item.id);
  acceptBtn.setAttribute("data-suggestion-action", "accept");
  acceptBtn.textContent = acceptLabelOf(item.kind);
  if (item.permissionBlocked) {
    acceptBtn.disabled = true;
    acceptBtn.title = item.permissionReason || "权限受限，无法采纳";
  }

  const rejectBtn = docRef.createElement("button");
  rejectBtn.type = "button";
  rejectBtn.className = "kdoc-ai-suggestion-btn kdoc-ai-suggestion-btn-reject";
  rejectBtn.setAttribute("data-suggestion-id", item.id);
  rejectBtn.setAttribute("data-suggestion-action", "reject");
  rejectBtn.textContent = "拒绝";

  const bindBtn = (btn: HTMLButtonElement, action: "accept" | "reject") => {
    btn.addEventListener("mousedown", (e) => {
      e.preventDefault();
      e.stopPropagation();
    });
    btn.addEventListener("click", (e) => {
      e.preventDefault();
      e.stopPropagation();
      if (btn.disabled) return;
      const registered = view ? viewActionHandlers.get(view) : undefined;
      if (action === "accept") {
        if (registered?.onAccept) registered.onAccept(item.id);
        else options?.onAcceptItem?.(item.id);
      } else {
        if (registered?.onReject) registered.onReject(item.id);
        else options?.onRejectItem?.(item.id);
      }
    });
  };
  bindBtn(acceptBtn, "accept");
  bindBtn(rejectBtn, "reject");

  actions.appendChild(acceptBtn);
  actions.appendChild(rejectBtn);
  head.appendChild(actions);
  root.appendChild(head);

  if (item.hasConflict && item.baseBlock) {
    const baseText = kdocBlockText(item.baseBlock).trim();
    if (baseText) {
      const baseBox = docRef.createElement("div");
      baseBox.className = "kdoc-ai-suggestion-base";
      baseBox.setAttribute("data-testid", "kdoc-ai-suggestion-base");
      const baseLabel = docRef.createElement("span");
      baseLabel.className = "kdoc-ai-suggestion-base-label";
      baseLabel.textContent = "共同基线（Base）";
      const baseBody = docRef.createElement("div");
      baseBody.className = "kdoc-ai-suggestion-base-text";
      baseBody.textContent = baseText;
      baseBox.appendChild(baseLabel);
      baseBox.appendChild(baseBody);
      root.appendChild(baseBox);
    }
  }

  if (
    item.kind === "modified" &&
    item.inlineDiff &&
    item.inlineDiff.length > 0
  ) {
    const diffBox = docRef.createElement("div");
    diffBox.className = "kdoc-ai-suggestion-inline-diff";
    for (const span of item.inlineDiff) {
      if (span.kind === "removed") {
        const del = docRef.createElement("del");
        del.className = "kdoc-ai-diff-del";
        del.textContent = span.text;
        diffBox.appendChild(del);
      } else if (span.kind === "added") {
        const ins = docRef.createElement("ins");
        ins.className = "kdoc-ai-diff-add";
        ins.textContent = span.text;
        diffBox.appendChild(ins);
      } else {
        diffBox.appendChild(docRef.createTextNode(span.text));
      }
    }
    root.appendChild(diffBox);
  }

  if (item.kind === "modified" || item.kind === "added") {
    const html = buildCandidateHtml(item, options?.locale);
    if (html) {
      const preview = docRef.createElement("div");
      preview.className = "kdoc-body kdoc-ai-suggestion-preview";
      preview.innerHTML = html;
      root.appendChild(preview);
    }
  }

  return root;
}

export function aiSuggestionReviewDecorations(
  state: EditorState,
  options?: AiSuggestionReviewPluginOptions,
): DecorationSet {
  const session = aiSuggestionReviewKey.getState(state);
  if (!session) return DecorationSet.empty;

  const decos: Decoration[] = [];
  const docSize = state.doc.content.size;

  for (const item of session.items) {
    if (item.status !== "pending") continue;
    const isActive = session.activeItemId === item.id;
    const stateClasses = [
      isActive ? "kdoc-ai-suggestion-active" : "",
      item.permissionBlocked ? "kdoc-ai-suggestion-blocked" : "",
      item.hasConflict ? "kdoc-ai-suggestion-conflict" : "",
    ]
      .filter(Boolean)
      .join(" ");

    if (item.kind === "added") {
      const pos = Math.max(
        0,
        Math.min(resolveInsertPos(state.doc, item), docSize),
      );
      decos.push(
        Decoration.widget(
          pos,
          (view) =>
            createSuggestionWidgetElement(item, isActive, view, options),
          {
            side: pos === 0 ? -1 : 1,
            key: `ai-sug-${session.id}-${item.id}-${isActive ? 1 : 0}-${item.permissionBlocked ? 1 : 0}-${item.hasConflict ? 1 : 0}`,
          },
        ),
      );
      continue;
    }

    const target = resolveItemTarget(state.doc, item);
    if (!target) continue;

    const nodeClass =
      item.kind === "modified"
        ? `kdoc-ai-suggestion-original kdoc-ai-suggestion-modified${stateClasses ? ` ${stateClasses}` : ""}`
        : item.kind === "removed"
          ? `kdoc-ai-suggestion-removed${stateClasses ? ` ${stateClasses}` : ""}`
          : `kdoc-ai-suggestion-moved${stateClasses ? ` ${stateClasses}` : ""}`;

    decos.push(
      Decoration.node(target.pos, target.end, {
        class: nodeClass,
        "data-suggestion-id": item.id,
        "data-suggestion-kind": item.kind,
        ...(isActive ? { "data-suggestion-active": "true" } : {}),
        ...(item.permissionBlocked
          ? { "data-suggestion-blocked": "true" }
          : {}),
        ...(item.hasConflict ? { "data-suggestion-conflict": "true" } : {}),
      }),
    );

    decos.push(
      Decoration.widget(
        target.end,
        (view) => createSuggestionWidgetElement(item, isActive, view, options),
        {
          side: -1,
          key: `ai-sug-w-${session.id}-${item.id}-${isActive ? 1 : 0}-${item.permissionBlocked ? 1 : 0}-${item.hasConflict ? 1 : 0}`,
        },
      ),
    );
  }

  return decos.length > 0
    ? DecorationSet.create(state.doc, decos)
    : DecorationSet.empty;
}

export function getAiSuggestionReviewState(
  editor: Editor | null | undefined,
): AiSuggestionReviewSession | null {
  if (!editor || editor.isDestroyed) return null;
  return aiSuggestionReviewKey.getState(editor.state) ?? null;
}

/**
 * 下发候选 KDoc V1 审阅会话至插件纯视图 state（addToHistory: false）。
 */
export function setAiSuggestionReview(
  editor: Editor | null | undefined,
  candidateKdoc: unknown,
  options?: AiSuggestionReviewOptions,
): AiSuggestionReviewSession | null {
  if (!editor || editor.isDestroyed || !editor.view) return null;
  const session = buildAiSuggestionReviewSession(
    editor.state,
    candidateKdoc,
    options,
  );
  if (!session) return null;
  const tr = editor.state.tr
    .setMeta(aiSuggestionReviewKey, session)
    .setMeta("addToHistory", false);
  editor.view.dispatch(tr);
  return session;
}

/**
 * 采纳单条待审阅 AI 建议：
 * - 单步 ProseMirror Transaction + `closeHistory` 界定撤销边界（一次 Ctrl+Z 恢复）；
 * - 兼容单块 `modified` 保留原 `blockId`，`added` 分配唯一合法 `blockId`；
 * - 移动操作附带 `BLOCK_PERMISSION_MOVE_META` 以支持 `move: true && delete: false`；
 * - 被权限拦截时绝不标记为已采纳。
 */
export function acceptAiSuggestionItem(
  editor: Editor | null | undefined,
  itemId: string,
): AiSuggestionApplyResult {
  if (!editor || editor.isDestroyed || !editor.view) {
    return {
      ok: false,
      appliedCount: 0,
      skippedBlockedIds: [],
      reason: "Editor is not available",
    };
  }
  const session = aiSuggestionReviewKey.getState(editor.state);
  if (!session) {
    return {
      ok: false,
      appliedCount: 0,
      skippedBlockedIds: [],
      reason: "No active AI suggestion review session",
    };
  }
  const item = session.items.find((entry) => entry.id === itemId);
  if (!item) {
    return {
      ok: false,
      appliedCount: 0,
      skippedBlockedIds: [],
      reason: `Suggestion item '${itemId}' not found`,
    };
  }
  if (item.status !== "pending") {
    return {
      ok: false,
      appliedCount: 0,
      skippedBlockedIds: [],
      reason: `Suggestion item '${itemId}' is already ${item.status}`,
    };
  }
  const livePerm = evaluateItemPermission(editor.state, item);
  if (item.permissionBlocked || livePerm.blocked) {
    return {
      ok: false,
      appliedCount: 0,
      skippedBlockedIds: [item.id],
      reason:
        livePerm.reason ??
        item.permissionReason ??
        "Blocked by block permissions",
    };
  }

  // Close open typing group before building tr so one Ctrl+Z reverts solely this suggestion.
  editor.view.dispatch(closeHistory(editor.state.tr));

  const { state } = editor;
  const { doc, schema } = state;
  let tr = state.tr;

  if (item.kind === "modified") {
    const target = resolveItemTarget(doc, item);
    if (!target) {
      return {
        ok: false,
        appliedCount: 0,
        skippedBlockedIds: [],
        reason: "Target block no longer exists",
      };
    }
    const usedIds = collectUsedBlockIds(doc, target.pos, target.end);
    const preserve = target.node.attrs?.id
      ? { id: String(target.node.attrs.id), sourceType: target.node.type.name }
      : null;
    const nodes = parseCandidateNodes(schema, item, usedIds, preserve);
    if (!nodes || nodes.length === 0) {
      return {
        ok: false,
        appliedCount: 0,
        skippedBlockedIds: [],
        reason: "Invalid candidate KDoc block",
      };
    }
    tr = tr.replaceWith(target.pos, target.end, nodes);
  } else if (item.kind === "removed") {
    const target = resolveItemTarget(doc, item);
    if (!target) {
      return {
        ok: false,
        appliedCount: 0,
        skippedBlockedIds: [],
        reason: "Target block no longer exists",
      };
    }
    if (doc.childCount === 1) {
      const paragraphType = schema.nodes.paragraph;
      if (!paragraphType) {
        return {
          ok: false,
          appliedCount: 0,
          skippedBlockedIds: [],
          reason: "Paragraph node missing from schema",
        };
      }
      tr = tr.replaceWith(
        target.pos,
        target.end,
        paragraphType.create({ id: newBlockId() }),
      );
    } else {
      tr = tr.delete(target.pos, target.end);
    }
  } else if (item.kind === "added") {
    const insertPos = resolveInsertPos(doc, item);
    const usedIds = collectUsedBlockIds(doc, -1, -1);
    const nodes = parseCandidateNodes(schema, item, usedIds, null);
    if (!nodes || nodes.length === 0) {
      return {
        ok: false,
        appliedCount: 0,
        skippedBlockedIds: [],
        reason: "Invalid candidate KDoc block",
      };
    }
    tr = tr.insert(insertPos, nodes);
  } else if (item.kind === "moved") {
    const target = resolveItemTarget(doc, item);
    if (!target) {
      return {
        ok: false,
        appliedCount: 0,
        skippedBlockedIds: [],
        reason: "Target block no longer exists",
      };
    }
    const { destPos, targetIndex } = resolveMoveDest(doc, item, target.index);
    tr = tr.delete(target.pos, target.end);
    const mappedDest = tr.mapping.map(destPos);
    tr = tr.insert(mappedDest, target.node);
    const moveMeta: BlockPermissionMoveMeta = {
      kind: "move",
      sourceBlockId:
        typeof target.node.attrs?.id === "string" ? target.node.attrs.id : null,
      sourceParentId: null,
      targetParentId: null,
      targetIndex,
    };
    tr.setMeta(BLOCK_PERMISSION_MOVE_META, moveMeta);
  }

  const nextItems = session.items.map((entry) =>
    entry.id === item.id ? { ...entry, status: "accepted" as const } : entry,
  );
  const nextSession = updateSessionItems(
    remapSessionPositions(session, tr),
    nextItems,
  );
  tr = closeHistory(tr.setMeta(aiSuggestionReviewKey, nextSession));

  const prevDoc = editor.state.doc;
  editor.view.dispatch(tr.scrollIntoView());
  if (editor.state.doc === prevDoc) {
    return {
      ok: false,
      appliedCount: 0,
      skippedBlockedIds: [item.id],
      reason: "Transaction blocked by block permissions",
    };
  }
  return {
    ok: true,
    appliedCount: 1,
    skippedBlockedIds: [],
  };
}

/**
 * 拒绝单条 AI 建议：纯视图层状态更新，不改动文档也不污染撤销栈。
 */
export function rejectAiSuggestionItem(
  editor: Editor | null | undefined,
  itemId: string,
): boolean {
  if (!editor || editor.isDestroyed || !editor.view) return false;
  const session = aiSuggestionReviewKey.getState(editor.state);
  if (!session) return false;
  const target = session.items.find((entry) => entry.id === itemId);
  if (!target || target.status !== "pending") return false;

  const nextItems = session.items.map((entry) =>
    entry.id === itemId ? { ...entry, status: "rejected" as const } : entry,
  );
  const nextSession = updateSessionItems(session, nextItems);
  const tr = editor.state.tr
    .setMeta(aiSuggestionReviewKey, nextSession)
    .setMeta("addToHistory", false);
  editor.view.dispatch(tr);
  return true;
}

/**
 * 将全部未阻塞的 pending 建议按文档从后向前偏移顺序打包为单步原子事务：
 * - 兼容单块 `modified` 保留原 `blockId`，新增块分配唯一合法 `blockId`；
 * - 一次 `Ctrl+Z` 整批撤销；
 * - 自动跳过全部 `permissionBlocked` 项并在 `skippedBlockedIds` 中上报。
 */
export function acceptAllAiSuggestions(
  editor: Editor | null | undefined,
): AiSuggestionApplyResult {
  if (!editor || editor.isDestroyed || !editor.view) {
    return {
      ok: false,
      appliedCount: 0,
      skippedBlockedIds: [],
      reason: "Editor is not available",
    };
  }
  const session = aiSuggestionReviewKey.getState(editor.state);
  if (!session) {
    return {
      ok: false,
      appliedCount: 0,
      skippedBlockedIds: [],
      reason: "No active AI suggestion review session",
    };
  }

  const pending = session.items.filter((item) => item.status === "pending");
  const blockedIds = pending
    .filter((item) => item.permissionBlocked)
    .map((item) => item.id);
  const eligible = pending.filter((item) => !item.permissionBlocked);

  if (eligible.length === 0) {
    return {
      ok: false,
      appliedCount: 0,
      skippedBlockedIds: blockedIds,
      reason:
        blockedIds.length > 0
          ? "All pending suggestions are blocked by block permissions"
          : "No pending suggestions to accept",
    };
  }

  editor.view.dispatch(closeHistory(editor.state.tr));

  const { state } = editor;
  const { doc, schema } = state;
  const usedIds = collectUsedBlockIds(doc, -1, -1);

  type BatchOp =
    | {
        kind: "modified";
        item: AiSuggestionItem;
        sortPos: number;
        priority: 0;
        originalOrder: number;
        target: NonNullable<ReturnType<typeof resolveItemTarget>>;
        nodes: ProseMirrorNode[];
      }
    | {
        kind: "removed";
        item: AiSuggestionItem;
        sortPos: number;
        priority: 0;
        originalOrder: number;
        target: NonNullable<ReturnType<typeof resolveItemTarget>>;
      }
    | {
        kind: "added";
        item: AiSuggestionItem;
        sortPos: number;
        priority: 1;
        originalOrder: number;
        nodes: ProseMirrorNode[];
      };

  const ops: BatchOp[] = [];
  const moveItems: AiSuggestionItem[] = [];
  const appliedIds = new Set<string>();
  const skippedIds = [...blockedIds];

  eligible.forEach((item, originalOrder) => {
    if (item.kind === "moved") {
      moveItems.push(item);
      return;
    }
    if (item.kind === "modified") {
      const target = resolveItemTarget(doc, item);
      if (!target) {
        skippedIds.push(item.id);
        return;
      }
      const targetId =
        typeof target.node.attrs?.id === "string" ? target.node.attrs.id : null;
      if (targetId) usedIds.delete(targetId);
      const preserve = targetId
        ? { id: targetId, sourceType: target.node.type.name }
        : null;
      const nodes = parseCandidateNodes(schema, item, usedIds, preserve);
      if (!nodes || nodes.length === 0) {
        if (targetId) usedIds.add(targetId);
        skippedIds.push(item.id);
        return;
      }
      ops.push({
        kind: "modified",
        item,
        sortPos: target.pos,
        priority: 0,
        originalOrder,
        target,
        nodes,
      });
      appliedIds.add(item.id);
      return;
    }
    if (item.kind === "removed") {
      const target = resolveItemTarget(doc, item);
      if (!target) {
        skippedIds.push(item.id);
        return;
      }
      ops.push({
        kind: "removed",
        item,
        sortPos: target.pos,
        priority: 0,
        originalOrder,
        target,
      });
      appliedIds.add(item.id);
      return;
    }
    if (item.kind === "added") {
      const insertPos = resolveInsertPos(doc, item);
      const nodes = parseCandidateNodes(schema, item, usedIds, null);
      if (!nodes || nodes.length === 0) {
        skippedIds.push(item.id);
        return;
      }
      ops.push({
        kind: "added",
        item,
        sortPos: insertPos,
        priority: 1,
        originalOrder,
        nodes,
      });
      appliedIds.add(item.id);
    }
  });

  // Sort reverse by document position; at identical offsets execute replace/remove before insert.
  ops.sort((a, b) => {
    if (b.sortPos !== a.sortPos) return b.sortPos - a.sortPos;
    if (a.priority !== b.priority) return a.priority - b.priority;
    return b.originalOrder - a.originalOrder;
  });

  const removedCount = ops.filter((op) => op.kind === "removed").length;
  const keepsOrAddsBlocks =
    ops.some((op) => op.kind === "added" || op.kind === "modified") ||
    removedCount < doc.childCount;

  const needsSeparateMoveTx =
    ops.length > 0 &&
    moveItems.some((item) => {
      const target = resolveItemTarget(doc, item);
      return target ? !canDeleteBlockAt(state, target.pos) : false;
    });

  if (needsSeparateMoveTx) {
    // blockPermission's checkMoveTransaction forbids mixing edits/adds/deletes
    // with BLOCK_PERMISSION_MOVE_META. When a moved block has move:true &&
    // delete:false alongside non-move ops, run non-move ops first and then
    // dispatch the pure move items in a follow-up transaction with move meta.
    // Each transaction updates session status only for its own items so any
    // filterTransaction rejection leaves those items pending accurately.
    let tr1 = state.tr;
    for (let i = 0; i < ops.length; i += 1) {
      const op = ops[i];
      if (op.kind === "modified") {
        tr1 = tr1.replaceWith(op.target.pos, op.target.end, op.nodes);
      } else if (op.kind === "removed") {
        if (!keepsOrAddsBlocks && i === ops.length - 1) {
          const paragraphType = schema.nodes.paragraph;
          if (paragraphType) {
            tr1 = tr1.replaceWith(
              op.target.pos,
              op.target.end,
              paragraphType.create({ id: newBlockId() }),
            );
            continue;
          }
        }
        tr1 = tr1.delete(op.target.pos, op.target.end);
      } else if (op.kind === "added") {
        tr1 = tr1.insert(op.sortPos, op.nodes);
      }
    }

    const opSessionItems = session.items.map((entry) =>
      appliedIds.has(entry.id)
        ? { ...entry, status: "accepted" as const }
        : entry,
    );
    const opSession = updateSessionItems(
      remapSessionPositions(session, tr1),
      opSessionItems,
    );
    tr1 = tr1.setMeta(aiSuggestionReviewKey, opSession);

    const prevDoc1 = editor.state.doc;
    editor.view.dispatch(tr1);
    const opSucceeded = editor.state.doc !== prevDoc1;
    if (!opSucceeded) {
      for (const id of appliedIds) skippedIds.push(id);
      appliedIds.clear();
    }

    const postOpState = editor.state;
    const latestSession =
      aiSuggestionReviewKey.getState(postOpState) ?? session;
    let tr2 = postOpState.tr;
    const movedSourceIds: string[] = [];
    const moveAppliedIds = new Set<string>();
    for (const item of moveItems) {
      const target = resolveItemTarget(tr2.doc, item);
      if (!target) {
        skippedIds.push(item.id);
        continue;
      }
      const { destPos } = resolveMoveDest(tr2.doc, item, target.index);
      const delStepIdx = tr2.steps.length;
      tr2 = tr2.delete(target.pos, target.end);
      const mappedDest = tr2.mapping.slice(delStepIdx).map(destPos);
      tr2 = tr2.insert(mappedDest, target.node);
      if (typeof target.node.attrs?.id === "string") {
        movedSourceIds.push(target.node.attrs.id);
      }
      moveAppliedIds.add(item.id);
    }

    if (moveAppliedIds.size > 0) {
      const moveMeta: BlockPermissionMoveMeta = {
        kind: "move",
        sourceBlockIds: movedSourceIds,
        sourceParentId: null,
        targetParentId: null,
      };
      const moveSessionItems = latestSession.items.map((entry) =>
        moveAppliedIds.has(entry.id)
          ? { ...entry, status: "accepted" as const }
          : entry,
      );
      const moveSession = updateSessionItems(
        remapSessionPositions(latestSession, tr2),
        moveSessionItems,
      );
      tr2 = closeHistory(
        tr2
          .setMeta(BLOCK_PERMISSION_MOVE_META, moveMeta)
          .setMeta(aiSuggestionReviewKey, moveSession),
      );
      const prevDoc2 = editor.state.doc;
      editor.view.dispatch(tr2.scrollIntoView());
      if (editor.state.doc === prevDoc2) {
        for (const id of moveAppliedIds) skippedIds.push(id);
      } else {
        for (const id of moveAppliedIds) appliedIds.add(id);
      }
    }

    const dedupSkipped = [...new Set(skippedIds)];
    if (appliedIds.size === 0) {
      return {
        ok: false,
        appliedCount: 0,
        skippedBlockedIds: dedupSkipped,
        reason: "Transaction blocked by block permissions",
      };
    }
    return {
      ok: true,
      appliedCount: appliedIds.size,
      skippedBlockedIds: dedupSkipped,
    };
  }

  let tr = state.tr;
  for (let i = 0; i < ops.length; i += 1) {
    const op = ops[i];
    if (op.kind === "modified") {
      tr = tr.replaceWith(op.target.pos, op.target.end, op.nodes);
    } else if (op.kind === "removed") {
      if (!keepsOrAddsBlocks && i === ops.length - 1) {
        const paragraphType = schema.nodes.paragraph;
        if (paragraphType) {
          tr = tr.replaceWith(
            op.target.pos,
            op.target.end,
            paragraphType.create({ id: newBlockId() }),
          );
          continue;
        }
      }
      tr = tr.delete(op.target.pos, op.target.end);
    } else if (op.kind === "added") {
      tr = tr.insert(op.sortPos, op.nodes);
    }
  }

  const movedSourceIds: string[] = [];
  for (const item of moveItems) {
    const target = resolveItemTarget(tr.doc, item);
    if (!target) {
      skippedIds.push(item.id);
      continue;
    }
    const { destPos } = resolveMoveDest(tr.doc, item, target.index);
    const delStepIdx = tr.steps.length;
    tr = tr.delete(target.pos, target.end);
    const mappedDest = tr.mapping.slice(delStepIdx).map(destPos);
    tr = tr.insert(mappedDest, target.node);
    if (typeof target.node.attrs?.id === "string") {
      movedSourceIds.push(target.node.attrs.id);
    }
    appliedIds.add(item.id);
  }

  if (appliedIds.size === 0) {
    return {
      ok: false,
      appliedCount: 0,
      skippedBlockedIds: [...new Set(skippedIds)],
      reason: "No applicable suggestions found",
    };
  }

  if (ops.length === 0 && movedSourceIds.length > 0) {
    const moveMeta: BlockPermissionMoveMeta = {
      kind: "move",
      sourceBlockIds: movedSourceIds,
      sourceParentId: null,
      targetParentId: null,
    };
    tr.setMeta(BLOCK_PERMISSION_MOVE_META, moveMeta);
  }

  const nextItems = session.items.map((entry) =>
    appliedIds.has(entry.id)
      ? { ...entry, status: "accepted" as const }
      : entry,
  );
  const nextSession = updateSessionItems(
    remapSessionPositions(session, tr),
    nextItems,
  );
  tr = closeHistory(tr.setMeta(aiSuggestionReviewKey, nextSession));

  const prevDoc = editor.state.doc;
  editor.view.dispatch(tr.scrollIntoView());
  if (editor.state.doc === prevDoc) {
    return {
      ok: false,
      appliedCount: 0,
      skippedBlockedIds: [...new Set([...skippedIds, ...appliedIds])],
      reason: "Transaction blocked by block permissions",
    };
  }

  return {
    ok: true,
    appliedCount: appliedIds.size,
    skippedBlockedIds: [...new Set(skippedIds)],
  };
}

/**
 * 拒绝全部待审阅 AI 建议：纯视图层更新（addToHistory: false），零文档污染。
 */
export function rejectAllAiSuggestions(
  editor: Editor | null | undefined,
): number {
  if (!editor || editor.isDestroyed || !editor.view) return 0;
  const session = aiSuggestionReviewKey.getState(editor.state);
  if (!session) return 0;
  let rejectedCount = 0;
  const nextItems = session.items.map((entry) => {
    if (entry.status !== "pending") return entry;
    rejectedCount += 1;
    return { ...entry, status: "rejected" as const };
  });
  if (rejectedCount === 0) return 0;
  const nextSession = updateSessionItems(session, nextItems);
  const tr = editor.state.tr
    .setMeta(aiSuggestionReviewKey, nextSession)
    .setMeta("addToHistory", false);
  editor.view.dispatch(tr);
  return rejectedCount;
}

/**
 * 在待审阅建议之间循环步进导航（addToHistory: false），并返回聚焦项。
 */
export function stepAiSuggestion(
  editor: Editor | null | undefined,
  delta: number,
): AiSuggestionItem | null {
  if (!editor || editor.isDestroyed || !editor.view) return null;
  const session = aiSuggestionReviewKey.getState(editor.state);
  if (!session) return null;
  const pending = session.items.filter((entry) => entry.status === "pending");
  if (pending.length === 0) return null;

  const curIdx = pending.findIndex(
    (entry) => entry.id === session.activeItemId,
  );
  const baseIdx = curIdx >= 0 ? curIdx : 0;
  const step = Number.isFinite(delta) ? Math.trunc(delta) : 1;
  const nextIdx =
    (((baseIdx + step) % pending.length) + pending.length) % pending.length;
  const nextItem = pending[nextIdx];

  const nextSession: AiSuggestionReviewSession = {
    ...session,
    activeItemId: nextItem.id,
  };
  const tr = editor.state.tr
    .setMeta(aiSuggestionReviewKey, nextSession)
    .setMeta("addToHistory", false);
  editor.view.dispatch(tr);
  return nextItem;
}

/**
 * 清空 AI 建议审阅会话（addToHistory: false），不改动文档正文或撤销栈。
 */
export function clearAiSuggestionReview(
  editor: Editor | null | undefined,
): void {
  if (!editor || editor.isDestroyed || !editor.view) return;
  const session = aiSuggestionReviewKey.getState(editor.state);
  if (!session) return;
  const tr = editor.state.tr
    .setMeta(aiSuggestionReviewKey, null)
    .setMeta("addToHistory", false);
  editor.view.dispatch(tr);
}
