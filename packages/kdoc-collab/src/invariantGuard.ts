import {
  Fragment,
  type Node as ProseMirrorNode,
  type Schema,
} from "@tiptap/pm/model";
import { Plugin, PluginKey, type EditorState } from "@tiptap/pm/state";
import {
  BLOCK_PERMISSION_BYPASS_META,
  MAX_STRUCTURAL_NESTING_DEPTH,
  NON_EMPTY_CONTAINER_PARENTS,
  STRUCTURAL_CONTAINERS,
} from "@jacktea/kdoc-editor/core";
import {
  resolveBlockPermissions,
  type BlockPermissionBits,
  type BlockPermissionConfig,
} from "@jacktea/kdoc-tiptap/permissions";
import { ySyncPluginKey } from "y-prosemirror";
import * as Y from "yjs";
import {
  fnv1aBase36,
  isYjsRemoteTransaction,
  isYjsUndoRedoTransaction,
  KDOC_COLLAB_SEED_ORIGIN,
  KDOC_COLLAB_SYSTEM_ORIGIN,
} from "./docCodec.ts";
import type { KdocCollabPermissionAuditEvent } from "./types.ts";

export const KDOC_COLLAB_INVARIANT_META = "kdocCollabInvariantHeal";

const INLINE_HOST_BLOCK_TYPES = new Set(["paragraph", "heading", "codeBlock"]);
const WRAPPER_CONTAINER_TYPES = new Set([
  "table",
  "tableRow",
  "tableCell",
  "tableHeader",
  "tabs",
  "tab",
  "columns",
  "column",
  "steps",
  "step",
  "details",
  "callout",
  "blockquote",
  "section",
  "bulletList",
  "orderedList",
  "taskList",
  "listItem",
  "taskItem",
]);

interface NestingState {
  inTable: boolean;
  inTabs: boolean;
  inColumns: boolean;
  depth: number;
}

interface PendingPatch {
  from: number;
  to: number;
  replacement: ProseMirrorNode[];
  label: string;
}

interface LightKdocNode {
  type: string;
  id?: string;
  content?: LightKdocNode[];
}

interface IndexedBlock {
  blockId: string;
  nodeType: string;
  parentId: string | null;
  index: number;
  selfSignature: string;
  childIds: string[];
}

export const collabInvariantGuardPluginKey = new PluginKey<{
  pendingAudits: KdocCollabPermissionAuditEvent[];
}>("kdocCollabInvariantGuard");

function isLiveInFragment(
  target: Y.AbstractType<any>,
  fragment: Y.XmlFragment,
): boolean {
  let curr: Y.AbstractType<any> | null = target;
  while (curr) {
    if (curr === fragment) return true;
    const item: Y.Item | null = curr._item;
    if (!item || item.deleted) return false;
    curr = item.parent instanceof Y.AbstractType ? item.parent : null;
  }
  return false;
}

function deterministicEmptyParagraphId(
  el: Y.XmlElement | Y.XmlFragment,
  isRoot = false,
  fallbackPath?: string,
): string {
  const itemId = el._item?.id;
  if (itemId) {
    return `b_e_${itemId.client.toString(36)}_${itemId.clock.toString(36)}`;
  }
  if (isRoot && !fallbackPath) {
    return "b_e_root";
  }
  return `b_e_${fnv1aBase36(fallbackPath ?? "root")}`;
}

export interface EmptyContainerGuardOptions {
  onInvariantHealed?: (events: readonly string[]) => void;
}

/**
 * Attach a Yjs `beforeObserverCalls` guard BEFORE `ySyncPlugin` mounts so that
 * concurrent deletes emptying `NON_EMPTY_CONTAINER_PARENTS` (e.g. `callout`,
 * `tableCell`, `blockquote`) immediately gain a deterministic empty paragraph
 * before `y-prosemirror`'s `createNodeFromYElement` throws and deletes the container.
 */
export function attachYjsEmptyContainerGuard(
  doc: Y.Doc,
  fragment: Y.XmlFragment,
  options: EmptyContainerGuardOptions = {},
): () => void {
  const handler = (transaction: Y.Transaction) => {
    if (
      transaction.origin === KDOC_COLLAB_SYSTEM_ORIGIN ||
      transaction.origin === KDOC_COLLAB_SEED_ORIGIN
    ) {
      return;
    }
    if (transaction.deleteSet.clients.size === 0) {
      return;
    }

    const emptyTargets: Array<Y.XmlElement | Y.XmlFragment> = [];
    for (const changedType of transaction.changed.keys()) {
      if ((changedType as unknown) === fragment) {
        if (fragment.length === 0) {
          emptyTargets.push(fragment);
        }
        continue;
      }
      if (
        changedType instanceof Y.XmlElement &&
        changedType.length === 0 &&
        NON_EMPTY_CONTAINER_PARENTS.has(changedType.nodeName) &&
        isLiveInFragment(changedType, fragment)
      ) {
        emptyTargets.push(changedType);
      }
    }

    if (emptyTargets.length === 0) return;

    const events: string[] = [];
    doc.transact((healTr) => {
      healTr.meta.set("addToHistory", false);
      for (const target of emptyTargets) {
        if (target.length > 0) continue;
        const p = new Y.XmlElement("paragraph");
        const id = deterministicEmptyParagraphId(target, target === fragment);
        p.setAttribute("id", id);
        target.insert(0, [p]);
        const name =
          target instanceof Y.XmlElement ? target.nodeName : "document";
        events.push(`empty_container_healed:${name}:${id}`);
      }
    }, KDOC_COLLAB_SYSTEM_ORIGIN);

    if (events.length > 0) {
      options.onInvariantHealed?.(events);
    }
  };

  doc.on("beforeObserverCalls", handler);
  return () => {
    doc.off("beforeObserverCalls", handler);
  };
}

function nestingViolationCode(
  nodeType: string,
  ctx: NestingState,
): string | null {
  if (nodeType === "table" && ctx.inTable) return "nested_table";
  if (nodeType === "tabs" && ctx.inTabs) return "nested_tabs";
  if (nodeType === "columns" && ctx.inColumns) return "nested_columns";
  if (nodeType === "columns" && ctx.inTable) return "columns_in_table";
  if (
    STRUCTURAL_CONTAINERS.has(nodeType) &&
    ctx.depth + 1 > MAX_STRUCTURAL_NESTING_DEPTH
  ) {
    return "max_nesting_depth";
  }
  return null;
}

function countInvariants(doc: ProseMirrorNode): {
  nestingViolations: number;
  emptyContainers: number;
} {
  let nestingViolations = 0;
  let emptyContainers = 0;

  const walk = (node: ProseMirrorNode, ctx: NestingState) => {
    const type = node.type.name;
    if (NON_EMPTY_CONTAINER_PARENTS.has(type) && node.childCount === 0) {
      emptyContainers += 1;
    }
    const violation = nestingViolationCode(type, ctx);
    if (violation) {
      nestingViolations += 1;
    }
    if (node.childCount === 0 || node.isTextblock) return;
    const childCtx: NestingState = {
      inTable: ctx.inTable || type === "table",
      inTabs: ctx.inTabs || type === "tabs",
      inColumns: ctx.inColumns || type === "columns",
      depth: STRUCTURAL_CONTAINERS.has(type) ? ctx.depth + 1 : ctx.depth,
    };
    for (let i = 0; i < node.childCount; i += 1) {
      walk(node.child(i), childCtx);
    }
  };

  walk(doc, { inTable: false, inTabs: false, inColumns: false, depth: 0 });
  return { nestingViolations, emptyContainers };
}

function makeParagraphNode(
  schema: Schema,
  id: string,
  text?: string,
  bold?: boolean,
): ProseMirrorNode | null {
  const paragraphType = schema.nodes.paragraph;
  if (!paragraphType) return null;
  const attrs =
    paragraphType.spec.attrs && Object.hasOwn(paragraphType.spec.attrs, "id")
      ? { id }
      : undefined;
  const trimmed = text?.trim();
  if (trimmed) {
    const marks =
      bold && schema.marks.bold ? [schema.marks.bold.create()] : undefined;
    return paragraphType.create(attrs, [schema.text(trimmed, marks)]);
  }
  return paragraphType.create(attrs);
}

function sanitizeSubtree(
  node: ProseMirrorNode,
  ctx: NestingState,
  schema: Schema,
  path: string,
  synthCounter: { value: number },
  events: string[],
): ProseMirrorNode[] {
  const type = node.type.name;
  const violation = nestingViolationCode(type, ctx);

  if (violation) {
    events.push(`${violation}:${type}:${path}`);
    return flattenContainerNode(node, ctx, schema, path, synthCounter, events);
  }

  const isContainer = WRAPPER_CONTAINER_TYPES.has(type);
  if (isContainer && node.childCount === 0) {
    if (NON_EMPTY_CONTAINER_PARENTS.has(type)) {
      synthCounter.value += 1;
      const pId = `b_s_${fnv1aBase36(`${path}:empty:${synthCounter.value}`)}`;
      const emptyP = makeParagraphNode(schema, pId);
      events.push(`empty_container_healed:${type}:${pId}`);
      if (emptyP) {
        return [node.copy(Fragment.from(emptyP))];
      }
    }
    return [node];
  }

  if (node.childCount === 0 || node.isTextblock) {
    return [node];
  }

  const childCtx: NestingState = {
    inTable: ctx.inTable || type === "table",
    inTabs: ctx.inTabs || type === "tabs",
    inColumns: ctx.inColumns || type === "columns",
    depth: STRUCTURAL_CONTAINERS.has(type) ? ctx.depth + 1 : ctx.depth,
  };

  let changed = false;
  const nextChildren: ProseMirrorNode[] = [];
  for (let i = 0; i < node.childCount; i += 1) {
    const child = node.child(i);
    const sanitized = sanitizeSubtree(
      child,
      childCtx,
      schema,
      `${path}/${i}`,
      synthCounter,
      events,
    );
    if (sanitized.length !== 1 || sanitized[0] !== child) {
      changed = true;
    }
    nextChildren.push(...sanitized);
  }

  if (nextChildren.length === 0 && NON_EMPTY_CONTAINER_PARENTS.has(type)) {
    synthCounter.value += 1;
    const pId = `b_s_${fnv1aBase36(`${path}:fallback:${synthCounter.value}`)}`;
    const emptyP = makeParagraphNode(schema, pId);
    if (emptyP) {
      nextChildren.push(emptyP);
      changed = true;
    }
  }

  if (!changed) return [node];
  try {
    return [node.type.create(node.attrs, nextChildren, node.marks)];
  } catch {
    return nextChildren;
  }
}

function flattenContainerNode(
  node: ProseMirrorNode,
  ctx: NestingState,
  schema: Schema,
  path: string,
  synthCounter: { value: number },
  events: string[],
): ProseMirrorNode[] {
  const out: ProseMirrorNode[] = [];
  const type = node.type.name;

  if (type === "details" && typeof node.attrs.summary === "string") {
    const summary = node.attrs.summary.trim();
    if (summary) {
      synthCounter.value += 1;
      const pId = `b_s_${fnv1aBase36(`${path}:summary:${synthCounter.value}`)}`;
      const p = makeParagraphNode(schema, pId, summary, true);
      if (p) out.push(p);
    }
  } else if (type === "tab" && typeof node.attrs.label === "string") {
    const label = node.attrs.label.trim();
    if (label) {
      synthCounter.value += 1;
      const pId = `b_s_${fnv1aBase36(`${path}:label:${synthCounter.value}`)}`;
      const p = makeParagraphNode(schema, pId, label, true);
      if (p) out.push(p);
    }
  }

  for (let i = 0; i < node.childCount; i += 1) {
    const child = node.child(i);
    const childPath = `${path}/${i}`;
    if (
      WRAPPER_CONTAINER_TYPES.has(child.type.name) &&
      (child.type.name === "tableRow" ||
        child.type.name === "tableCell" ||
        child.type.name === "tableHeader" ||
        child.type.name === "tab" ||
        child.type.name === "step" ||
        child.type.name === "column" ||
        child.type.name === "listItem" ||
        child.type.name === "taskItem")
    ) {
      out.push(
        ...flattenContainerNode(
          child,
          ctx,
          schema,
          childPath,
          synthCounter,
          events,
        ),
      );
    } else {
      out.push(
        ...sanitizeSubtree(child, ctx, schema, childPath, synthCounter, events),
      );
    }
  }

  return out;
}

function docToLightTree(doc: ProseMirrorNode): LightKdocNode {
  const visit = (node: ProseMirrorNode): LightKdocNode => {
    const id =
      typeof node.attrs?.id === "string" && node.attrs.id.length > 0
        ? node.attrs.id
        : undefined;
    const out: LightKdocNode = { type: node.type.name };
    if (id) out.id = id;
    if (!INLINE_HOST_BLOCK_TYPES.has(node.type.name) && node.childCount > 0) {
      const children: LightKdocNode[] = [];
      for (let i = 0; i < node.childCount; i += 1) {
        const child = node.child(i);
        if (child.isBlock) {
          children.push(visit(child));
        }
      }
      if (children.length > 0) out.content = children;
    }
    return out;
  };
  const rootChildren: LightKdocNode[] = [];
  for (let i = 0; i < doc.childCount; i += 1) {
    rootChildren.push(visit(doc.child(i)));
  }
  return { type: "document", content: rootChildren };
}

function selfSignature(node: ProseMirrorNode): string {
  const inline = INLINE_HOST_BLOCK_TYPES.has(node.type.name)
    ? JSON.stringify(node.content.toJSON())
    : "";
  return `${node.type.name}|${JSON.stringify(node.attrs ?? {})}|${inline}`;
}

function indexBlocks(doc: ProseMirrorNode): Map<string, IndexedBlock> {
  const map = new Map<string, IndexedBlock>();
  const walk = (container: ProseMirrorNode, parentId: string | null) => {
    for (let i = 0; i < container.childCount; i += 1) {
      const child = container.child(i);
      if (!child.isBlock) continue;
      const id = typeof child.attrs?.id === "string" ? child.attrs.id : "";
      const childIds: string[] = [];
      if (!INLINE_HOST_BLOCK_TYPES.has(child.type.name)) {
        for (let c = 0; c < child.childCount; c += 1) {
          const grand = child.child(c);
          if (grand.isBlock && typeof grand.attrs?.id === "string") {
            childIds.push(grand.attrs.id);
          }
        }
      }
      if (id) {
        map.set(id, {
          blockId: id,
          nodeType: child.type.name,
          parentId,
          index: i,
          selfSignature: selfSignature(child),
          childIds,
        });
      }
      if (
        !INLINE_HOST_BLOCK_TYPES.has(child.type.name) &&
        child.childCount > 0
      ) {
        walk(child, id || parentId);
      }
    }
  };
  walk(doc, null);
  return map;
}

function detectRemotePermissionViolations(
  oldDoc: ProseMirrorNode,
  newDoc: ProseMirrorNode,
  config: BlockPermissionConfig,
): KdocCollabPermissionAuditEvent[] {
  const permissions: Record<string, BlockPermissionBits> =
    resolveBlockPermissions(docToLightTree(oldDoc), config);
  const oldIndex = indexBlocks(oldDoc);
  const newIndex = indexBlocks(newDoc);
  const events: KdocCollabPermissionAuditEvent[] = [];
  const timestamp = Date.now();

  for (const oldBlock of oldIndex.values()) {
    const perm = permissions[oldBlock.blockId];
    if (!perm) continue;
    const newBlock = newIndex.get(oldBlock.blockId);

    if (!newBlock) {
      if (!perm.delete) {
        events.push({
          action: "delete",
          blockId: oldBlock.blockId,
          blockType: oldBlock.nodeType,
          origin: "remote",
          reason: `Remote update deleted protected block '${oldBlock.blockId}'`,
          timestamp,
        });
      }
      continue;
    }

    if (!perm.edit && newBlock.selfSignature !== oldBlock.selfSignature) {
      events.push({
        action: "edit",
        blockId: oldBlock.blockId,
        blockType: oldBlock.nodeType,
        origin: "remote",
        reason: `Remote update modified readonly block '${oldBlock.blockId}'`,
        timestamp,
      });
    }

    if (!perm.move && newBlock.parentId !== oldBlock.parentId) {
      events.push({
        action: "move",
        blockId: oldBlock.blockId,
        blockType: oldBlock.nodeType,
        origin: "remote",
        reason: `Remote update moved protected block '${oldBlock.blockId}'`,
        timestamp,
      });
    }

    if (!perm.insertChild) {
      const oldChildSet = new Set(oldBlock.childIds);
      const inserted = newBlock.childIds.some((id) => !oldChildSet.has(id));
      if (inserted) {
        events.push({
          action: "insert_child",
          blockId: oldBlock.blockId,
          blockType: oldBlock.nodeType,
          origin: "remote",
          reason: `Remote update inserted children into protected container '${oldBlock.blockId}'`,
          timestamp,
        });
      }
    }
  }

  return events;
}

export interface CollabInvariantGuardOptions {
  doc: Y.Doc;
  blockPermissions?: BlockPermissionConfig;
  onRemotePermissionViolation?: (event: KdocCollabPermissionAuditEvent) => void;
  onInvariantHealed?: (events: readonly string[]) => void;
}

function getYElementForNode(
  state: EditorState,
  target: ProseMirrorNode,
): Y.XmlElement | null {
  const syncState = ySyncPluginKey.getState(state) as
    | {
        binding?: {
          mapping?: Map<
            Y.AbstractType<unknown>,
            ProseMirrorNode | ProseMirrorNode[]
          >;
        };
      }
    | undefined;
  const mapping = syncState?.binding?.mapping;
  if (!mapping) return null;
  for (const [yType, pmTarget] of mapping) {
    if (yType instanceof Y.XmlElement && pmTarget === target) {
      return yType;
    }
  }
  return null;
}

/**
 * Collaborative invariant guard plugin:
 * - `filterTransaction`: blocks local edits that introduce illegal structural
 *   nesting (depth > 3, nested table/tabs/columns, columns in table) or empty
 *   non-empty containers.
 * - `appendTransaction`: deterministically heals remote-induced empty
 *   containers and illegal structural nesting in 1 pass (`bypass = "system"`,
 *   `addToHistory = false`).
 * - Audits remote CRDT updates that mutate locally readonly blocks.
 */
export function createCollabInvariantGuardPlugin(
  options: CollabInvariantGuardOptions,
): Plugin {
  return new Plugin<{ pendingAudits: KdocCollabPermissionAuditEvent[] }>({
    key: collabInvariantGuardPluginKey,
    state: {
      init: () => ({ pendingAudits: [] }),
      apply(tr, value, oldState, newState) {
        if (
          options.blockPermissions &&
          options.onRemotePermissionViolation &&
          tr.docChanged &&
          isYjsRemoteTransaction(tr) &&
          !isYjsUndoRedoTransaction(tr)
        ) {
          const audits = detectRemotePermissionViolations(
            oldState.doc,
            newState.doc,
            options.blockPermissions,
          );
          if (audits.length > 0) {
            return { pendingAudits: audits };
          }
        }
        return value.pendingAudits.length > 0 ? { pendingAudits: [] } : value;
      },
    },
    filterTransaction(tr, state) {
      if (!tr.docChanged) return true;
      if (isYjsRemoteTransaction(tr)) return true;
      if (tr.getMeta(KDOC_COLLAB_INVARIANT_META)) return true;
      const bypass = tr.getMeta(BLOCK_PERMISSION_BYPASS_META);
      if (bypass === "system" || bypass === "remote" || bypass === "host") {
        return true;
      }
      const before = countInvariants(state.doc);
      const after = countInvariants(tr.doc);
      if (after.nestingViolations > before.nestingViolations) return false;
      if (after.emptyContainers > before.emptyContainers) return false;
      return true;
    },
    appendTransaction(transactions, _oldState, state) {
      const docChanged = transactions.some((tr) => tr.docChanged);
      if (!docChanged) return undefined;
      if (
        transactions.every(
          (tr) =>
            !tr.docChanged || Boolean(tr.getMeta(KDOC_COLLAB_INVARIANT_META)),
        )
      ) {
        return undefined;
      }

      const patches: PendingPatch[] = [];
      const events: string[] = [];
      const synthCounter = { value: 0 };

      const collectPatches = (
        parent: ProseMirrorNode,
        basePos: number,
        ctx: NestingState,
        path: string,
      ) => {
        if (
          NON_EMPTY_CONTAINER_PARENTS.has(parent.type.name) &&
          parent.childCount === 0
        ) {
          const yEl = getYElementForNode(state, parent);
          const id = yEl
            ? deterministicEmptyParagraphId(yEl, false, path)
            : `b_e_${fnv1aBase36(`${path}:empty`)}`;
          const p = makeParagraphNode(state.schema, id);
          if (p) {
            events.push(`empty_container_healed:${parent.type.name}:${id}`);
            patches.push({
              from: basePos,
              to: basePos,
              replacement: [p],
              label: `empty:${parent.type.name}`,
            });
          }
          return;
        }

        let offset = 0;
        for (let i = 0; i < parent.childCount; i += 1) {
          const child = parent.child(i);
          const pos = basePos + offset;
          offset += child.nodeSize;
          const childPath = `${path}/${i}`;
          const violation = nestingViolationCode(child.type.name, ctx);

          if (violation) {
            const flattened = flattenContainerNode(
              child,
              ctx,
              state.schema,
              childPath,
              synthCounter,
              events,
            );
            const replacement = [...flattened];
            if (
              replacement.length === 0 &&
              NON_EMPTY_CONTAINER_PARENTS.has(parent.type.name) &&
              parent.childCount === 1
            ) {
              synthCounter.value += 1;
              const pId = `b_s_${fnv1aBase36(`${childPath}:fallback:${synthCounter.value}`)}`;
              const emptyP = makeParagraphNode(state.schema, pId);
              if (emptyP) replacement.push(emptyP);
            }
            events.push(`${violation}:${child.type.name}:${childPath}`);
            patches.push({
              from: pos,
              to: pos + child.nodeSize,
              replacement,
              label: violation,
            });
            continue;
          }

          if (child.childCount === 0 || child.isTextblock) {
            if (
              NON_EMPTY_CONTAINER_PARENTS.has(child.type.name) &&
              child.childCount === 0
            ) {
              const yEl = getYElementForNode(state, child);
              const id = yEl
                ? deterministicEmptyParagraphId(yEl, false, childPath)
                : `b_e_${fnv1aBase36(`${childPath}:empty`)}`;
              const p = makeParagraphNode(state.schema, id);
              if (p) {
                events.push(`empty_container_healed:${child.type.name}:${id}`);
                patches.push({
                  from: pos + 1,
                  to: pos + 1,
                  replacement: [p],
                  label: `empty:${child.type.name}`,
                });
              }
            }
            continue;
          }

          const childCtx: NestingState = {
            inTable: ctx.inTable || child.type.name === "table",
            inTabs: ctx.inTabs || child.type.name === "tabs",
            inColumns: ctx.inColumns || child.type.name === "columns",
            depth: STRUCTURAL_CONTAINERS.has(child.type.name)
              ? ctx.depth + 1
              : ctx.depth,
          };
          collectPatches(child, pos + 1, childCtx, childPath);
        }
      };

      collectPatches(
        state.doc,
        0,
        { inTable: false, inTabs: false, inColumns: false, depth: 0 },
        "",
      );

      if (patches.length === 0) return undefined;

      // Apply non-overlapping patches in reverse position order.
      patches.sort((a, b) => b.from - a.from);
      const tr = state.tr;
      for (const patch of patches) {
        tr.replaceWith(patch.from, patch.to, patch.replacement);
      }
      if (!tr.docChanged) return undefined;

      tr.setMeta(BLOCK_PERMISSION_BYPASS_META, "system");
      tr.setMeta("addToHistory", false);
      tr.setMeta(KDOC_COLLAB_INVARIANT_META, true);
      options.onInvariantHealed?.(events);
      return tr;
    },
    view() {
      return {
        update(view) {
          if (!options.onRemotePermissionViolation) return;
          const pluginState = collabInvariantGuardPluginKey.getState(
            view.state,
          );
          if (!pluginState || pluginState.pendingAudits.length === 0) return;
          for (const event of pluginState.pendingAudits) {
            options.onRemotePermissionViolation(event);
          }
        },
      };
    },
  });
}
