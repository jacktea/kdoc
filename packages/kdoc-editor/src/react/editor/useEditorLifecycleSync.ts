import { useEffect, useRef, type MutableRefObject } from "react";
import type { Editor } from "@tiptap/core";
import type { KdocUiLabels } from "@jacktea/kdoc-renderer";
import type {
  BlockPermissionConfig,
  KdocStructureConstraint,
} from "@jacktea/kdoc-tiptap/permissions";
import {
  blockHighlightKey,
  blockPermissionPluginKey,
  canEditBlockAt,
  closeActiveNumberingPopover,
  getAnnotationHighlightState,
  HEADING_NUMBERING_REFRESH_META,
  scrollToAnnotationInEditor,
  setAiAnchorHighlight,
  setAiLiveStream,
  setAnnotationHighlightState,
  setBlockPermissions,
  setDocumentLiveStream,
  subscribeBlockPermissionSync,
  syncCalloutTitlesInRoot,
  syncCustomBlockViews,
  tableScrollTabIndexKey,
  type AnnotationAnchor,
  type AnnotationThreadInput,
  type InlineHighlightTarget,
  type KdocHtmlImportWarning,
  type ResolvedAnnotationAnchor,
} from "../../core/index.ts";
import {
  acceptAiSuggestionItem,
  getAiSuggestionReviewState,
  registerAiSuggestionActionHandlers,
  rejectAiSuggestionItem,
  type AiSuggestionReviewSession,
} from "../../core/aiSuggestionReview.ts";
import type { ImageCropTarget } from "../chrome/ImageCropModal.tsx";
import type {
  AiSessionState,
  LinkPreviewState,
} from "./useEditorModalsAndPopovers.ts";

export interface UseEditorLifecycleSyncOptions {
  editor: Editor | null;
  editable: boolean;
  preview: boolean;
  disabled: boolean;
  isClassic: boolean;
  uiLabels: KdocUiLabels;
  uiLabelsRef: MutableRefObject<KdocUiLabels>;
  normalizedInitialWarnings: readonly KdocHtmlImportWarning[];
  blockPermissions?: BlockPermissionConfig;
  structureConstraint?: KdocStructureConstraint;
  customBlockDataVersion?: unknown;
  includeEmbeddedHeadings: boolean;
  includeEmbeddedHeadingsRef: MutableRefObject<boolean>;
  annotations?: readonly AnnotationThreadInput[];
  draftAnnotationAnchor?: AnnotationAnchor | null;
  activeAnnotationThreadId?: string | null;
  focusedResolvedAnnotationThreadId?: string | null;
  highlightBlockId?: string | null;
  highlightInlineTarget?: InlineHighlightTarget | null;
  tocEnabled: boolean;
  aiEnabled: boolean;
  aiSession: AiSessionState | null;
  fontSizeMenuOpen: boolean;
  fontSizeMenuRef: MutableRefObject<HTMLDivElement | null>;
  blockLinkCopied: boolean;
  notice: string;
  cropTargetRef: MutableRefObject<ImageCropTarget | null>;
  linkPreviewRef: MutableRefObject<LinkPreviewState | null>;
  aiSessionRef: MutableRefObject<AiSessionState | null>;
  hadAiSessionRef: MutableRefObject<boolean>;
  externalLiveStreamRef: MutableRefObject<{
    text: string;
    streaming: boolean;
  } | null>;
  prevAiSuggestionSessionRef: MutableRefObject<AiSuggestionReviewSession | null>;
  onAiSuggestionReviewChangeRef: MutableRefObject<
    ((session: AiSuggestionReviewSession | null) => void) | undefined
  >;
  pendingDeletedAnnotationThreadIdsRef: MutableRefObject<Set<string>>;
  pendingDeletedDraftRef: MutableRefObject<boolean>;
  annotationPulseTimerRef: MutableRefObject<number>;
  noticeTimerRef: MutableRefObject<number>;
  scrollHighlightTimerRef: MutableRefObject<number>;
  inlineMathPopoverCloseRef: MutableRefObject<(() => void) | null>;
  blockShellCloseOverlaysRef: MutableRefObject<(() => void) | null>;
  onImportWarnings: (warnings: readonly KdocHtmlImportWarning[]) => void;
  onAnnotationsTextDeleted: (threadIds: readonly string[]) => void;
  onDraftAnnotationTextDeleted: () => void;
  notifyResolvedIfChanged: (
    resolved: readonly ResolvedAnnotationAnchor[],
  ) => void;
  syncToc: (e: Editor) => void;
  setTocItemsEmpty: () => void;
  setToolbarVersion: (updater: (v: number) => number) => void;
  setColorPickerOpen: (open: boolean) => void;
  setFontSizeMenuOpen: (open: boolean) => void;
  setLinkOpen: (open: boolean) => void;
  setLinkPreview: (next: LinkPreviewState | null) => void;
  setCropTarget: (next: ImageCropTarget | null) => void;
  setAiSession: (next: AiSessionState | null) => void;
  setAiSuggestionSession: (next: AiSuggestionReviewSession | null) => void;
  setBlockLinkCopied: (copied: boolean) => void;
  setNotice: (msg: string) => void;
}

export function useEditorLifecycleSync({
  editor,
  editable,
  preview,
  disabled,
  isClassic,
  uiLabels,
  uiLabelsRef,
  normalizedInitialWarnings,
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
  tocEnabled,
  aiEnabled,
  aiSession,
  fontSizeMenuOpen,
  fontSizeMenuRef,
  blockLinkCopied,
  notice,
  cropTargetRef,
  linkPreviewRef,
  aiSessionRef,
  hadAiSessionRef,
  externalLiveStreamRef,
  prevAiSuggestionSessionRef,
  onAiSuggestionReviewChangeRef,
  pendingDeletedAnnotationThreadIdsRef,
  pendingDeletedDraftRef,
  annotationPulseTimerRef,
  noticeTimerRef,
  scrollHighlightTimerRef,
  inlineMathPopoverCloseRef,
  blockShellCloseOverlaysRef,
  onImportWarnings,
  onAnnotationsTextDeleted,
  onDraftAnnotationTextDeleted,
  notifyResolvedIfChanged,
  syncToc,
  setTocItemsEmpty,
  setToolbarVersion,
  setColorPickerOpen,
  setFontSizeMenuOpen,
  setLinkOpen,
  setLinkPreview,
  setCropTarget,
  setAiSession,
  setAiSuggestionSession,
  setBlockLinkCopied,
  setNotice,
}: UseEditorLifecycleSyncOptions): void {
  const lastEmittedWarningsRef = useRef<readonly KdocHtmlImportWarning[]>([]);
  const lastActiveThreadIdRef = useRef<string | null>(null);
  const prevPermSnapRef = useRef<{
    docDefaultEdit: boolean;
    permissions: Record<string, { edit: boolean }>;
  } | null>(null);
  const permMountSkipRef = useRef(true);
  const customDataVersionSkipRef = useRef(true);
  const includeHeadingsSkipRef = useRef(true);

  useEffect(() => {
    if (
      normalizedInitialWarnings.length > 0 &&
      normalizedInitialWarnings !== lastEmittedWarningsRef.current
    ) {
      lastEmittedWarningsRef.current = normalizedInitialWarnings;
      onImportWarnings(normalizedInitialWarnings);
    }
  }, [normalizedInitialWarnings, onImportWarnings]);

  useEffect(() => {
    if (!editor || editor.isDestroyed) return;
    editor.setEditable(editable && !preview);
    editor.view.dispatch(
      editor.view.state.tr
        .setMeta(tableScrollTabIndexKey, preview || !editable)
        .setMeta("addToHistory", false),
    );
    if (isClassic) setToolbarVersion((v) => v + 1);
  }, [editor, editable, preview, isClassic, setToolbarVersion]);

  useEffect(() => {
    uiLabelsRef.current = uiLabels;
    if (!editor || editor.isDestroyed) return;
    syncCalloutTitlesInRoot(editor.view.dom, uiLabels);
  }, [editor, uiLabels, uiLabelsRef]);

  useEffect(() => {
    if (!disabled) return;
    inlineMathPopoverCloseRef.current?.();
    closeActiveNumberingPopover(false);
    setColorPickerOpen(false);
    setFontSizeMenuOpen(false);
    setLinkOpen(false);
    setLinkPreview(null);
    setCropTarget(null);
    setAiSession(null);
    blockShellCloseOverlaysRef.current?.();
  }, [
    disabled,
    inlineMathPopoverCloseRef,
    blockShellCloseOverlaysRef,
    setColorPickerOpen,
    setFontSizeMenuOpen,
    setLinkOpen,
    setLinkPreview,
    setCropTarget,
    setAiSession,
  ]);

  useEffect(() => {
    if (!editor || editor.isDestroyed) return;
    if (permMountSkipRef.current) {
      permMountSkipRef.current = false;
      return;
    }
    setBlockPermissions(
      editor.view,
      blockPermissions ?? {},
      structureConstraint,
    );
  }, [editor, blockPermissions, structureConstraint]);

  useEffect(() => {
    if (!editor || editor.isDestroyed) return;
    if (customDataVersionSkipRef.current) {
      customDataVersionSkipRef.current = false;
      return;
    }
    syncCustomBlockViews(editor.view);
  }, [editor, customBlockDataVersion]);

  useEffect(() => {
    if (!editor || editor.isDestroyed) return;
    if (includeHeadingsSkipRef.current) {
      includeHeadingsSkipRef.current = false;
      return;
    }
    includeEmbeddedHeadingsRef.current = includeEmbeddedHeadings !== false;
    editor.view.dispatch(
      editor.view.state.tr
        .setMeta(HEADING_NUMBERING_REFRESH_META, true)
        .setMeta("addToHistory", false),
    );
    syncToc(editor);
  }, [editor, includeEmbeddedHeadings, includeEmbeddedHeadingsRef, syncToc]);

  useEffect(() => {
    if (!editor || editor.isDestroyed) return;
    const findPosByBlockId = (blockId: string): number | null => {
      if (!blockId) return null;
      let hit: number | null = null;
      editor.state.doc.descendants((node, pos) => {
        if (hit !== null) return false;
        if (node.isBlock && node.attrs?.id === blockId) {
          hit = pos;
          return false;
        }
        return true;
      });
      return hit;
    };
    const snapshotPermissions = () => {
      const ps = blockPermissionPluginKey.getState(editor.state);
      if (!ps) return null;
      const permissions: Record<string, { edit: boolean }> = {};
      for (const [id, bits] of Object.entries(ps.permissions)) {
        permissions[id] = { edit: bits.edit };
      }
      return { docDefaultEdit: ps.docDefault.edit, permissions };
    };
    prevPermSnapRef.current = snapshotPermissions();
    return subscribeBlockPermissionSync(editor.view, () => {
      if (editor.isDestroyed) return;
      const prevSnap = prevPermSnapRef.current;
      const nextSnap = snapshotPermissions();
      let anyEditTightened = false;
      if (prevSnap && nextSnap) {
        if (prevSnap.docDefaultEdit && !nextSnap.docDefaultEdit) {
          anyEditTightened = true;
        } else {
          for (const [id, bits] of Object.entries(nextSnap.permissions)) {
            if (prevSnap.permissions[id]?.edit && !bits.edit) {
              anyEditTightened = true;
              break;
            }
          }
        }
      }
      prevPermSnapRef.current = nextSnap;

      const canEditCurrent = canEditBlockAt(
        editor.state,
        editor.state.selection.from,
      );
      if (!canEditCurrent) {
        inlineMathPopoverCloseRef.current?.();
        closeActiveNumberingPopover(false);
        setColorPickerOpen(false);
        setFontSizeMenuOpen(false);
        setLinkOpen(false);
        setLinkPreview(null);
        setCropTarget(null);
        setAiSession(null);
        blockShellCloseOverlaysRef.current?.();
      } else {
        const activeCrop = cropTargetRef.current;
        if (activeCrop) {
          const cropPos = findPosByBlockId(activeCrop.blockId);
          if (cropPos === null || !canEditBlockAt(editor.state, cropPos)) {
            setCropTarget(null);
          }
        }

        const activeAi = aiSessionRef.current;
        if (activeAi) {
          const { anchor } = activeAi;
          let aiEditable = true;
          if (anchor.sourceBlockId) {
            const aiPos = findPosByBlockId(anchor.sourceBlockId);
            if (aiPos === null || !canEditBlockAt(editor.state, aiPos)) {
              aiEditable = false;
            }
          } else {
            const clampedPos = Math.max(
              0,
              Math.min(anchor.blockPos, editor.state.doc.content.size),
            );
            aiEditable = canEditBlockAt(editor.state, clampedPos);
          }
          if (aiEditable && anchor.mode === "selection") {
            const from = Math.max(
              0,
              Math.min(anchor.from, editor.state.doc.content.size),
            );
            const to = Math.max(
              from,
              Math.min(anchor.to, editor.state.doc.content.size),
            );
            editor.state.doc.nodesBetween(from, to, (node, pos) => {
              if (!aiEditable) return false;
              if (node.isTextblock && !canEditBlockAt(editor.state, pos)) {
                aiEditable = false;
                return false;
              }
              return true;
            });
          }
          if (!aiEditable) {
            setAiSession(null);
          }
        }

        const activeLinkPreview = linkPreviewRef.current;
        if (activeLinkPreview) {
          const hostBlockId = activeLinkPreview.trigger
            .closest?.("[data-block-id]")
            ?.getAttribute("data-block-id");
          if (hostBlockId) {
            const linkPos = findPosByBlockId(hostBlockId);
            if (linkPos === null || !canEditBlockAt(editor.state, linkPos)) {
              setLinkPreview(null);
            }
          } else if (anyEditTightened) {
            setLinkPreview(null);
          }
        }

        if (anyEditTightened) {
          inlineMathPopoverCloseRef.current?.();
          closeActiveNumberingPopover(false);
        }
      }
      setToolbarVersion((v) => v + 1);
    });
  }, [
    editor,
    cropTargetRef,
    aiSessionRef,
    linkPreviewRef,
    inlineMathPopoverCloseRef,
    blockShellCloseOverlaysRef,
    setColorPickerOpen,
    setFontSizeMenuOpen,
    setLinkOpen,
    setLinkPreview,
    setCropTarget,
    setAiSession,
    setToolbarVersion,
  ]);

  useEffect(() => {
    if (!fontSizeMenuOpen) return;
    const handleMouseDown = (event: MouseEvent) => {
      if (
        fontSizeMenuRef.current &&
        !fontSizeMenuRef.current.contains(event.target as Node)
      ) {
        setFontSizeMenuOpen(false);
      }
    };
    document.addEventListener("mousedown", handleMouseDown);
    return () => document.removeEventListener("mousedown", handleMouseDown);
  }, [fontSizeMenuOpen, fontSizeMenuRef, setFontSizeMenuOpen]);

  useEffect(() => {
    if (!editor || editor.isDestroyed) return;
    const resolved = setAnnotationHighlightState(editor, {
      threads: annotations ?? [],
      activeThreadId: activeAnnotationThreadId ?? null,
      focusedResolvedThreadId: focusedResolvedAnnotationThreadId ?? null,
      draftAnchor: draftAnnotationAnchor ?? null,
    });
    notifyResolvedIfChanged(resolved);

    const nextActive = activeAnnotationThreadId ?? null;
    if (nextActive && nextActive !== lastActiveThreadIdRef.current) {
      lastActiveThreadIdRef.current = nextActive;
      const raf = requestAnimationFrame(() => {
        if (!editor.isDestroyed) {
          scrollToAnnotationInEditor(editor, nextActive, {
            pulse: true,
            pulseTimerRef: annotationPulseTimerRef,
          });
        }
      });
      return () => cancelAnimationFrame(raf);
    }
    if (!nextActive) {
      lastActiveThreadIdRef.current = null;
    }
    return undefined;
  }, [
    editor,
    annotations,
    draftAnnotationAnchor,
    activeAnnotationThreadId,
    focusedResolvedAnnotationThreadId,
    notifyResolvedIfChanged,
    annotationPulseTimerRef,
  ]);

  useEffect(() => {
    if (!editor || editor.isDestroyed || !editor.view?.dom) return;
    const dom = editor.view.dom;
    const handleCompositionEnd = () => {
      window.setTimeout(() => {
        if (editor.isDestroyed || !editor.view || editor.view.composing) {
          return;
        }
        const hlState = getAnnotationHighlightState(editor.state);
        if (pendingDeletedAnnotationThreadIdsRef.current.size > 0 && hlState) {
          const stillDeleted = Array.from(
            pendingDeletedAnnotationThreadIdsRef.current,
          ).filter((id) => {
            const found = hlState.resolved.find((r) => r.threadId === id);
            return (
              found &&
              found.status === "open" &&
              found.resolvedState === "detached"
            );
          });
          pendingDeletedAnnotationThreadIdsRef.current.clear();
          if (stillDeleted.length > 0) {
            onAnnotationsTextDeleted(stillDeleted);
          }
        } else {
          pendingDeletedAnnotationThreadIdsRef.current.clear();
        }
        if (pendingDeletedDraftRef.current && hlState) {
          pendingDeletedDraftRef.current = false;
          if (hlState.draftAnchor && hlState.draftRanges.length === 0) {
            onDraftAnnotationTextDeleted();
          }
        } else {
          pendingDeletedDraftRef.current = false;
        }
      }, 0);
    };
    dom.addEventListener("compositionend", handleCompositionEnd);
    return () => {
      dom.removeEventListener("compositionend", handleCompositionEnd);
    };
  }, [
    editor,
    pendingDeletedAnnotationThreadIdsRef,
    pendingDeletedDraftRef,
    onAnnotationsTextDeleted,
    onDraftAnnotationTextDeleted,
  ]);

  useEffect(
    () => () => {
      if (annotationPulseTimerRef.current) {
        window.clearTimeout(annotationPulseTimerRef.current);
        annotationPulseTimerRef.current = 0;
      }
      if (noticeTimerRef.current) {
        window.clearTimeout(noticeTimerRef.current);
        noticeTimerRef.current = 0;
      }
      if (scrollHighlightTimerRef.current) {
        window.clearTimeout(scrollHighlightTimerRef.current);
        scrollHighlightTimerRef.current = 0;
      }
      inlineMathPopoverCloseRef.current?.();
    },
    [
      annotationPulseTimerRef,
      noticeTimerRef,
      scrollHighlightTimerRef,
      inlineMathPopoverCloseRef,
    ],
  );

  useEffect(() => {
    if (!aiEnabled) setAiSession(null);
  }, [aiEnabled, setAiSession]);

  useEffect(() => {
    if (!editor) return;
    if (!tocEnabled) {
      setTocItemsEmpty();
      return;
    }
    syncToc(editor);
  }, [editor, tocEnabled, syncToc, setTocItemsEmpty]);

  useEffect(() => {
    if (!editor || !highlightBlockId) return;
    const blockId = highlightBlockId;
    const selector = `[data-block-id="${CSS.escape(blockId)}"]`;
    const clear = () => {
      if (editor.isDestroyed) return;
      editor.view.dispatch(
        editor.view.state.tr.setMeta(blockHighlightKey, {
          blockId: null,
          inline: null,
        }),
      );
    };
    editor.view.dispatch(
      editor.view.state.tr.setMeta(blockHighlightKey, {
        blockId,
        inline: highlightInlineTarget ?? null,
      }),
    );
    let raf = 0;
    let tries = 0;
    const scroll = () => {
      const el = editor.view.dom.querySelector<HTMLElement>(selector);
      if (el && el.isConnected) {
        el.scrollIntoView({ block: "center" });
        return;
      }
      if (tries++ < 180) raf = requestAnimationFrame(scroll);
    };
    scroll();
    const timer = window.setTimeout(clear, 2600);
    return () => {
      cancelAnimationFrame(raf);
      window.clearTimeout(timer);
      clear();
    };
  }, [editor, highlightBlockId, highlightInlineTarget]);

  useEffect(() => {
    if (!blockLinkCopied) return;
    const timer = window.setTimeout(() => setBlockLinkCopied(false), 2600);
    return () => window.clearTimeout(timer);
  }, [blockLinkCopied, setBlockLinkCopied]);

  useEffect(() => {
    setLinkPreview(null);
  }, [editor, preview, setLinkPreview]);

  useEffect(() => {
    if (!notice) return;
    const timer = window.setTimeout(() => setNotice(""), 2600);
    return () => window.clearTimeout(timer);
  }, [notice, setNotice]);

  useEffect(() => {
    if (!editor) return;
    const syncReviewState = () => {
      const next = getAiSuggestionReviewState(editor);
      if (next === prevAiSuggestionSessionRef.current) return;
      prevAiSuggestionSessionRef.current = next;
      setAiSuggestionSession(next);
      onAiSuggestionReviewChangeRef.current?.(next);
    };
    syncReviewState();
    editor.on("transaction", syncReviewState);
    const unregister = registerAiSuggestionActionHandlers(editor, {
      onAccept: (itemId) => {
        const res = acceptAiSuggestionItem(editor, itemId);
        if (!res.ok && res.reason) {
          setNotice(res.reason);
        }
      },
      onReject: (itemId) => {
        rejectAiSuggestionItem(editor, itemId);
      },
    });
    return () => {
      editor.off("transaction", syncReviewState);
      unregister();
    };
  }, [
    editor,
    prevAiSuggestionSessionRef,
    onAiSuggestionReviewChangeRef,
    setAiSuggestionSession,
    setNotice,
  ]);

  useEffect(() => {
    if (!editor) return;
    const hadSession = hadAiSessionRef.current;
    hadAiSessionRef.current = Boolean(aiSession);
    setAiAnchorHighlight(editor, aiSession?.anchor ?? null);
    if (!aiSession && hadSession) {
      setAiLiveStream(editor, null);
    } else if (!aiSession && externalLiveStreamRef.current) {
      setDocumentLiveStream(editor, externalLiveStreamRef.current);
    }
    return () => {
      setAiAnchorHighlight(editor, null);
      if (hadAiSessionRef.current) {
        setAiLiveStream(editor, null);
      }
    };
  }, [editor, aiSession, hadAiSessionRef, externalLiveStreamRef]);
}
