import {
  useImperativeHandle,
  type ForwardedRef,
  type MutableRefObject,
} from "react";
import type { Editor, JSONContent } from "@tiptap/core";
import { closeHistory, redo, undo } from "@tiptap/pm/history";
import { NodeSelection } from "@tiptap/pm/state";
import type {
  KdocImageSourceMode,
  KdocImageSrcPolicy,
  KdocResourceAdapter,
} from "@jacktea/kdoc-renderer";
import {
  annotationHighlightKey,
  applyWholeDocumentKdocToEditor,
  blockHighlightKey,
  clearEditorHistory,
  contentForEditor,
  detectEditorValueFormat,
  editorJSON,
  findNearestScrollParent,
  kdocDocumentToHtml,
  newBlockId,
  normalizeEditorInputToTiptap,
  planSnippetCopyInsertTransaction,
  replaceKdocDocumentInEditor,
  resolveDefaultInsertWidth,
  revealTabSection,
  scrollToAnnotationInEditor,
  scrollToDraftAnnotationInEditor,
  setBlockPermissions,
  setDocumentLiveStream,
  tiptapJsonToHtml,
  tiptapJsonToHtmlAsync,
  tiptapJsonToKdocDocument,
  type BlockInsertPlacement,
  type ImageAssetSizeHint,
  type ImageDisplayRef,
  type KdocCustomBlockDefinition,
  type KdocExternalExtensionConfig,
  type KdocHtmlImportWarning,
  type SnippetCopyResult,
} from "../../core/index.ts";
import {
  acceptAiSuggestionItem,
  acceptAllAiSuggestions,
  clearAiSuggestionReview,
  getAiSuggestionReviewState,
  rejectAiSuggestionItem,
  rejectAllAiSuggestions,
  setAiSuggestionReview,
  stepAiSuggestion,
} from "../../core/aiSuggestionReview.ts";
import type { FindReplaceMode } from "../useFindReplace.ts";
import type { KdocEditorHandle } from "./types.ts";

export interface UseEditorHandleOptions {
  ref: ForwardedRef<KdocEditorHandle>;
  editor: Editor | null;
  initialContent: JSONContent;
  rootRef: MutableRefObject<HTMLDivElement | null>;
  imageDisplay: ImageDisplayRef;
  pendingInsertAnchor: MutableRefObject<number | null>;
  pendingInsertPlacement: MutableRefObject<BlockInsertPlacement | boolean>;
  scrollHighlightTimerRef: MutableRefObject<number>;
  annotationPulseTimerRef: MutableRefObject<number>;
  externalLiveStreamRef: MutableRefObject<{
    text: string;
    streaming: boolean;
  } | null>;
  suppressUpdateEmitRef: MutableRefObject<boolean>;
  imageSourceModeRef: MutableRefObject<KdocImageSourceMode>;
  resourceAdapterRef: MutableRefObject<KdocResourceAdapter | undefined>;
  imageSrcPolicyRef: MutableRefObject<KdocImageSrcPolicy>;
  localeRef: MutableRefObject<string | undefined>;
  coreCustomBlocksRef: MutableRefObject<readonly KdocCustomBlockDefinition[]>;
  detachSnippetRefFnRef: MutableRefObject<
    (blockId: string, body: unknown) => SnippetCopyResult
  >;
  openFindReplaceRef: MutableRefObject<(mode?: FindReplaceMode) => void>;
  externalExtensionsRef: MutableRefObject<
    KdocExternalExtensionConfig | undefined
  >;
  onImportWarnings: (warnings: readonly KdocHtmlImportWarning[]) => void;
  closeFindReplace: () => void;
  insertAnchorPos: (anchor?: number | null) => number;
  insertBlockAt: (
    pos: number,
    content: JSONContent,
    placement?: boolean | BlockInsertPlacement,
  ) => void;
  insertImageAsset: (
    assetId: string,
    altText: string | undefined,
    assetVersion: number,
    anchor?: number | null,
    sizeHint?: ImageAssetSizeHint,
    placement?: boolean | BlockInsertPlacement,
  ) => void;
  insertExternalImageAt: (
    src: string,
    altText: string | undefined,
    anchor?: number | null,
    sizeHint?: ImageAssetSizeHint,
    placement?: boolean | BlockInsertPlacement,
  ) => void;
  editorContentWidth: () => number | null;
  keepBlockInPlaceAfterReplace: (blockId: string) => () => void;
  syncToc: (e: Editor) => void;
  syncContextual: (e: Editor) => void;
}

export function useEditorHandle(opts: UseEditorHandleOptions): void {
  const {
    ref,
    editor,
    initialContent,
    rootRef,
    imageDisplay,
    pendingInsertAnchor,
    pendingInsertPlacement,
    scrollHighlightTimerRef,
    annotationPulseTimerRef,
    externalLiveStreamRef,
    suppressUpdateEmitRef,
    imageSourceModeRef,
    resourceAdapterRef,
    imageSrcPolicyRef,
    localeRef,
    coreCustomBlocksRef,
    detachSnippetRefFnRef,
    openFindReplaceRef,
    externalExtensionsRef,
    onImportWarnings,
    closeFindReplace,
    insertAnchorPos,
    insertBlockAt,
    insertImageAsset,
    insertExternalImageAt,
    editorContentWidth,
    keepBlockInPlaceAfterReplace,
    syncToc,
    syncContextual,
  } = opts;

  useImperativeHandle(
    ref,
    () => ({
      insertImage(assetId, altText, assetVersion = 1, sizeHint) {
        if (!editor) return;
        const anchor = pendingInsertAnchor.current;
        const placement = pendingInsertPlacement.current;
        pendingInsertAnchor.current = null;
        pendingInsertPlacement.current = false;
        insertImageAsset(
          assetId,
          altText,
          assetVersion,
          anchor,
          sizeHint,
          placement,
        );
      },
      insertExternalImage(src, altText, sizeHint) {
        if (!editor || editor.isDestroyed) return;
        const anchor = pendingInsertAnchor.current;
        const placement = pendingInsertPlacement.current;
        pendingInsertAnchor.current = null;
        pendingInsertPlacement.current = false;
        insertExternalImageAt(src, altText, anchor, sizeHint, placement);
      },
      insertAttachment(assetId) {
        if (!editor) return;
        const anchor = pendingInsertAnchor.current;
        const placement = pendingInsertPlacement.current;
        pendingInsertAnchor.current = null;
        pendingInsertPlacement.current = false;
        insertBlockAt(
          insertAnchorPos(anchor),
          { type: "attachment", attrs: { id: newBlockId(), assetId } },
          placement,
        );
      },
      replaceAsset(blockId, assetId, altText, assetVersion, sizeHint) {
        if (!editor) return;
        let targetPos: number | null = null;
        let targetAttrs: Record<string, unknown> | null = null;
        editor.state.doc.descendants((node, pos) => {
          if (node.attrs?.id === blockId) {
            targetPos = pos;
            targetAttrs = node.attrs as Record<string, unknown>;
            return false;
          }
          return true;
        });
        if (targetPos === null || !targetAttrs) return;
        const targetNode = editor.state.doc.nodeAt(targetPos);
        const prevAssetId = (targetAttrs as Record<string, unknown>).assetId;
        const assetChanged = prevAssetId !== assetId;
        const nextAttrs: Record<string, unknown> = {
          ...(targetAttrs as Record<string, unknown>),
          assetId,
        };
        if (targetNode?.type.name === "image") {
          if (altText !== undefined) nextAttrs.altText = altText;
          else delete nextAttrs.altText;
          if (assetChanged) {
            delete nextAttrs.width;
            delete nextAttrs.height;
            const defaultWidth = resolveDefaultInsertWidth(
              editorContentWidth(),
              sizeHint,
            );
            if (defaultWidth !== undefined) nextAttrs.width = defaultWidth;
          }
          if (assetVersion !== undefined)
            imageDisplay.current.record.pin(blockId, assetId, assetVersion);
        }
        const keepScroll = keepBlockInPlaceAfterReplace(blockId);
        const tr = editor.state.tr.setNodeMarkup(
          targetPos,
          undefined,
          nextAttrs,
        );
        if (targetNode?.type.name === "image") {
          try {
            tr.setSelection(NodeSelection.create(tr.doc, targetPos));
          } catch {
            /* ignore selection fallback */
          }
        }
        editor.view.dispatch(tr);
        keepScroll();
      },
      insertSnippetRef(snippetId, revision) {
        if (!editor || !editor.isEditable || !editor.schema.nodes.snippetRef)
          return;
        const anchor = pendingInsertAnchor.current;
        const placement = pendingInsertPlacement.current;
        pendingInsertAnchor.current = null;
        pendingInsertPlacement.current = false;
        insertBlockAt(
          insertAnchorPos(anchor),
          {
            type: "snippetRef",
            attrs: { id: newBlockId(), snippetId, revision },
          },
          placement,
        );
      },
      insertSnippetCopy(body) {
        const anchor = pendingInsertAnchor.current;
        const placement = pendingInsertPlacement.current;
        pendingInsertAnchor.current = null;
        pendingInsertPlacement.current = false;
        if (!editor || editor.isDestroyed || !editor.isEditable) {
          return {
            inserted: false,
            degradedKinds: [],
            error: "编辑器当前不可编辑",
          };
        }
        const planned = planSnippetCopyInsertTransaction(
          editor.state,
          insertAnchorPos(anchor),
          body,
          placement === true || placement === "after",
        );
        if (!planned.tr) return planned.result;
        editor.view.dispatch(planned.tr.scrollIntoView());
        if (!editor.isDestroyed) editor.commands.focus();
        return planned.result;
      },
      detachSnippetRef(blockId, body) {
        return detachSnippetRefFnRef.current(blockId, body);
      },
      insertDocumentRef(documentId, blockId) {
        if (!editor?.isEditable || !blockId) return;
        const anchor = pendingInsertAnchor.current;
        const placement = pendingInsertPlacement.current;
        pendingInsertAnchor.current = null;
        pendingInsertPlacement.current = false;
        editor.view.dispatch(closeHistory(editor.state.tr));
        insertBlockAt(
          insertAnchorPos(anchor),
          {
            type: "documentRef",
            attrs: { id: newBlockId(), documentId, blockId },
          },
          placement,
        );
      },
      changeDocumentRef(referenceId, target) {
        if (!editor?.isEditable) return;
        let position: number | undefined;
        editor.state.doc.descendants((node, pos) => {
          if (
            node.type.name === "documentRef" &&
            node.attrs.id === referenceId
          ) {
            position = pos;
            return false;
          }
          return position === undefined;
        });
        if (position === undefined) return;
        const node = editor.state.doc.nodeAt(position);
        if (!node) return;
        const transaction = closeHistory(editor.state.tr);
        if (target) {
          transaction.setNodeMarkup(position, undefined, {
            ...node.attrs,
            documentId: target.documentId,
            blockId: target.blockId,
          });
        } else {
          transaction.delete(position, position + node.nodeSize);
        }
        editor.view.focus();
        editor.view.dispatch(transaction);
      },
      updateSnippetRevision(blockId, revision) {
        if (!editor) return;
        let targetPos: number | null = null;
        let targetAttrs: Record<string, unknown> | null = null;
        editor.state.doc.descendants((node, pos) => {
          if (node.type.name === "snippetRef" && node.attrs?.id === blockId) {
            targetPos = pos;
            targetAttrs = node.attrs as Record<string, unknown>;
            return false;
          }
          return true;
        });
        if (targetPos !== null && targetAttrs) {
          editor.view.dispatch(
            editor.state.tr.setNodeMarkup(targetPos, undefined, {
              ...(targetAttrs as Record<string, unknown>),
              revision,
            }),
          );
        }
      },
      scrollToBlock(blockId, options) {
        if (!editor || editor.isDestroyed || !blockId) return false;
        const escaped =
          typeof CSS !== "undefined" && typeof CSS.escape === "function"
            ? CSS.escape(blockId)
            : blockId.replace(/["\\]/g, "\\$&");
        const selector = `[data-block-id="${escaped}"]`;
        let el = editor.view.dom.querySelector<HTMLElement>(selector);
        if (!el) {
          let foundPos: number | null = null;
          editor.state.doc.descendants((node, pos) => {
            if (foundPos !== null) return false;
            if (node.attrs?.id === blockId) {
              foundPos = pos;
              return false;
            }
            return true;
          });
          if (foundPos !== null) {
            const domNode = editor.view.nodeDOM(foundPos);
            if (domNode instanceof HTMLElement) el = domNode;
          }
        }
        if (!el) return false;
        revealTabSection(el);
        if (scrollHighlightTimerRef.current) {
          window.clearTimeout(scrollHighlightTimerRef.current);
          scrollHighlightTimerRef.current = 0;
        }
        const highlightMs = options?.highlightMs ?? 2600;
        if (highlightMs > 0) {
          editor.view.dispatch(
            editor.view.state.tr
              .setMeta(blockHighlightKey, { blockId, inline: null })
              .setMeta("addToHistory", false),
          );
        }
        el.scrollIntoView?.({ block: "center" });
        if (highlightMs > 0) {
          scrollHighlightTimerRef.current = window.setTimeout(() => {
            if (editor.isDestroyed) return;
            editor.view.dispatch(
              editor.view.state.tr
                .setMeta(blockHighlightKey, { blockId: null, inline: null })
                .setMeta("addToHistory", false),
            );
            scrollHighlightTimerRef.current = 0;
          }, highlightMs);
        }
        return true;
      },
      scrollToAnnotation(threadId) {
        return scrollToAnnotationInEditor(editor, threadId, {
          pulse: true,
          pulseTimerRef: annotationPulseTimerRef,
        });
      },
      scrollToDraftAnnotation() {
        return scrollToDraftAnnotationInEditor(editor, {
          pulse: true,
          pulseTimerRef: annotationPulseTimerRef,
        });
      },
      openFindReplace(nextMode) {
        openFindReplaceRef.current(nextMode ?? "find");
      },
      closeFindReplace() {
        closeFindReplace();
      },
      setLiveStream(live) {
        externalLiveStreamRef.current = live;
        setDocumentLiveStream(editor, live);
        if (live?.streaming && editor && !editor.isDestroyed && editor.view) {
          requestAnimationFrame(() => {
            if (!editor || editor.isDestroyed || !editor.view) return;
            const caret = editor.view.dom.querySelector<HTMLElement>(
              '[data-testid="kdoc-ai-live-stream"] .kdoc-ai-stream-caret',
            );
            if (!caret) return;
            const rect = caret.getBoundingClientRect();
            const container = findNearestScrollParent(rootRef.current);
            const viewBottom = container
              ? container.getBoundingClientRect().bottom
              : window.innerHeight;
            if (rect.bottom > viewBottom - 24) {
              caret.scrollIntoView({ block: "nearest" });
            }
          });
        }
      },
      replaceDocument(next, options) {
        if (!editor) return false;
        return replaceKdocDocumentInEditor(editor, next, options, {
          imageSourceMode: imageSourceModeRef.current,
          customBlocks: coreCustomBlocksRef.current,
          withSuppressedUpdate: (suppress, run) => {
            if (!suppress) {
              run();
              return;
            }
            suppressUpdateEmitRef.current = true;
            try {
              run();
            } finally {
              suppressUpdateEmitRef.current = false;
            }
          },
          getScrollContainer: () => findNearestScrollParent(rootRef.current),
          onAfterReplace: () => {
            syncToc(editor);
            syncContextual(editor);
          },
        });
      },
      replaceKdocDocument(kdocDoc, options) {
        if (!editor) return false;
        return replaceKdocDocumentInEditor(editor, kdocDoc, options, {
          imageSourceMode: imageSourceModeRef.current,
          customBlocks: coreCustomBlocksRef.current,
          withSuppressedUpdate: (suppress, run) => {
            if (!suppress) {
              run();
              return;
            }
            suppressUpdateEmitRef.current = true;
            try {
              run();
            } finally {
              suppressUpdateEmitRef.current = false;
            }
          },
          getScrollContainer: () => findNearestScrollParent(rootRef.current),
          onAfterReplace: () => {
            syncToc(editor);
            syncContextual(editor);
          },
        });
      },
      appendKdocDocument(kdocDoc) {
        if (!editor) return false;
        return applyWholeDocumentKdocToEditor(editor, kdocDoc, "append");
      },
      getJSON() {
        if (!editor || editor.isDestroyed) return null;
        return editorJSON(editor);
      },
      getKdoc() {
        const json =
          editor && !editor.isDestroyed ? editorJSON(editor) : initialContent;
        return tiptapJsonToKdocDocument(json, {
          imageSourceMode: imageSourceModeRef.current,
          customBlocks: coreCustomBlocksRef.current,
        });
      },
      getHtml() {
        const json =
          editor && !editor.isDestroyed ? editorJSON(editor) : initialContent;
        return tiptapJsonToHtml(json, {
          resourceAdapter: resourceAdapterRef.current,
          imageSourceMode: imageSourceModeRef.current,
          customBlocks: coreCustomBlocksRef.current,
          ...imageSrcPolicyRef.current,
          locale: localeRef.current,
        });
      },
      async getHtmlAsync() {
        const json =
          editor && !editor.isDestroyed ? editorJSON(editor) : initialContent;
        return await tiptapJsonToHtmlAsync(json, {
          resourceAdapter: resourceAdapterRef.current,
          imageSourceMode: imageSourceModeRef.current,
          customBlocks: coreCustomBlocksRef.current,
          ...imageSrcPolicyRef.current,
          locale: localeRef.current,
        });
      },
      getValue() {
        const json =
          editor && !editor.isDestroyed ? editorJSON(editor) : initialContent;
        const mode = imageSourceModeRef.current;
        const kdoc = tiptapJsonToKdocDocument(json, {
          imageSourceMode: mode,
          customBlocks: coreCustomBlocksRef.current,
        });
        const html = kdocDocumentToHtml(kdoc, {
          resourceAdapter: resourceAdapterRef.current,
          imageSourceMode: mode,
          ...imageSrcPolicyRef.current,
          locale: localeRef.current,
        });
        return { kdoc, tiptap: json, html };
      },
      setValue(input, format) {
        if (!editor || editor.isDestroyed) return false;
        const resolvedFormat = format ?? detectEditorValueFormat(input);
        const normalized = normalizeEditorInputToTiptap(input, {
          format: resolvedFormat,
          imageSourceMode: imageSourceModeRef.current,
          resourceAdapter: resourceAdapterRef.current,
          customBlocks: coreCustomBlocksRef.current,
          ...imageSrcPolicyRef.current,
        });
        if (normalized.warnings.length > 0) {
          onImportWarnings(normalized.warnings);
        }
        try {
          const parsedDoc = editor.state.schema.nodeFromJSON(
            contentForEditor(normalized.tiptap),
          );
          const tr = editor.state.tr
            .replaceWith(0, editor.state.doc.content.size, parsedDoc.content)
            .setMeta("addToHistory", false)
            .setMeta(annotationHighlightKey, { resetLiveAnchors: true });
          suppressUpdateEmitRef.current = true;
          try {
            editor.view.dispatch(tr);
          } finally {
            suppressUpdateEmitRef.current = false;
          }
          syncToc(editor);
          syncContextual(editor);
          return true;
        } catch {
          return false;
        }
      },
      setHtml(html) {
        if (!editor || editor.isDestroyed) return false;
        const normalized = normalizeEditorInputToTiptap(html, {
          format: "html",
          imageSourceMode: imageSourceModeRef.current,
          resourceAdapter: resourceAdapterRef.current,
          ...imageSrcPolicyRef.current,
        });
        if (normalized.warnings.length > 0) {
          onImportWarnings(normalized.warnings);
        }
        try {
          const parsedDoc = editor.state.schema.nodeFromJSON(
            contentForEditor(normalized.tiptap),
          );
          const tr = editor.state.tr
            .replaceWith(0, editor.state.doc.content.size, parsedDoc.content)
            .setMeta("addToHistory", false)
            .setMeta(annotationHighlightKey, { resetLiveAnchors: true });
          suppressUpdateEmitRef.current = true;
          try {
            editor.view.dispatch(tr);
          } finally {
            suppressUpdateEmitRef.current = false;
          }
          syncToc(editor);
          syncContextual(editor);
          return true;
        } catch {
          return false;
        }
      },
      focus() {
        if (editor && !editor.isDestroyed) editor.chain().focus().run();
      },
      undo() {
        const strategy = externalExtensionsRef.current?.historyStrategy;
        if (strategy === "disabled") return;
        if (
          strategy &&
          typeof strategy === "object" &&
          strategy.mode === "external"
        ) {
          strategy.controller.undo();
          return;
        }
        if (editor) undo(editor.state, editor.view.dispatch);
      },
      redo() {
        const strategy = externalExtensionsRef.current?.historyStrategy;
        if (strategy === "disabled") return;
        if (
          strategy &&
          typeof strategy === "object" &&
          strategy.mode === "external"
        ) {
          strategy.controller.redo();
          return;
        }
        if (editor) redo(editor.state, editor.view.dispatch);
      },
      canUndo() {
        const strategy = externalExtensionsRef.current?.historyStrategy;
        if (strategy === "disabled") return false;
        if (
          strategy &&
          typeof strategy === "object" &&
          strategy.mode === "external"
        ) {
          return strategy.controller.canUndo?.() ?? false;
        }
        return editor ? undo(editor.state) : false;
      },
      canRedo() {
        const strategy = externalExtensionsRef.current?.historyStrategy;
        if (strategy === "disabled") return false;
        if (
          strategy &&
          typeof strategy === "object" &&
          strategy.mode === "external"
        ) {
          return strategy.controller.canRedo?.() ?? false;
        }
        return editor ? redo(editor.state) : false;
      },
      clearHistory() {
        const strategy = externalExtensionsRef.current?.historyStrategy;
        if (strategy === "disabled") return false;
        if (
          strategy &&
          typeof strategy === "object" &&
          strategy.mode === "external"
        ) {
          return strategy.controller.clearHistory?.() ?? false;
        }
        return editor ? clearEditorHistory(editor) : false;
      },
      setBlockPermissions(config, nextConstraint) {
        if (!editor || editor.isDestroyed) return;
        setBlockPermissions(editor.view, config, nextConstraint);
      },
      setAiSuggestions(candidateKdoc, options) {
        if (!editor || editor.isDestroyed) return null;
        return setAiSuggestionReview(editor, candidateKdoc, options);
      },
      getAiSuggestionReviewState() {
        return getAiSuggestionReviewState(editor);
      },
      acceptAiSuggestion(itemId) {
        return acceptAiSuggestionItem(editor, itemId);
      },
      rejectAiSuggestion(itemId) {
        return rejectAiSuggestionItem(editor, itemId);
      },
      acceptAllAiSuggestions() {
        return acceptAllAiSuggestions(editor);
      },
      rejectAllAiSuggestions() {
        return rejectAllAiSuggestions(editor);
      },
      stepAiSuggestion(delta) {
        return stepAiSuggestion(editor, delta);
      },
      clearAiSuggestions() {
        clearAiSuggestionReview(editor);
      },
    }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [editor],
  );
}
