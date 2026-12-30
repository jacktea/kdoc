import {
  forwardRef,
  useCallback,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import { createPortal } from "react-dom";
import { EditorContent } from "@tiptap/react";
import type { Editor } from "@tiptap/core";
import {
  KDOC_ZH_LABELS,
  kdocUiLabels,
  type KdocUiLabels,
} from "@jacktea/kdoc-renderer";
import {
  computeInitialTableColumnWidths,
  contentForEditor,
  createTableContent,
  dispatchHostShortcutOnce,
  DOCUMENT_INCLUDE_UPDATE_META,
  editorJSON,
  extractDocumentToc,
  extractDocumentTocFromJson,
  getAnnotationHighlightState,
  getDocumentIncludeResolvedMap,
  insertKinds as coreInsertKinds,
  kdocDocumentToHtml,
  matchIgnoredShortcut,
  normalizeEditorInputToTiptap,
  resolvedAnnotationSignature,
  resolvePortalContainer,
  safeNodeAt,
  selectionDeepestBlockPos,
  setDocumentLiveStream,
  supportsBlockAiMenu,
  tiptapJsonToKdocDocument,
  tocItemsEqual,
  type AiTriggerMode,
  type DocumentTocItem,
  type KdocEditorVariant,
  type KdocHostShortcutHandler,
  type KdocPreviewHostRef,
  type ResolvedAnnotationAnchor,
} from "../core/index.ts";
import {
  KdocEditorIsolateThemeContext,
  KdocEditorPortalContext,
  KdocEditorThemeContext,
} from "./chrome/EditorPrimitives.tsx";
import { BlockEditorShell } from "./BlockEditorShell.tsx";
import { ClassicEditorShell } from "./ClassicEditorShell.tsx";
import { useKdocEditor } from "./useKdocEditor.ts";
import { useFindReplace, type FindReplaceMode } from "./useFindReplace.ts";
import {
  availableTableWidthOf,
  classicEmptyHint,
  contextualStateKey,
  defaultEmptyHint,
  resolveChromeOptions,
  stageOf,
  type KdocEditorHandle,
  type KdocEditorProps,
} from "./editor/types.ts";
import { useCustomBlockPortals } from "./editor/useCustomBlockPortals.ts";
import { useEditorMediaAndAssets } from "./editor/useEditorMediaAndAssets.ts";
import { useEditorModalsAndPopovers } from "./editor/useEditorModalsAndPopovers.ts";
import { useEditorLifecycleSync } from "./editor/useEditorLifecycleSync.ts";
import { useEditorHandle } from "./editor/useEditorHandle.ts";
import {
  EditorContextualToolbar,
  EditorStatusOverlays,
  getContextualToolbarFlags,
  renderEditorBlockMenu,
  renderEditorSelectionBubble,
} from "./editor/EditorOverlays.tsx";

export * from "./editor/types.ts";

/**
 * KDoc 内容编辑器统一入口：编排共享 Tiptap 内核、句柄、生命周期同步与业务弹层，
 * 并在 `BlockEditorShell`（现代块式模式）与 `ClassicEditorShell`（传统富文本模式）
 * 之间支持运行期无损切换。
 */
export const KdocEditor = forwardRef<KdocEditorHandle, KdocEditorProps>(
  function KdocEditor(props, ref) {
    const {
      value,
      defaultValue,
      valueFormat,
      inputFormat,
      editable = true,
      mode = "edit",
      theme,
      isolateTheme,
      variant = "block",
      preset = "classic-standard",
      stickyHeader = true,
      toolbarWidth,
      restriction,
      ariaLabel = "正文",
      locale,
      resourceAdapter,
      imageSourceMode,
      allowLoopbackHttp,
      allowedImageSchemes,
      ignoredShortcuts,
      onHostShortcut,
      imageDisplay: imageDisplayProp,
      attachmentDisplay: attachmentDisplayProp,
      attachmentActions,
      previewHost,
      insertKinds,
      snippetApproved,
      uploadImage,
      importExternalImage,
      onRequestAsset,
      onRequestDocumentRef,
      documentLinkProject,
      onRequestDocumentLink,
      onRequestSnippetRef,
      resetKey,
      chrome,
      className,
      emptyHint,
      highlightBlockId,
      highlightInlineTarget,
      aiAssistant,
      annotations,
      draftAnnotationAnchor,
      activeAnnotationThreadId,
      focusedResolvedAnnotationThreadId,
      onRequestCreateAnnotation,
      renderAnnotationSidebar,
      blockPermissions,
      structureConstraint,
      blockChrome,
      renderBlockHeader,
      renderBlockFooter,
      includeEmbeddedHeadings = true,
      customBlocks,
      customBlockDataVersion,
      onAiSuggestionReviewChange,
      externalExtensions,
    } = props;

    const isClassic = variant === "classic";
    const chromeOptions = resolveChromeOptions(variant, chrome);
    const preview = mode === "preview";
    const disabled = preview || !editable;
    const hasRail = !disabled && chromeOptions.blockRail;
    const aiEnabled = Boolean(aiAssistant?.enabled && !disabled);
    const canAnnotate = Boolean(onRequestCreateAnnotation);
    const viewerClassicAnnotationBubble =
      isClassic && disabled && canAnnotate && !preview;
    const mountBlockShell =
      !isClassic ||
      chromeOptions.blockRail ||
      chromeOptions.blockMenu ||
      chromeOptions.blockToolbar ||
      chromeOptions.tableGuide ||
      chromeOptions.slashMenu ||
      chromeOptions.selectionBubble ||
      viewerClassicAnnotationBubble;

    const uiLabels = useMemo<KdocUiLabels>(
      () => (locale ? kdocUiLabels(locale) : KDOC_ZH_LABELS),
      [locale],
    );
    const uiLabelsRef = useRef(uiLabels);
    uiLabelsRef.current = uiLabels;
    const variantRef = useRef<KdocEditorVariant>(variant);
    variantRef.current = variant;
    const localeRef = useRef(locale);
    localeRef.current = locale;
    const includeEmbeddedHeadingsRef = useRef(
      includeEmbeddedHeadings !== false,
    );
    includeEmbeddedHeadingsRef.current = includeEmbeddedHeadings !== false;
    const ignoredShortcutsRef = useRef<readonly string[] | undefined>(
      ignoredShortcuts,
    );
    ignoredShortcutsRef.current = ignoredShortcuts;
    const onHostShortcutRef = useRef<KdocHostShortcutHandler | undefined>(
      onHostShortcut,
    );
    onHostShortcutRef.current = onHostShortcut;
    const externalExtensionsRef = useRef(externalExtensions);
    externalExtensionsRef.current = externalExtensions;
    const callbacksRef = useRef(props);
    callbacksRef.current = props;

    const rootRef = useRef<HTMLDivElement>(null);
    const [stageEl, setStageEl] = useState<HTMLDivElement | null>(null);
    const setRootNode = useCallback((node: HTMLDivElement | null) => {
      rootRef.current = node;
      setStageEl(node);
    }, []);
    const portalContainer = useMemo(
      () => resolvePortalContainer(stageEl),
      [stageEl],
    );

    const [contextualKey, setContextualKey] = useState("");
    void contextualKey;
    const [toolbarVersion, setToolbarVersion] = useState(0);
    const suppressUpdateEmitRef = useRef(false);
    const pendingDeletedAnnotationThreadIdsRef = useRef<Set<string>>(new Set());
    const pendingDeletedDraftRef = useRef(false);
    const lastResolvedSignatureRef = useRef<string>("");

    const portals = useCustomBlockPortals({
      blockChrome,
      renderBlockHeader,
      renderBlockFooter,
      customBlocks,
    });
    const ui = useEditorModalsAndPopovers({
      findReplaceEnabled: chromeOptions.findReplace,
      onAiSuggestionReviewChange,
    });

    const previewHostPropRef = useRef(previewHost);
    previewHostPropRef.current = previewHost;
    const effectivePreviewHostRef = useMemo<KdocPreviewHostRef>(
      () => ({
        get current() {
          const base = previewHostPropRef.current?.current ?? null;
          if (!base) return null;
          const hostDetach =
            base.onDetachSnippetRef ?? callbacksRef.current.onDetachSnippetRef;
          const hostOpen =
            base.onOpenSnippet ?? callbacksRef.current.onOpenSnippet;
          return {
            ...base,
            onDetachSnippetRef:
              hostDetach ??
              ((blockId, _snippetId, _revision, body) => {
                const res = ui.detachSnippetRefFnRef.current(blockId, body);
                if (res.inserted) {
                  ui.setNotice(
                    "已将关联引用转为可编辑内容，可按 Cmd/Ctrl+Z 撤销",
                  );
                } else if (res.error) {
                  ui.setNotice(res.error);
                }
              }),
            ...(hostOpen ? { onOpenSnippet: hostOpen } : {}),
          };
        },
      }),
      // eslint-disable-next-line react-hooks/exhaustive-deps
      [],
    );

    const media = useEditorMediaAndAssets({
      resourceAdapter,
      imageSourceMode,
      allowLoopbackHttp,
      allowedImageSchemes,
      imageDisplayProp,
      attachmentDisplayProp,
      previewHost,
      uploadImage,
      importExternalImage,
      rootRef,
      effectivePreviewHostRef,
      setNotice: ui.setNotice,
    });

    const menuItems = useMemo(() => {
      const hasDrawing = Boolean(
        effectivePreviewHostRef.current?.drawings?.openDrawingEditor,
      );
      const canInsertExternalImage =
        media.effectiveImageSourceMode === "external-allowed";
      return (insertKinds ?? coreInsertKinds).filter(([kind]) => {
        if (kind === "image-upload") {
          return Boolean(media.effectiveUploadImage) && !onRequestAsset;
        }
        if (kind === "image") {
          return Boolean(onRequestAsset) || canInsertExternalImage;
        }
        if (kind === "attachment") return Boolean(onRequestAsset);
        if (kind === "documentRef") return Boolean(onRequestDocumentRef);
        if (kind === "snippetRef") return Boolean(onRequestSnippetRef);
        if (kind === "drawingBlock") return hasDrawing;
        return true;
      });
    }, [
      media.effectiveImageSourceMode,
      media.effectiveUploadImage,
      effectivePreviewHostRef,
      insertKinds,
      onRequestAsset,
      onRequestDocumentRef,
      onRequestSnippetRef,
    ]);

    const normalizedInitial = useMemo(() => {
      const normalized = normalizeEditorInputToTiptap(value ?? defaultValue, {
        format: valueFormat ?? inputFormat,
        imageSourceMode: media.effectiveImageSourceMode,
        resourceAdapter: media.effectiveResourceAdapter,
        customBlocks: portals.coreCustomBlocksRef.current,
        ...media.effectiveImageSrcPolicy,
      });
      return {
        content: contentForEditor(normalized.tiptap),
        warnings: normalized.warnings,
      };
      // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [resetKey]);
    const initialContent = normalizedInitial.content;

    const [tocItems, setTocItems] = useState<DocumentTocItem[]>(() =>
      chromeOptions.toc ? extractDocumentTocFromJson(initialContent) : [],
    );
    const tocEnabledRef = useRef(chromeOptions.toc);
    tocEnabledRef.current = chromeOptions.toc;
    const syncToc = useCallback((e: Editor) => {
      if (!tocEnabledRef.current) return;
      const next = extractDocumentToc(e.state.doc, {
        includeEmbeddedHeadings: includeEmbeddedHeadingsRef.current,
        resolvedIncludes: getDocumentIncludeResolvedMap(e.state),
      });
      setTocItems((prev) => (tocItemsEqual(prev, next) ? prev : next));
    }, []);
    const setTocItemsEmpty = useCallback(
      () => setTocItems((prev) => (prev.length === 0 ? prev : [])),
      [],
    );
    const syncContextual = useCallback((e: Editor) => {
      const next = contextualStateKey(e);
      setContextualKey((prev) => (prev === next ? prev : next));
    }, []);
    const notifyResolvedIfChanged = useCallback(
      (resolved: readonly ResolvedAnnotationAnchor[]) => {
        const sig = resolvedAnnotationSignature(resolved);
        if (sig === lastResolvedSignatureRef.current) return;
        lastResolvedSignatureRef.current = sig;
        callbacksRef.current.onAnnotationAnchorsResolved?.(resolved);
      },
      [],
    );

    const editor = useKdocEditor({
      content: initialContent,
      editable: editable && !preview,
      externalExtensions,
      extensionOptions: {
        locale,
        uiLabelsRef,
        imageDisplay: media.imageDisplay,
        attachmentDisplay: media.attachmentDisplay,
        attachmentActions,
        previewHost: effectivePreviewHostRef,
        restriction,
        imageSourceMode: media.effectiveImageSourceMode,
        resourceAdapter: media.effectiveResourceAdapter ?? null,
        ...media.effectiveImageSrcPolicy,
        imageSrcPolicyRef: media.imageSrcPolicyRef,
        ignoredShortcuts,
        ignoredShortcutsRef,
        onHostShortcut,
        onHostShortcutRef,
        blockPermissions,
        structureConstraint,
        blockChrome: portals.chromeAdapterProxy,
        customBlocks: portals.coreCustomBlocks,
        includeEmbeddedHeadingsRef,
        onPermissionDenied: (e) => callbacksRef.current.onPermissionDenied?.(e),
        onBlockCreated: (e) => callbacksRef.current.onBlockCreated?.(e),
        onSectionInserted: (e) => callbacksRef.current.onSectionInserted?.(e),
        onSectionUpdated: (e) => callbacksRef.current.onSectionUpdated?.(e),
        onSectionDeleted: (e) => callbacksRef.current.onSectionDeleted?.(e),
        onTopBlockInserted: (e) => callbacksRef.current.onTopBlockInserted?.(e),
        onTopBlockUpdated: (e) => callbacksRef.current.onTopBlockUpdated?.(e),
        onTopBlockDeleted: (e) => callbacksRef.current.onTopBlockDeleted?.(e),
        onTopBlockDrop: (e) => callbacksRef.current.onTopBlockDrop?.(e),
        onTopBlockKeyDown: (ctx) =>
          Boolean(callbacksRef.current.onTopBlockKeyDown?.(ctx)),
        hostHooks: {
          onImageFiles: (files) => media.startImageUploadsRef.current(files),
          onExternalImages:
            media.effectiveUploadImage ||
            media.effectiveImportExternalImage ||
            media.effectiveImageSourceMode === "external-allowed"
              ? (items) => media.startExternalImageImportsRef.current(items)
              : undefined,
          ensureTrailingBlock: editable && !preview,
          documentLinkProject,
          onRequestBlockAnnotation: (blockId) =>
            ui.requestBlockAnnotationRef.current(blockId),
          onCopyBlockLink: (blockId) => ui.copyBlockLinkRef.current(blockId),
          onPreviewDrawing: (target) => media.previewDrawingRef.current(target),
          onSelectAnnotationThreads: (hits, context) =>
            callbacksRef.current.onSelectAnnotationThreads?.(hits, context),
        },
      },
      ariaLabel,
      role: "textbox",
      editorProps: {
        handleKeyDown: (view, event) => {
          const ignored = matchIgnoredShortcut(
            event,
            ignoredShortcutsRef.current,
          );
          if (ignored) {
            dispatchHostShortcutOnce(ignored, event, onHostShortcutRef.current);
            return false;
          }
          if (ui.blockShellKeyHandlerRef.current(view, event)) return true;
          if (
            ui.findReplaceEnabledRef.current &&
            (event.metaKey || event.ctrlKey) &&
            !event.shiftKey &&
            !event.altKey
          ) {
            const lowerKey = event.key.toLowerCase();
            if (lowerKey === "f" || lowerKey === "h") {
              event.preventDefault();
              ui.openFindReplaceRef.current(
                lowerKey === "h" ? "replace" : "find",
              );
              return true;
            }
          }
          if (
            (event.metaKey || event.ctrlKey) &&
            event.shiftKey &&
            !event.altKey &&
            event.key.toLowerCase() === "e"
          ) {
            event.preventDefault();
            ui.openInlineMathAtSelectionRef.current();
            return true;
          }
          if (
            (event.metaKey || event.ctrlKey) &&
            !event.shiftKey &&
            !event.altKey &&
            event.key.toLowerCase() === "k" &&
            view.editable
          ) {
            const docLinkMark = view.state.schema.marks.documentLink;
            const { from, to } = view.state.selection;
            const hasDocLink =
              Boolean(docLinkMark) &&
              from !== to &&
              view.state.doc.rangeHasMark(from, to, docLinkMark);
            if (!hasDocLink && view.state.schema.marks.link) {
              event.preventDefault();
              ui.openLinkDialogRef.current();
              return true;
            }
          }
          return false;
        },
      },
      callbacks: {
        onCreate: ({ editor: e }) => {
          syncContextual(e);
          syncToc(e);
          if (ui.externalLiveStreamRef.current) {
            setDocumentLiveStream(e, ui.externalLiveStreamRef.current);
          }
          callbacksRef.current.onReady?.();
        },
        onUpdate: ({ editor: e, transaction }) => {
          if (!transaction.docChanged) return;
          syncToc(e);
          syncContextual(e);
          const hlState = getAnnotationHighlightState(e.state);
          if (hlState?.resolved) notifyResolvedIfChanged(hlState.resolved);
          if (!e.isEditable || suppressUpdateEmitRef.current) return;
          if (transaction.getMeta("addToHistory") !== false) {
            if (hlState?.deletedTextThreadIds.length) {
              if (e.view?.composing) {
                for (const id of hlState.deletedTextThreadIds) {
                  pendingDeletedAnnotationThreadIdsRef.current.add(id);
                }
              } else {
                callbacksRef.current.onAnnotationsTextDeleted?.(
                  hlState.deletedTextThreadIds,
                );
              }
            }
            if (hlState?.draftTextDeleted) {
              if (e.view?.composing) pendingDeletedDraftRef.current = true;
              else callbacksRef.current.onDraftAnnotationTextDeleted?.();
            }
          }
          const nextJson = editorJSON(e);
          callbacksRef.current.onChange?.(nextJson);
          const {
            onValueChange: cbValue,
            onKdocChange: cbKdoc,
            onHtmlChange: cbHtml,
          } = callbacksRef.current;
          if (cbValue || cbKdoc || cbHtml) {
            const currentMode = media.imageSourceModeRef.current;
            const kdoc = tiptapJsonToKdocDocument(nextJson, {
              imageSourceMode: currentMode,
              normalized: true,
              customBlocks: portals.coreCustomBlocksRef.current,
            });
            cbKdoc?.(kdoc);
            if (cbValue || cbHtml) {
              const html = kdocDocumentToHtml(kdoc, {
                resourceAdapter: media.resourceAdapterRef.current,
                imageSourceMode: currentMode,
                ...media.imageSrcPolicyRef.current,
                locale: localeRef.current,
              });
              cbHtml?.(html);
              cbValue?.({ kdoc, tiptap: nextJson, html });
            }
          }
        },
        onSelectionUpdate: ({ editor: e }) => syncContextual(e),
        onTransaction: ({ editor: e, transaction }) => {
          if (transaction.getMeta(DOCUMENT_INCLUDE_UPDATE_META)) syncToc(e);
          if (
            variantRef.current === "classic" &&
            (transaction.docChanged ||
              transaction.selectionSet ||
              transaction.storedMarksSet)
          ) {
            setToolbarVersion((v) => v + 1);
          }
        },
      },
      deps: [resetKey],
    });

    const findReplace = useFindReplace({
      editor,
      enabled: chromeOptions.findReplace,
      editable: !disabled,
    });
    ui.openFindReplaceRef.current = (nextMode: FindReplaceMode = "find") => {
      if (!chromeOptions.findReplace) return;
      let seedQuery: string | undefined;
      if (editor && !editor.isDestroyed && !editor.state.selection.empty) {
        const { from, to } = editor.state.selection;
        const selected = editor.state.doc.textBetween(from, to, "\n");
        if (selected && selected.length <= 200 && !selected.includes("\n")) {
          seedQuery = selected;
        }
      }
      findReplace.openPanel(nextMode, seedQuery);
    };

    const onImportWarningsStable = useCallback(
      (
        warnings: Parameters<
          NonNullable<KdocEditorProps["onImportWarnings"]>
        >[0],
      ) => callbacksRef.current.onImportWarnings?.(warnings),
      [],
    );
    const onAnnotationsDeletedStable = useCallback(
      (ids: readonly string[]) =>
        callbacksRef.current.onAnnotationsTextDeleted?.(ids),
      [],
    );
    const onDraftDeletedStable = useCallback(
      () => callbacksRef.current.onDraftAnnotationTextDeleted?.(),
      [],
    );

    useEditorLifecycleSync({
      editor,
      editable,
      preview,
      disabled,
      isClassic,
      uiLabels,
      uiLabelsRef,
      normalizedInitialWarnings: normalizedInitial.warnings,
      blockPermissions,
      structureConstraint,
      customBlockDataVersion,
      includeEmbeddedHeadings,
      includeEmbeddedHeadingsRef,
      annotations,
      draftAnnotationAnchor,
      activeAnnotationThreadId,
      focusedResolvedAnnotationThreadId,
      highlightBlockId,
      highlightInlineTarget,
      tocEnabled: chromeOptions.toc,
      aiEnabled,
      aiSession: ui.aiSession,
      fontSizeMenuOpen: ui.fontSizeMenuOpen,
      fontSizeMenuRef: ui.fontSizeMenuRef,
      blockLinkCopied: ui.blockLinkCopied,
      notice: ui.notice,
      cropTargetRef: media.cropTargetRef,
      linkPreviewRef: ui.linkPreviewRef,
      aiSessionRef: ui.aiSessionRef,
      hadAiSessionRef: ui.hadAiSessionRef,
      externalLiveStreamRef: ui.externalLiveStreamRef,
      prevAiSuggestionSessionRef: ui.prevAiSuggestionSessionRef,
      onAiSuggestionReviewChangeRef: ui.onAiSuggestionReviewChangeRef,
      pendingDeletedAnnotationThreadIdsRef,
      pendingDeletedDraftRef,
      annotationPulseTimerRef: ui.annotationPulseTimerRef,
      noticeTimerRef: ui.noticeTimerRef,
      scrollHighlightTimerRef: ui.scrollHighlightTimerRef,
      inlineMathPopoverCloseRef: ui.inlineMathPopoverCloseRef,
      blockShellCloseOverlaysRef: ui.blockShellCloseOverlaysRef,
      onImportWarnings: onImportWarningsStable,
      onAnnotationsTextDeleted: onAnnotationsDeletedStable,
      onDraftAnnotationTextDeleted: onDraftDeletedStable,
      notifyResolvedIfChanged,
      syncToc,
      setTocItemsEmpty,
      setToolbarVersion,
      setColorPickerOpen: ui.setColorPickerOpen,
      setFontSizeMenuOpen: ui.setFontSizeMenuOpen,
      setLinkOpen: ui.setLinkOpen,
      setLinkPreview: ui.setLinkPreview,
      setCropTarget: media.setCropTarget,
      setAiSession: ui.setAiSession,
      setAiSuggestionSession: ui.setAiSuggestionSession,
      setBlockLinkCopied: ui.setBlockLinkCopied,
      setNotice: ui.setNotice,
    });

    const mediaActions = media.bindEditorActions(editor);

    useEditorHandle({
      ref,
      editor,
      initialContent,
      rootRef,
      imageDisplay: media.imageDisplay,
      pendingInsertAnchor: ui.pendingInsertAnchor,
      pendingInsertPlacement: ui.pendingInsertPlacement,
      scrollHighlightTimerRef: ui.scrollHighlightTimerRef,
      annotationPulseTimerRef: ui.annotationPulseTimerRef,
      externalLiveStreamRef: ui.externalLiveStreamRef,
      suppressUpdateEmitRef,
      imageSourceModeRef: media.imageSourceModeRef,
      resourceAdapterRef: media.resourceAdapterRef,
      imageSrcPolicyRef: media.imageSrcPolicyRef,
      localeRef,
      coreCustomBlocksRef: portals.coreCustomBlocksRef,
      detachSnippetRefFnRef: ui.detachSnippetRefFnRef,
      openFindReplaceRef: ui.openFindReplaceRef,
      externalExtensionsRef,
      onImportWarnings: onImportWarningsStable,
      closeFindReplace: findReplace.closePanel,
      insertAnchorPos: mediaActions.insertAnchorPos,
      insertBlockAt: mediaActions.insertBlockAt,
      insertImageAsset: mediaActions.insertImageAsset,
      insertExternalImageAt: mediaActions.insertExternalImageAt,
      editorContentWidth: mediaActions.editorContentWidth,
      keepBlockInPlaceAfterReplace: mediaActions.keepBlockInPlaceAfterReplace,
      syncToc,
      syncContextual,
    });

    if (!editor) return null;

    const actions = ui.bindEditorHandlers({
      editor,
      rootRef,
      preview,
      aiEnabled,
      canAnnotate,
      restriction,
      structureConstraint,
      callbacksRef,
      imageSourceModeRef: media.imageSourceModeRef,
      coreCustomBlocksRef: portals.coreCustomBlocksRef,
      effectivePreviewHostRef,
      uploadInputRef: media.uploadInputRef,
      setExternalImageError: media.setExternalImageError,
      setExternalImageDialogOpen: media.setExternalImageDialogOpen,
      insertAnchorPos: mediaActions.insertAnchorPos,
      insertBlockAt: mediaActions.insertBlockAt,
    });

    const contextualFlags = getContextualToolbarFlags(editor);
    const renderContextualToolbar = () => (
      <EditorContextualToolbar
        editor={editor}
        flags={contextualFlags}
        uiLabels={uiLabels}
        snippetApproved={snippetApproved}
        canAnnotate={canAnnotate}
        rootRef={rootRef}
        onAppendSiblingTab={actions.appendSiblingTab}
        onDownloadAttachment={(assetId) =>
          callbacksRef.current.onDownloadAttachment?.(assetId)
        }
        onRequestAsset={(req) => callbacksRef.current.onRequestAsset?.(req)}
        onTriggerBlockAnnotation={actions.triggerBlockAnnotation}
      />
    );

    const hint =
      emptyHint ??
      (locale?.toLowerCase().startsWith("en")
        ? isClassic
          ? "Start writing…"
          : "Start writing, or type “/” to insert content…"
        : isClassic
          ? classicEmptyHint
          : defaultEmptyHint);

    return (
      <KdocEditorPortalContext.Provider value={portalContainer}>
        <KdocEditorThemeContext.Provider value={theme}>
          <KdocEditorIsolateThemeContext.Provider value={isolateTheme}>
            <div
              className={[
                "kdoc-editor-shell",
                isClassic
                  ? "kdoc-editor-shell--classic"
                  : "kdoc-editor-shell--block",
                className,
              ]
                .filter(Boolean)
                .join(" ")}
              ref={setRootNode}
              data-kdoc-editor=""
              data-kdoc-editor-theme={theme}
              data-kdoc-editor-isolate-theme={isolateTheme ? "" : undefined}
              data-variant={variant}
              data-has-rail={hasRail ? "true" : "false"}
              data-preset={isClassic ? preset : undefined}
              data-editor-mode={mode}
              data-can-annotate={canAnnotate ? "true" : undefined}
              onKeyDownCapture={(event) => {
                const ignored = matchIgnoredShortcut(
                  event.nativeEvent,
                  ignoredShortcutsRef.current,
                );
                if (ignored) {
                  dispatchHostShortcutOnce(
                    ignored,
                    event.nativeEvent,
                    onHostShortcutRef.current,
                  );
                  return;
                }
                if (
                  ui.findReplaceEnabledRef.current &&
                  (event.metaKey || event.ctrlKey) &&
                  !event.shiftKey &&
                  !event.altKey
                ) {
                  const lowerKey = event.key.toLowerCase();
                  if (lowerKey === "f" || lowerKey === "h") {
                    event.preventDefault();
                    ui.openFindReplaceRef.current(
                      lowerKey === "h" ? "replace" : "find",
                    );
                  }
                }
              }}
            >
              {isClassic && (
                <ClassicEditorShell
                  editor={editor}
                  preset={preset}
                  stickyHeader={stickyHeader}
                  mode={mode}
                  editable={editable}
                  ignoredShortcuts={ignoredShortcuts}
                  onHostShortcut={onHostShortcut}
                  restriction={restriction}
                  insertKinds={insertKinds}
                  capabilities={{
                    hasImageUpload:
                      Boolean(media.effectiveUploadImage) && !onRequestAsset,
                    hasImagePicker: Boolean(onRequestAsset),
                    hasImageUrl:
                      media.effectiveImageSourceMode === "external-allowed",
                    hasAttachmentPicker: Boolean(onRequestAsset),
                    hasDrawingEditor: Boolean(
                      effectivePreviewHostRef.current?.drawings
                        ?.openDrawingEditor,
                    ),
                    hasSnippetPicker: Boolean(onRequestSnippetRef),
                    hasDocumentRefPicker: Boolean(onRequestDocumentRef),
                    hasDocumentLinkPicker: Boolean(onRequestDocumentLink),
                  }}
                  toolbarVersion={toolbarVersion}
                  toolbarWidth={toolbarWidth}
                  imageCropEnabled={chromeOptions.imageCrop}
                  canAnnotate={canAnnotate}
                  aiEnabled={aiEnabled}
                  onInsertKind={(kind) => actions.insert(kind)}
                  onInsertTable={(rows, cols) => {
                    const targetPos = mediaActions.insertAnchorPos(null);
                    mediaActions.insertBlockAt(
                      targetPos,
                      createTableContent(
                        rows,
                        cols,
                        computeInitialTableColumnWidths(
                          cols,
                          availableTableWidthOf(editor, targetPos),
                        ),
                      ),
                      false,
                    );
                  }}
                  onOpenLinkDialog={() => {
                    ui.setLinkError("");
                    ui.setLinkOpen(true);
                  }}
                  onInsertInlineMath={() =>
                    ui.openInlineMathAtSelectionRef.current()
                  }
                  onImageAction={(actionMode) => {
                    if (actionMode === "upload") actions.insert("image-upload");
                    else if (actionMode === "url") {
                      actions.closeAllShellOverlays(false);
                      ui.pendingInsertAnchor.current = null;
                      ui.pendingInsertPlacement.current = false;
                      media.setExternalImageError("");
                      media.setExternalImageDialogOpen(true);
                    } else actions.insert("image");
                  }}
                  onImageCrop={(target) => media.setCropTarget(target)}
                  onImageEditCaption={(blockId) => {
                    const page = stageOf(rootRef.current);
                    page
                      ?.querySelector<HTMLElement>(
                        `.tiptap .image-block[data-block-id="${blockId}"]`,
                      )
                      ?.dispatchEvent(new CustomEvent("start-edit-caption"));
                  }}
                  onAnnotateBlock={(blockId) =>
                    actions.triggerBlockAnnotation(blockId, "image_bubble")
                  }
                  onAnnotate={() => {
                    if (!editor.state.selection.empty) {
                      actions.triggerSelectionAnnotation("selection_bubble");
                    } else {
                      actions.triggerBlockAnnotation(
                        selectionDeepestBlockPos(editor),
                        "block_toolbar",
                      );
                    }
                  }}
                  onOpenAi={(triggerEl) => {
                    const blockPos = selectionDeepestBlockPos(editor);
                    const blockNode = safeNodeAt(editor.state.doc, blockPos);
                    const triggerMode: AiTriggerMode = !editor.state.selection
                      .empty
                      ? "selection"
                      : supportsBlockAiMenu(blockNode?.type.name)
                        ? "block"
                        : "insert";
                    const stage = stageOf(rootRef.current);
                    let coords: { top: number; left: number } | undefined;
                    if (triggerEl && stage) {
                      const stageRect = stage.getBoundingClientRect();
                      const btnRect = triggerEl.getBoundingClientRect();
                      coords = {
                        top: Math.max(8, btnRect.bottom - stageRect.top + 8),
                        left: Math.max(8, btnRect.left - stageRect.left - 200),
                      };
                    }
                    actions.openAiSession(triggerMode, { blockPos, coords });
                  }}
                  showImageContextBar={!chromeOptions.selectionBubble}
                  showTableContextBar={!chromeOptions.tableGuide}
                  renderContextualContent={
                    chromeOptions.blockToolbar
                      ? undefined
                      : renderContextualToolbar
                  }
                />
              )}
              {mountBlockShell && (
                <BlockEditorShell
                  editor={editor}
                  rootRef={rootRef}
                  disabled={disabled}
                  editable={editable}
                  preview={preview}
                  canAnnotate={canAnnotate}
                  aiEnabled={aiEnabled}
                  restriction={restriction}
                  structureConstraint={structureConstraint}
                  getBlockHandleConfig={(ctx) =>
                    callbacksRef.current.getBlockHandleConfig?.(ctx)
                  }
                  hasCustomMenuForBlock={(layer, block) => {
                    const node = safeNodeAt(editor.state.doc, block.pos);
                    if (!node) return false;
                    if (
                      portals.customBlocksRef.current?.some(
                        (def) =>
                          def.name === node.type.name &&
                          (Boolean(def.getMenuItems) ||
                            Boolean(def.renderMenu)),
                      )
                    ) {
                      return true;
                    }
                    return (
                      layer === "outer" &&
                      (Boolean(callbacksRef.current.getBlockMenuItems) ||
                        Boolean(callbacksRef.current.renderCustomBlockMenu))
                    );
                  }}
                  menuItems={menuItems}
                  chrome={{
                    blockRail: chromeOptions.blockRail,
                    blockMenu: chromeOptions.blockMenu,
                    blockToolbar: chromeOptions.blockToolbar,
                    tableGuide: chromeOptions.tableGuide,
                    slashMenu: chromeOptions.slashMenu,
                    selectionBubble:
                      chromeOptions.selectionBubble ||
                      viewerClassicAnnotationBubble,
                    drag: chromeOptions.drag,
                  }}
                  bubbleFocusHold={
                    ui.linkOpen ||
                    ui.colorPickerOpen ||
                    ui.fontSizeMenuOpen ||
                    Boolean(ui.aiSession)
                  }
                  hasDocumentLinkRequest={Boolean(onRequestDocumentLink)}
                  contextual={contextualFlags.contextual}
                  onInsertKind={actions.insert}
                  onInsertBlockAt={mediaActions.insertBlockAt}
                  onOpenInlineMathAtSelection={() =>
                    ui.openInlineMathAtSelectionRef.current()
                  }
                  onOpenAiFromSlash={(blockPos, coords) =>
                    actions.openAiSession("insert", { blockPos, coords })
                  }
                  onOpenAiFromMenu={(menuMode, blockPos, coords) =>
                    actions.openAiSession(menuMode, { blockPos, coords })
                  }
                  onCopyBlockLink={actions.copyBlockLink}
                  availableTableWidth={(anchorPos) =>
                    availableTableWidthOf(editor, anchorPos)
                  }
                  renderContextualToolbar={renderContextualToolbar}
                  renderBlockMenu={(params) =>
                    renderEditorBlockMenu({
                      editor,
                      params,
                      restriction,
                      structureConstraint,
                      aiEnabled,
                      canAnnotate,
                      customBlocks: portals.customBlocksRef.current,
                      getBlockMenuItems: callbacksRef.current.getBlockMenuItems,
                      renderCustomBlockMenu:
                        callbacksRef.current.renderCustomBlockMenu,
                      onInsert: actions.insert,
                      onConvert: actions.convertBlockAtPos,
                      onBlockAction: actions.blockActionAt,
                      onCopyBlockLink: actions.copyBlockLink,
                      onTriggerBlockAnnotation: actions.triggerBlockAnnotation,
                    })
                  }
                  renderSelectionBubble={(params) =>
                    renderEditorSelectionBubble({
                      editor,
                      params,
                      disabled,
                      canAnnotate,
                      aiEnabled,
                      aiSession: ui.aiSession,
                      chromeOptions,
                      imageDisplay: media.imageDisplay,
                      rootRef,
                      fontSizeMenuOpen: ui.fontSizeMenuOpen,
                      fontSizeMenuRef: ui.fontSizeMenuRef,
                      setFontSizeMenuOpen: ui.setFontSizeMenuOpen,
                      setColorPickerOpen: ui.setColorPickerOpen,
                      setLinkError: ui.setLinkError,
                      setLinkOpen: ui.setLinkOpen,
                      setCropTarget: media.setCropTarget,
                      setLightbox: media.setLightbox,
                      setNotice: ui.setNotice,
                      setToolbarVersion,
                      onRequestDocumentLink,
                      onRequestAsset: callbacksRef.current.onRequestAsset,
                      onDownloadAttachment:
                        callbacksRef.current.onDownloadAttachment,
                      onOpenInlineMathAtSelection: () =>
                        ui.openInlineMathAtSelectionRef.current(),
                      onOpenAiSession: actions.openAiSession,
                      onTriggerSelectionAnnotation:
                        actions.triggerSelectionAnnotation,
                      onTriggerBlockAnnotation: actions.triggerBlockAnnotation,
                      onBlockAction: actions.blockActionAt,
                      onConvertBlock: actions.convertBlockAtPos,
                    })
                  }
                  keyHandlerRef={ui.blockShellKeyHandlerRef}
                  closeOverlaysRef={ui.blockShellCloseOverlaysRef}
                  openTablePickerRef={ui.blockShellOpenTablePickerRef}
                  openColumnsPickerRef={ui.blockShellOpenColumnsPickerRef}
                />
              )}
              <EditorStatusOverlays
                editor={editor}
                disabled={disabled}
                chromeOptions={chromeOptions}
                blockLinkCopied={ui.blockLinkCopied}
                uploads={media.uploads}
                setUploads={media.setUploads}
                notice={ui.notice}
                setNotice={ui.setNotice}
                aiSuggestionSession={ui.aiSuggestionSession}
                aiSession={ui.aiSession}
                aiEnabled={aiEnabled}
                aiAssistant={aiAssistant}
                restriction={restriction}
                rootRef={rootRef}
                stageEl={stageEl}
                aiLiveStreamRafRef={ui.aiLiveStreamRafRef}
                aiLiveStreamPendingRef={ui.aiLiveStreamPendingRef}
                imageSourceModeRef={media.imageSourceModeRef}
                coreCustomBlocksRef={portals.coreCustomBlocksRef}
                imageSrcPolicyRef={media.imageSrcPolicyRef}
                findReplace={findReplace}
                linkPreview={ui.linkPreview}
                setLinkPreview={ui.setLinkPreview}
                effectivePreviewHostRef={effectivePreviewHostRef}
                onRequestDocumentLink={onRequestDocumentLink}
                tocItems={tocItems}
                renderAnnotationSidebar={renderAnnotationSidebar}
                activeAnnotationThreadId={activeAnnotationThreadId}
                draftAnnotationAnchor={draftAnnotationAnchor}
                annotationPulseTimerRef={ui.annotationPulseTimerRef}
                uploadInputRef={media.uploadInputRef}
                pendingInsertAnchor={ui.pendingInsertAnchor}
                pendingInsertPlacement={ui.pendingInsertPlacement}
                onRunImageUploads={mediaActions.runImageUploads}
                externalImageDialogOpen={media.externalImageDialogOpen}
                setExternalImageDialogOpen={media.setExternalImageDialogOpen}
                externalImageError={media.externalImageError}
                setExternalImageError={media.setExternalImageError}
                onInsertExternalImageAt={mediaActions.insertExternalImageAt}
                linkOpen={ui.linkOpen}
                setLinkOpen={ui.setLinkOpen}
                linkError={ui.linkError}
                setLinkError={ui.setLinkError}
                lightbox={media.lightbox}
                setLightbox={media.setLightbox}
                cropTarget={media.cropTarget}
                setCropTarget={media.setCropTarget}
                imageDisplay={media.imageDisplay}
                onCropComplete={mediaActions.handleCropComplete}
                onCloseAiSession={actions.closeAiSession}
              />
              <div
                className={
                  isClassic ? "editor-body kdoc-classic-canvas" : "editor-body"
                }
                data-empty={editor.isEmpty ? "true" : undefined}
                style={
                  { "--kdoc-empty-hint": JSON.stringify(hint) } as CSSProperties
                }
                onClickCapture={actions.previewNavigate}
              >
                <EditorContent editor={editor} />
              </div>
              {portals.portalEntries.map((entry) => {
                if (
                  entry.slot === "custom-header" ||
                  entry.slot === "custom-footer" ||
                  entry.slot === "custom-leaf"
                ) {
                  if (!entry.customDefName || !entry.customCtx) return null;
                  const liveDef = portals.customBlocksRef.current?.find(
                    (def) => def.name === entry.customDefName,
                  );
                  const renderer =
                    entry.slot === "custom-header"
                      ? liveDef?.renderHeader
                      : entry.slot === "custom-footer"
                        ? liveDef?.renderFooter
                        : liveDef?.renderLeaf;
                  if (!renderer) return null;
                  return createPortal(
                    renderer(entry.customCtx),
                    entry.container,
                    entry.key,
                  );
                }
                const renderer =
                  entry.slot === "header"
                    ? portals.renderBlockHeaderRef.current
                    : portals.renderBlockFooterRef.current;
                if (!renderer) return null;
                return createPortal(
                  renderer(entry.ctx),
                  entry.container,
                  entry.key,
                );
              })}
            </div>
          </KdocEditorIsolateThemeContext.Provider>
        </KdocEditorThemeContext.Provider>
      </KdocEditorPortalContext.Provider>
    );
  },
);
