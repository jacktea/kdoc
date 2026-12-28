import {
  validateKdocDocument,
  type KDocDocument,
  type KDocNode,
} from "./index.ts";
import {
  resolveBlockPermissions,
  validateBlockPermissionChanges,
  type BlockPermissionBits,
  type BlockPermissionConfig,
  type BlockPermissionOverride,
  type KdocStructureConstraint,
  type KdocStructureInsertContext,
  type KdocStructureViolation,
  type PermissionViolation,
} from "./permissions.ts";

const KDOC_ID_RE = /^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/;
const INLINE_HOST_BLOCK_TYPES = new Set(["paragraph", "heading", "codeBlock"]);

export interface ComposeSourceInput {
  /** 本次组装内的唯一源标识（同一模块被多次复用时须不同）。 */
  sourceId: string;
  documentId: string;
  /** 传入时表示固定基线版本，该源下全部块自动强制 readonly。 */
  revision?: number;
  readOnly?: boolean;
  document: KDocDocument;
  blockPermissions?: BlockPermissionConfig;
  /** 可选模块头部平铺 section（通常为 h1/h2 标题段），标记为合成头不写回源正文。 */
  headerSection?: KDocNode;
  headingOffset?: number;
  /** 默认 false：阻断跨 sourceId 拖拽移动与边界合并。 */
  allowCrossBoundaryMove?: boolean;
}

export interface ComposeSourceMappingEntry {
  sourceId: string;
  documentId: string;
  originalBlockId: string;
  revision?: number;
  headingOffset: number;
  isSyntheticHeader?: boolean;
  readOnly: boolean;
  /** 仅针对标题节点记录原始层级，确保发生 clamp(1..6) 后拆解仍无损还原。 */
  originalHeadingLevel?: number;
}

export interface ComposeSourceMeta {
  sourceId: string;
  documentId: string;
  revision?: number;
  readOnly: boolean;
  headingOffset: number;
  allowCrossBoundaryMove: boolean;
  headerBlockId?: string;
  rootBlockIds: string[];
  rootInsertChild?: boolean;
  allowsHeadInsert?: boolean;
  allowsTailInsert?: boolean;
}

export interface ComposeSourceMap {
  version: 1;
  sources: ReadonlyArray<ComposeSourceMeta>;
  /** compositeBlockId -> 原始归属映射 */
  byCompositeId: Readonly<Record<string, ComposeSourceMappingEntry>>;
  /** `${sourceId}::${originalBlockId}` -> compositeBlockId */
  bySourceKey: Readonly<Record<string, string>>;
}

export type BoundaryInsertPolicy =
  "previous" | "next" | "previous_fallback_next" | "reject";

export interface ComposeKdocOptions {
  boundaryInsertPolicy?: BoundaryInsertPolicy;
}

export interface ComposeKdocResult {
  document: KDocDocument;
  sourceMap: ComposeSourceMap;
  permissionPolicy: BlockPermissionConfig;
  structureConstraint: KdocStructureConstraint;
}

export interface DecomposeSourceResult {
  sourceId: string;
  documentId: string;
  revision?: number;
  document: KDocDocument;
  changed: boolean;
  insertedBlockIds: string[];
  violations: PermissionViolation[];
}

export interface DecomposeKdocOptions {
  attachTo?: BoundaryInsertPolicy;
  validateWithPolicy?: Readonly<Record<string, BlockPermissionConfig>>;
  baseDocuments?: Readonly<Record<string, KDocDocument>>;
}

export interface DecomposeKdocResult {
  ok: boolean;
  sources: DecomposeSourceResult[];
  unassignedBlockIds: string[];
  violations: PermissionViolation[];
}

function clampHeadingLevel(level: number): number {
  if (!Number.isFinite(level)) return 2;
  return Math.max(1, Math.min(6, Math.trunc(level)));
}

function normalizeHeadingOffset(offset: number | undefined): number {
  if (typeof offset !== "number" || !Number.isFinite(offset)) return 0;
  return Math.trunc(offset);
}

/** 零依赖确定性短哈希（双 32-bit FNV-1a，输出 16 位十六进制字符串）。 */
function fnv1a64Hex(input: string): string {
  let h1 = 0x811c9dc5;
  let h2 = 0x050c5d1f;
  for (let i = 0; i < input.length; i += 1) {
    const ch = input.charCodeAt(i);
    h1 ^= ch;
    h1 = Math.imul(h1, 0x01000193) >>> 0;
    h2 ^= ch ^ ((i + 1) & 0xff);
    h2 = Math.imul(h2, 0x85ebca6b) >>> 0;
  }
  return h1.toString(16).padStart(8, "0") + h2.toString(16).padStart(8, "0");
}

function sanitizeIdPart(raw: string): string {
  const cleaned = raw.replace(/[^A-Za-z0-9_-]+/g, "_").replace(/^_+|_+$/g, "");
  return cleaned || "blk";
}

function allocateCompositeId(
  originalId: string,
  sourceId: string,
  usedIds: Set<string>,
): string {
  if (KDOC_ID_RE.test(originalId) && !usedIds.has(originalId)) {
    usedIds.add(originalId);
    return originalId;
  }

  let base = `${sanitizeIdPart(sourceId)}__${sanitizeIdPart(originalId)}`;
  if (!/^[A-Za-z0-9]/.test(base)) {
    base = `b_${base}`;
  }
  if (base.length <= 128 && KDOC_ID_RE.test(base) && !usedIds.has(base)) {
    usedIds.add(base);
    return base;
  }

  const hash = fnv1a64Hex(`${sourceId}::${originalId}`);
  const maxPrefixLen = 128 - 1 - hash.length;
  const prefix = base.slice(0, maxPrefixLen).replace(/[_-]+$/, "") || "b";
  let candidate = `${prefix}_${hash}`;
  if (!/^[A-Za-z0-9]/.test(candidate)) {
    candidate = `b_${candidate}`.slice(0, 128);
  }
  let attempt = 2;
  while (usedIds.has(candidate)) {
    const suffix = `_${hash}_${attempt}`;
    const trimmed =
      base.slice(0, Math.max(1, 128 - suffix.length)).replace(/[_-]+$/, "") ||
      "b";
    candidate = `${trimmed}${suffix}`;
    attempt += 1;
  }
  usedIds.add(candidate);
  return candidate;
}

function cloneNodeWithTransform(
  node: KDocNode,
  visit: (cloned: KDocNode, original: KDocNode) => KDocNode,
): KDocNode {
  const cloned: KDocNode = { ...node };
  if (node.attrs) {
    cloned.attrs = structuredClone(node.attrs);
  }
  if (node.marks) {
    cloned.marks = structuredClone(node.marks);
  }
  if (Array.isArray(node.content)) {
    cloned.content = node.content.map((child) =>
      cloneNodeWithTransform(child, visit),
    );
  }
  return visit(cloned, node);
}

function readNodeType(node: unknown): string {
  if (!node || typeof node !== "object") return "";
  const rec = node as { type?: unknown };
  if (typeof rec.type === "string") return rec.type;
  if (rec.type && typeof rec.type === "object") {
    const name = (rec.type as { name?: unknown }).name;
    if (typeof name === "string") return name;
  }
  return "";
}

function readNodeId(node: unknown): string | null {
  if (!node || typeof node !== "object") return null;
  const rec = node as { id?: unknown; attrs?: unknown };
  if (typeof rec.id === "string" && rec.id.length > 0) return rec.id;
  if (rec.attrs && typeof rec.attrs === "object") {
    const attrId = (rec.attrs as { id?: unknown }).id;
    if (typeof attrId === "string" && attrId.length > 0) return attrId;
  }
  return null;
}

function readNodeChildren(node: unknown): unknown[] {
  if (!node || typeof node !== "object") return [];
  const rec = node as {
    content?: unknown;
    childCount?: unknown;
    child?: (i: number) => unknown;
  };
  if (Array.isArray(rec.content)) return rec.content;
  if (typeof rec.childCount === "number" && typeof rec.child === "function") {
    const out: unknown[] = [];
    for (let i = 0; i < rec.childCount; i += 1) {
      out.push(rec.child(i));
    }
    return out;
  }
  if (rec.content && typeof rec.content === "object") {
    const pmFragment = rec.content as {
      childCount?: unknown;
      child?: (i: number) => unknown;
    };
    if (
      typeof pmFragment.childCount === "number" &&
      typeof pmFragment.child === "function"
    ) {
      const out: unknown[] = [];
      for (let i = 0; i < pmFragment.childCount; i += 1) {
        out.push(pmFragment.child(i));
      }
      return out;
    }
  }
  return [];
}

function readNodeSourceId(
  node: unknown,
  byCompositeId: Readonly<Record<string, ComposeSourceMappingEntry>>,
): string | null {
  const id = readNodeId(node);
  if (!id) return null;
  return byCompositeId[id]?.sourceId ?? null;
}

function isSyntheticHeaderNode(
  node: unknown,
  byCompositeId: Readonly<Record<string, ComposeSourceMappingEntry>>,
): boolean {
  const id = readNodeId(node);
  if (!id) return false;
  return byCompositeId[id]?.isSyntheticHeader === true;
}

function resolveSourceRootInsertChild(
  config: BlockPermissionConfig | undefined,
  effectiveReadOnly: boolean,
): boolean {
  if (effectiveReadOnly) return false;
  if (!config) return true;
  if (typeof config.documentRoot?.insertChild === "boolean") {
    return config.documentRoot.insertChild;
  }
  if (config.defaultPermission === "readonly") return false;
  if (config.defaultPermission === "editable") return true;
  if (
    config.defaultPermission &&
    typeof config.defaultPermission === "object" &&
    typeof config.defaultPermission.insertChild === "boolean"
  ) {
    return config.defaultPermission.insertChild;
  }
  return true;
}

function setInsertEdgeBit(
  mergedBlocks: Record<string, BlockPermissionOverride>,
  blockId: string,
  side: "before" | "after",
  value: boolean,
): void {
  const current = mergedBlocks[blockId];
  if (current === "readonly" && value === false) {
    return;
  }
  let next: Partial<BlockPermissionBits>;
  if (current === "readonly") {
    next = {
      edit: false,
      delete: false,
      move: false,
      insertBefore: false,
      insertAfter: false,
      insertChild: false,
    };
  } else if (current === "editable") {
    next = {
      edit: true,
      delete: true,
      move: true,
      insertBefore: true,
      insertAfter: true,
      insertChild: true,
    };
  } else if (current && typeof current === "object") {
    next = { ...current };
  } else {
    next = {};
  }
  if (side === "before") {
    next.insertBefore = value;
  } else {
    next.insertAfter = value;
  }
  setOwnEntry(mergedBlocks, blockId, next);
}

interface BoundaryInsertResolution {
  ownerSourceId: string | null;
  ambiguous: boolean;
  reason?: string;
}

function resolveBoundaryInsertOwner(params: {
  prevSourceId: string | null;
  nextSourceId: string | null;
  rightIsSyntheticHeader: boolean;
  policy: BoundaryInsertPolicy | undefined;
  prevAllowsTail: boolean;
  nextAllowsHead: boolean;
}): BoundaryInsertResolution {
  const {
    prevSourceId,
    nextSourceId,
    rightIsSyntheticHeader,
    policy,
    prevAllowsTail,
    nextAllowsHead,
  } = params;
  const canGoPrev = Boolean(prevSourceId) && prevAllowsTail;
  const canGoNext =
    Boolean(nextSourceId) && !rightIsSyntheticHeader && nextAllowsHead;

  if (policy === "reject") {
    return {
      ownerSourceId: null,
      ambiguous: false,
      reason: "Inserting at source boundary is rejected",
    };
  }
  if (policy === "previous") {
    return canGoPrev
      ? { ownerSourceId: prevSourceId, ambiguous: false }
      : {
          ownerSourceId: null,
          ambiguous: false,
          reason: "Previous source does not accept boundary insertion",
        };
  }
  if (policy === "next") {
    return canGoNext
      ? { ownerSourceId: nextSourceId, ambiguous: false }
      : {
          ownerSourceId: null,
          ambiguous: false,
          reason: rightIsSyntheticHeader
            ? "Cannot insert above a source's synthetic header"
            : "Next source does not accept boundary insertion",
        };
  }
  if (policy === "previous_fallback_next") {
    if (canGoPrev) {
      return { ownerSourceId: prevSourceId, ambiguous: false };
    }
    if (canGoNext) {
      return { ownerSourceId: nextSourceId, ambiguous: false };
    }
    return {
      ownerSourceId: null,
      ambiguous: false,
      reason: rightIsSyntheticHeader
        ? "Previous source is read-only and cannot insert above next source's synthetic header"
        : "Neither adjacent source accepts boundary insertion",
    };
  }

  if (canGoPrev && !canGoNext) {
    return { ownerSourceId: prevSourceId, ambiguous: false };
  }
  if (!canGoPrev && canGoNext) {
    return { ownerSourceId: nextSourceId, ambiguous: false };
  }
  if (canGoPrev && canGoNext) {
    return {
      ownerSourceId: null,
      ambiguous: true,
      reason: "New block at source boundary has ambiguous ownership",
    };
  }
  return {
    ownerSourceId: null,
    ambiguous: false,
    reason: "Adjacent sources are read-only or forbid boundary insertion",
  };
}

function validateTopLevelSourceOrderAndHeaders(
  topChildren: readonly unknown[],
  sourceMap: ComposeSourceMap,
  byCompositeId: Readonly<Record<string, ComposeSourceMappingEntry>>,
): KdocStructureViolation[] {
  const violations: KdocStructureViolation[] = [];
  const sourceById = new Map<string, ComposeSourceMeta>();
  for (const meta of sourceMap.sources) {
    sourceById.set(meta.sourceId, meta);
  }
  const isCrossBoundaryBlocked = (sourceId: string): boolean =>
    !(sourceById.get(sourceId)?.allowCrossBoundaryMove ?? false);

  const topSourceIds: (string | null)[] = topChildren.map((child) =>
    readNodeSourceId(child, byCompositeId),
  );
  const seenRange = new Map<string, { first: number; last: number }>();
  const headerIndexBySource = new Map<string, number>();

  topChildren.forEach((child, idx) => {
    const id = readNodeId(child);
    const entry = id ? byCompositeId[id] : undefined;
    if (!entry) return;
    if (entry.isSyntheticHeader) {
      const expectedHeaderId = sourceById.get(entry.sourceId)?.headerBlockId;
      if (expectedHeaderId === undefined || id === expectedHeaderId) {
        headerIndexBySource.set(entry.sourceId, idx);
      }
    }
    const current = seenRange.get(entry.sourceId);
    if (!current) {
      seenRange.set(entry.sourceId, { first: idx, last: idx });
    } else {
      current.last = idx;
    }
  });

  // 1. 同源非合成头块不得出现在自身合成头之前
  for (let i = 0; i < topChildren.length; i += 1) {
    const id = readNodeId(topChildren[i]);
    const entry = id ? byCompositeId[id] : undefined;
    if (!entry || entry.isSyntheticHeader) continue;
    const hdrIdx = headerIndexBySource.get(entry.sourceId);
    if (hdrIdx !== undefined && i < hdrIdx) {
      violations.push({
        code: "synthetic_header_misplaced",
        blockId: id,
        path: `/content/${i}`,
        message: `Block '${id}' of source '${entry.sourceId}' cannot appear before its synthetic header`,
      });
    }
  }

  // 2. 跨源交错校验
  for (const [sourceId, range] of seenRange.entries()) {
    if (!isCrossBoundaryBlocked(sourceId)) continue;
    for (let i = range.first; i <= range.last; i += 1) {
      const otherSourceId = topSourceIds[i];
      if (otherSourceId && otherSourceId !== sourceId) {
        const offendingId = readNodeId(topChildren[i]);
        violations.push({
          code: "cross_boundary_move_forbidden",
          blockId: offendingId,
          path: `/content/${i}`,
          message: `Source '${sourceId}' blocks cannot be interleaved with source '${otherSourceId}'`,
        });
      }
    }
  }

  // 3. 整源换序校验（受保护源顶层起始索引须按 sourceMap.sources 顺序严格递增）
  let maxPrevFirst = -1;
  let maxPrevSourceId = "";
  for (const meta of sourceMap.sources) {
    if (!isCrossBoundaryBlocked(meta.sourceId)) continue;
    const range = seenRange.get(meta.sourceId);
    if (!range) continue;
    if (range.first <= maxPrevFirst) {
      const offendingId = readNodeId(topChildren[range.first]);
      violations.push({
        code: "cross_boundary_move_forbidden",
        blockId: offendingId,
        path: `/content/${range.first}`,
        message: `Source '${meta.sourceId}' cannot be reordered before source '${maxPrevSourceId}'`,
      });
    } else {
      maxPrevFirst = range.first;
      maxPrevSourceId = meta.sourceId;
    }
  }

  return violations;
}

function setOwnEntry<T>(
  record: Record<string, T>,
  key: string,
  value: T,
): void {
  Object.defineProperty(record, key, {
    value,
    enumerable: true,
    writable: true,
    configurable: true,
  });
}

function canonicalJson(value: unknown): string {
  if (value === null || typeof value !== "object") {
    return JSON.stringify(value);
  }
  if (Array.isArray(value)) {
    return "[" + value.map(canonicalJson).join(",") + "]";
  }
  const obj = value as Record<string, unknown>;
  const keys = Object.keys(obj).sort();
  return (
    "{" +
    keys
      .filter((key) => obj[key] !== undefined)
      .map((key) => JSON.stringify(key) + ":" + canonicalJson(obj[key]))
      .join(",") +
    "}"
  );
}

function createComposeStructureConstraint(
  sourceMap: ComposeSourceMap,
  boundaryInsertPolicy: BoundaryInsertPolicy | undefined,
): KdocStructureConstraint {
  const sourceById = new Map<string, ComposeSourceMeta>();
  for (const meta of sourceMap.sources) {
    sourceById.set(meta.sourceId, meta);
  }
  const { byCompositeId } = sourceMap;

  const isSourceReadOnly = (sourceId: string): boolean =>
    sourceById.get(sourceId)?.readOnly ?? true;

  const isSourceRootWritable = (sourceId: string): boolean => {
    const meta = sourceById.get(sourceId);
    if (!meta || meta.readOnly) return false;
    return meta.rootInsertChild !== false;
  };

  const sourceAllowsTail = (sourceId: string | null): boolean => {
    if (!sourceId) return false;
    const meta = sourceById.get(sourceId);
    if (!meta || meta.readOnly || meta.rootInsertChild === false) return false;
    return meta.allowsTailInsert !== false;
  };

  const sourceAllowsHead = (sourceId: string | null): boolean => {
    if (!sourceId) return false;
    const meta = sourceById.get(sourceId);
    if (!meta || meta.readOnly || meta.rootInsertChild === false) return false;
    return meta.allowsHeadInsert !== false;
  };

  const isCrossBoundaryBlocked = (sourceId: string): boolean =>
    !(sourceById.get(sourceId)?.allowCrossBoundaryMove ?? false);

  return {
    canInsertAt(ctx: KdocStructureInsertContext) {
      const parentType = ctx.parentType;
      const candidateSourceId = readNodeSourceId(
        ctx.candidateNode,
        byCompositeId,
      );

      if (parentType === "doc" || parentType === "document") {
        const topChildren = readNodeChildren(ctx.doc);
        const clampedIndex = Math.max(
          0,
          Math.min(topChildren.length, ctx.index),
        );
        const leftNode =
          clampedIndex > 0 ? topChildren[clampedIndex - 1] : undefined;
        const rightNode =
          clampedIndex < topChildren.length
            ? topChildren[clampedIndex]
            : undefined;
        const leftSourceId = leftNode
          ? readNodeSourceId(leftNode, byCompositeId)
          : null;
        const rightSourceId = rightNode
          ? readNodeSourceId(rightNode, byCompositeId)
          : null;
        const rightIsHeader = rightNode
          ? isSyntheticHeaderNode(rightNode, byCompositeId)
          : false;

        if (candidateSourceId && isCrossBoundaryBlocked(candidateSourceId)) {
          if (rightIsHeader && rightSourceId === candidateSourceId) {
            return {
              allowed: false,
              code: "synthetic_header_misplaced",
              reason: `Cannot insert block of source '${candidateSourceId}' above its synthetic header`,
            };
          }
          const matchesLeft = leftSourceId === candidateSourceId;
          const matchesRight = rightSourceId === candidateSourceId;
          if (!matchesLeft && !matchesRight) {
            return {
              allowed: false,
              code: "cross_boundary_move_forbidden",
              reason: `Block from source '${candidateSourceId}' cannot cross source boundaries`,
            };
          }
          return true;
        }

        if (leftSourceId && rightSourceId && leftSourceId === rightSourceId) {
          if (rightIsHeader) {
            return {
              allowed: false,
              code: "synthetic_header_misplaced",
              reason: `Cannot insert above synthetic header for source '${rightSourceId}'`,
            };
          }
          if (
            isSourceReadOnly(leftSourceId) ||
            !isSourceRootWritable(leftSourceId)
          ) {
            return {
              allowed: false,
              code: "readonly_source_insert_forbidden",
              reason: `Source '${leftSourceId}' is read-only`,
            };
          }
          return true;
        }

        // 两源交界处或文档最外侧：统一调用边界归属判定
        const resolution = resolveBoundaryInsertOwner({
          prevSourceId: leftSourceId,
          nextSourceId: rightSourceId,
          rightIsSyntheticHeader: rightIsHeader,
          policy: boundaryInsertPolicy,
          prevAllowsTail: sourceAllowsTail(leftSourceId),
          nextAllowsHead: sourceAllowsHead(rightSourceId),
        });
        if (!resolution.ownerSourceId) {
          return {
            allowed: false,
            code: "boundary_insert_forbidden",
            reason:
              resolution.reason ?? "Inserting at source boundary is forbidden",
          };
        }
        return true;
      }

      // 非顶层容器插入
      const parentEntry = ctx.parentId
        ? byCompositeId[ctx.parentId]
        : undefined;
      if (parentEntry) {
        if (parentEntry.readOnly || parentEntry.isSyntheticHeader) {
          return {
            allowed: false,
            code: "readonly_source_insert_forbidden",
            reason: `Container '${ctx.parentId}' belongs to a read-only source or synthetic header`,
          };
        }
        if (
          candidateSourceId &&
          candidateSourceId !== parentEntry.sourceId &&
          (isCrossBoundaryBlocked(candidateSourceId) ||
            isCrossBoundaryBlocked(parentEntry.sourceId))
        ) {
          return {
            allowed: false,
            code: "cross_boundary_move_forbidden",
            reason: `Cannot move or merge block from '${candidateSourceId}' into '${parentEntry.sourceId}'`,
          };
        }
      }
      return true;
    },

    validateStructure(doc: unknown): KdocStructureViolation[] {
      const violations: KdocStructureViolation[] = [];
      const topChildren = readNodeChildren(doc);

      // 1. 检查全树：合成头错位 + 非顶层跨源归属冲突
      const walkSubtree = (
        node: unknown,
        path: string,
        ancestorSourceIds: readonly string[],
        depth: number,
        syntheticHeaderRootId: string | null,
      ) => {
        const type = readNodeType(node);
        const id = readNodeId(node);
        const entry = id ? byCompositeId[id] : undefined;

        let nextSyntheticHeaderRootId = syntheticHeaderRootId;
        if (entry) {
          const expectedHeaderRootId = sourceById.get(
            entry.sourceId,
          )?.headerBlockId;
          if (entry.isSyntheticHeader) {
            const isHeaderRoot =
              expectedHeaderRootId !== undefined && id === expectedHeaderRootId;
            if (isHeaderRoot) {
              if (depth > 0) {
                violations.push({
                  code: "synthetic_header_misplaced",
                  blockId: id,
                  path,
                  message: `Synthetic header '${id}' must remain at the document top level`,
                });
              } else {
                nextSyntheticHeaderRootId = id;
              }
            } else if (syntheticHeaderRootId !== expectedHeaderRootId) {
              violations.push({
                code: "synthetic_header_misplaced",
                blockId: id,
                path,
                message: `Synthetic header child '${id}' must remain inside '${expectedHeaderRootId ?? "header"}'`,
              });
            }
          }
          for (const ancSourceId of ancestorSourceIds) {
            if (
              ancSourceId !== entry.sourceId &&
              (isCrossBoundaryBlocked(entry.sourceId) ||
                isCrossBoundaryBlocked(ancSourceId))
            ) {
              violations.push({
                code: "cross_boundary_move_forbidden",
                blockId: id,
                path,
                message: `Block '${id}' from source '${entry.sourceId}' cannot be nested under source '${ancSourceId}'`,
              });
              break;
            }
          }
        }

        if (INLINE_HOST_BLOCK_TYPES.has(type)) return;
        const nextAncestors = entry
          ? [...ancestorSourceIds, entry.sourceId]
          : ancestorSourceIds;
        const children = readNodeChildren(node);
        children.forEach((child, idx) =>
          walkSubtree(
            child,
            `${path}/content/${idx}`,
            nextAncestors,
            depth + 1,
            nextSyntheticHeaderRootId,
          ),
        );
      };

      topChildren.forEach((child, idx) =>
        walkSubtree(child, `/content/${idx}`, [], 0, null),
      );

      // 2. 检查顶层源区间交错、整源换序与合成头顺序
      violations.push(
        ...validateTopLevelSourceOrderAndHeaders(
          topChildren,
          sourceMap,
          byCompositeId,
        ),
      );

      // 3. 统一检查所有未知顶层新块的归属合法性（与 canInsertAt / decomposeKdocDocument 口径一致）
      const topSourceIds: (string | null)[] = topChildren.map((child) =>
        readNodeSourceId(child, byCompositeId),
      );
      for (let i = 0; i < topChildren.length; i += 1) {
        if (topSourceIds[i] !== null) continue;
        let leftSource: string | null = null;
        for (let l = i - 1; l >= 0; l -= 1) {
          if (topSourceIds[l]) {
            leftSource = topSourceIds[l];
            break;
          }
        }
        let rightSource: string | null = null;
        let rightIsHeader = false;
        for (let r = i + 1; r < topSourceIds.length; r += 1) {
          if (topSourceIds[r]) {
            rightSource = topSourceIds[r];
            rightIsHeader = isSyntheticHeaderNode(
              topChildren[r],
              byCompositeId,
            );
            break;
          }
        }
        if (leftSource && rightSource && leftSource === rightSource) {
          if (rightIsHeader) {
            violations.push({
              code: "synthetic_header_misplaced",
              blockId: readNodeId(topChildren[i]),
              path: `/content/${i}`,
              message: `New block cannot be placed above synthetic header of source '${rightSource}'`,
            });
          } else if (
            isSourceReadOnly(leftSource) ||
            !isSourceRootWritable(leftSource)
          ) {
            violations.push({
              code: "readonly_source_insert_forbidden",
              blockId: readNodeId(topChildren[i]),
              path: `/content/${i}`,
              message: `Source '${leftSource}' is read-only`,
            });
          }
          continue;
        }
        const resolution = resolveBoundaryInsertOwner({
          prevSourceId: leftSource,
          nextSourceId: rightSource,
          rightIsSyntheticHeader: rightIsHeader,
          policy: boundaryInsertPolicy,
          prevAllowsTail: sourceAllowsTail(leftSource),
          nextAllowsHead: sourceAllowsHead(rightSource),
        });
        if (!resolution.ownerSourceId) {
          violations.push({
            code: "boundary_insert_forbidden",
            blockId: readNodeId(topChildren[i]),
            path: `/content/${i}`,
            message:
              resolution.reason ??
              "New top-level block is not allowed at a source boundary",
          });
        }
      }

      return violations;
    },
  };
}

/**
 * 将多篇独立 KDoc 文档复合组装为单篇顶层平铺 `section` / `block` 的复合文档，
 * 同时生成确定性防冲突双向 `sourceMap`、合成权限策略与跨源结构约束。
 */
export function composeKdocDocuments(
  sources: readonly ComposeSourceInput[],
  options?: ComposeKdocOptions,
): ComposeKdocResult {
  const usedIds = new Set<string>();
  const seenSourceIds = new Set<string>();
  const byCompositeId: Record<string, ComposeSourceMappingEntry> = {};
  const bySourceKey: Record<string, string> = {};
  const sourceMetas: ComposeSourceMeta[] = [];
  const compositeContent: KDocNode[] = [];
  const mergedBlocks: Record<string, BlockPermissionOverride> = {};

  const boundaryInsertPolicy = options?.boundaryInsertPolicy;
  let anyRootWritable = false;

  for (const source of sources) {
    if (!source.sourceId || typeof source.sourceId !== "string") {
      throw new Error("Compose source must specify a non-empty sourceId");
    }
    if (seenSourceIds.has(source.sourceId)) {
      throw new Error(
        `Duplicate sourceId in compose input: '${source.sourceId}'`,
      );
    }
    seenSourceIds.add(source.sourceId);

    const validated = validateKdocDocument(source.document);
    if (!validated.ok) {
      throw new Error(
        `Invalid KDoc document for source '${source.sourceId}': ${validated.issues[0]?.message ?? "schema error"}`,
      );
    }

    const effectiveReadOnly =
      source.readOnly === true || source.revision !== undefined;
    const sourceRootInsertChild = resolveSourceRootInsertChild(
      source.blockPermissions,
      effectiveReadOnly,
    );
    if (sourceRootInsertChild) {
      anyRootWritable = true;
    }

    const headingOffset = normalizeHeadingOffset(source.headingOffset);
    const allowCrossBoundaryMove = source.allowCrossBoundaryMove === true;
    const sourceResolvedPerms: Record<string, BlockPermissionBits> =
      effectiveReadOnly
        ? {}
        : resolveBlockPermissions(validated.value, source.blockPermissions);

    const firstOrigId = validated.value.content[0]?.id;
    const lastOrigId =
      validated.value.content[validated.value.content.length - 1]?.id;
    const firstBlockPerm = firstOrigId
      ? sourceResolvedPerms[firstOrigId]
      : undefined;
    const lastBlockPerm = lastOrigId
      ? sourceResolvedPerms[lastOrigId]
      : undefined;
    const allowsHeadInsert =
      sourceRootInsertChild &&
      (firstBlockPerm ? firstBlockPerm.insertBefore : true);
    const allowsTailInsert =
      sourceRootInsertChild &&
      (lastBlockPerm ? lastBlockPerm.insertAfter : true);

    let headerBlockId: string | undefined;
    if (source.headerSection) {
      if (source.headerSection.type !== "section") {
        throw new Error(
          `headerSection for source '${source.sourceId}' must be a 'section' node`,
        );
      }
      if (
        !source.headerSection.id ||
        !Array.isArray(source.headerSection.content) ||
        source.headerSection.content.length === 0
      ) {
        throw new Error(
          `headerSection for source '${source.sourceId}' must have an id and non-empty content`,
        );
      }
      const transformedHeader = cloneNodeWithTransform(
        source.headerSection,
        (cloned, original) => {
          if (original.id) {
            const compositeId = allocateCompositeId(
              original.id,
              source.sourceId,
              usedIds,
            );
            cloned.id = compositeId;
            setOwnEntry(byCompositeId, compositeId, {
              sourceId: source.sourceId,
              documentId: source.documentId,
              originalBlockId: original.id,
              ...(source.revision !== undefined
                ? { revision: source.revision }
                : {}),
              headingOffset: 0,
              isSyntheticHeader: true,
              readOnly: true,
            });
            setOwnEntry(
              bySourceKey,
              `${source.sourceId}::${original.id}`,
              compositeId,
            );
            if (original === source.headerSection && sourceRootInsertChild) {
              setOwnEntry(mergedBlocks, compositeId, {
                edit: false,
                delete: false,
                move: false,
                insertBefore: false,
                insertAfter: true,
                insertChild: false,
              });
            } else {
              setOwnEntry(mergedBlocks, compositeId, "readonly");
            }
          }
          return cloned;
        },
      );
      headerBlockId = transformedHeader.id;
      compositeContent.push(transformedHeader);
    }

    const rootBlockIds: string[] = [];
    for (const topNode of validated.value.content) {
      const transformedTop = cloneNodeWithTransform(
        topNode,
        (cloned, original) => {
          let originalHeadingLevel: number | undefined;
          if (original.type === "heading") {
            const rawLevel =
              typeof original.attrs?.level === "number"
                ? original.attrs.level
                : 2;
            originalHeadingLevel = clampHeadingLevel(rawLevel);
            if (headingOffset !== 0) {
              cloned.attrs = {
                ...(cloned.attrs ?? {}),
                level: clampHeadingLevel(originalHeadingLevel + headingOffset),
              };
            }
          }

          if (original.id) {
            const compositeId = allocateCompositeId(
              original.id,
              source.sourceId,
              usedIds,
            );
            cloned.id = compositeId;
            const entry: ComposeSourceMappingEntry = {
              sourceId: source.sourceId,
              documentId: source.documentId,
              originalBlockId: original.id,
              ...(source.revision !== undefined
                ? { revision: source.revision }
                : {}),
              headingOffset,
              readOnly: effectiveReadOnly,
              ...(originalHeadingLevel !== undefined
                ? { originalHeadingLevel }
                : {}),
            };
            setOwnEntry(byCompositeId, compositeId, entry);
            setOwnEntry(
              bySourceKey,
              `${source.sourceId}::${original.id}`,
              compositeId,
            );

            if (effectiveReadOnly) {
              setOwnEntry(mergedBlocks, compositeId, "readonly");
            } else {
              const effectivePerm = sourceResolvedPerms[original.id];
              if (effectivePerm) {
                setOwnEntry(mergedBlocks, compositeId, { ...effectivePerm });
              }
            }
          }
          return cloned;
        },
      );
      if (transformedTop.id) {
        rootBlockIds.push(transformedTop.id);
      }
      compositeContent.push(transformedTop);
    }

    sourceMetas.push({
      sourceId: source.sourceId,
      documentId: source.documentId,
      ...(source.revision !== undefined ? { revision: source.revision } : {}),
      readOnly: effectiveReadOnly,
      headingOffset,
      allowCrossBoundaryMove,
      ...(headerBlockId !== undefined ? { headerBlockId } : {}),
      rootBlockIds,
      rootInsertChild: sourceRootInsertChild,
      allowsHeadInsert,
      allowsTailInsert,
    });
  }

  // 同步相邻非空源的跨源交界权限位，确保与 structureConstraint.canInsertAt 一致。
  const nonEmptySourceMetas = sourceMetas.filter(
    (meta) => meta.headerBlockId !== undefined || meta.rootBlockIds.length > 0,
  );
  for (let i = 0; i < nonEmptySourceMetas.length - 1; i += 1) {
    const prevMeta = nonEmptySourceMetas[i];
    const nextMeta = nonEmptySourceMetas[i + 1];
    const leftBoundaryId =
      prevMeta.rootBlockIds[prevMeta.rootBlockIds.length - 1] ??
      prevMeta.headerBlockId;
    const rightBoundaryId = nextMeta.headerBlockId ?? nextMeta.rootBlockIds[0];
    if (!leftBoundaryId || !rightBoundaryId) continue;
    const resolution = resolveBoundaryInsertOwner({
      prevSourceId: prevMeta.sourceId,
      nextSourceId: nextMeta.sourceId,
      rightIsSyntheticHeader: nextMeta.headerBlockId !== undefined,
      policy: boundaryInsertPolicy,
      prevAllowsTail: prevMeta.allowsTailInsert !== false,
      nextAllowsHead: nextMeta.allowsHeadInsert !== false,
    });
    if (resolution.ownerSourceId === prevMeta.sourceId) {
      setInsertEdgeBit(mergedBlocks, rightBoundaryId, "before", true);
    } else if (resolution.ownerSourceId === nextMeta.sourceId) {
      setInsertEdgeBit(mergedBlocks, leftBoundaryId, "after", true);
    } else {
      setInsertEdgeBit(mergedBlocks, leftBoundaryId, "after", false);
      setInsertEdgeBit(mergedBlocks, rightBoundaryId, "before", false);
    }
  }

  const document: KDocDocument = {
    schema: "kdoc",
    version: 1,
    type: "document",
    content: compositeContent,
  };

  const sourceMap: ComposeSourceMap = {
    version: 1,
    sources: sourceMetas,
    byCompositeId,
    bySourceKey,
  };

  const permissionPolicy: BlockPermissionConfig = anyRootWritable
    ? {
        defaultPermission: "editable",
        documentRoot: { insertChild: true },
        blocks: mergedBlocks,
      }
    : {
        defaultPermission: "readonly",
        documentRoot: { insertChild: false },
        blocks: mergedBlocks,
      };

  const structureConstraint = createComposeStructureConstraint(
    sourceMap,
    boundaryInsertPolicy,
  );

  return {
    document,
    sourceMap,
    permissionPolicy,
    structureConstraint,
  };
}

function sourceBoundaryAllowsInsert(
  sourceMeta: ComposeSourceMeta,
  side: "before" | "after",
  options: DecomposeKdocOptions | undefined,
  byCompositeId: Readonly<Record<string, ComposeSourceMappingEntry>>,
): boolean {
  if (sourceMeta.readOnly) return false;
  const policy =
    options?.validateWithPolicy?.[sourceMeta.sourceId] ??
    options?.validateWithPolicy?.[sourceMeta.documentId];
  if (!policy) {
    if (sourceMeta.rootInsertChild === false) return false;
    return side === "after"
      ? sourceMeta.allowsTailInsert !== false
      : sourceMeta.allowsHeadInsert !== false;
  }

  const baseDoc =
    options?.baseDocuments?.[sourceMeta.sourceId] ??
    options?.baseDocuments?.[sourceMeta.documentId];
  const rootDefaultInsertChild =
    policy.documentRoot?.insertChild ??
    (policy.defaultPermission === "readonly"
      ? false
      : typeof policy.defaultPermission === "object" &&
          policy.defaultPermission !== null &&
          typeof policy.defaultPermission.insertChild === "boolean"
        ? policy.defaultPermission.insertChild
        : true);
  if (!rootDefaultInsertChild) return false;

  if (baseDoc && baseDoc.content.length > 0) {
    const resolved = resolveBlockPermissions(baseDoc, policy);
    const anchor =
      side === "after"
        ? baseDoc.content[baseDoc.content.length - 1]
        : baseDoc.content[0];
    if (anchor?.id && resolved[anchor.id]) {
      return side === "after"
        ? resolved[anchor.id].insertAfter
        : resolved[anchor.id].insertBefore;
    }
  }

  const boundaryCompositeId =
    side === "after"
      ? sourceMeta.rootBlockIds[sourceMeta.rootBlockIds.length - 1]
      : sourceMeta.rootBlockIds[0];
  const boundaryOrigId = boundaryCompositeId
    ? (byCompositeId[boundaryCompositeId]?.originalBlockId ??
      boundaryCompositeId)
    : undefined;
  if (
    boundaryOrigId &&
    policy.blocks &&
    Object.hasOwn(policy.blocks, boundaryOrigId)
  ) {
    const override = policy.blocks[boundaryOrigId];
    if (override === "readonly") return false;
    if (override === "editable") return true;
    if (override && typeof override === "object") {
      const bit =
        side === "after" ? override.insertAfter : override.insertBefore;
      if (typeof bit === "boolean") return bit;
    }
  }
  return side === "after"
    ? sourceMeta.allowsTailInsert !== false
    : sourceMeta.allowsHeadInsert !== false;
}

/**
 * 将编辑后的复合文档按 `sourceMap` 拆解还原回各源文档：
 * 剔除合成头部、还原原始 `blockId` 与 `headingOffset`、归属内部与边界新增块，
 * 并可串联 `validateBlockPermissionChanges` 输出逐源防篡改校验报告。
 */
export function decomposeKdocDocument(
  editedCompositeDoc: KDocDocument,
  sourceMap: ComposeSourceMap,
  options?: DecomposeKdocOptions,
): DecomposeKdocResult {
  const checked = validateKdocDocument(editedCompositeDoc);
  if (!checked.ok) {
    const violations: PermissionViolation[] = checked.issues.map((issue) => ({
      blockId: null,
      code: issue.code,
      path: issue.path,
      message: issue.message,
    }));
    return {
      ok: false,
      sources: [],
      unassignedBlockIds: [],
      violations,
    };
  }

  const validDoc = checked.value;
  const { byCompositeId } = sourceMap;
  const sourceMetaById = new Map<string, ComposeSourceMeta>();
  const sourceBuckets = new Map<
    string,
    {
      meta: ComposeSourceMeta;
      nodes: KDocNode[];
      insertedBlockIds: string[];
      violations: PermissionViolation[];
      usedRestoredIds: Set<string>;
    }
  >();

  for (const meta of sourceMap.sources) {
    sourceMetaById.set(meta.sourceId, meta);
    sourceBuckets.set(meta.sourceId, {
      meta,
      nodes: [],
      insertedBlockIds: [],
      violations: [],
      usedRestoredIds: new Set<string>(),
    });
  }

  const topNodes = validDoc.content;
  const topOwnerIds: (string | null)[] = topNodes.map((node) =>
    node.id ? (byCompositeId[node.id]?.sourceId ?? null) : null,
  );

  const unassignedBlockIds: string[] = [];
  const globalViolations: PermissionViolation[] = [];

  const restoreSubtree = (
    node: KDocNode,
    ownerSourceId: string,
    ownerHeadingOffset: number,
    path: string,
  ): KDocNode => {
    const bucket = sourceBuckets.get(ownerSourceId)!;
    const entry = node.id ? byCompositeId[node.id] : undefined;

    let restoredId = node.id;
    if (entry) {
      if (entry.sourceId !== ownerSourceId) {
        const violation: PermissionViolation = {
          blockId: node.id ?? null,
          code: "cross_boundary_move_forbidden",
          path,
          message: `Block '${node.id}' from source '${entry.sourceId}' cannot be moved into source '${ownerSourceId}'`,
        };
        bucket.violations.push(violation);
        globalViolations.push(violation);
      }
      restoredId = entry.originalBlockId;
    } else if (node.id) {
      if (!bucket.insertedBlockIds.includes(node.id)) {
        bucket.insertedBlockIds.push(node.id);
      }
    }

    if (restoredId && bucket.usedRestoredIds.has(restoredId) && node.id) {
      restoredId = node.id;
    }
    if (restoredId) {
      bucket.usedRestoredIds.add(restoredId);
    }

    const restored: KDocNode = { ...node };
    if (restoredId !== undefined) restored.id = restoredId;
    if (node.attrs) restored.attrs = structuredClone(node.attrs);
    if (node.marks) restored.marks = structuredClone(node.marks);

    if (node.type === "heading") {
      const currentLevel =
        typeof node.attrs?.level === "number"
          ? clampHeadingLevel(node.attrs.level)
          : 2;
      const appliedOffset = entry ? entry.headingOffset : ownerHeadingOffset;
      if (entry?.originalHeadingLevel !== undefined) {
        const composedLevel = clampHeadingLevel(
          entry.originalHeadingLevel + appliedOffset,
        );
        const restoredLevel =
          currentLevel === composedLevel
            ? entry.originalHeadingLevel
            : appliedOffset !== 0
              ? clampHeadingLevel(currentLevel - appliedOffset)
              : currentLevel;
        restored.attrs = {
          ...(restored.attrs ?? {}),
          level: restoredLevel,
        };
      } else if (appliedOffset !== 0) {
        restored.attrs = {
          ...(restored.attrs ?? {}),
          level: clampHeadingLevel(currentLevel - appliedOffset),
        };
      }
    }

    if (Array.isArray(node.content)) {
      restored.content = node.content.map((child, idx) =>
        restoreSubtree(
          child,
          ownerSourceId,
          ownerHeadingOffset,
          `${path}/content/${idx}`,
        ),
      );
    }
    return restored;
  };

  const orderViolations = validateTopLevelSourceOrderAndHeaders(
    topNodes,
    sourceMap,
    byCompositeId,
  );
  for (const violation of orderViolations) {
    const permViolation: PermissionViolation = {
      blockId: violation.blockId ?? null,
      code: violation.code,
      path: violation.path ?? "",
      message: violation.message,
    };
    globalViolations.push(permViolation);
    const ownerId = permViolation.blockId
      ? byCompositeId[permViolation.blockId]?.sourceId
      : undefined;
    if (ownerId) {
      sourceBuckets.get(ownerId)?.violations.push(permViolation);
    }
  }

  for (let i = 0; i < topNodes.length; i += 1) {
    const node = topNodes[i];
    const entry = node.id ? byCompositeId[node.id] : undefined;

    if (entry) {
      // 剔除合成头部，不写回任何源正文。
      if (entry.isSyntheticHeader) {
        continue;
      }
      const bucket = sourceBuckets.get(entry.sourceId);
      if (!bucket) {
        if (node.id) unassignedBlockIds.push(node.id);
        continue;
      }
      bucket.nodes.push(
        restoreSubtree(
          node,
          bucket.meta.sourceId,
          bucket.meta.headingOffset,
          `/content/${i}`,
        ),
      );
      continue;
    }

    // 新增顶层块：判断处于哪两源之间
    let prevSourceId: string | null = null;
    for (let l = i - 1; l >= 0; l -= 1) {
      if (topOwnerIds[l]) {
        prevSourceId = topOwnerIds[l];
        break;
      }
    }
    let nextSourceId: string | null = null;
    let nextIsSyntheticHeader = false;
    for (let r = i + 1; r < topOwnerIds.length; r += 1) {
      if (topOwnerIds[r]) {
        nextSourceId = topOwnerIds[r];
        nextIsSyntheticHeader = isSyntheticHeaderNode(
          topNodes[r],
          byCompositeId,
        );
        break;
      }
    }

    let targetSourceId: string | null = null;
    if (prevSourceId && nextSourceId && prevSourceId === nextSourceId) {
      if (nextIsSyntheticHeader) {
        const id = node.id ?? `index-${i}`;
        unassignedBlockIds.push(id);
        globalViolations.push({
          blockId: node.id ?? null,
          code: "synthetic_header_misplaced",
          path: `/content/${i}`,
          message: `New block '${id}' cannot be placed above synthetic header of source '${nextSourceId}'`,
        });
        continue;
      }
      targetSourceId = prevSourceId;
    } else {
      // 所有边界策略（previous / next / previous_fallback_next / reject / 缺省）统一复用 resolveBoundaryInsertOwner，
      // 严禁绕过只读源或合成头约束。
      const prevMeta = prevSourceId
        ? sourceMetaById.get(prevSourceId)
        : undefined;
      const nextMeta = nextSourceId
        ? sourceMetaById.get(nextSourceId)
        : undefined;
      const prevAllows = prevMeta
        ? sourceBoundaryAllowsInsert(prevMeta, "after", options, byCompositeId)
        : false;
      const nextAllows = nextMeta
        ? sourceBoundaryAllowsInsert(nextMeta, "before", options, byCompositeId)
        : false;
      const resolution = resolveBoundaryInsertOwner({
        prevSourceId,
        nextSourceId,
        rightIsSyntheticHeader: nextIsSyntheticHeader,
        policy: options?.attachTo,
        prevAllowsTail: prevAllows,
        nextAllowsHead: nextAllows,
      });
      if (!resolution.ownerSourceId) {
        const id = node.id ?? `index-${i}`;
        unassignedBlockIds.push(id);
        globalViolations.push({
          blockId: node.id ?? null,
          code: resolution.ambiguous
            ? "ambiguous_boundary_block"
            : "unassigned_boundary_block",
          path: `/content/${i}`,
          message:
            resolution.reason ??
            `New block '${id}' at source boundary could not be assigned`,
        });
        continue;
      }
      targetSourceId = resolution.ownerSourceId;
    }

    if (!targetSourceId) {
      const id = node.id ?? `index-${i}`;
      unassignedBlockIds.push(id);
      globalViolations.push({
        blockId: node.id ?? null,
        code: "unassigned_boundary_block",
        path: `/content/${i}`,
        message: `New block '${id}' could not be assigned to any source`,
      });
      continue;
    }

    const bucket = sourceBuckets.get(targetSourceId)!;
    bucket.nodes.push(
      restoreSubtree(
        node,
        bucket.meta.sourceId,
        bucket.meta.headingOffset,
        `/content/${i}`,
      ),
    );
  }

  const sources: DecomposeSourceResult[] = [];
  for (const meta of sourceMap.sources) {
    const bucket = sourceBuckets.get(meta.sourceId)!;
    const decomposedDoc: KDocDocument = {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: bucket.nodes,
    };

    const baseDoc =
      options?.baseDocuments?.[meta.sourceId] ??
      options?.baseDocuments?.[meta.documentId];
    const explicitPolicy =
      options?.validateWithPolicy?.[meta.sourceId] ??
      options?.validateWithPolicy?.[meta.documentId];

    const changed = baseDoc
      ? canonicalJson(baseDoc) !== canonicalJson(decomposedDoc)
      : bucket.insertedBlockIds.length > 0;

    if (baseDoc && (explicitPolicy !== undefined || meta.readOnly)) {
      const effectivePolicy: BlockPermissionConfig = meta.readOnly
        ? {
            defaultPermission: "readonly",
            documentRoot: { insertChild: false },
          }
        : explicitPolicy!;
      const checkedPerms = validateBlockPermissionChanges(
        baseDoc,
        decomposedDoc,
        effectivePolicy,
      );
      for (const violation of checkedPerms.violations) {
        bucket.violations.push(violation);
        globalViolations.push(violation);
      }
    }

    sources.push({
      sourceId: meta.sourceId,
      documentId: meta.documentId,
      ...(meta.revision !== undefined ? { revision: meta.revision } : {}),
      document: decomposedDoc,
      changed,
      insertedBlockIds: bucket.insertedBlockIds,
      violations: bucket.violations,
    });
  }

  return {
    ok: globalViolations.length === 0 && unassignedBlockIds.length === 0,
    sources,
    unassignedBlockIds,
    violations: globalViolations,
  };
}
