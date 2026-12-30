import type { Node as ProseMirrorNode } from "@tiptap/pm/model";
import { Plugin, PluginKey, type EditorState } from "@tiptap/pm/state";
import { ySyncPluginKey } from "y-prosemirror";
import * as Y from "yjs";
import { BLOCK_PERMISSION_BYPASS_META } from "@jacktea/kdoc-editor/core";
import { fnv1aBase36, KDOC_BLOCK_ID_RE } from "./docCodec.ts";

export const KDOC_COLLAB_ID_REPAIR_META = "kdocCollabIdRepair";

export const collabBlockIdRepairPluginKey = new PluginKey<{
  repairPasses: number;
  oscillationDetected: boolean;
}>("kdocCollabBlockIdRepair");

interface YSyncBindingLike {
  mapping?: Map<Y.AbstractType<unknown>, ProseMirrorNode | ProseMirrorNode[]>;
}

interface YSyncStateLike {
  binding?: YSyncBindingLike;
  doc?: Y.Doc;
}

export interface DeterministicBlockIdInput {
  itemId?: { client: number; clock: number } | null;
  clientId: number;
  structuralPath: string;
  nodeType: string;
  ordinal: number;
  usedIds: ReadonlySet<string>;
}

function clampCandidate(base: string, suffix: string): string {
  const maxBase = 128 - suffix.length;
  const trimmed = base.length > maxBase ? base.slice(0, maxBase) : base;
  return `${trimmed}${suffix}`;
}

/**
 * Derive a deterministic, schema-valid, globally unique Block ID.
 * Prefers immutable Yjs CRDT item creation coordinates `(client, clock)` so
 * independent replicas converge to identical IDs without negotiation.
 */
export function resolveDeterministicBlockId(
  input: DeterministicBlockIdInput,
): string {
  const base = input.itemId
    ? `b_y_${input.itemId.client.toString(36)}_${input.itemId.clock.toString(36)}`
    : `b_f_${fnv1aBase36(`${input.clientId}:${input.structuralPath}:${input.nodeType}:${input.ordinal}`)}`;

  if (!input.usedIds.has(base) && KDOC_BLOCK_ID_RE.test(base)) {
    return base;
  }
  let counter = 1;
  while (counter < 10_000) {
    const candidate = clampCandidate(base, `_${counter}`);
    if (!input.usedIds.has(candidate) && KDOC_BLOCK_ID_RE.test(candidate)) {
      return candidate;
    }
    counter += 1;
  }
  return `b_f_${fnv1aBase36(`${base}:${input.usedIds.size}:${input.ordinal}`)}`;
}

function invertBindingMapping(
  state: EditorState,
): Map<ProseMirrorNode, Y.XmlElement> {
  const inverted = new Map<ProseMirrorNode, Y.XmlElement>();
  const syncState = ySyncPluginKey.getState(state) as
    YSyncStateLike | undefined;
  const mapping = syncState?.binding?.mapping;
  if (!mapping) return inverted;
  for (const [yType, pmTarget] of mapping) {
    if (yType instanceof Y.XmlElement && pmTarget && !Array.isArray(pmTarget)) {
      inverted.set(pmTarget, yType);
    }
  }
  return inverted;
}

export interface CollabBlockIdRepairOptions {
  doc: Y.Doc;
  onBlockIdRepaired?: (repairedIds: readonly string[]) => void;
  onRepairOscillation?: (message: string) => void;
}

/**
 * Deterministic concurrent Block ID self-healing plugin mounted at M3.3's
 * `"before-id-repair"` slot with `disableBuiltinBlockIdRepair: true`.
 */
export function createCollabBlockIdRepairPlugin(
  options: CollabBlockIdRepairOptions,
): Plugin {
  let consecutiveRepairPasses = 0;

  return new Plugin({
    key: collabBlockIdRepairPluginKey,
    state: {
      init: () => ({ repairPasses: 0, oscillationDetected: false }),
      apply: (tr, value) => {
        if (tr.getMeta(KDOC_COLLAB_ID_REPAIR_META)) {
          return {
            repairPasses: value.repairPasses + 1,
            oscillationDetected: value.oscillationDetected,
          };
        }
        return value;
      },
    },
    appendTransaction(transactions, _oldState, state) {
      const docChanged = transactions.some((tr) => tr.docChanged);
      if (!docChanged) return undefined;

      const repairOnly = transactions.every(
        (tr) =>
          !tr.docChanged || Boolean(tr.getMeta(KDOC_COLLAB_ID_REPAIR_META)),
      );
      if (repairOnly) {
        if (consecutiveRepairPasses >= 1) {
          const message =
            "kdoc-collab blockId repair exceeded 1 pass on unchanged input; stopping to prevent oscillation.";
          options.onRepairOscillation?.(message);
          console.warn(`[kdoc-collab] ${message}`);
          return undefined;
        }
      } else {
        consecutiveRepairPasses = 0;
      }

      const inverted = invertBindingMapping(state);
      const seen = new Set<string>();
      const assignedIds: string[] = [];
      const tr = state.tr;
      const syncState = ySyncPluginKey.getState(state) as
        YSyncStateLike | undefined;
      const clientId = syncState?.doc?.clientID ?? options.doc.clientID;

      const walk = (parent: ProseMirrorNode, basePos: number, path: string) => {
        let offset = 0;
        for (let index = 0; index < parent.childCount; index += 1) {
          const node = parent.child(index);
          const pos = basePos + offset;
          offset += node.nodeSize;
          if (!node.isBlock) continue;

          const nodePath = `${path}/${index}`;
          const attrSpec = node.type.spec.attrs;
          if (attrSpec && Object.hasOwn(attrSpec, "id")) {
            let id = node.attrs.id;
            if (
              typeof id !== "string" ||
              !KDOC_BLOCK_ID_RE.test(id) ||
              seen.has(id)
            ) {
              const yEl = inverted.get(node);
              const itemId = yEl?._item?.id ?? null;
              id = resolveDeterministicBlockId({
                itemId,
                clientId,
                structuralPath: nodePath,
                nodeType: node.type.name,
                ordinal: index,
                usedIds: seen,
              });
              tr.setNodeMarkup(pos, undefined, { ...node.attrs, id });
              assignedIds.push(id);
            }
            seen.add(id);
          }

          if (node.childCount > 0 && !node.isTextblock) {
            walk(node, pos + 1, nodePath);
          }
        }
      };

      walk(state.doc, 0, "");
      if (!tr.docChanged) {
        consecutiveRepairPasses = 0;
        return undefined;
      }

      consecutiveRepairPasses += 1;
      tr.setMeta(BLOCK_PERMISSION_BYPASS_META, "system");
      tr.setMeta("addToHistory", false);
      tr.setMeta(KDOC_COLLAB_ID_REPAIR_META, true);
      options.onBlockIdRepaired?.(assignedIds);
      return tr;
    },
  });
}
