// 零 React 依赖的命令式核心挂载入口（@jacktea/kdoc-editor/core）。
// 直接驱动 @tiptap/core `Editor` + 完整 KDoc Schema + 全部原生 DOM NodeView +
// Block 权限、查找替换、AI 建议审阅与受控外部插件扩展（zero react/react-dom/@tiptap/react）。
import { Editor, type JSONContent } from "@tiptap/core";
import { undo as pmUndo, redo as pmRedo } from "@tiptap/pm/history";
import type { KDocDocument } from "@jacktea/kdoc-tiptap";
import type {
  BlockPermissionConfig,
  KdocStructureConstraint,
} from "@jacktea/kdoc-tiptap/permissions";
import type {
  KdocHtmlImportWarning,
  KdocImageSourceMode,
  KdocResourceAdapter,
} from "@jacktea/kdoc-renderer";
import {
  acceptAiSuggestionItem,
  acceptAllAiSuggestions,
  clearAiSuggestionReview,
  getAiSuggestionReviewState,
  rejectAiSuggestionItem,
  rejectAllAiSuggestions,
  setAiSuggestionReview,
  stepAiSuggestion,
  type AiSuggestionApplyResult,
  type AiSuggestionItem,
  type AiSuggestionReviewOptions,
  type AiSuggestionReviewSession,
} from "./aiSuggestionReview.ts";
import { blockHighlightKey } from "./blockHighlight.ts";
import {
  clearEditorHistory,
  setBlockPermissions as applyBlockPermissions,
} from "./blockPermission.ts";
import {
  replaceKdocDocumentInEditor,
  type ReplaceDocumentOptions,
  type ScrollToBlockOptions,
} from "./documentReplace.ts";
import {
  contentForEditor,
  createEditorExtensions,
  editorJSON,
  type EditorExtensionOptions,
  type KdocExternalExtensionConfig,
} from "./extensions.ts";
import {
  closeFindReplace,
  replaceAllFindMatches,
  replaceCurrentFindMatch,
  setFindReplaceState,
  type FindReplaceMatch,
  type FindReplaceQueryOptions,
  type ReplaceAllFindMatchesResult,
  type ReplaceCurrentFindMatchResult,
} from "./findReplace.ts";
import {
  normalizeEditorInputToTiptap,
  tiptapJsonToHtml,
  tiptapJsonToHtmlAsync,
  tiptapJsonToKdocDocument,
  type KdocEditorInput,
  type KdocEditorValue,
  type KdocEditorValueFormat,
} from "./valueCodec.ts";

export interface KdocCoreEditorOptions extends Omit<
  EditorExtensionOptions,
  "hostHooks"
> {
  value?: KdocEditorInput;
  valueFormat?: KdocEditorValueFormat;
  editable?: boolean;
  readOnly?: boolean;
  className?: string;
  ariaLabel?: string;
  attributes?: Record<string, string>;
  onReady?: () => void;
  onChange?: (tiptap: JSONContent) => void;
  onValueChange?: (value: KdocEditorValue) => void;
  onKdocChange?: (kdoc: KDocDocument) => void;
  onHtmlChange?: (html: string) => void;
  onImportWarnings?: (warnings: readonly KdocHtmlImportWarning[]) => void;
  onAiSuggestionReviewChange?: (
    session: AiSuggestionReviewSession | null,
  ) => void;
  externalExtensions?: KdocExternalExtensionConfig;
}

export interface KdocCoreEditorInstance {
  readonly editor: Editor;
  readonly element: HTMLElement;
  getJSON(): JSONContent | null;
  getKdoc(): KDocDocument;
  getHtml(): string;
  getHtmlAsync(): Promise<string>;
  getValue(): KdocEditorValue;
  setValue(input: KdocEditorInput, format?: KdocEditorValueFormat): boolean;
  setHtml(html: string): boolean;
  setReadOnly(readOnly: boolean): void;
  replaceDocument(
    next: KDocDocument | unknown,
    options?: ReplaceDocumentOptions,
  ): boolean;
  scrollToBlock(blockId: string, options?: ScrollToBlockOptions): boolean;
  focus(): void;
  undo(): void;
  redo(): void;
  canUndo(): boolean;
  canRedo(): boolean;
  clearHistory(): boolean;
  setBlockPermissions(
    config: BlockPermissionConfig,
    structureConstraint?: KdocStructureConstraint,
  ): void;
  findMatches(options: FindReplaceQueryOptions): FindReplaceMatch[];
  replaceCurrentMatch(
    replacementOverride?: string,
  ): ReplaceCurrentFindMatchResult;
  replaceAllMatches(
    queryOrReplacement?: string,
    replacement?: string,
  ): ReplaceAllFindMatchesResult;
  clearFind(): void;
  setAiSuggestions(
    candidateKdoc: unknown,
    options?: AiSuggestionReviewOptions,
  ): AiSuggestionReviewSession | null;
  getAiSuggestionReviewState(): AiSuggestionReviewSession | null;
  acceptAiSuggestion(itemId: string): AiSuggestionApplyResult;
  rejectAiSuggestion(itemId: string): boolean;
  acceptAllAiSuggestions(): AiSuggestionApplyResult;
  rejectAllAiSuggestions(): number;
  stepAiSuggestion(delta: number): AiSuggestionItem | null;
  clearAiSuggestions(): void;
  destroy(): void;
}

function resolveTarget(target: string | HTMLElement): HTMLElement {
  if (typeof target !== "string") return target;
  if (typeof document === "undefined") {
    throw new Error("mountKdocEditorCore requires a browser DOM environment");
  }
  const el = document.querySelector<HTMLElement>(target);
  if (!el) {
    throw new Error(`mountKdocEditorCore target selector not found: ${target}`);
  }
  return el;
}

/**
 * 零 React 运行时的 KDoc 核心命令式挂载入口。
 * 适合非 React 宿主（Vue / Svelte / 原生 JS / 服务端受控浏览器环境）直连 KDoc Schema
 * 与全部原生 DOM NodeView、权限守卫、查找替换、AI 审阅与受控协同插件。
 */
export function mountKdocEditorCore(
  target: string | HTMLElement,
  options: KdocCoreEditorOptions = {},
): KdocCoreEditorInstance {
  const hostContainer = resolveTarget(target);
  const ownerDoc = hostContainer.ownerDocument ?? document;
  const mountNode = ownerDoc.createElement("div");
  mountNode.className = "kdoc-editor-core-host";
  hostContainer.appendChild(mountNode);

  const {
    value,
    valueFormat,
    editable,
    readOnly,
    className = "tiptap kdoc-body",
    ariaLabel,
    attributes,
    onReady,
    onChange,
    onValueChange,
    onKdocChange,
    onHtmlChange,
    onImportWarnings,
    onAiSuggestionReviewChange,
    ...extensionOptions
  } = options;

  const effectiveImageSourceMode: KdocImageSourceMode =
    extensionOptions.imageSourceMode ??
    extensionOptions.resourceAdapter?.imageSourceMode ??
    (extensionOptions.imageDisplay || extensionOptions.previewHost
      ? "asset-only"
      : "external-allowed");

  const initialNormalized = normalizeEditorInputToTiptap(value, {
    format: valueFormat,
    imageSourceMode: effectiveImageSourceMode,
    resourceAdapter: extensionOptions.resourceAdapter as
      KdocResourceAdapter | null | undefined,
    allowLoopbackHttp: extensionOptions.allowLoopbackHttp,
    allowedImageSchemes: extensionOptions.allowedImageSchemes,
    customBlocks: extensionOptions.customBlocks,
  });
  if (initialNormalized.warnings.length > 0) {
    onImportWarnings?.(initialNormalized.warnings);
  }

  let suppressUpdates = false;
  let destroyed = false;
  let highlightTimer: ReturnType<typeof setTimeout> | null = null;
  const historyStrategy = extensionOptions.externalExtensions?.historyStrategy;
  const externalHistory =
    historyStrategy &&
    typeof historyStrategy === "object" &&
    historyStrategy.mode === "external"
      ? historyStrategy.controller
      : null;

  const buildValue = (ed: Editor): KdocEditorValue => {
    const tiptap = editorJSON(ed);
    const kdoc = tiptapJsonToKdocDocument(tiptap, {
      imageSourceMode: effectiveImageSourceMode,
      normalized: true,
      customBlocks: extensionOptions.customBlocks,
    });
    const html = tiptapJsonToHtml(tiptap, {
      resourceAdapter: extensionOptions.resourceAdapter,
      imageSourceMode: effectiveImageSourceMode,
      allowLoopbackHttp: extensionOptions.allowLoopbackHttp,
      allowedImageSchemes: extensionOptions.allowedImageSchemes,
      locale: extensionOptions.locale,
      normalized: true,
      customBlocks: extensionOptions.customBlocks,
    });
    return { kdoc, tiptap, html };
  };

  const emitUpdates = (ed: Editor) => {
    if (suppressUpdates || destroyed) return;
    if (onChange) onChange(ed.getJSON());
    if (onValueChange || onKdocChange || onHtmlChange) {
      const val = buildValue(ed);
      onValueChange?.(val);
      onKdocChange?.(val.kdoc);
      onHtmlChange?.(val.html);
    }
  };

  const editor = new Editor({
    element: mountNode,
    extensions: createEditorExtensions({
      ...extensionOptions,
      imageSourceMode: effectiveImageSourceMode,
    }),
    content: contentForEditor(initialNormalized.tiptap),
    editable: readOnly !== undefined ? !readOnly : (editable ?? true),
    enableContentCheck: true,
    editorProps: {
      attributes: {
        class: className,
        ...(ariaLabel ? { "aria-label": ariaLabel } : {}),
        spellcheck: "false",
        ...attributes,
      },
    },
    onCreate: () => {
      onReady?.();
    },
    onUpdate: ({ editor: ed }) => {
      emitUpdates(ed);
    },
  });

  const applyInput = (
    input: KdocEditorInput,
    format?: KdocEditorValueFormat,
  ): boolean => {
    if (destroyed || editor.isDestroyed) return false;
    const normalized = normalizeEditorInputToTiptap(input, {
      format,
      imageSourceMode: effectiveImageSourceMode,
      resourceAdapter: extensionOptions.resourceAdapter as
        KdocResourceAdapter | null | undefined,
      allowLoopbackHttp: extensionOptions.allowLoopbackHttp,
      allowedImageSchemes: extensionOptions.allowedImageSchemes,
      customBlocks: extensionOptions.customBlocks,
    });
    if (normalized.warnings.length > 0) {
      onImportWarnings?.(normalized.warnings);
    }
    const prevSuppressed = suppressUpdates;
    suppressUpdates = true;
    try {
      editor.commands.setContent(contentForEditor(normalized.tiptap), {
        emitUpdate: false,
      });
    } finally {
      suppressUpdates = prevSuppressed;
    }
    return true;
  };

  const notifyReviewChange = () => {
    onAiSuggestionReviewChange?.(getAiSuggestionReviewState(editor));
  };

  return {
    editor,
    element: mountNode,
    getJSON() {
      return destroyed || editor.isDestroyed ? null : editor.getJSON();
    },
    getKdoc() {
      if (destroyed || editor.isDestroyed) {
        throw new Error(
          "KdocCoreEditor instance is not ready or has been destroyed",
        );
      }
      return tiptapJsonToKdocDocument(editorJSON(editor), {
        imageSourceMode: effectiveImageSourceMode,
        normalized: true,
        customBlocks: extensionOptions.customBlocks,
      });
    },
    getHtml() {
      if (destroyed || editor.isDestroyed) return "";
      return tiptapJsonToHtml(editorJSON(editor), {
        resourceAdapter: extensionOptions.resourceAdapter,
        imageSourceMode: effectiveImageSourceMode,
        allowLoopbackHttp: extensionOptions.allowLoopbackHttp,
        allowedImageSchemes: extensionOptions.allowedImageSchemes,
        locale: extensionOptions.locale,
        normalized: true,
        customBlocks: extensionOptions.customBlocks,
      });
    },
    async getHtmlAsync() {
      if (destroyed || editor.isDestroyed) return "";
      return tiptapJsonToHtmlAsync(editorJSON(editor), {
        resourceAdapter: extensionOptions.resourceAdapter,
        imageSourceMode: effectiveImageSourceMode,
        allowLoopbackHttp: extensionOptions.allowLoopbackHttp,
        allowedImageSchemes: extensionOptions.allowedImageSchemes,
        locale: extensionOptions.locale,
        customBlocks: extensionOptions.customBlocks,
      });
    },
    getValue() {
      if (destroyed || editor.isDestroyed) {
        throw new Error(
          "KdocCoreEditor instance is not ready or has been destroyed",
        );
      }
      return buildValue(editor);
    },
    setValue(input, format) {
      return applyInput(input, format);
    },
    setHtml(html) {
      return applyInput(html, "html");
    },
    setReadOnly(nextReadOnly) {
      if (destroyed || editor.isDestroyed) return;
      editor.setEditable(!nextReadOnly);
    },
    replaceDocument(next, replaceOpts) {
      if (destroyed || editor.isDestroyed) return false;
      return replaceKdocDocumentInEditor(editor, next, replaceOpts, {
        imageSourceMode: effectiveImageSourceMode,
        customBlocks: extensionOptions.customBlocks,
        withSuppressedUpdate: (suppress, fn) => {
          const prev = suppressUpdates;
          if (suppress) suppressUpdates = true;
          try {
            fn();
          } finally {
            suppressUpdates = prev;
          }
        },
      });
    },
    scrollToBlock(blockId, scrollOpts) {
      if (destroyed || editor.isDestroyed || !blockId) return false;
      let targetPos: number | null = null;
      editor.state.doc.descendants((node, pos) => {
        if (targetPos === null && node.attrs?.id === blockId) {
          targetPos = pos;
          return false;
        }
        return true;
      });
      if (targetPos === null) return false;
      const dom = editor.view.nodeDOM(targetPos) as HTMLElement | null;
      if (dom && typeof dom.scrollIntoView === "function") {
        dom.scrollIntoView({ block: "center" });
      }
      const highlightMs = scrollOpts?.highlightMs ?? 2600;
      if (highlightMs > 0) {
        editor.view.dispatch(
          editor.state.tr
            .setMeta(blockHighlightKey, { blockId, inline: null })
            .setMeta("addToHistory", false),
        );
        if (highlightTimer) clearTimeout(highlightTimer);
        highlightTimer = setTimeout(() => {
          if (!destroyed && !editor.isDestroyed) {
            editor.view.dispatch(
              editor.state.tr
                .setMeta(blockHighlightKey, { blockId: null, inline: null })
                .setMeta("addToHistory", false),
            );
          }
        }, highlightMs);
      }
      return true;
    },
    focus() {
      if (!destroyed && !editor.isDestroyed) editor.commands.focus();
    },
    undo() {
      if (destroyed || editor.isDestroyed || historyStrategy === "disabled") {
        return;
      }
      if (externalHistory) {
        externalHistory.undo();
        return;
      }
      pmUndo(editor.state, editor.view.dispatch);
    },
    redo() {
      if (destroyed || editor.isDestroyed || historyStrategy === "disabled") {
        return;
      }
      if (externalHistory) {
        externalHistory.redo();
        return;
      }
      pmRedo(editor.state, editor.view.dispatch);
    },
    canUndo() {
      if (destroyed || editor.isDestroyed || historyStrategy === "disabled") {
        return false;
      }
      if (externalHistory) {
        return externalHistory.canUndo?.() ?? false;
      }
      return pmUndo(editor.state);
    },
    canRedo() {
      if (destroyed || editor.isDestroyed || historyStrategy === "disabled") {
        return false;
      }
      if (externalHistory) {
        return externalHistory.canRedo?.() ?? false;
      }
      return pmRedo(editor.state);
    },
    clearHistory() {
      if (destroyed || editor.isDestroyed || historyStrategy === "disabled") {
        return false;
      }
      if (externalHistory) {
        return externalHistory.clearHistory?.() ?? false;
      }
      return clearEditorHistory(editor);
    },
    setBlockPermissions(config, structureConstraint) {
      if (destroyed || editor.isDestroyed) return;
      applyBlockPermissions(editor.view, config, structureConstraint);
    },
    findMatches(findOpts) {
      if (destroyed || editor.isDestroyed) return [];
      const ps = setFindReplaceState(editor, {
        active: true,
        query: findOpts.query,
        matchCase: findOpts.matchCase,
        wholeWord: findOpts.wholeWord,
        useRegex: findOpts.useRegex,
        activeIndex: 0,
      });
      return ps?.matches ?? [];
    },
    replaceCurrentMatch(replacementOverride) {
      return replaceCurrentFindMatch(editor, replacementOverride);
    },
    replaceAllMatches(queryOrReplacement, replacement) {
      if (replacement !== undefined && queryOrReplacement !== undefined) {
        setFindReplaceState(editor, {
          active: true,
          query: queryOrReplacement,
          replacement,
          activeIndex: 0,
        });
        return replaceAllFindMatches(editor, replacement);
      }
      return replaceAllFindMatches(editor, queryOrReplacement);
    },
    clearFind() {
      closeFindReplace(editor);
    },
    setAiSuggestions(candidateKdoc, reviewOpts) {
      const session = setAiSuggestionReview(editor, candidateKdoc, reviewOpts);
      notifyReviewChange();
      return session;
    },
    getAiSuggestionReviewState() {
      return getAiSuggestionReviewState(editor);
    },
    acceptAiSuggestion(itemId) {
      const res = acceptAiSuggestionItem(editor, itemId);
      notifyReviewChange();
      return res;
    },
    rejectAiSuggestion(itemId) {
      const ok = rejectAiSuggestionItem(editor, itemId);
      notifyReviewChange();
      return ok;
    },
    acceptAllAiSuggestions() {
      const res = acceptAllAiSuggestions(editor);
      notifyReviewChange();
      return res;
    },
    rejectAllAiSuggestions() {
      const count = rejectAllAiSuggestions(editor);
      notifyReviewChange();
      return count;
    },
    stepAiSuggestion(delta) {
      const item = stepAiSuggestion(editor, delta);
      notifyReviewChange();
      return item;
    },
    clearAiSuggestions() {
      clearAiSuggestionReview(editor);
      notifyReviewChange();
    },
    destroy() {
      if (destroyed) return;
      destroyed = true;
      if (highlightTimer) {
        clearTimeout(highlightTimer);
        highlightTimer = null;
      }
      if (!editor.isDestroyed) {
        editor.destroy();
      }
      mountNode.remove();
    },
  };
}
