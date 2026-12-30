import { Extension, type Editor } from "@tiptap/core";
import { splitBlock } from "@tiptap/pm/commands";
import { history, redo, undo } from "@tiptap/pm/history";
import type { Node as ProseMirrorNode } from "@tiptap/pm/model";
import {
  liftListItem,
  sinkListItem,
  splitListItem,
} from "@tiptap/pm/schema-list";
import {
  NodeSelection,
  Plugin,
  Selection,
  TextSelection,
  type Transaction,
} from "@tiptap/pm/state";
import type { EditorView } from "@tiptap/pm/view";
import type { KdocStructureConstraint } from "@jacktea/kdoc-tiptap/permissions";
import { aiAnchorHighlightPlugin, aiLiveStreamPlugin } from "../aiAuthoring.ts";
import { aiSuggestionReviewPlugin } from "../aiSuggestionReview.ts";
import { annotationHighlightPlugin } from "../annotationHighlight.ts";
import { blockFoldPlugin } from "../blockFold.ts";
import { changeIndent } from "../blockFormat.ts";
import { blockHighlightPlugin } from "../blockHighlight.ts";
import {
  BLOCK_PERMISSION_BYPASS_META,
  BLOCK_PERMISSION_SESSION_IDS_META,
  blockPermissionPluginKey,
  canEditBlockAt,
  canInsertAtPos,
  canMoveBlockAt,
  createBlockPermissionPlugin,
} from "../blockPermission.ts";
import { executeClassicBlockToggle } from "../classicToolbar.ts";
import { pasteHtmlIntoView } from "../clipboardPaste.ts";
import { codeHighlightPlugin } from "../codeHighlight.ts";
import {
  createCustomBlockChromeSyncPlugin,
  isSectionLikeNode,
} from "../customBlock.ts";
import { createDocumentIncludeSyncPlugin } from "../documentIncludeState.ts";
import {
  copyDocumentLinks,
  pasteDocumentLinks,
  repairDocumentLinkRanges,
} from "../documentLinks.ts";
import { getActiveElementInRoot } from "../domRoot.ts";
import {
  collectVisibleTopBlockCandidates,
  createBlockDropIndicatorPlugin,
  planBlockDragMove,
  resolveNestedBlockDropTarget,
  resolveSourceTopBlockRange,
  resolveTopBlockDropTarget,
  setBlockDropIndicator,
  type BlockDragPayload,
} from "../dragReorder.ts";
import { findReplacePlugin } from "../findReplace.ts";
import { headingNumberingPlugin } from "../headingNumbering.ts";
import { imageImportPlugin } from "../imageImport.ts";
import { imageFilesOf } from "../imageUpload.ts";
import { insertAnchorHighlightPlugin } from "../insertAnchorHighlight.ts";
import { orderedListNumberingPlugin } from "../listNumbering.ts";
import { markdownToHtml } from "../markdownPaste.ts";
import {
  canConvertBlockAt,
  canInsertBlockKindAt,
  canInsertNodesAt,
} from "../nestingPolicy.ts";
import { createSectionChromeSyncPlugin } from "../sectionNodeView.ts";
import { isRegisteredShortcutIgnored } from "../shortcuts.ts";
import { columnResizePlugin } from "../tableColumnResize.ts";
import {
  deleteTableColumn,
  deleteTableRow,
  insertTableColumnAfter,
  insertTableColumnBefore,
  insertTableRowAbove,
  insertTableRowBelow,
  isInTableContext,
  mergeTableCells,
  nextCell,
  splitTableCells,
  tableEditingPlugin,
} from "../tableCommands.ts";
import { trailingLinePlugin } from "../trailingLine.ts";
import {
  KDOC_ID,
  newBlockId,
  transactionTouchesBlockStructure,
} from "./helpers.ts";
import { tableScrollTabIndexPlugin } from "./nodes-table.ts";
import {
  partitionExternalPlugins,
  type EditorBlockRestriction,
  type EditorHostHooks,
  type EditorPermissionOptions,
  type KdocExternalExtensionConfig,
} from "./types.ts";

/**
 * 编辑器状态级插件装配（槽位顺序契约）：
 * 1. `before-guards` 外部插件
 * 2. `blockPermissionPlugin`（注入 `classifyTransactionBypass`）
 * 3. section/customBlock/dropIndicator/documentInclude 同步插件
 * 4. 内置 `history()`（仅 `historyStrategy` 缺省或 `"builtin"` 时挂载）
 * 5. `after-guards` 外部插件（裸 `Plugin` 默认槽位）
 * 6. documentLink 修复与复制/剪切、表格列宽/编辑/scrollTabIndex、视图层装饰与尾行插件
 * 7. `before-id-repair` 外部插件
 * 8. 内置 blockId 自愈与 DOM 事件插件（`disableBuiltinBlockIdRepair === true` 时仅跳过随机 ID 改写，保留全部 DOM 处理器）
 * 9. `after-all` 外部插件
 */
export const editorStatePlugins = (
  hooks: EditorHostHooks = {},
  restriction: EditorBlockRestriction = {},
  permissionOptions: EditorPermissionOptions = {},
) => {
  const external = permissionOptions.externalExtensions;
  const slots = partitionExternalPlugins(external?.plugins);
  const mountBuiltinHistory =
    !external?.historyStrategy || external.historyStrategy === "builtin";
  const skipBuiltinIdRepair = external?.disableBuiltinBlockIdRepair === true;

  const handleInternalBlockDragOver = (
    view: EditorView,
    event: DragEvent,
  ): boolean => {
    if (!view.editable) return false;
    const dragging = view.dragging as BlockDragPayload | null;
    if (!dragging || dragging.from === undefined) return false;
    event.preventDefault();
    const srcRange = resolveSourceTopBlockRange(
      view.state.doc,
      dragging.from,
      dragging.to,
    );
    if (srcRange) {
      const candidates = collectVisibleTopBlockCandidates(view);
      let resolved = resolveTopBlockDropTarget(
        candidates,
        event.clientY,
        srcRange.sourceStartIndex,
        srcRange.sourceEndIndex,
      );
      if (resolved && !permissionOptions.onTopBlockDrop) {
        const allowed =
          canMoveBlockAt(view.state, dragging.from) &&
          canInsertAtPos(view.state, resolved.targetPos, resolved.placement) &&
          canInsertNodesAt(
            view.state,
            resolved.dropPos,
            dragging.slice.content,
            restriction,
            permissionOptions.structureConstraint,
            { source: "drop" },
          );
        if (!allowed) {
          resolved = null;
        }
      }
      setBlockDropIndicator(
        view,
        resolved
          ? {
              pos: resolved.targetPos,
              nodeSize: resolved.targetNodeSize,
              placement: resolved.placement,
            }
          : null,
      );
      if (event.dataTransfer) {
        event.dataTransfer.dropEffect = resolved ? "move" : "none";
      }
    } else {
      const resolved = resolveNestedBlockDropTarget(
        view,
        dragging,
        event.clientX,
        event.clientY,
        {
          restriction,
          structureConstraint: permissionOptions.structureConstraint,
        },
      );
      setBlockDropIndicator(
        view,
        resolved
          ? {
              pos: resolved.targetPos,
              nodeSize: resolved.targetNodeSize,
              placement: resolved.placement,
            }
          : null,
      );
      if (event.dataTransfer) {
        event.dataTransfer.dropEffect = resolved ? "move" : "none";
      }
    }
    return true;
  };

  const handleInternalBlockDrop = (
    view: EditorView,
    event: DragEvent,
  ): boolean => {
    const dragging = view.dragging as BlockDragPayload | null;
    if (!dragging || dragging.from === undefined) return false;
    if (!view.editable) {
      event.preventDefault();
      return true;
    }
    view.dragging = null;
    setBlockDropIndicator(view, null);
    if (!canMoveBlockAt(view.state, dragging.from)) {
      event.preventDefault();
      permissionOptions.onPermissionDenied?.({
        action: "drop",
        blockId: null,
        blockType: view.state.doc.nodeAt(dragging.from)?.type.name ?? null,
        reason: "Moving protected block is forbidden",
        requiredPermission: "move",
        source: "drop",
      });
      return true;
    }
    const srcRange = resolveSourceTopBlockRange(
      view.state.doc,
      dragging.from,
      dragging.to,
    );
    if (srcRange) {
      event.preventDefault();
      const candidates = collectVisibleTopBlockCandidates(view);
      const resolved = resolveTopBlockDropTarget(
        candidates,
        event.clientY,
        srcRange.sourceStartIndex,
        srcRange.sourceEndIndex,
      );
      if (!resolved) return true;
      if (permissionOptions.onTopBlockDrop) {
        const handled = permissionOptions.onTopBlockDrop({
          sourceBlockIds: srcRange.sourceBlockIds,
          sourceIndex: srcRange.sourceStartIndex,
          targetBlockId: resolved.targetBlockId,
          targetIndex: resolved.targetIndex,
          placement: resolved.placement,
        });
        if (handled === true) return true;
      }
      const topTr = planBlockDragMove(
        view.state,
        dragging.from,
        dragging.to,
        dragging.slice,
        resolved.dropPos,
        newBlockId,
        permissionOptions.structureConstraint,
        restriction,
      );
      if (topTr) view.dispatch(topTr.scrollIntoView());
      return true;
    }
    const resolvedNested = resolveNestedBlockDropTarget(
      view,
      dragging,
      event.clientX,
      event.clientY,
      {
        restriction,
        structureConstraint: permissionOptions.structureConstraint,
      },
    );
    if (!resolvedNested) {
      event.preventDefault();
      return true;
    }
    const tr = planBlockDragMove(
      view.state,
      dragging.from,
      dragging.to,
      dragging.slice,
      resolvedNested.dropPos,
      newBlockId,
      permissionOptions.structureConstraint,
      restriction,
    );
    if (!tr) return true;
    view.dispatch(tr.scrollIntoView());
    return true;
  };

  return [
    ...slots.beforeGuards,
    createBlockPermissionPlugin({
      config: permissionOptions.blockPermissions,
      structureConstraint: permissionOptions.structureConstraint,
      onPermissionDenied: permissionOptions.onPermissionDenied,
      onBlockCreated: permissionOptions.onBlockCreated,
      onSectionInserted: permissionOptions.onSectionInserted,
      onSectionUpdated: permissionOptions.onSectionUpdated,
      onSectionDeleted: permissionOptions.onSectionDeleted,
      onTopBlockInserted: permissionOptions.onTopBlockInserted,
      onTopBlockUpdated: permissionOptions.onTopBlockUpdated,
      onTopBlockDeleted: permissionOptions.onTopBlockDeleted,
      classifyTransactionBypass: external?.classifyTransactionBypass,
    }),
    createSectionChromeSyncPlugin(),
    createCustomBlockChromeSyncPlugin(),
    createBlockDropIndicatorPlugin(),
    createDocumentIncludeSyncPlugin(),
    ...(mountBuiltinHistory ? [history()] : []),
    ...slots.afterGuards,
    new Plugin({
      appendTransaction(transactions, _oldState, state) {
        if (!transactions.some((transaction) => transaction.docChanged)) return;
        const transaction = repairDocumentLinkRanges(state);
        return transaction.docChanged ? transaction : undefined;
      },
      props: {
        handleDOMEvents: {
          copy: (view, event) =>
            hooks.documentLinkProject
              ? copyDocumentLinks(view, event, hooks.documentLinkProject)
              : false,
          cut: (view, event) =>
            hooks.documentLinkProject
              ? copyDocumentLinks(view, event, hooks.documentLinkProject)
              : false,
        },
      },
    }),
    ...(restriction.allowTables === false ? [] : [columnResizePlugin()]),
    ...(restriction.allowTables === false ? [] : [tableEditingPlugin()]),
    ...(restriction.allowTables === false ? [] : [tableScrollTabIndexPlugin()]),
    blockHighlightPlugin(),
    insertAnchorHighlightPlugin(),
    annotationHighlightPlugin({
      onSelectThreads: (hits, context) =>
        hooks.onSelectAnnotationThreads?.(hits, context),
    }),
    findReplacePlugin(),
    imageImportPlugin(),
    aiAnchorHighlightPlugin(),
    aiLiveStreamPlugin(),
    aiSuggestionReviewPlugin(),
    codeHighlightPlugin(),
    orderedListNumberingPlugin(newBlockId),
    headingNumberingPlugin({
      includeEmbeddedHeadingsRef: permissionOptions.includeEmbeddedHeadingsRef,
    }),
    blockFoldPlugin(),
    trailingLinePlugin(newBlockId, Boolean(hooks.ensureTrailingBlock), {
      restriction,
      structureConstraint: permissionOptions.structureConstraint,
    }),
    ...slots.beforeIdRepair,
    new Plugin({
      ...(skipBuiltinIdRepair
        ? {}
        : {
            appendTransaction(
              transactions: readonly Transaction[],
              _oldState: EditorView["state"],
              state: EditorView["state"],
            ) {
              if (
                !transactions.some(
                  (transaction) =>
                    transaction.docChanged &&
                    transactionTouchesBlockStructure(transaction),
                )
              )
                return;
              const seen = new Set<string>();
              const assignedIds: string[] = [];
              const tr = state.tr;
              state.doc.descendants((node, pos) => {
                if (!node.isBlock) return;
                let id = node.attrs.id;
                if (
                  typeof id !== "string" ||
                  !KDOC_ID.test(id) ||
                  seen.has(id)
                ) {
                  do {
                    id = newBlockId();
                  } while (seen.has(id));
                  tr.setNodeMarkup(pos, undefined, { ...node.attrs, id });
                  assignedIds.push(id);
                }
                seen.add(id);
              });
              if (!tr.docChanged) return;
              const fromUserEdit = transactions.some(
                (t) => t.docChanged && !t.getMeta(BLOCK_PERMISSION_BYPASS_META),
              );
              tr.setMeta(BLOCK_PERMISSION_BYPASS_META, "system");
              if (fromUserEdit && assignedIds.length > 0) {
                tr.setMeta(BLOCK_PERMISSION_SESSION_IDS_META, assignedIds);
              }
              return tr;
            },
          }),
      props: {
        handleDOMEvents: {
          mousedown(view, event) {
            if (event.button !== 0) return false;
            const target = event.target as Element | null;
            if (view.editable) {
              const scrollEl = target?.closest?.(".kdoc-table-scroll");
              if (
                scrollEl &&
                view.dom.contains(scrollEl) &&
                !target?.closest?.("table")
              ) {
                const tableEl = scrollEl.querySelector("table");
                if (tableEl) {
                  const rows = Array.from(tableEl.rows);
                  let targetRow = rows[0];
                  let bestDy = Number.POSITIVE_INFINITY;
                  for (const row of rows) {
                    const r = row.getBoundingClientRect();
                    const dy =
                      event.clientY < r.top
                        ? r.top - event.clientY
                        : event.clientY > r.bottom
                          ? event.clientY - r.bottom
                          : 0;
                    if (dy < bestDy) {
                      bestDy = dy;
                      targetRow = row;
                    }
                  }
                  const cells = targetRow ? Array.from(targetRow.cells) : [];
                  const tableRect = tableEl.getBoundingClientRect();
                  const targetCell =
                    cells.length > 0
                      ? event.clientX < tableRect.left
                        ? cells[0]
                        : cells[cells.length - 1]
                      : null;
                  if (targetCell) {
                    try {
                      const cellPos = view.posAtDOM(targetCell, 0);
                      event.preventDefault();
                      view.dispatch(
                        view.state.tr.setSelection(
                          Selection.near(view.state.doc.resolve(cellPos), 1),
                        ),
                      );
                      view.focus();
                      return true;
                    } catch {
                      // 忽略未挂载节点的边界
                    }
                  }
                }
              }
            }
            const titleEl = target?.closest?.(".kdoc-callout-title");
            if (!titleEl) return false;
            const calloutEl = titleEl.closest("aside.kdoc-callout");
            if (!calloutEl || !view.dom.contains(calloutEl)) return false;

            const active = getActiveElementInRoot(view.dom);
            if (
              active &&
              typeof active.blur === "function" &&
              !view.dom.contains(active)
            ) {
              active.blur();
            }

            const bodyEl =
              calloutEl.querySelector(".kdoc-callout-body") ?? calloutEl;
            let calloutPos: number | null = null;
            try {
              const pos = view.posAtDOM(bodyEl, 0);
              const $pos = view.state.doc.resolve(pos);
              for (let d = $pos.depth; d >= 0; d -= 1) {
                if ($pos.node(d).type.name === "callout") {
                  calloutPos = $pos.before(d);
                  break;
                }
              }
            } catch {
              calloutPos = null;
            }
            if (calloutPos === null) return false;

            event.preventDefault();
            if (view.editable) {
              const inside = Math.min(
                calloutPos + 1,
                view.state.doc.content.size,
              );
              view.dispatch(
                view.state.tr.setSelection(
                  Selection.near(view.state.doc.resolve(inside), 1),
                ),
              );
              view.focus();
            } else {
              const node = view.state.doc.nodeAt(calloutPos);
              if (node) {
                view.dispatch(
                  view.state.tr.setSelection(
                    NodeSelection.create(view.state.doc, calloutPos),
                  ),
                );
              }
            }
            return true;
          },
          dragover(view, event) {
            return handleInternalBlockDragOver(view, event);
          },
          dragleave(view, event) {
            const next = event.relatedTarget as globalThis.Node | null;
            const stage = view.dom.closest(".editor-page, .editor-body");
            if (next && (view.dom.contains(next) || stage?.contains(next))) {
              return false;
            }
            setBlockDropIndicator(view, null);
            return false;
          },
          dragend(view) {
            setBlockDropIndicator(view, null);
            return false;
          },
        },
        handlePaste(view, event) {
          const editableTarget = (event.target as HTMLElement | null)?.closest(
            "input, textarea, [contenteditable='true']",
          );
          if (editableTarget && editableTarget !== view.dom) return false;
          if (!view.editable) {
            event.preventDefault();
            return true;
          }
          const selFrom = view.state.selection.from;
          const selTo = view.state.selection.to;
          const canPasteHere =
            canEditBlockAt(view.state, selFrom) &&
            (selTo === selFrom || canEditBlockAt(view.state, selTo));
          if (!canPasteHere) {
            event.preventDefault();
            permissionOptions.onPermissionDenied?.({
              action: "paste",
              blockId: null,
              blockType: view.state.selection.$from.parent.type.name,
              reason: "Pasting into readonly block is forbidden",
              requiredPermission: "edit",
              source: "paste",
            });
            return true;
          }
          const files = event.clipboardData?.files;
          if (files && files.length > 0 && imageFilesOf(files).length > 0) {
            event.preventDefault();
            hooks.onImageFiles?.(imageFilesOf(files));
            return true;
          }
          event.preventDefault();
          const text = event.clipboardData?.getData("text/plain") ?? "";
          const inCodeBlock =
            view.state.selection.$from.parent.type.name === "codeBlock";
          if (!inCodeBlock) {
            if (
              hooks.documentLinkProject &&
              pasteDocumentLinks(view, event, hooks.documentLinkProject)
            )
              return true;
            const html = event.clipboardData?.getData("text/html") ?? "";
            if (
              html &&
              pasteHtmlIntoView(view, html, {
                onExternalImages: hooks.onExternalImages,
                restriction,
                structureConstraint: permissionOptions.structureConstraint,
              })
            )
              return true;
            const markdown = text ? markdownToHtml(text) : null;
            if (
              markdown &&
              pasteHtmlIntoView(view, markdown, {
                onExternalImages: hooks.onExternalImages,
                restriction,
                structureConstraint: permissionOptions.structureConstraint,
              })
            )
              return true;
          }
          if (text) view.dispatch(view.state.tr.insertText(text));
          return true;
        },
        handleDrop: (view, event, sliceFromPm, move) => {
          if (!view.editable) {
            event.preventDefault();
            return true;
          }
          if (handleInternalBlockDrop(view, event)) {
            return true;
          }
          void sliceFromPm;
          void move;
          const dropCoords = view.posAtCoords({
            left: event.clientX,
            top: event.clientY,
          });
          const checkPos = dropCoords?.pos ?? view.state.selection.from;
          if (
            !canEditBlockAt(view.state, checkPos) &&
            !canInsertAtPos(view.state, checkPos)
          ) {
            event.preventDefault();
            permissionOptions.onPermissionDenied?.({
              action: "drop",
              blockId: null,
              blockType: null,
              reason: "Dropping onto readonly block is forbidden",
              requiredPermission: "insertChild",
              source: "drop",
            });
            return true;
          }
          const files = event.dataTransfer?.files;
          if (files && files.length > 0 && imageFilesOf(files).length > 0) {
            event.preventDefault();
            const drop = view.posAtCoords({
              left: event.clientX,
              top: event.clientY,
            });
            if (drop)
              view.dispatch(
                view.state.tr.setSelection(
                  TextSelection.near(view.state.doc.resolve(drop.pos)),
                ),
              );
            hooks.onImageFiles?.(imageFilesOf(files));
            return true;
          }
          event.preventDefault();
          return true;
        },
      },
      view(editorView) {
        const stage = editorView.dom.closest<HTMLElement>(
          ".editor-page, .editor-body",
        );
        if (!stage) return {};
        const onStageDragOver = (event: DragEvent) => {
          if (
            event.target instanceof globalThis.Node &&
            editorView.dom.contains(event.target)
          ) {
            return;
          }
          handleInternalBlockDragOver(editorView, event);
        };
        const onStageDrop = (event: DragEvent) => {
          if (
            event.target instanceof globalThis.Node &&
            editorView.dom.contains(event.target)
          ) {
            return;
          }
          handleInternalBlockDrop(editorView, event);
        };
        const onStageDragLeave = (event: DragEvent) => {
          const next = event.relatedTarget as globalThis.Node | null;
          if (next && stage.contains(next)) return;
          setBlockDropIndicator(editorView, null);
        };
        stage.addEventListener("dragover", onStageDragOver);
        stage.addEventListener("drop", onStageDrop);
        stage.addEventListener("dragleave", onStageDragLeave);
        return {
          destroy() {
            stage.removeEventListener("dragover", onStageDragOver);
            stage.removeEventListener("drop", onStageDrop);
            stage.removeEventListener("dragleave", onStageDragLeave);
          },
        };
      },
    }),
    ...slots.afterAll,
  ];
};

export function createCopyButtonExtension() {
  return Extension.create({
    name: "kdocCopyButton",
    addProseMirrorPlugins: () => [
      new Plugin({
        props: {
          handleDOMEvents: {
            click: (_view, event) => {
              const target = event.target as HTMLElement | null;
              const button = target?.closest<HTMLElement>("[data-copy-code]");
              if (!button) return false;
              event.preventDefault();
              const code =
                button.closest(".kdoc-code")?.querySelector(".kdoc-code-text")
                  ?.textContent ?? "";
              void navigator.clipboard?.writeText(code).catch(() => {});
              button.classList.add("copied");
              button.setAttribute("aria-label", "已复制");
              button.title = "已复制";
              window.setTimeout(() => {
                button.classList.remove("copied");
                button.setAttribute("aria-label", "复制代码");
                button.title = "复制代码";
              }, 1400);
              return true;
            },
          },
        },
      }),
    ],
  });
}

export interface DraftHistoryAndIdsOptions {
  hostHooks?: EditorHostHooks;
  restriction?: EditorBlockRestriction;
  permissionOptions: EditorPermissionOptions;
  structureConstraint?: KdocStructureConstraint;
  currentIgnoredShortcuts: () => readonly string[] | undefined;
  onTopBlockKeyDown?: (ctx: {
    editor: Editor;
    view: EditorView;
    node: ProseMirrorNode;
    pos: number;
    blockId: string | null;
    key: string;
  }) => boolean;
  externalExtensions?: KdocExternalExtensionConfig;
}

export function createDraftHistoryAndIdsExtension(
  options: DraftHistoryAndIdsOptions,
) {
  const {
    hostHooks,
    restriction,
    permissionOptions,
    structureConstraint,
    currentIgnoredShortcuts,
    onTopBlockKeyDown,
    externalExtensions,
  } = options;
  const strategy = externalExtensions?.historyStrategy;
  const runUndo = (editor: Editor): boolean => {
    if (strategy === "disabled") return false;
    if (
      strategy &&
      typeof strategy === "object" &&
      strategy.mode === "external"
    ) {
      if (strategy.bindShortcuts === false) return false;
      return strategy.controller.undo() !== false;
    }
    return undo(editor.state, editor.view.dispatch);
  };
  const runRedo = (editor: Editor): boolean => {
    if (strategy === "disabled") return false;
    if (
      strategy &&
      typeof strategy === "object" &&
      strategy.mode === "external"
    ) {
      if (strategy.bindShortcuts === false) return false;
      return strategy.controller.redo() !== false;
    }
    return redo(editor.state, editor.view.dispatch);
  };

  return Extension.create({
    name: "draftHistoryAndIds",
    addKeyboardShortcuts() {
      const listItem = this.editor.schema.nodes.listItem;
      const taskItem = this.editor.schema.nodes.taskItem;
      const stepItem = this.editor.schema.nodes.step;
      const hasTable = Boolean(this.editor.schema.nodes.table);
      const runFormat = (tr: ReturnType<typeof changeIndent>) => {
        if (!tr) return false;
        this.editor.view.dispatch(tr);
        return true;
      };
      const sinkList = (dir: 1 | -1) =>
        (listItem &&
          (dir === 1 ? sinkListItem(listItem) : liftListItem(listItem))(
            this.editor.state,
            this.editor.view.dispatch,
          )) ||
        (taskItem &&
          (dir === 1 ? sinkListItem(taskItem) : liftListItem(taskItem))(
            this.editor.state,
            this.editor.view.dispatch,
          ));
      const bindings: Record<string, () => boolean> = {
        "Mod-z": () => runUndo(this.editor),
        "Mod-Shift-z": () => runRedo(this.editor),
        "Mod-y": () => runRedo(this.editor),
        "Mod-b": () => this.editor.commands.toggleMark("bold"),
        "Mod-i": () => this.editor.commands.toggleMark("italic"),
        "Mod-u": () => this.editor.commands.toggleMark("underline"),
        "Mod-Shift-x": () => this.editor.commands.toggleMark("strike"),
        "Mod-e": () => this.editor.commands.toggleMark("code"),
        "Mod-Alt-0": () =>
          executeClassicBlockToggle(this.editor, "paragraph", restriction),
        "Mod-Alt-1": () =>
          executeClassicBlockToggle(this.editor, "heading-1", restriction),
        "Mod-Alt-2": () =>
          executeClassicBlockToggle(this.editor, "heading-2", restriction),
        "Mod-Alt-3": () =>
          executeClassicBlockToggle(this.editor, "heading-3", restriction),
        "Mod-Alt-4": () =>
          executeClassicBlockToggle(this.editor, "heading-4", restriction),
        "Mod-Shift-7": () =>
          executeClassicBlockToggle(this.editor, "orderedList", restriction),
        "Mod-Shift-8": () =>
          executeClassicBlockToggle(this.editor, "bulletList", restriction),
        "Mod-Shift-9": () =>
          executeClassicBlockToggle(this.editor, "taskList", restriction),
        "Mod-Shift-b": () =>
          executeClassicBlockToggle(this.editor, "blockquote", restriction),
        "Mod-Alt-c": () =>
          executeClassicBlockToggle(this.editor, "codeBlock", restriction),
        "Mod-Enter": () =>
          hasTable &&
          isInTableContext(this.editor.state) &&
          insertTableRowBelow(this.editor),
        "Mod-Shift-Enter": () =>
          hasTable &&
          isInTableContext(this.editor.state) &&
          insertTableRowAbove(this.editor),
        "Mod-Alt-ArrowUp": () =>
          hasTable &&
          isInTableContext(this.editor.state) &&
          insertTableRowAbove(this.editor),
        "Mod-Alt-ArrowDown": () =>
          hasTable &&
          isInTableContext(this.editor.state) &&
          insertTableRowBelow(this.editor),
        "Mod-Alt-ArrowLeft": () =>
          hasTable &&
          isInTableContext(this.editor.state) &&
          insertTableColumnBefore(this.editor),
        "Mod-Alt-ArrowRight": () =>
          hasTable &&
          isInTableContext(this.editor.state) &&
          insertTableColumnAfter(this.editor),
        "Mod-Alt-Backspace": () =>
          hasTable &&
          isInTableContext(this.editor.state) &&
          deleteTableRow(this.editor),
        "Mod-Alt-Shift-Backspace": () =>
          hasTable &&
          isInTableContext(this.editor.state) &&
          deleteTableColumn(this.editor),
        "Mod-Alt-m": () =>
          hasTable &&
          isInTableContext(this.editor.state) &&
          mergeTableCells(this.editor),
        "Mod-Alt-Shift-m": () =>
          hasTable &&
          isInTableContext(this.editor.state) &&
          splitTableCells(this.editor),
        "Shift-Enter": () =>
          this.editor.commands.insertContent({ type: "hardBreak" }),
        Enter: () => {
          if (
            (listItem &&
              splitListItem(listItem)(
                this.editor.state,
                this.editor.view.dispatch,
              )) ||
            (taskItem &&
              splitListItem(taskItem)(
                this.editor.state,
                this.editor.view.dispatch,
              )) ||
            (stepItem &&
              splitListItem(stepItem)(
                this.editor.state,
                this.editor.view.dispatch,
              ))
          ) {
            return true;
          }
          const { state, view } = this.editor;
          const { $from } = state.selection;
          if ($from.depth === 1) {
            const topPos = $from.before(1);
            const topNode = $from.node(1);
            if (
              onTopBlockKeyDown?.({
                editor: this.editor,
                view,
                node: topNode,
                pos: topPos,
                blockId:
                  typeof topNode.attrs?.id === "string"
                    ? topNode.attrs.id
                    : null,
                key: "Enter",
              })
            ) {
              return true;
            }
            const activeConstraint =
              blockPermissionPluginKey.getState(state)?.structureConstraint ??
              structureConstraint;
            if (
              topNode.type.name === "heading" &&
              !canInsertBlockKindAt(
                state,
                $from.after(1),
                "paragraph",
                restriction,
                activeConstraint,
              )
            ) {
              const nextPos = $from.after(1);
              if (nextPos < state.doc.content.size) {
                try {
                  const tr = state.tr
                    .setSelection(
                      TextSelection.near(state.doc.resolve(nextPos), 1),
                    )
                    .scrollIntoView();
                  view.dispatch(tr);
                } catch {
                  // 下方无可用文本位置时保持原地不动
                }
              }
              return true;
            }
          }
          if (
            $from.depth >= 2 &&
            $from.parent.isTextblock &&
            $from.parent.type.name !== "codeBlock" &&
            isSectionLikeNode($from.node($from.depth - 1))
          ) {
            return splitBlock(state, view.dispatch);
          }
          return false;
        },
        Tab: () =>
          sinkList(1) ||
          (hasTable &&
            (nextCell(1)(this.editor.state, this.editor.view.dispatch) ||
              (insertTableRowBelow(this.editor) &&
                nextCell(1)(this.editor.state, this.editor.view.dispatch)))) ||
          runFormat(changeIndent(this.editor.state, 1)),
        "Mod-]": () => runFormat(changeIndent(this.editor.state, 1)),
        "Mod-[": () => runFormat(changeIndent(this.editor.state, -1)),
        "Shift-Tab": () =>
          sinkList(-1) ||
          (hasTable &&
            nextCell(-1)(this.editor.state, this.editor.view.dispatch)) ||
          runFormat(changeIndent(this.editor.state, -1)),
        Backspace: () => {
          const { state, view } = this.editor;
          if (
            state.plugins.some(
              (plugin) =>
                (plugin.spec as { isInputRules?: boolean }).isInputRules &&
                plugin.getState(state),
            )
          ) {
            return false;
          }
          const { selection } = state;
          if (!selection.empty) return false;
          const { $from } = selection;
          if (
            $from.parent.type.name === "heading" &&
            $from.parentOffset === 0
          ) {
            const headingPos = $from.before($from.depth);
            const activeConstraint =
              blockPermissionPluginKey.getState(state)?.structureConstraint ??
              structureConstraint;
            if (
              !canConvertBlockAt(
                state,
                headingPos,
                "paragraph",
                restriction,
                activeConstraint,
              )
            ) {
              return true;
            }
            if ($from.parent.attrs?.numbering === true) {
              view.dispatch(
                state.tr.setNodeMarkup(headingPos, undefined, {
                  ...$from.parent.attrs,
                  numbering: undefined,
                  numberingStart: undefined,
                }),
              );
              return true;
            }
            const paragraphType = state.schema.nodes.paragraph;
            if (paragraphType) {
              view.dispatch(
                state.tr.setNodeMarkup(headingPos, paragraphType, {
                  id: $from.parent.attrs.id ?? null,
                  align: $from.parent.attrs.align ?? null,
                  indent: $from.parent.attrs.indent ?? null,
                }),
              );
              return true;
            }
          }
          return false;
        },
      };
      return Object.fromEntries(
        Object.entries(bindings).map(([shortcut, handler]) => [
          shortcut,
          () => {
            if (
              isRegisteredShortcutIgnored(shortcut, currentIgnoredShortcuts())
            ) {
              return false;
            }
            return handler();
          },
        ]),
      );
    },
    addProseMirrorPlugins: () =>
      editorStatePlugins(hostHooks, restriction, permissionOptions),
  });
}
