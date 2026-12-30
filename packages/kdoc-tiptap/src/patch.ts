// Atomic copy-on-write block patch engine aligned 1:1 with kdoc/patch.go.

import { isValidKDocId, parseMarkdownBlocks } from "@jacktea/kdoc-markdown";
import {
  validateKdocDocument,
  type AdapterIssue,
  type KDocDocument,
  type KDocNode,
} from "./index.ts";

export type BlockPatchOpType =
  "insert_after" | "insert_before" | "replace" | "delete" | "move";

export interface BlockPatchOp {
  op: BlockPatchOpType;
  targetBlockId: string;
  afterBlockId?: string;
  markdown?: string;
  blocks?: readonly KDocNode[];
}

export interface PatchResult {
  doc: KDocDocument;
  affectedBlockIds: string[];
  warnings?: string[];
}

export type PatchErrorCode =
  | "invalid_document"
  | "invalid_op"
  | "invalid_payload"
  | "markdown_parse_failed"
  | "target_not_found"
  | "protected_structural_node"
  | "empty_container"
  | "move_cycle"
  | "nesting_violation"
  | "validation_failed";

export interface ApplyBlockOpsOptions {
  /**
   * Custom markdown block parser. Defaults to `parseMarkdownBlocks` from
   * `@jacktea/kdoc-markdown`. Pass `null` to reject markdown payloads.
   */
  markdownParser?: ((markdown: string) => KDocNode[]) | null;
}

export interface KdocPatchErrorInit {
  opIndex: number;
  op?: string;
  code: PatchErrorCode;
  targetBlockId?: string;
  enclosingBlockId?: string;
  enclosingBlockType?: string;
  path?: string;
  message: string;
  issues?: AdapterIssue[];
  cause?: unknown;
}

export class KdocPatchError extends Error {
  readonly opIndex: number;
  readonly op: string;
  readonly code: PatchErrorCode;
  readonly targetBlockId: string;
  readonly enclosingBlockId: string;
  readonly enclosingBlockType: string;
  readonly path: string;
  readonly issues: AdapterIssue[];
  override readonly cause?: unknown;

  constructor(init: KdocPatchErrorInit) {
    const prefix = init.op
      ? `patch[${init.opIndex}] (${init.op})`
      : `patch[${init.opIndex}]`;
    const formatted = init.path
      ? `${prefix} at ${init.path}: ${init.message}`
      : `${prefix}: ${init.message}`;
    super(formatted);
    this.name = "KdocPatchError";
    this.opIndex = init.opIndex;
    this.op = init.op ?? "";
    this.code = init.code;
    this.targetBlockId = init.targetBlockId ?? "";
    this.enclosingBlockId = init.enclosingBlockId ?? "";
    this.enclosingBlockType = init.enclosingBlockType ?? "";
    this.path = init.path ?? "";
    this.issues = init.issues ?? [];
    if ("cause" in init) this.cause = init.cause;
  }
}

const MAX_CLONE_DEPTH = 128;

const PROTECTED_SHELL_TYPES = new Set([
  "tableRow",
  "tableCell",
  "tableHeader",
  "tab",
  "step",
  "column",
  "listItem",
  "taskItem",
]);

const NON_ID_NODE_TYPES = new Set([
  "document",
  "text",
  "hardBreak",
  "mention",
  "inlineMath",
]);

const NESTING_ISSUE_CODES = new Set([
  "nested_table",
  "nested_tabs",
  "nested_columns",
  "columns_in_table",
  "max_nesting_depth",
]);

type AnyNode = Record<string, unknown>;

function isPlainObject(value: unknown): value is AnyNode {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function cloneNormalized(
  value: unknown,
  onInvalid: (message: string) => KdocPatchError,
  active = new Set<object>(),
  depth = 0,
): unknown {
  if (value === null || typeof value !== "object") {
    return value;
  }
  if (depth > MAX_CLONE_DEPTH || active.has(value)) {
    throw onInvalid("expected acyclic JSON data (maximum depth 128)");
  }
  active.add(value);
  try {
    if (Array.isArray(value)) {
      return value.map((item) =>
        cloneNormalized(item, onInvalid, active, depth + 1),
      );
    }
    if (isPlainObject(value)) {
      const out: AnyNode = {};
      for (const [key, child] of Object.entries(value)) {
        if (child === undefined) continue;
        out[key] = cloneNormalized(child, onInvalid, active, depth + 1);
      }
      return out;
    }
    return value;
  } finally {
    active.delete(value);
  }
}

interface LocatedBlock {
  parent: AnyNode;
  index: number;
  node: AnyNode;
  path: string;
  ancestors: AnyNode[];
}

function locateBlock(rootDoc: AnyNode, targetId: string): LocatedBlock | null {
  const walk = (
    parent: AnyNode,
    parentPath: string,
    ancestors: AnyNode[],
  ): LocatedBlock | null => {
    const content = parent.content;
    if (!Array.isArray(content)) return null;
    const nextAncestors = [...ancestors, parent];
    for (let idx = 0; idx < content.length; idx += 1) {
      const child = content[idx];
      if (!isPlainObject(child)) continue;
      const childPath = `${parentPath}/content/${idx}`;
      if (child.id === targetId) {
        return {
          parent,
          index: idx,
          node: child,
          path: childPath,
          ancestors: nextAncestors,
        };
      }
      const nested = walk(child, childPath, nextAncestors);
      if (nested) return nested;
    }
    return null;
  };
  return walk(rootDoc, "", []);
}

function enclosingReplaceable(ancestors: readonly AnyNode[]): {
  blockId: string;
  blockType: string;
} {
  for (let i = ancestors.length - 1; i >= 0; i -= 1) {
    const node = ancestors[i];
    const t = typeof node.type === "string" ? node.type : "";
    if (!t || t === "document" || PROTECTED_SHELL_TYPES.has(t)) continue;
    const id = typeof node.id === "string" ? node.id : "";
    return { blockId: id, blockType: t };
  }
  return { blockId: "", blockType: "" };
}

function collectUsedIds(
  rootDoc: AnyNode,
  skipNode: AnyNode | null,
): Set<string> {
  const used = new Set<string>();
  const walk = (node: AnyNode) => {
    if (skipNode && node === skipNode) return;
    if (typeof node.id === "string" && node.id) used.add(node.id);
    if (!Array.isArray(node.content)) return;
    for (const child of node.content) {
      if (isPlainObject(child)) walk(child);
    }
  };
  walk(rootDoc);
  return used;
}

function subtreeContains(root: AnyNode, targetId: string): boolean {
  if (!Array.isArray(root.content)) return false;
  for (const child of root.content) {
    if (!isPlainObject(child)) continue;
    if (child.id === targetId) return true;
    if (subtreeContains(child, targetId)) return true;
  }
  return false;
}

function assignUniqueBlockIds(
  blocks: AnyNode[],
  used: Set<string>,
  affected: string[],
  seenAffected: Set<string>,
): void {
  let seq = 0;
  const nextId = (): string => {
    while (true) {
      seq += 1;
      const cand = `blk_${seq}`;
      if (!used.has(cand)) {
        used.add(cand);
        return cand;
      }
    }
  };
  const record = (id: string) => {
    if (!id || seenAffected.has(id)) return;
    seenAffected.add(id);
    affected.push(id);
  };
  const walk = (node: AnyNode, isRoot: boolean) => {
    const nodeType = typeof node.type === "string" ? node.type : "";
    if (NON_ID_NODE_TYPES.has(nodeType)) {
      delete node.id;
    } else {
      const curId = typeof node.id === "string" ? node.id : "";
      if (!curId || !isValidKDocId(curId) || used.has(curId)) {
        const fresh = nextId();
        node.id = fresh;
        record(fresh);
      } else {
        used.add(curId);
        if (isRoot) record(curId);
      }
    }
    if (!Array.isArray(node.content)) return;
    for (const child of node.content) {
      if (isPlainObject(child)) walk(child, false);
    }
  };
  for (const blk of blocks) {
    walk(blk, true);
  }
}

function resolveOpBlocks(
  opIndex: number,
  op: BlockPatchOp,
  mdParser: ((markdown: string) => KDocNode[]) | null,
): AnyNode[] {
  const hasMd = typeof op.markdown === "string" && op.markdown.trim() !== "";
  const hasBlocks = Array.isArray(op.blocks) && op.blocks.length > 0;
  if (hasMd === hasBlocks) {
    throw new KdocPatchError({
      opIndex,
      op: op.op,
      code: "invalid_payload",
      targetBlockId: op.targetBlockId,
      message: "operation requires exactly one of non-empty markdown or blocks",
    });
  }

  let rawBlocks: readonly unknown[];
  if (hasMd) {
    if (!mdParser) {
      throw new KdocPatchError({
        opIndex,
        op: op.op,
        code: "invalid_payload",
        targetBlockId: op.targetBlockId,
        message: "markdown payload provided but mdParser is nil",
      });
    }
    let parsed: KDocNode[];
    try {
      parsed = mdParser(op.markdown!);
    } catch (err) {
      const reason = err instanceof Error ? err.message : String(err);
      throw new KdocPatchError({
        opIndex,
        op: op.op,
        code: "markdown_parse_failed",
        targetBlockId: op.targetBlockId,
        message: `failed to parse markdown: ${reason}`,
        cause: err,
      });
    }
    if (!Array.isArray(parsed) || parsed.length === 0) {
      throw new KdocPatchError({
        opIndex,
        op: op.op,
        code: "markdown_parse_failed",
        targetBlockId: op.targetBlockId,
        message: "markdown parsed into zero blocks",
      });
    }
    rawBlocks = parsed;
  } else {
    rawBlocks = op.blocks!;
  }

  const cloned: AnyNode[] = [];
  for (let i = 0; i < rawBlocks.length; i += 1) {
    const blk = rawBlocks[i];
    if (blk === null || blk === undefined) {
      throw new KdocPatchError({
        opIndex,
        op: op.op,
        code: "invalid_payload",
        targetBlockId: op.targetBlockId,
        message: `blocks[${i}] must not be nil`,
      });
    }
    if (!isPlainObject(blk)) {
      throw new KdocPatchError({
        opIndex,
        op: op.op,
        code: "invalid_payload",
        targetBlockId: op.targetBlockId,
        message: `blocks[${i}] must be an object`,
      });
    }
    cloned.push(
      cloneNormalized(
        blk,
        (message) =>
          new KdocPatchError({
            opIndex,
            op: op.op,
            code: "invalid_payload",
            targetBlockId: op.targetBlockId,
            message: `blocks[${i}]: ${message}`,
          }),
      ) as AnyNode,
    );
  }
  return cloned;
}

function protectedNodeError(
  opIndex: number,
  op: BlockPatchOp,
  loc: LocatedBlock,
): KdocPatchError {
  const nodeType = typeof loc.node.type === "string" ? loc.node.type : "";
  const targetId = typeof loc.node.id === "string" ? loc.node.id : "";
  const enc = enclosingReplaceable(loc.ancestors);
  const message = enc.blockId
    ? `block '${targetId}' is a structural ${nodeType}; modify the enclosing ${enc.blockType} '${enc.blockId}' instead`
    : `block '${targetId}' is a structural ${nodeType} and cannot be modified directly`;
  return new KdocPatchError({
    opIndex,
    op: op.op,
    code: "protected_structural_node",
    targetBlockId: targetId,
    enclosingBlockId: enc.blockId,
    enclosingBlockType: enc.blockType,
    path: loc.path,
    message,
  });
}

function emptyContainerError(
  opIndex: number,
  op: BlockPatchOp,
  loc: LocatedBlock,
): KdocPatchError {
  const parentType = typeof loc.parent.type === "string" ? loc.parent.type : "";
  const parentId = typeof loc.parent.id === "string" ? loc.parent.id : "";
  const enc = enclosingReplaceable(loc.ancestors);
  let message: string;
  if (!enc.blockId) {
    message = `cannot remove the last block from ${parentType} '${parentId}'`;
  } else if (enc.blockId === parentId) {
    message = `cannot remove the last block from ${parentType} '${parentId}'; replace '${enc.blockId}' instead`;
  } else {
    message = `cannot remove the last block from ${parentType} '${parentId}'; replace the enclosing ${enc.blockType} '${enc.blockId}' instead`;
  }
  return new KdocPatchError({
    opIndex,
    op: op.op,
    code: "empty_container",
    targetBlockId: op.targetBlockId,
    enclosingBlockId: enc.blockId,
    enclosingBlockType: enc.blockType,
    path: loc.path,
    message,
  });
}

function resolveEditableTarget(
  opIndex: number,
  op: BlockPatchOp,
  root: AnyNode,
): LocatedBlock {
  if (!op.targetBlockId) {
    throw new KdocPatchError({
      opIndex,
      op: op.op,
      code: "target_not_found",
      message: `${op.op} requires a non-empty target_block_id`,
    });
  }
  const loc = locateBlock(root, op.targetBlockId);
  if (!loc) {
    throw new KdocPatchError({
      opIndex,
      op: op.op,
      code: "target_not_found",
      targetBlockId: op.targetBlockId,
      message: `target block '${op.targetBlockId}' not found`,
    });
  }
  const nodeType = typeof loc.node.type === "string" ? loc.node.type : "";
  if (PROTECTED_SHELL_TYPES.has(nodeType)) {
    throw protectedNodeError(opIndex, op, loc);
  }
  return loc;
}

function defaultMarkdownParser(markdown: string): KDocNode[] {
  return parseMarkdownBlocks(markdown) as KDocNode[];
}

export function applyBlockOps(
  doc: KDocDocument | Record<string, unknown> | null | undefined,
  ops: readonly BlockPatchOp[],
  options: ApplyBlockOpsOptions = {},
): PatchResult {
  if (doc === null || doc === undefined) {
    throw new KdocPatchError({
      opIndex: -1,
      code: "invalid_document",
      message: "document must not be nil",
    });
  }
  if (!isPlainObject(doc)) {
    throw new KdocPatchError({
      opIndex: -1,
      code: "invalid_document",
      message: "document must be a KDoc document object",
    });
  }
  const cloned = cloneNormalized(
    doc,
    (message) =>
      new KdocPatchError({
        opIndex: -1,
        code: "invalid_document",
        message,
      }),
  ) as AnyNode;
  if (cloned.type !== "document") {
    throw new KdocPatchError({
      opIndex: -1,
      code: "invalid_document",
      message: "document must be a KDoc document object",
    });
  }
  if (!Array.isArray(cloned.content)) {
    throw new KdocPatchError({
      opIndex: -1,
      code: "invalid_document",
      path: "/content",
      message: "document content must be an array",
    });
  }

  const mdParser =
    options.markdownParser === undefined
      ? defaultMarkdownParser
      : options.markdownParser;

  const affectedBlockIds: string[] = [];
  const seenAffected = new Set<string>();
  const recordAffected = (id: string) => {
    if (!id || seenAffected.has(id)) return;
    seenAffected.add(id);
    affectedBlockIds.push(id);
  };

  for (let i = 0; i < ops.length; i += 1) {
    const op = ops[i];
    switch (op.op) {
      case "insert_after": {
        const blocks = resolveOpBlocks(i, op, mdParser);
        const used = collectUsedIds(cloned, null);
        assignUniqueBlockIds(blocks, used, affectedBlockIds, seenAffected);
        if (!op.targetBlockId) {
          const cur = cloned.content as unknown[];
          cloned.content = [...cur, ...blocks];
          break;
        }
        const loc = resolveEditableTarget(i, op, cloned);
        const parentContent = loc.parent.content as unknown[];
        loc.parent.content = [
          ...parentContent.slice(0, loc.index + 1),
          ...blocks,
          ...parentContent.slice(loc.index + 1),
        ];
        break;
      }

      case "insert_before": {
        const blocks = resolveOpBlocks(i, op, mdParser);
        const used = collectUsedIds(cloned, null);
        assignUniqueBlockIds(blocks, used, affectedBlockIds, seenAffected);
        if (!op.targetBlockId) {
          const cur = cloned.content as unknown[];
          cloned.content = [...blocks, ...cur];
          break;
        }
        const loc = resolveEditableTarget(i, op, cloned);
        const parentContent = loc.parent.content as unknown[];
        loc.parent.content = [
          ...parentContent.slice(0, loc.index),
          ...blocks,
          ...parentContent.slice(loc.index),
        ];
        break;
      }

      case "replace": {
        const loc = resolveEditableTarget(i, op, cloned);
        const blocks = resolveOpBlocks(i, op, mdParser);
        const used = collectUsedIds(cloned, loc.node);
        assignUniqueBlockIds(blocks, used, affectedBlockIds, seenAffected);
        const parentContent = loc.parent.content as unknown[];
        loc.parent.content = [
          ...parentContent.slice(0, loc.index),
          ...blocks,
          ...parentContent.slice(loc.index + 1),
        ];
        break;
      }

      case "delete": {
        const loc = resolveEditableTarget(i, op, cloned);
        const parentContent = loc.parent.content as unknown[];
        if (loc.parent.type !== "document" && parentContent.length <= 1) {
          throw emptyContainerError(i, op, loc);
        }
        loc.parent.content = [
          ...parentContent.slice(0, loc.index),
          ...parentContent.slice(loc.index + 1),
        ];
        recordAffected(op.targetBlockId);
        break;
      }

      case "move": {
        const src = resolveEditableTarget(i, op, cloned);
        const afterBlockId = op.afterBlockId ?? "";
        if (afterBlockId === op.targetBlockId) {
          recordAffected(op.targetBlockId);
          break;
        }
        let dstParent: AnyNode;
        let sameContainer = false;
        if (!afterBlockId) {
          dstParent = cloned;
          sameContainer = src.parent === cloned;
        } else {
          const dst = locateBlock(cloned, afterBlockId);
          if (!dst) {
            throw new KdocPatchError({
              opIndex: i,
              op: op.op,
              code: "target_not_found",
              targetBlockId: afterBlockId,
              message: `after_block_id '${afterBlockId}' not found`,
            });
          }
          const dstType =
            typeof dst.node.type === "string" ? dst.node.type : "";
          if (PROTECTED_SHELL_TYPES.has(dstType)) {
            throw protectedNodeError(i, op, dst);
          }
          if (subtreeContains(src.node, afterBlockId)) {
            throw new KdocPatchError({
              opIndex: i,
              op: op.op,
              code: "move_cycle",
              targetBlockId: op.targetBlockId,
              path: dst.path,
              message: `cannot move block '${op.targetBlockId}' after its own descendant '${afterBlockId}'`,
            });
          }
          dstParent = dst.parent;
          sameContainer = src.parent === dstParent;
        }
        const srcContent = src.parent.content as unknown[];
        if (
          !sameContainer &&
          src.parent.type !== "document" &&
          srcContent.length <= 1
        ) {
          throw emptyContainerError(i, op, src);
        }
        src.parent.content = [
          ...srcContent.slice(0, src.index),
          ...srcContent.slice(src.index + 1),
        ];
        if (!afterBlockId) {
          const dstContent = cloned.content as unknown[];
          cloned.content = [src.node, ...dstContent];
        } else {
          const dstAfter = locateBlock(cloned, afterBlockId)!;
          const dstContent = dstAfter.parent.content as unknown[];
          dstAfter.parent.content = [
            ...dstContent.slice(0, dstAfter.index + 1),
            src.node,
            ...dstContent.slice(dstAfter.index + 1),
          ];
        }
        recordAffected(op.targetBlockId);
        break;
      }

      default:
        throw new KdocPatchError({
          opIndex: i,
          op: String((op as { op?: unknown }).op ?? ""),
          code: "invalid_op",
          targetBlockId: op.targetBlockId,
          message: `unsupported patch op '${String((op as { op?: unknown }).op ?? "")}'`,
        });
    }
  }

  const checked = validateKdocDocument(cloned);
  if (!checked.ok) {
    let code: PatchErrorCode = "validation_failed";
    for (const iss of checked.issues) {
      if (NESTING_ISSUE_CODES.has(iss.code)) {
        code = "nesting_violation";
        break;
      }
    }
    const first = checked.issues[0];
    throw new KdocPatchError({
      opIndex: ops.length - 1,
      code,
      path: first?.path ?? "",
      message: first
        ? `patched document failed validation (${first.code}): ${first.message}`
        : "patched document failed KDoc V1 validation",
      issues: checked.issues,
    });
  }

  return {
    doc: checked.value,
    affectedBlockIds,
  };
}
