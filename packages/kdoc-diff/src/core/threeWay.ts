// 纯函数 KDoc 三方语义合并引擎（@jacktea/kdoc-diff/core，M2.2 / Refs #13）。
// 基于 base / current / incoming 三版文档执行块级语义对齐、收敛识别、冲突检测、
// 只读源锁定保护与 KDoc V1 强校验输出，与现有两方 API 保持 100% 独立兼容。

import {
  validateKdocDocument,
  type KDocDocument,
  type KDocNode,
} from "@jacktea/kdoc-tiptap";
import {
  resolveBlockPermissions,
  type BlockPermissionBits,
  type BlockPermissionConfig,
} from "@jacktea/kdoc-tiptap/permissions";
import {
  areDiffNodesCanonicallyEqual,
  buildKdocDocumentDiff,
  type KdocBlockDiff,
  type KdocDocumentDiffOptions,
  type KdocDocumentDiffResult,
} from "./diff.ts";
import { normalizeDiffInput } from "./inputNormalize.ts";
import {
  deduplicateTreeIdsAndOccurrences,
  diffNodeToKdocNode,
  extractRawKdocBlocks,
  resolveSideNode,
} from "./merge.ts";
import type {
  JSONContent,
  KdocDiffSideInput,
  KdocThreeWayBlockStatus,
  KdocThreeWayMergeChoice,
  KdocThreeWayMergeDecisions,
  KdocThreeWayOrigin,
  KdocThreeWayReadonlyViolation,
  KdocThreeWayUnresolvedPolicy,
} from "./types.ts";

export type KdocThreeWaySideInput =
  KDocDocument | KdocDiffSideInput | readonly JSONContent[];

export interface KdocThreeWayOptions {
  enableSimilarityMatch?: boolean;
  similarityThreshold?: number;
  similarityWindow?: number;
  collapseUnchanged?: boolean;
  readonlyBlockIds?: ReadonlySet<string> | readonly string[];
  blockPermissions?: BlockPermissionConfig;
}

export interface KdocThreeWayBlockDiff {
  anchorId: string;
  blockId: string | null;
  status: KdocThreeWayBlockStatus;
  origin: KdocThreeWayOrigin;
  autoResolved: boolean;
  autoChoice: KdocThreeWayMergeChoice;
  moved: boolean;
  readonlyLocked: boolean;
  readonlyViolation?: KdocThreeWayReadonlyViolation;
  base?: JSONContent;
  current?: JSONContent;
  incoming?: JSONContent;
  baseIndex: number | null;
  currentIndex: number | null;
  incomingIndex: number | null;
  pairDiff: KdocBlockDiff | null;
}

export interface KdocThreeWayDiffStats {
  total: number;
  unchanged: number;
  added: number;
  removed: number;
  modified: number;
  moved: number;
  converged: number;
  conflict: number;
  autoMerged: number;
  readonlyViolations: number;
}

export interface KdocThreeWayDiffResult {
  blocks: KdocThreeWayBlockDiff[];
  conflictAnchorIds: string[];
  autoMergedAnchorIds: string[];
  readonlyViolationAnchorIds: string[];
  stats: KdocThreeWayDiffStats;
  twoWayDiff: KdocDocumentDiffResult;
}

export interface KdocThreeWayMergeOptions {
  unresolvedConflictPolicy?: KdocThreeWayUnresolvedPolicy;
}

interface NormalizedThreeWaySide {
  blocks: JSONContent[];
  rawBlocks: readonly KDocNode[] | null;
}

function isKdocDocumentRoot(value: unknown): value is KDocDocument {
  return (
    typeof value === "object" &&
    value !== null &&
    !Array.isArray(value) &&
    (value as { schema?: unknown }).schema === "kdoc" &&
    Array.isArray((value as { content?: unknown }).content)
  );
}

function normalizeThreeWaySide(
  input: KdocThreeWaySideInput,
  side: "base" | "left" | "right",
): NormalizedThreeWaySide {
  const rawBlocks = extractRawKdocBlocks(input);
  if (Array.isArray(input)) {
    const normalized = normalizeDiffInput(
      { label: side, format: "tiptap", content: input },
      { side },
    );
    return { blocks: normalized.blocks, rawBlocks: null };
  }
  if (isKdocDocumentRoot(input)) {
    const normalized = normalizeDiffInput(
      { label: side, format: "kdoc", content: input },
      { side },
    );
    return { blocks: normalized.blocks, rawBlocks };
  }
  const normalized = normalizeDiffInput(input as KdocDiffSideInput, { side });
  return { blocks: normalized.blocks, rawBlocks };
}

function extractNodeId(node: JSONContent | undefined): string | null {
  if (!node || typeof node !== "object") return null;
  const attrId = node.attrs?.id;
  if (typeof attrId === "string" && attrId) return attrId;
  const rawId = (node as { id?: unknown }).id;
  if (typeof rawId === "string" && rawId) return rawId;
  return null;
}

function computeInsertAfterBaseIdx(
  sideIndex: number,
  sideToBase: ReadonlyMap<number, number>,
  excludeBaseIdx?: number,
): number {
  for (let i = sideIndex - 1; i >= 0; i -= 1) {
    const bIdx = sideToBase.get(i);
    if (bIdx !== undefined && bIdx !== excludeBaseIdx) return bIdx;
  }
  return -1;
}

function computeNextBaseIdx(
  sideIndex: number,
  sideToBase: ReadonlyMap<number, number>,
  sideLen: number,
  excludeBaseIdx?: number,
): number {
  for (let i = sideIndex + 1; i < sideLen; i += 1) {
    const bIdx = sideToBase.get(i);
    if (bIdx !== undefined && bIdx !== excludeBaseIdx) return bIdx;
  }
  return Number.POSITIVE_INFINITY;
}

function sameMoveDestination(
  baseIdx: number,
  curIdx: number,
  incIdx: number,
  curToBase: ReadonlyMap<number, number>,
  incToBase: ReadonlyMap<number, number>,
  curLen: number,
  incLen: number,
): boolean {
  const curPrev = computeInsertAfterBaseIdx(curIdx, curToBase, baseIdx);
  const incPrev = computeInsertAfterBaseIdx(incIdx, incToBase, baseIdx);
  const curNext = computeNextBaseIdx(curIdx, curToBase, curLen, baseIdx);
  const incNext = computeNextBaseIdx(incIdx, incToBase, incLen, baseIdx);
  return curPrev === incPrev && curNext === incNext;
}

function computeMovedBaseIndicesFromBlocks(
  blocks: readonly KdocThreeWayBlockDiff[],
  sideKey: "currentIndex" | "incomingIndex",
): Set<number> {
  const pairs: Array<{ baseIdx: number; sideIdx: number }> = [];
  for (const blk of blocks) {
    const sideIdx = blk[sideKey];
    if (blk.baseIndex !== null && sideIdx !== null) {
      pairs.push({ baseIdx: blk.baseIndex, sideIdx });
    }
  }
  pairs.sort((a, b) => a.baseIdx - b.baseIdx);
  const n = pairs.length;
  if (n <= 1) return new Set();

  // Compute Longest Increasing Subsequence of sideIdx
  const dp = new Array<number>(n).fill(1);
  const prev = new Array<number>(n).fill(-1);
  let bestIdx = 0;
  for (let i = 0; i < n; i += 1) {
    for (let j = 0; j < i; j += 1) {
      if (pairs[j].sideIdx < pairs[i].sideIdx && dp[j] + 1 > dp[i]) {
        dp[i] = dp[j] + 1;
        prev[i] = j;
      }
    }
    if (dp[i] > dp[bestIdx]) bestIdx = i;
  }
  const inLis = new Set<number>();
  for (let k = bestIdx; k !== -1; k = prev[k]) {
    inLis.add(pairs[k].baseIdx);
  }
  const moved = new Set<number>();
  for (const p of pairs) {
    if (!inLis.has(p.baseIdx)) moved.add(p.baseIdx);
  }
  return moved;
}

function toReadonlySet(
  input?: ReadonlySet<string> | readonly string[],
): ReadonlySet<string> {
  if (!input) return new Set();
  return input instanceof Set ? input : new Set(input);
}

function resolveDocPermissionsForSide(
  side: NormalizedThreeWaySide,
  config: BlockPermissionConfig,
): Record<string, BlockPermissionBits> {
  const content: KDocNode[] = side.rawBlocks
    ? [...side.rawBlocks]
    : side.blocks.map((n) => diffNodeToKdocNode(n));
  return resolveBlockPermissions(
    {
      schema: "kdoc",
      version: 1,
      type: "document",
      content,
    },
    config,
  );
}

function indexDescendantNodes(
  node: JSONContent | undefined,
  out: Map<string, { node: JSONContent; siblingOrder: string[] }>,
): void {
  if (!node || !Array.isArray(node.content)) return;
  const siblingOrder: string[] = [];
  for (const child of node.content) {
    const cid = extractNodeId(child);
    if (cid) siblingOrder.push(cid);
  }
  for (const child of node.content) {
    const cid = extractNodeId(child);
    if (cid) {
      out.set(cid, { node: child, siblingOrder });
    }
    indexDescendantNodes(child, out);
  }
}

function isProtectedForAction(
  blockId: string,
  action: "edit" | "delete" | "move",
  readonlySet: ReadonlySet<string>,
  basePerms: Record<string, BlockPermissionBits>,
  curPerms: Record<string, BlockPermissionBits>,
): boolean {
  if (readonlySet.has(blockId)) return true;
  return (
    basePerms[blockId]?.[action] === false ||
    curPerms[blockId]?.[action] === false
  );
}

function detectReadonlyViolation(
  topBlockId: string | null,
  baseNode: JSONContent,
  curNode: JSONContent | undefined,
  incNode: JSONContent | undefined,
  incModified: boolean,
  incDeleted: boolean,
  incMoved: boolean,
  readonlySet: ReadonlySet<string>,
  basePerms: Record<string, BlockPermissionBits>,
  curPerms: Record<string, BlockPermissionBits>,
): KdocThreeWayReadonlyViolation | undefined {
  if (topBlockId) {
    if (
      incModified &&
      isProtectedForAction(topBlockId, "edit", readonlySet, basePerms, curPerms)
    ) {
      return {
        code: "readonly_block_locked",
        blockId: topBlockId,
        message: `Read-only block '${topBlockId}' cannot be modified by incoming changes`,
      };
    }
    if (
      incDeleted &&
      isProtectedForAction(
        topBlockId,
        "delete",
        readonlySet,
        basePerms,
        curPerms,
      )
    ) {
      return {
        code: "readonly_block_locked",
        blockId: topBlockId,
        message: `Read-only block '${topBlockId}' cannot be deleted by incoming changes`,
      };
    }
    if (
      incMoved &&
      isProtectedForAction(topBlockId, "move", readonlySet, basePerms, curPerms)
    ) {
      return {
        code: "readonly_block_locked",
        blockId: topBlockId,
        message: `Read-only block '${topBlockId}' cannot be moved by incoming changes`,
      };
    }
  }

  // Check nested descendant block permissions when incoming modifies a container
  if (
    incModified &&
    incNode &&
    (Array.isArray(baseNode.content) || Array.isArray(curNode?.content))
  ) {
    const baseDesc = new Map<
      string,
      { node: JSONContent; siblingOrder: string[] }
    >();
    const incDesc = new Map<
      string,
      { node: JSONContent; siblingOrder: string[] }
    >();
    indexDescendantNodes(baseNode, baseDesc);
    indexDescendantNodes(incNode, incDesc);

    for (const [cid, baseEntry] of baseDesc.entries()) {
      const incEntry = incDesc.get(cid);
      if (!incEntry) {
        if (
          isProtectedForAction(cid, "delete", readonlySet, basePerms, curPerms)
        ) {
          return {
            code: "readonly_block_locked",
            blockId: cid,
            message: `Read-only block '${cid}' cannot be deleted by incoming changes`,
          };
        }
        continue;
      }
      if (
        !areDiffNodesCanonicallyEqual(baseEntry.node, incEntry.node) &&
        isProtectedForAction(cid, "edit", readonlySet, basePerms, curPerms)
      ) {
        return {
          code: "readonly_block_locked",
          blockId: cid,
          message: `Read-only block '${cid}' cannot be modified by incoming changes`,
        };
      }
      // Check sibling reordering of descendant
      const sharedBaseOrder = baseEntry.siblingOrder.filter((id) =>
        incEntry.siblingOrder.includes(id),
      );
      const sharedIncOrder = incEntry.siblingOrder.filter((id) =>
        baseEntry.siblingOrder.includes(id),
      );
      if (
        sharedBaseOrder.indexOf(cid) !== sharedIncOrder.indexOf(cid) &&
        isProtectedForAction(cid, "move", readonlySet, basePerms, curPerms)
      ) {
        return {
          code: "readonly_block_locked",
          blockId: cid,
          message: `Read-only block '${cid}' cannot be moved by incoming changes`,
        };
      }
    }
  }

  return undefined;
}

function makeDiffOpts(options?: KdocThreeWayOptions): KdocDocumentDiffOptions {
  return {
    enableSimilarityMatch: options?.enableSimilarityMatch ?? true,
    ...(options?.similarityThreshold !== undefined
      ? { similarityThreshold: options.similarityThreshold }
      : {}),
    ...(options?.similarityWindow !== undefined
      ? { similarityWindow: options.similarityWindow }
      : {}),
    collapseUnchanged: options?.collapseUnchanged ?? false,
  };
}

interface AddedEntry {
  side: "current" | "incoming";
  sideIndex: number;
  node: JSONContent;
  blockId: string | null;
  insertAfterBaseIdx: number;
}

export function buildKdocThreeWayDiff(
  base: KdocThreeWaySideInput,
  current: KdocThreeWaySideInput,
  incoming: KdocThreeWaySideInput,
  options?: KdocThreeWayOptions,
): KdocThreeWayDiffResult {
  const normBase = normalizeThreeWaySide(base, "base");
  const normCurrent = normalizeThreeWaySide(current, "left");
  const normIncoming = normalizeThreeWaySide(incoming, "right");

  const readonlySet = toReadonlySet(options?.readonlyBlockIds);
  const basePerms = options?.blockPermissions
    ? resolveDocPermissionsForSide(normBase, options.blockPermissions)
    : {};
  const curPerms = options?.blockPermissions
    ? resolveDocPermissionsForSide(normCurrent, options.blockPermissions)
    : {};

  const diffOpts = makeDiffOpts(options);
  const baseToCur = buildKdocDocumentDiff(
    normBase.blocks,
    normCurrent.blocks,
    diffOpts,
  );
  const baseToInc = buildKdocDocumentDiff(
    normBase.blocks,
    normIncoming.blocks,
    diffOpts,
  );
  const twoWayDiff = buildKdocDocumentDiff(
    normCurrent.blocks,
    normIncoming.blocks,
    diffOpts,
  );

  // Index base -> current / incoming alignment and move flags
  const baseToCurIdx = new Map<number, number>();
  const curToBaseIdx = new Map<number, number>();
  const curMovedBaseSet = new Set<number>();
  for (const blk of baseToCur.blocks) {
    if (blk.leftIndex !== null && blk.rightIndex !== null) {
      baseToCurIdx.set(blk.leftIndex, blk.rightIndex);
      curToBaseIdx.set(blk.rightIndex, blk.leftIndex);
      if (blk.status === "moved" || blk.status === "moved_and_modified") {
        curMovedBaseSet.add(blk.leftIndex);
      }
    }
  }

  const baseToIncIdx = new Map<number, number>();
  const incToBaseIdx = new Map<number, number>();
  const incMovedBaseSet = new Set<number>();
  for (const blk of baseToInc.blocks) {
    if (blk.leftIndex !== null && blk.rightIndex !== null) {
      baseToIncIdx.set(blk.leftIndex, blk.rightIndex);
      incToBaseIdx.set(blk.rightIndex, blk.leftIndex);
      if (blk.status === "moved" || blk.status === "moved_and_modified") {
        incMovedBaseSet.add(blk.leftIndex);
      }
    }
  }

  // Index twoWayDiff blocks for pairDiff lookup and anchor reuse
  const pairByCurIdx = new Map<number, KdocBlockDiff>();
  const pairByIncIdx = new Map<number, KdocBlockDiff>();
  for (const blk of twoWayDiff.blocks) {
    if (blk.leftIndex !== null) pairByCurIdx.set(blk.leftIndex, blk);
    if (blk.rightIndex !== null) pairByIncIdx.set(blk.rightIndex, blk);
  }

  const findPairDiff = (
    curIdx: number | null,
    incIdx: number | null,
  ): KdocBlockDiff | null => {
    if (curIdx !== null) {
      const hit = pairByCurIdx.get(curIdx);
      if (hit) return hit;
    }
    if (incIdx !== null) {
      const hit = pairByIncIdx.get(incIdx);
      if (hit) return hit;
    }
    return null;
  };

  // Collect additions from current & incoming
  const curAdded: AddedEntry[] = [];
  for (let i = 0; i < normCurrent.blocks.length; i += 1) {
    if (curToBaseIdx.has(i)) continue;
    const node = normCurrent.blocks[i];
    curAdded.push({
      side: "current",
      sideIndex: i,
      node,
      blockId: extractNodeId(node),
      insertAfterBaseIdx: computeInsertAfterBaseIdx(i, curToBaseIdx),
    });
  }

  const incAdded: AddedEntry[] = [];
  for (let i = 0; i < normIncoming.blocks.length; i += 1) {
    if (incToBaseIdx.has(i)) continue;
    const node = normIncoming.blocks[i];
    incAdded.push({
      side: "incoming",
      sideIndex: i,
      node,
      blockId: extractNodeId(node),
      insertAfterBaseIdx: computeInsertAfterBaseIdx(i, incToBaseIdx),
    });
  }

  // Pair additions by identical explicit ID first, then identical canonical content at same slot
  const matchedCurAdd = new Set<number>();
  const matchedIncAdd = new Set<number>();
  const pairedAdditions: Array<{
    cur: AddedEntry;
    inc: AddedEntry;
    slot: number;
  }> = [];

  for (let ci = 0; ci < curAdded.length; ci += 1) {
    const c = curAdded[ci];
    if (!c.blockId) continue;
    const ii = incAdded.findIndex(
      (x, idx) => !matchedIncAdd.has(idx) && x.blockId === c.blockId,
    );
    if (ii !== -1) {
      matchedCurAdd.add(ci);
      matchedIncAdd.add(ii);
      pairedAdditions.push({
        cur: c,
        inc: incAdded[ii],
        slot: c.insertAfterBaseIdx,
      });
    }
  }

  for (let ci = 0; ci < curAdded.length; ci += 1) {
    if (matchedCurAdd.has(ci)) continue;
    const c = curAdded[ci];
    const ii = incAdded.findIndex(
      (x, idx) =>
        !matchedIncAdd.has(idx) &&
        x.insertAfterBaseIdx === c.insertAfterBaseIdx &&
        areDiffNodesCanonicallyEqual(c.node, x.node),
    );
    if (ii !== -1) {
      matchedCurAdd.add(ci);
      matchedIncAdd.add(ii);
      pairedAdditions.push({
        cur: c,
        inc: incAdded[ii],
        slot: c.insertAfterBaseIdx,
      });
    }
  }

  // Third pass: same-slot divergent additions conflict
  for (let ci = 0; ci < curAdded.length; ci += 1) {
    if (matchedCurAdd.has(ci)) continue;
    const c = curAdded[ci];
    const ii = incAdded.findIndex(
      (x, idx) =>
        !matchedIncAdd.has(idx) &&
        x.insertAfterBaseIdx === c.insertAfterBaseIdx,
    );
    if (ii !== -1) {
      matchedCurAdd.add(ci);
      matchedIncAdd.add(ii);
      pairedAdditions.push({
        cur: c,
        inc: incAdded[ii],
        slot: c.insertAfterBaseIdx,
      });
    }
  }

  const usedAnchors = new Set<string>();
  const allocateAnchor = (
    pairDiff: KdocBlockDiff | null,
    blockId: string | null,
    fallbackIdx: number,
    nodeType: string,
  ): string => {
    const preferred =
      pairDiff?.anchorId ??
      (blockId ? `blk-${blockId}` : `tw-${fallbackIdx}-${nodeType}`);
    let candidate = preferred;
    let seq = 1;
    while (usedAnchors.has(candidate)) {
      seq += 1;
      candidate = `${preferred}-${seq}`;
    }
    usedAnchors.add(candidate);
    return candidate;
  };

  const blocks: KdocThreeWayBlockDiff[] = [];
  const additionsBySlot = new Map<number, KdocThreeWayBlockDiff[]>();
  const pushAddedToSlot = (slot: number, item: KdocThreeWayBlockDiff) => {
    const list = additionsBySlot.get(slot) ?? [];
    list.push(item);
    additionsBySlot.set(slot, list);
  };

  // Emit paired additions
  for (let idx = 0; idx < pairedAdditions.length; idx += 1) {
    const { cur, inc, slot } = pairedAdditions[idx];
    const equal = areDiffNodesCanonicallyEqual(cur.node, inc.node);
    const pairDiff = findPairDiff(cur.sideIndex, inc.sideIndex);
    const blockId = cur.blockId ?? inc.blockId;
    const anchorId = allocateAnchor(
      pairDiff,
      blockId,
      blocks.length + idx,
      String(cur.node.type ?? "block"),
    );
    pushAddedToSlot(slot, {
      anchorId,
      blockId,
      status: equal ? "converged" : "conflict",
      origin: "both",
      autoResolved: equal,
      autoChoice: "current",
      moved: false,
      readonlyLocked: false,
      current: cur.node,
      incoming: inc.node,
      baseIndex: null,
      currentIndex: cur.sideIndex,
      incomingIndex: inc.sideIndex,
      pairDiff,
    });
  }

  // Emit unpaired current additions
  for (let ci = 0; ci < curAdded.length; ci += 1) {
    if (matchedCurAdd.has(ci)) continue;
    const c = curAdded[ci];
    const pairDiff = findPairDiff(c.sideIndex, null);
    const anchorId = allocateAnchor(
      pairDiff,
      c.blockId,
      c.sideIndex,
      String(c.node.type ?? "block"),
    );
    pushAddedToSlot(c.insertAfterBaseIdx, {
      anchorId,
      blockId: c.blockId,
      status: "added",
      origin: "current",
      autoResolved: true,
      autoChoice: "current",
      moved: false,
      readonlyLocked: false,
      current: c.node,
      baseIndex: null,
      currentIndex: c.sideIndex,
      incomingIndex: null,
      pairDiff,
    });
  }

  // Emit unpaired incoming additions
  for (let ii = 0; ii < incAdded.length; ii += 1) {
    if (matchedIncAdd.has(ii)) continue;
    const inc = incAdded[ii];
    const pairDiff = findPairDiff(null, inc.sideIndex);
    const anchorId = allocateAnchor(
      pairDiff,
      inc.blockId,
      inc.sideIndex,
      String(inc.node.type ?? "block"),
    );
    pushAddedToSlot(inc.insertAfterBaseIdx, {
      anchorId,
      blockId: inc.blockId,
      status: "added",
      origin: "incoming",
      autoResolved: true,
      autoChoice: "incoming",
      moved: false,
      readonlyLocked: false,
      incoming: inc.node,
      baseIndex: null,
      currentIndex: null,
      incomingIndex: inc.sideIndex,
      pairDiff,
    });
  }

  const headAdds = additionsBySlot.get(-1);
  if (headAdds) blocks.push(...headAdds);

  for (let bIdx = 0; bIdx < normBase.blocks.length; bIdx += 1) {
    const baseNode = normBase.blocks[bIdx];
    const curIdx = baseToCurIdx.get(bIdx) ?? null;
    const incIdx = baseToIncIdx.get(bIdx) ?? null;
    const curNode = curIdx !== null ? normCurrent.blocks[curIdx] : undefined;
    const incNode = incIdx !== null ? normIncoming.blocks[incIdx] : undefined;
    const curRemoved = curIdx === null;
    const incRemoved = incIdx === null;
    const curModified =
      !curRemoved && !areDiffNodesCanonicallyEqual(baseNode, curNode);
    const incModified =
      !incRemoved && !areDiffNodesCanonicallyEqual(baseNode, incNode);
    const curMoved = !curRemoved && curMovedBaseSet.has(bIdx);
    const incMoved = !incRemoved && incMovedBaseSet.has(bIdx);
    const moved = curMoved || incMoved;
    const moveConflict =
      curMoved &&
      incMoved &&
      !sameMoveDestination(
        bIdx,
        curIdx,
        incIdx,
        curToBaseIdx,
        incToBaseIdx,
        normCurrent.blocks.length,
        normIncoming.blocks.length,
      );

    let status: KdocThreeWayBlockStatus;
    let origin: KdocThreeWayOrigin;
    let autoResolved: boolean;
    let autoChoice: KdocThreeWayMergeChoice;

    if (curRemoved && incRemoved) {
      status = "converged";
      origin = "both";
      autoResolved = true;
      autoChoice = "current";
    } else if (curRemoved && !incRemoved) {
      if (incModified || incMoved) {
        status = "conflict";
        origin = "both";
        autoResolved = false;
        autoChoice = "current";
      } else {
        status = "removed";
        origin = "current";
        autoResolved = true;
        autoChoice = "current";
      }
    } else if (!curRemoved && incRemoved) {
      if (curModified || curMoved) {
        status = "conflict";
        origin = "both";
        autoResolved = false;
        autoChoice = "current";
      } else {
        status = "removed";
        origin = "incoming";
        autoResolved = true;
        autoChoice = "incoming";
      }
    } else if (moveConflict) {
      status = "conflict";
      origin = "both";
      autoResolved = false;
      autoChoice = "current";
    } else if (curModified && incModified) {
      const equal = areDiffNodesCanonicallyEqual(curNode, incNode);
      status = equal ? "converged" : "conflict";
      origin = "both";
      autoResolved = equal;
      autoChoice = "current";
    } else if (curModified) {
      status = "modified";
      origin = "current";
      autoResolved = true;
      autoChoice = "current";
    } else if (incModified) {
      status = "modified";
      origin = "incoming";
      autoResolved = true;
      autoChoice = "incoming";
    } else if (curMoved && incMoved) {
      status = "converged";
      origin = "both";
      autoResolved = true;
      autoChoice = "current";
    } else if (curMoved) {
      status = "modified";
      origin = "current";
      autoResolved = true;
      autoChoice = "current";
    } else if (incMoved) {
      status = "modified";
      origin = "incoming";
      autoResolved = true;
      autoChoice = "incoming";
    } else {
      status = "unchanged";
      origin = "none";
      autoResolved = true;
      autoChoice = "current";
    }

    const pairDiff = findPairDiff(curIdx, incIdx);
    const blockId =
      extractNodeId(curNode) ??
      extractNodeId(incNode) ??
      extractNodeId(baseNode);
    const readonlyViolation = detectReadonlyViolation(
      blockId,
      baseNode,
      curNode,
      incNode,
      incModified,
      incRemoved,
      incMoved,
      readonlySet,
      basePerms,
      curPerms,
    );
    const readonlyLocked = readonlyViolation !== undefined;
    if (readonlyLocked && autoChoice === "incoming") {
      autoChoice = "current";
    }
    const anchorId = allocateAnchor(
      pairDiff,
      blockId,
      bIdx,
      String(baseNode.type ?? "block"),
    );

    blocks.push({
      anchorId,
      blockId,
      status,
      origin,
      autoResolved,
      autoChoice,
      moved,
      readonlyLocked,
      ...(readonlyViolation ? { readonlyViolation } : {}),
      base: baseNode,
      ...(curNode ? { current: curNode } : {}),
      ...(incNode ? { incoming: incNode } : {}),
      baseIndex: bIdx,
      currentIndex: curIdx,
      incomingIndex: incIdx,
      pairDiff,
    });

    const tailAdds = additionsBySlot.get(bIdx);
    if (tailAdds) blocks.push(...tailAdds);
  }

  const conflictAnchorIds: string[] = [];
  const autoMergedAnchorIds: string[] = [];
  const readonlyViolationAnchorIds: string[] = [];
  const stats: KdocThreeWayDiffStats = {
    total: blocks.length,
    unchanged: 0,
    added: 0,
    removed: 0,
    modified: 0,
    moved: 0,
    converged: 0,
    conflict: 0,
    autoMerged: 0,
    readonlyViolations: 0,
  };

  for (const blk of blocks) {
    stats[blk.status] += 1;
    if (blk.moved) stats.moved += 1;
    if (blk.status === "conflict") {
      conflictAnchorIds.push(blk.anchorId);
    } else if (
      blk.autoResolved &&
      blk.status !== "unchanged" &&
      !blk.readonlyLocked
    ) {
      autoMergedAnchorIds.push(blk.anchorId);
      stats.autoMerged += 1;
    }
    if (blk.readonlyLocked) {
      readonlyViolationAnchorIds.push(blk.anchorId);
      stats.readonlyViolations += 1;
    }
  }

  return {
    blocks,
    conflictAnchorIds,
    autoMergedAnchorIds,
    readonlyViolationAnchorIds,
    stats,
    twoWayDiff,
  };
}

export function mergeKdocThreeWay(
  base: KdocThreeWaySideInput,
  current: KdocThreeWaySideInput,
  incoming: KdocThreeWaySideInput,
  threeWayResult: KdocThreeWayDiffResult,
  decisions: KdocThreeWayMergeDecisions = {},
  options?: KdocThreeWayMergeOptions,
): KDocDocument {
  const unresolvedPolicy = options?.unresolvedConflictPolicy ?? "throw";
  const rawBase = extractRawKdocBlocks(base);
  const rawCurrent = extractRawKdocBlocks(current);
  const rawIncoming = extractRawKdocBlocks(incoming);

  const unresolved: string[] = [];
  const chosenByBlock = new Map<
    KdocThreeWayBlockDiff,
    KdocThreeWayMergeChoice
  >();

  for (const blk of threeWayResult.blocks) {
    let choice: KdocThreeWayMergeChoice;
    if (blk.status === "conflict") {
      const explicit = decisions[blk.anchorId];
      if (explicit) {
        choice = explicit;
      } else if (unresolvedPolicy === "throw") {
        unresolved.push(blk.anchorId);
        continue;
      } else {
        choice = unresolvedPolicy;
      }
    } else {
      choice = blk.autoChoice;
    }
    if (blk.readonlyLocked && choice === "incoming") {
      throw new Error(
        `mergeKdocThreeWay cannot apply incoming change to readonly locked block '${blk.readonlyViolation?.blockId ?? blk.blockId ?? blk.anchorId}'`,
      );
    }
    chosenByBlock.set(blk, choice);
  }

  if (unresolved.length > 0) {
    throw new Error(
      `mergeKdocThreeWay has unresolved conflicts: ${unresolved.join(", ")}`,
    );
  }

  const pickNode = (
    blk: KdocThreeWayBlockDiff,
    choice: KdocThreeWayMergeChoice,
  ): KDocNode | null => {
    if (choice === "incoming") {
      return resolveSideNode(rawIncoming, blk.incomingIndex, blk.incoming);
    }
    if (choice === "base") {
      return resolveSideNode(rawBase, blk.baseIndex, blk.base);
    }
    return resolveSideNode(rawCurrent, blk.currentIndex, blk.current);
  };

  interface PlacedItem {
    node: KDocNode;
    baseIndex: number | null;
    currentIndex: number | null;
    incomingIndex: number | null;
    insertedSlot?: number;
  }

  const curMovedSet = computeMovedBaseIndicesFromBlocks(
    threeWayResult.blocks,
    "currentIndex",
  );
  const incMovedSet = computeMovedBaseIndicesFromBlocks(
    threeWayResult.blocks,
    "incomingIndex",
  );
  const incToBase = new Map<number, number>();
  for (const blk of threeWayResult.blocks) {
    if (blk.baseIndex !== null && blk.incomingIndex !== null) {
      incToBase.set(blk.incomingIndex, blk.baseIndex);
    }
  }

  const curSpine: PlacedItem[] = [];
  const repositionedBase: PlacedItem[] = [];
  const repositionedIncoming: PlacedItem[] = [];

  for (const blk of threeWayResult.blocks) {
    const choice = chosenByBlock.get(blk)!;
    const node = pickNode(blk, choice);
    if (!node) continue;

    const curMoved = blk.baseIndex !== null && curMovedSet.has(blk.baseIndex);
    const incMoved = blk.baseIndex !== null && incMovedSet.has(blk.baseIndex);
    const isIncomingAdded =
      blk.baseIndex === null &&
      blk.currentIndex === null &&
      blk.incomingIndex !== null;

    const item: PlacedItem = {
      node,
      baseIndex: blk.baseIndex,
      currentIndex: blk.currentIndex,
      incomingIndex: blk.incomingIndex,
    };

    if (isIncomingAdded) {
      repositionedIncoming.push(item);
    } else if (
      blk.baseIndex !== null &&
      blk.incomingIndex !== null &&
      ((incMoved && !curMoved && !blk.readonlyLocked) ||
        (curMoved && incMoved && choice === "incoming" && !blk.readonlyLocked))
    ) {
      repositionedIncoming.push(item);
    } else if (
      blk.baseIndex !== null &&
      choice === "base" &&
      curMoved &&
      incMoved
    ) {
      repositionedBase.push(item);
    } else if (blk.currentIndex !== null) {
      curSpine.push(item);
    } else if (blk.baseIndex !== null) {
      repositionedBase.push(item);
    } else {
      repositionedIncoming.push(item);
    }
  }

  curSpine.sort((a, b) => (a.currentIndex ?? 0) - (b.currentIndex ?? 0));

  // Re-insert base-ordered items (restored deletes and conflicting moves resolved to "base")
  repositionedBase.sort((a, b) => (a.baseIndex ?? 0) - (b.baseIndex ?? 0));
  for (const item of repositionedBase) {
    const targetBase = item.baseIndex ?? Number.POSITIVE_INFINITY;
    let insertAt = curSpine.length;
    for (let i = 0; i < curSpine.length; i += 1) {
      const b = curSpine[i].baseIndex;
      if (b !== null && b > targetBase) {
        insertAt = i;
        break;
      }
    }
    curSpine.splice(insertAt, 0, item);
  }

  // Insert incoming-only additions and incoming-moved blocks relative to incoming anchor
  repositionedIncoming.sort(
    (a, b) => (a.incomingIndex ?? 0) - (b.incomingIndex ?? 0),
  );
  const slotCursorCount = new Map<number, number>();
  for (const item of repositionedIncoming) {
    const incIdx = item.incomingIndex ?? 0;
    const prevBase = computeInsertAfterBaseIdx(
      incIdx,
      incToBase,
      item.baseIndex ?? undefined,
    );
    item.insertedSlot = prevBase;
    let insertAt = 0;
    if (prevBase !== -1) {
      const anchorPos = curSpine.findIndex((x) => x.baseIndex === prevBase);
      if (anchorPos !== -1) {
        insertAt = anchorPos + 1;
      } else {
        // Fallback: place before first surviving block whose baseIndex > prevBase
        insertAt = curSpine.length;
        for (let i = 0; i < curSpine.length; i += 1) {
          const b = curSpine[i].baseIndex;
          if (b !== null && b > prevBase) {
            insertAt = i;
            break;
          }
        }
      }
    }
    const alreadyInSlot = slotCursorCount.get(prevBase) ?? 0;
    while (
      insertAt < curSpine.length &&
      curSpine[insertAt].insertedSlot === prevBase
    ) {
      insertAt += 1;
    }
    slotCursorCount.set(prevBase, alreadyInSlot + 1);
    curSpine.splice(insertAt, 0, item);
  }

  const content = deduplicateTreeIdsAndOccurrences(
    curSpine.map((item) => item.node),
  );
  const candidate: KDocDocument = {
    schema: "kdoc",
    version: 1,
    type: "document",
    content,
  };

  const validated = validateKdocDocument(candidate);
  if (!validated.ok) {
    const summary = validated.issues
      .slice(0, 8)
      .map((i) => `${i.path || "/"} [${i.code}] ${i.message}`)
      .join("; ");
    throw new Error(
      `mergeKdocThreeWay produced invalid KDoc V1 document: ${summary}`,
    );
  }
  return validated.value;
}
