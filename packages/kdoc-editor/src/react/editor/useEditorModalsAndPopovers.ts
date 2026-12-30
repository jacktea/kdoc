import {
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
  type MutableRefObject,
} from "react";
import type { Editor, JSONContent } from "@tiptap/core";
import { TextSelection } from "@tiptap/pm/state";
import type { EditorView } from "@tiptap/pm/view";
import type { KdocStructureConstraint } from "@jacktea/kdoc-tiptap/permissions";
import type { KdocImageSourceMode } from "@jacktea/kdoc-renderer";
import {
  applyInlineMathTransaction,
  blockContent,
  blockHighlightKey,
  canInsertBlockKindAt,
  captureAiAnchor,
  collapseAiSelection,
  computeInitialTableColumnWidths,
  copyBlockToClipboard,
  createTableContent,
  deleteBlockTransaction,
  duplicateBlockTransaction,
  extractAnnotationAnchorFromSelection,
  extractBlockAnnotationAnchor,
  getActiveElementInRoot,
  moveBlockTransaction,
  newBlockId,
  openInlineMathCreationPopover,
  planBlockConvert,
  planSnippetDetachTransaction,
  revealTabSection,
  safeNodeAt,
  selectionDeepestBlockPos,
  selectOrConvertInlineMath,
  type AiTriggerMode,
  type BlockConvertTarget,
  type BlockInsertPlacement,
  type CapturedAiAnchor,
  type EditorBlockRestriction,
  type KdocAiAction,
  type KdocCustomBlockDefinition,
  type KdocPreviewHostRef,
  type SnippetCopyResult,
} from "../../core/index.ts";
import type { AiSuggestionReviewSession } from "../../core/aiSuggestionReview.ts";
import type { FindReplaceMode } from "../useFindReplace.ts";
import {
  availableTableWidthOf,
  stageOf,
  type AnnotationCreateSource,
  type KdocEditorProps,
} from "./types.ts";

export interface AiSessionState {
  anchor: CapturedAiAnchor;
  styleAnchor: { top: number; left: number; stageWidth?: number };
  initialAction?: KdocAiAction;
}

export interface LinkPreviewState {
  trigger: HTMLElement;
  documentId: string;
  blockId?: string;
  occurrenceId: string | null;
}

export interface BindEditorHandlersOptions {
  editor: Editor;
  rootRef: MutableRefObject<HTMLDivElement | null>;
  preview: boolean;
  aiEnabled: boolean;
  canAnnotate: boolean;
  restriction?: EditorBlockRestriction;
  structureConstraint?: KdocStructureConstraint;
  callbacksRef: MutableRefObject<KdocEditorProps>;
  imageSourceModeRef: MutableRefObject<KdocImageSourceMode>;
  coreCustomBlocksRef: MutableRefObject<readonly KdocCustomBlockDefinition[]>;
  effectivePreviewHostRef: KdocPreviewHostRef;
  uploadInputRef: MutableRefObject<HTMLInputElement | null>;
  setExternalImageError: (err: string) => void;
  setExternalImageDialogOpen: (open: boolean) => void;
  insertAnchorPos: (anchor?: number | null) => number;
  insertBlockAt: (
    pos: number,
    content: JSONContent,
    placement?: boolean | BlockInsertPlacement,
  ) => void;
}

export function useEditorModalsAndPopovers(options: {
  findReplaceEnabled: boolean;
  onAiSuggestionReviewChange?: (
    session: AiSuggestionReviewSession | null,
  ) => void;
}) {
  const { findReplaceEnabled, onAiSuggestionReviewChange } = options;

  const [notice, setNotice] = useState("");
  const noticeTimerRef = useRef<number>(0);
  const [linkOpen, setLinkOpen] = useState(false);
  const [linkError, setLinkError] = useState("");
  const [colorPickerOpen, setColorPickerOpen] = useState(false);
  const [fontSizeMenuOpen, setFontSizeMenuOpen] = useState(false);
  const fontSizeMenuRef = useRef<HTMLDivElement | null>(null);
  const [blockLinkCopied, setBlockLinkCopied] = useState(false);
  const [linkPreview, setLinkPreview] = useState<LinkPreviewState | null>(null);
  const [aiSession, setAiSession] = useState<AiSessionState | null>(null);
  const [aiSuggestionSession, setAiSuggestionSession] =
    useState<AiSuggestionReviewSession | null>(null);

  const linkPreviewRef = useRef(linkPreview);
  linkPreviewRef.current = linkPreview;
  const aiSessionRef = useRef(aiSession);
  aiSessionRef.current = aiSession;
  const hadAiSessionRef = useRef(false);
  const externalLiveStreamRef = useRef<{
    text: string;
    streaming: boolean;
  } | null>(null);
  const aiLiveStreamRafRef = useRef(0);
  const aiLiveStreamPendingRef = useRef<{
    text: string;
    streaming: boolean;
  } | null>(null);
  const aiRestoreFocusRef = useRef<HTMLElement | null>(null);
  const onAiSuggestionReviewChangeRef = useRef(onAiSuggestionReviewChange);
  onAiSuggestionReviewChangeRef.current = onAiSuggestionReviewChange;
  const prevAiSuggestionSessionRef = useRef<AiSuggestionReviewSession | null>(
    null,
  );

  const scrollHighlightTimerRef = useRef<number>(0);
  const annotationPulseTimerRef = useRef<number>(0);
  const pendingInsertAnchor = useRef<number | null>(null);
  const pendingInsertPlacement = useRef<BlockInsertPlacement | boolean>(false);
  const requestBlockAnnotationRef = useRef<(blockId: string) => void>(() => {});
  const copyBlockLinkRef = useRef<(blockId: string) => void>(() => {});
  const blockShellKeyHandlerRef = useRef<
    (view: EditorView, event: KeyboardEvent) => boolean
  >(() => false);
  const blockShellCloseOverlaysRef = useRef<(() => void) | null>(null);
  const blockShellOpenTablePickerRef = useRef<
    | ((
        anchor?: number | null,
        placement?: boolean | BlockInsertPlacement,
      ) => boolean)
    | null
  >(null);
  const blockShellOpenColumnsPickerRef = useRef<
    | ((
        anchor?: number | null,
        placement?: boolean | BlockInsertPlacement,
      ) => boolean)
    | null
  >(null);
  const inlineMathPopoverCloseRef = useRef<(() => void) | null>(null);
  const openInlineMathAtSelectionRef = useRef<() => void>(() => {});
  const openLinkDialogRef = useRef<() => void>(() => {});
  const openFindReplaceRef = useRef<(mode?: FindReplaceMode) => void>(() => {});
  const findReplaceEnabledRef = useRef<boolean>(findReplaceEnabled);
  findReplaceEnabledRef.current = findReplaceEnabled;

  const detachSnippetRefFnRef = useRef<
    (blockId: string, body: unknown) => SnippetCopyResult
  >(() => ({
    inserted: false,
    degradedKinds: [],
    error: "编辑器未就绪",
  }));

  const showNotice = (msg: string) => {
    setNotice(msg);
    if (noticeTimerRef.current) window.clearTimeout(noticeTimerRef.current);
    noticeTimerRef.current = window.setTimeout(() => {
      setNotice("");
      noticeTimerRef.current = 0;
    }, 3000);
  };

  const bindEditorHandlers = (ctx: BindEditorHandlersOptions) => {
    const {
      editor,
      rootRef,
      preview,
      aiEnabled,
      canAnnotate,
      restriction,
      structureConstraint,
      callbacksRef,
      imageSourceModeRef,
      coreCustomBlocksRef,
      effectivePreviewHostRef,
      uploadInputRef,
      setExternalImageError,
      setExternalImageDialogOpen,
      insertAnchorPos,
      insertBlockAt,
    } = ctx;

    const closeAllShellOverlays = (focusEditor = true) => {
      blockShellCloseOverlaysRef.current?.();
      if (focusEditor && !editor.isDestroyed) editor.view.focus();
    };

    const openAiSession = (
      triggerMode: AiTriggerMode,
      opts?: {
        blockPos?: number | null;
        coords?: { top: number; left: number };
        initialAction?: KdocAiAction;
      },
    ) => {
      if (!aiEnabled) return;
      const active = getActiveElementInRoot(rootRef.current ?? document);
      aiRestoreFocusRef.current = active instanceof HTMLElement ? active : null;
      const anchor = captureAiAnchor(editor.state, triggerMode, opts?.blockPos);
      const pageWidth = stageOf(rootRef.current)?.clientWidth ?? 720;
      const rawLeft = opts?.coords?.left ?? 16;
      const clampedLeft = Math.max(
        8,
        Math.min(rawLeft, Math.max(8, pageWidth - 472)),
      );
      closeAllShellOverlays(false);
      setAiSession({
        anchor,
        styleAnchor: {
          top: Math.max(8, opts?.coords?.top ?? 44),
          left: clampedLeft,
          stageWidth: pageWidth,
        },
        initialAction: opts?.initialAction,
      });
    };

    const focusEditorIfMounted = () => {
      if (!editor.isDestroyed) editor.view?.focus();
    };

    const closeAiSession = (applied = false) => {
      setAiSession(null);
      if (applied) {
        aiRestoreFocusRef.current = null;
        focusEditorIfMounted();
        requestAnimationFrame(focusEditorIfMounted);
        return;
      }
      if (!editor.isDestroyed && editor.view) {
        const collapsed = collapseAiSelection(
          editor.state,
          aiSession?.anchor.to ?? editor.state.selection.to,
        );
        if (collapsed) editor.view.dispatch(collapsed);
      }
      const restore = aiRestoreFocusRef.current;
      aiRestoreFocusRef.current = null;
      const restoreExternal =
        restore &&
        restore.isConnected &&
        !restore.closest(".editor-menu") &&
        !restore.closest("[data-kdoc-editor] .tiptap")
          ? restore
          : null;
      if (restoreExternal) restoreExternal.focus({ preventScroll: true });
      else focusEditorIfMounted();
      requestAnimationFrame(() => {
        if (restoreExternal && restoreExternal.isConnected) {
          restoreExternal.focus({ preventScroll: true });
          return;
        }
        focusEditorIfMounted();
      });
    };

    const blockIdAt = (pos: number): string | null => {
      const id = safeNodeAt(editor.state.doc, pos)?.attrs?.id;
      return typeof id === "string" ? id : null;
    };

    const insert = (
      kind: string,
      anchor?: number | null,
      placement: boolean | BlockInsertPlacement = false,
    ) => {
      const targetPos = insertAnchorPos(anchor);
      if (
        !canInsertBlockKindAt(
          editor.state,
          targetPos,
          kind,
          restriction,
          structureConstraint,
        )
      ) {
        closeAllShellOverlays();
        return;
      }
      const forceAfter = placement === true || placement === "after";
      if (kind === "image") {
        const opensExternalDialog =
          !callbacksRef.current.onRequestAsset &&
          imageSourceModeRef.current === "external-allowed";
        closeAllShellOverlays(!opensExternalDialog);
        pendingInsertAnchor.current = anchor ?? null;
        pendingInsertPlacement.current = placement;
        if (callbacksRef.current.onRequestAsset) {
          callbacksRef.current.onRequestAsset({
            kind: "image",
            mode: "insert",
            blockId: blockIdAt(targetPos),
          });
        } else if (imageSourceModeRef.current === "external-allowed") {
          setExternalImageError("");
          setExternalImageDialogOpen(true);
        }
        return;
      }
      if (kind === "attachment") {
        closeAllShellOverlays();
        pendingInsertAnchor.current = anchor ?? null;
        pendingInsertPlacement.current = placement;
        callbacksRef.current.onRequestAsset?.({
          kind: "attachment",
          mode: "insert",
          blockId: blockIdAt(targetPos),
        });
        return;
      }
      if (kind === "image-upload") {
        closeAllShellOverlays();
        pendingInsertAnchor.current = anchor ?? null;
        pendingInsertPlacement.current = placement;
        uploadInputRef.current?.click();
        return;
      }
      if (kind === "documentRef") {
        closeAllShellOverlays();
        pendingInsertAnchor.current = anchor ?? null;
        pendingInsertPlacement.current = placement;
        callbacksRef.current.onRequestDocumentRef?.(blockIdAt(targetPos) ?? "");
        return;
      }
      if (kind === "snippetRef") {
        closeAllShellOverlays();
        pendingInsertAnchor.current = anchor ?? null;
        pendingInsertPlacement.current = placement;
        callbacksRef.current.onRequestSnippetRef?.(blockIdAt(targetPos) ?? "");
        return;
      }
      if (kind === "drawingBlock") {
        const targetBlockId = blockIdAt(targetPos);
        closeAllShellOverlays();
        const openEditor =
          effectivePreviewHostRef.current?.drawings?.openDrawingEditor;
        if (!openEditor) return;
        void openEditor({ mode: "create", blockId: targetBlockId }).then(
          (saved) => {
            if (!saved || editor.isDestroyed) return;
            insertBlockAt(
              Math.min(targetPos, editor.state.doc.content.size),
              {
                type: "drawingBlock",
                attrs: {
                  id: newBlockId(),
                  drawingId: saved.drawingId,
                  version: saved.version,
                  ...(saved.title?.trim() ? { title: saved.title.trim() } : {}),
                },
              },
              placement,
            );
          },
        );
        return;
      }
      if (
        kind === "table" &&
        blockShellOpenTablePickerRef.current?.(anchor, placement)
      ) {
        return;
      }
      if (
        kind === "columns" &&
        blockShellOpenColumnsPickerRef.current?.(anchor, placement)
      ) {
        return;
      }
      if (kind === "inlineMath") {
        closeAllShellOverlays(false);
        const anchorNode = safeNodeAt(editor.state.doc, targetPos);
        const { selection } = editor.state;
        const selectionInsideAnchor =
          selection.from >= targetPos &&
          anchorNode &&
          selection.to <= targetPos + anchorNode.nodeSize;
        if (
          !forceAfter &&
          placement !== "before" &&
          anchorNode?.type.inlineContent
        ) {
          const caretPos = selectionInsideAnchor
            ? selection.from
            : targetPos + 1 + anchorNode.content.size;
          editor.view.dispatch(
            editor.state.tr.setSelection(
              TextSelection.create(editor.state.doc, caretPos),
            ),
          );
          inlineMathPopoverCloseRef.current?.();
          inlineMathPopoverCloseRef.current = openInlineMathCreationPopover(
            editor.view,
            {
              from: caretPos,
              to: caretPos,
              host: rootRef.current,
              onClose: () => {
                inlineMathPopoverCloseRef.current = null;
              },
            },
          );
          return;
        }
        insertBlockAt(targetPos, blockContent("paragraph"), placement);
        const insertedAt = editor.state.selection.from;
        inlineMathPopoverCloseRef.current?.();
        inlineMathPopoverCloseRef.current = openInlineMathCreationPopover(
          editor.view,
          {
            from: insertedAt,
            to: insertedAt,
            host: rootRef.current,
            onClose: () => {
              inlineMathPopoverCloseRef.current = null;
            },
          },
        );
        return;
      }
      const content =
        kind === "table"
          ? createTableContent(
              2,
              2,
              computeInitialTableColumnWidths(
                2,
                availableTableWidthOf(editor, targetPos),
              ),
            )
          : blockContent(kind, coreCustomBlocksRef.current);
      insertBlockAt(targetPos, content, placement);
      if (kind === "details" && typeof content.attrs?.id === "string") {
        const detailsEl = editor.view.dom.querySelector<HTMLDetailsElement>(
          `details.kdoc-details[data-block-id="${CSS.escape(content.attrs.id)}"]`,
        );
        if (detailsEl) detailsEl.open = true;
      }
      closeAllShellOverlays(kind !== "mathBlock" && kind !== "mermaidBlock");
    };

    openInlineMathAtSelectionRef.current = () => {
      if (editor.isDestroyed || !editor.isEditable) return;
      if (!editor.schema.nodes.inlineMath) return;
      const target = selectOrConvertInlineMath(editor.state);
      if (!target) return;
      if (target.kind === "edit") {
        const nodeDom = editor.view.nodeDOM(target.pos) as HTMLElement | null;
        nodeDom?.dispatchEvent(new CustomEvent("start-edit-math"));
        return;
      }
      if (target.kind === "convert") {
        const tr = applyInlineMathTransaction(
          editor.state,
          target.from,
          target.to,
          target.latex,
        );
        if (tr) {
          editor.view.dispatch(tr);
          const nodeDom = editor.view.nodeDOM(
            target.from,
          ) as HTMLElement | null;
          nodeDom?.dispatchEvent(new CustomEvent("start-edit-math"));
        }
        return;
      }
      inlineMathPopoverCloseRef.current?.();
      inlineMathPopoverCloseRef.current = openInlineMathCreationPopover(
        editor.view,
        {
          from: target.pos,
          to: target.pos,
          host: rootRef.current,
          onClose: () => {
            inlineMathPopoverCloseRef.current = null;
          },
        },
      );
    };

    openLinkDialogRef.current = () => {
      setLinkError("");
      setLinkOpen(true);
    };

    const blockActionAt = (
      pos: number,
      action: "duplicate" | "delete" | "up" | "down" | "cut" | "copy",
    ) => {
      const node = safeNodeAt(editor.state.doc, pos);
      if (!node) {
        closeAllShellOverlays();
        return;
      }
      if (action === "copy") {
        void copyBlockToClipboard(editor, pos).then((ok) => {
          setNotice(ok ? "已复制块内容" : "复制失败，请使用快捷键复制");
        });
      } else if (action === "cut") {
        void copyBlockToClipboard(editor, pos);
        const delTr = deleteBlockTransaction(editor.state, pos);
        if (delTr) editor.view.dispatch(delTr);
        setNotice("已剪切块内容");
      } else if (action === "delete") {
        const delTr = deleteBlockTransaction(editor.state, pos);
        if (delTr) editor.view.dispatch(delTr);
      } else if (action === "duplicate") {
        const dupTr = duplicateBlockTransaction(editor.state, pos, newBlockId);
        if (dupTr) editor.view.dispatch(dupTr);
      } else {
        const moveTr = moveBlockTransaction(editor.state, pos, action);
        if (moveTr) editor.view.dispatch(moveTr);
      }
      closeAllShellOverlays();
    };

    const convertBlockAtPos = (pos: number, target: BlockConvertTarget) => {
      const tr = planBlockConvert(
        editor.state,
        pos,
        target,
        {},
        restriction,
        structureConstraint,
      );
      if (tr) editor.view.dispatch(tr);
      closeAllShellOverlays();
    };

    const appendSiblingTab = () => {
      const tabsType = editor.schema.nodes.tabs;
      const tabType = editor.schema.nodes.tab;
      const paragraphType = editor.schema.nodes.paragraph;
      if (!tabsType || !tabType || !paragraphType) return;
      const { $from } = editor.state.selection;
      for (let depth = $from.depth; depth > 0; depth -= 1) {
        if ($from.node(depth).type !== tabType) continue;
        const parent = $from.node(depth - 1);
        const insertPos = $from.after(depth);
        const tab = tabType.create(
          { id: newBlockId(), label: `标签 ${parent.childCount + 1}` },
          paragraphType.create({ id: newBlockId() }),
        );
        editor.view.dispatch(editor.state.tr.insert(insertPos, tab));
        editor.commands.focus(insertPos + 2);
        return;
      }
    };

    const copyBlockLink = (blockIdOverride?: string) => {
      const blockId =
        blockIdOverride ??
        safeNodeAt(editor.state.doc, selectionDeepestBlockPos(editor))?.attrs
          ?.id;
      if (typeof blockId === "string" && blockId) {
        copyBlockLinkRef.current(blockId);
      }
      closeAllShellOverlays();
    };

    detachSnippetRefFnRef.current = (blockId, body) => {
      if (editor.isDestroyed || !editor.isEditable) {
        return {
          inserted: false,
          degradedKinds: [],
          error: "编辑器当前不可编辑",
        } satisfies SnippetCopyResult;
      }
      const planned = planSnippetDetachTransaction(editor.state, blockId, body);
      if (!planned.tr) return planned.result;
      editor.view.dispatch(planned.tr.scrollIntoView());
      if (!editor.isDestroyed) editor.commands.focus();
      return planned.result;
    };

    const triggerSelectionAnnotation = (source: AnnotationCreateSource) => {
      if (!canAnnotate) return;
      const result = extractAnnotationAnchorFromSelection(
        editor.state.doc,
        editor.state.selection,
        { overflowMode: "reject" },
      );
      if (result.ok && result.anchor) {
        callbacksRef.current.onRequestCreateAnnotation?.({
          anchor: result.anchor,
          source,
          blockId:
            result.anchor.kind === "block"
              ? result.anchor.blockId
              : result.anchor.startBlockId,
        });
        return;
      }
      if (result.reason === "exceeds_max_length") {
        showNotice(result.message ?? "单次划词批注最多支持 1000 个字符");
      }
    };

    const triggerBlockAnnotation = (
      target: number | string,
      source: AnnotationCreateSource,
    ) => {
      if (!canAnnotate) return;
      const result = extractBlockAnnotationAnchor(editor.state.doc, target);
      if (result.ok && result.anchor) {
        callbacksRef.current.onRequestCreateAnnotation?.({
          anchor: result.anchor,
          source,
          blockId:
            result.anchor.kind === "block" ? result.anchor.blockId : null,
        });
      }
    };

    requestBlockAnnotationRef.current = (blockId: string) => {
      triggerBlockAnnotation(blockId, "code_block_bar");
    };

    copyBlockLinkRef.current = (blockId: string) => {
      if (!blockId) return;
      if (callbacksRef.current.onCopyBlockLink) {
        callbacksRef.current.onCopyBlockLink(blockId);
        setBlockLinkCopied(true);
        showNotice("块链接已复制到剪贴板");
        return;
      }
      const base =
        typeof window !== "undefined"
          ? (window.location.href.split("#")[0] ?? "")
          : "";
      const url = `${base}#${encodeURIComponent(blockId)}`;
      if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
        void navigator.clipboard.writeText(url).then(
          () => {
            setBlockLinkCopied(true);
            showNotice("块链接已复制到剪贴板");
          },
          () => showNotice("复制块链接失败，请检查浏览器剪贴板权限"),
        );
        return;
      }
      if (typeof document !== "undefined") {
        const input = document.createElement("textarea");
        input.value = url;
        input.setAttribute("readonly", "true");
        input.style.position = "fixed";
        input.style.opacity = "0";
        document.body.appendChild(input);
        input.select();
        const ok = document.execCommand("copy");
        input.remove();
        if (ok) {
          setBlockLinkCopied(true);
          showNotice("块链接已复制到剪贴板");
          return;
        }
      }
      showNotice("当前环境不支持自动复制剪贴板");
    };

    const jumpToBlock = (blockId: string) => {
      if (editor.isDestroyed || !blockId) return;
      const element = editor.view.dom.querySelector<HTMLElement>(
        `[data-block-id="${CSS.escape(blockId)}"]`,
      );
      if (!element) return;
      revealTabSection(element);
      if (scrollHighlightTimerRef.current) {
        window.clearTimeout(scrollHighlightTimerRef.current);
        scrollHighlightTimerRef.current = 0;
      }
      editor.view.dispatch(
        editor.view.state.tr.setMeta(blockHighlightKey, {
          blockId,
          inline: null,
        }),
      );
      element.scrollIntoView({ block: "center" });
      scrollHighlightTimerRef.current = window.setTimeout(() => {
        if (editor.isDestroyed) return;
        editor.view.dispatch(
          editor.view.state.tr.setMeta(blockHighlightKey, {
            blockId: null,
            inline: null,
          }),
        );
        scrollHighlightTimerRef.current = 0;
      }, 2600);
    };

    const previewNavigate = (event: ReactMouseEvent<HTMLDivElement>) => {
      if (editor.isDestroyed) return;
      const target = event.target as HTMLElement | null;
      if (
        !target ||
        target.closest(".kdoc-ref-wrapper") ||
        target.closest(".kdoc-link-popover")
      )
        return;
      const documentLink = target.closest<HTMLElement>(
        "[data-kdoc-document-id]",
      );
      if (documentLink) {
        const documentId = documentLink.dataset.kdocDocumentId ?? "";
        if (!documentId) return;
        const blockId = documentLink.dataset.kdocDocumentBlock || undefined;
        if (preview) {
          event.preventDefault();
          event.stopPropagation();
          void effectivePreviewHostRef.current?.documentReferences?.open(
            documentId,
            blockId,
          );
          return;
        }
        if (!effectivePreviewHostRef.current?.documentReferences) return;
        event.stopPropagation();
        let occurrenceId: string | null = null;
        try {
          const pos = editor.view.posAtDOM(documentLink, 0);
          const $pos = editor.state.doc.resolve(pos);
          const linkMarkOf = (node: typeof $pos.nodeAfter) =>
            node?.marks.find((mark) => mark.type.name === "documentLink");
          const mark =
            linkMarkOf($pos.nodeAfter) ??
            linkMarkOf($pos.nodeBefore) ??
            $pos.marks().find((mark) => mark.type.name === "documentLink");
          occurrenceId = mark?.attrs.occurrenceId ?? null;
        } catch {
          occurrenceId = null;
        }
        setLinkPreview((current) =>
          current && current.trigger === documentLink
            ? null
            : { trigger: documentLink, documentId, blockId, occurrenceId },
        );
        return;
      }
      const anchor = target.closest<HTMLAnchorElement>("a.kdoc-link");
      const href = anchor?.getAttribute("href") ?? "";
      if (!href.startsWith("#")) return;
      event.preventDefault();
      event.stopPropagation();
      const blockId = decodeURIComponent(href.slice(1));
      if (blockId) jumpToBlock(blockId);
    };

    return {
      closeAllShellOverlays,
      openAiSession,
      closeAiSession,
      insert,
      blockActionAt,
      convertBlockAtPos,
      appendSiblingTab,
      copyBlockLink,
      triggerSelectionAnnotation,
      triggerBlockAnnotation,
      previewNavigate,
    };
  };

  return {
    notice,
    setNotice,
    showNotice,
    noticeTimerRef,
    linkOpen,
    setLinkOpen,
    linkError,
    setLinkError,
    colorPickerOpen,
    setColorPickerOpen,
    fontSizeMenuOpen,
    setFontSizeMenuOpen,
    fontSizeMenuRef,
    blockLinkCopied,
    setBlockLinkCopied,
    linkPreview,
    setLinkPreview,
    linkPreviewRef,
    aiSession,
    setAiSession,
    aiSessionRef,
    hadAiSessionRef,
    externalLiveStreamRef,
    aiLiveStreamRafRef,
    aiLiveStreamPendingRef,
    aiRestoreFocusRef,
    aiSuggestionSession,
    setAiSuggestionSession,
    onAiSuggestionReviewChangeRef,
    prevAiSuggestionSessionRef,
    scrollHighlightTimerRef,
    annotationPulseTimerRef,
    pendingInsertAnchor,
    pendingInsertPlacement,
    requestBlockAnnotationRef,
    copyBlockLinkRef,
    blockShellKeyHandlerRef,
    blockShellCloseOverlaysRef,
    blockShellOpenTablePickerRef,
    blockShellOpenColumnsPickerRef,
    inlineMathPopoverCloseRef,
    openInlineMathAtSelectionRef,
    openLinkDialogRef,
    openFindReplaceRef,
    findReplaceEnabledRef,
    detachSnippetRefFnRef,
    bindEditorHandlers,
  };
}
