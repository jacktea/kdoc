import type { ReactNode } from "react";
import type { Editor, JSONContent } from "@tiptap/core";
import type { EditorView } from "@tiptap/pm/view";
import type { KDocDocument } from "@jacktea/kdoc-tiptap";
import type {
  KdocImageSourceMode,
  KdocResourceAdapter,
} from "@jacktea/kdoc-renderer";
import type {
  AttachmentActions,
  BlockChromeAdapter,
  BlockChromeContext,
  BlockCreatedEvent,
  BlockPermissionBits,
  BlockPermissionConfig,
  BlockPermissionDeniedEvent,
  CustomBlockHandleMeta,
  CustomBlockKind,
  CustomBlockLifecycleEvent,
  CustomBlockNodeViewContext,
  CustomBlockPlacement,
  EditorBlockRestriction,
  ImageAssetSizeHint,
  InlineHighlightTarget,
  KdocCustomBlockDefinition,
  KdocEditorAiAssistant,
  KdocEditorInput,
  KdocEditorPreset,
  KdocEditorTheme,
  KdocEditorValue,
  KdocEditorValueFormat,
  KdocEditorVariant,
  KdocExternalExtensionConfig,
  KdocExternalPluginEntry,
  KdocHistoryController,
  KdocHistoryStrategy,
  KdocHostShortcutHandler,
  KdocHtmlImportWarning,
  KdocImageSrcPolicy,
  KdocPluginSlot,
  KdocPreviewHostRef,
  KdocStructureConstraint,
  ReplaceDocumentOptions,
  safeNodeAt,
  ScrollToBlockOptions,
  SectionLifecycleEvent,
  SnippetCopyResult,
  TopBlockDragDropEvent,
} from "../../core/index.ts";
import { columnsMetrics } from "../../core/index.ts";
import type {
  AiSuggestionApplyResult,
  AiSuggestionItem,
  AiSuggestionReviewOptions,
  AiSuggestionReviewSession,
} from "../../core/aiSuggestionReview.ts";
import type {
  AnnotationAnchor,
  AnnotationThreadInput,
  ResolvedAnnotationAnchor,
} from "../../core/annotationAnchor.ts";
import type {
  AnnotationClickHit,
  AnnotationSelectContext,
} from "../../core/annotationHighlight.ts";
import type { AttachmentDisplayRef } from "../../core/attachmentDisplay.ts";
import type { DocumentLinkRequest } from "../../core/documentLinks.ts";
import type { ImageDisplayRef } from "../../core/imageDisplay.ts";
import type {
  KdocBlockMenuActionItem,
  KdocBlockMenuDividerItem,
  KdocBlockMenuHeader,
  KdocBlockMenuItem,
  KdocBlockMenuSubmenuItem,
  KdocCustomBlockMenuDescriptor,
} from "../chrome/CustomBlockMenuPanel.tsx";
import type { HandleLayer } from "../chrome/NestedBlockHandles.tsx";
import type { FindReplaceMode } from "../useFindReplace.ts";

export type { DocumentLinkRequest } from "../../core/documentLinks.ts";
export type { SnippetCopyResult } from "../../core/snippetCopy.ts";
export type { KdocEditorPreset, KdocEditorVariant } from "../../core/index.ts";
export type {
  KdocExternalExtensionConfig,
  KdocExternalPluginEntry,
  KdocHistoryController,
  KdocHistoryStrategy,
  KdocHostShortcutHandler,
  KdocImageSrcPolicy,
  KdocPluginSlot,
  ReplaceDocumentOptions,
  ScrollToBlockOptions,
};
export type {
  AttachmentActions,
  EditorBlockRestriction,
  ImageAssetSizeHint,
  KdocEditorInput,
  KdocEditorTheme,
  KdocEditorValue,
  KdocEditorValueFormat,
  KdocHtmlImportWarning,
} from "../../core/index.ts";
export type {
  KdocImageSourceMode,
  KdocResourceAdapter,
} from "@jacktea/kdoc-renderer";
export type {
  AiSuggestionApplyResult,
  AiSuggestionItem,
  AiSuggestionKind,
  AiSuggestionReviewOptions,
  AiSuggestionReviewSession,
  AiSuggestionReviewStats,
  AiSuggestionStatus,
} from "../../core/aiSuggestionReview.ts";
export type {
  KdocAiAction,
  KdocAiAuthoringRequest,
  KdocAiContextMeta,
  KdocAiScope,
  KdocAiStreamHandlers,
  KdocAiTone,
  KdocEditorAiAssistant,
} from "../../core/aiAuthoring.ts";
export type {
  AnnotationAnchor,
  AnnotationAnchorContext,
  AnnotationAnchorContextSource,
  AnnotationBlockAnchor,
  AnnotationHighlightRange,
  AnnotationTextRangeAnchor,
  AnnotationThreadInput,
  AnnotationThreadStatus,
  ResolvedAnnotationAnchor,
  ResolvedAnnotationState,
  ResolvedAnnotationTier,
} from "../../core/annotationAnchor.ts";
export type {
  AnnotationClickHit,
  AnnotationSelectContext,
} from "../../core/annotationHighlight.ts";

export type AnnotationCreateSource =
  | "selection_bubble"
  | "block_menu"
  | "image_bubble"
  | "attachment_bubble"
  | "code_block_bar"
  | "table_toolbar"
  | "block_toolbar";

export interface AnnotationCreateRequest {
  anchor: AnnotationAnchor;
  source: AnnotationCreateSource;
  blockId?: string | null;
}

export type KdocEditorMode = "edit" | "preview";

/** 块手柄元数据定制上下文（领域无关）。 */
export interface KdocBlockHandleContext {
  editor: Editor;
  layer: HandleLayer;
  pos: number;
  node: NonNullable<ReturnType<typeof safeNodeAt>>;
  blockId: string | null;
  parentType: string;
  permission: BlockPermissionBits;
}

/** 块操作菜单定制上下文（领域无关；返回 null/undefined 回退默认 BlockHandleMenu）。 */
export interface KdocBlockMenuContext {
  editor: Editor;
  layer: HandleLayer;
  mode: "insert" | "block";
  pos: number;
  node: NonNullable<ReturnType<typeof safeNodeAt>>;
  blockId: string | null;
  parentType: string;
  permission: BlockPermissionBits;
  anchor: { top: number; left: number; flipTop: number } | null;
  scrollMaxHeight?: number;
  onClose: (focusEditor?: boolean) => void;
}

/** React 宿主声明式一等自定义块定义（零污染 KDoc V1 Schema）。 */
export interface KdocReactCustomBlockDefinition extends Omit<
  KdocCustomBlockDefinition,
  | "renderHeader"
  | "updateHeader"
  | "destroyHeader"
  | "renderFooter"
  | "updateFooter"
  | "destroyFooter"
  | "renderLeaf"
  | "updateLeaf"
  | "destroyLeaf"
> {
  renderHeader?: (ctx: CustomBlockNodeViewContext) => ReactNode;
  renderFooter?: (ctx: CustomBlockNodeViewContext) => ReactNode;
  renderLeaf?: (ctx: CustomBlockNodeViewContext) => ReactNode;
  getMenuItems?: (
    ctx: KdocBlockMenuContext,
  ) => KdocCustomBlockMenuDescriptor | null | undefined;
  renderMenu?: (ctx: KdocBlockMenuContext) => ReactNode | null | undefined;
}

export type {
  CustomBlockHandleMeta,
  CustomBlockKind,
  CustomBlockLifecycleEvent,
  CustomBlockNodeViewContext,
  CustomBlockPlacement,
  KdocBlockMenuActionItem,
  KdocBlockMenuDividerItem,
  KdocBlockMenuHeader,
  KdocBlockMenuItem,
  KdocBlockMenuSubmenuItem,
  KdocCustomBlockDefinition,
  KdocCustomBlockMenuDescriptor,
  TopBlockDragDropEvent,
};

/** 插入菜单条目：与核心 `insertKinds` 同构，宿主可传入受限集合。 */
export type KdocInsertKind = readonly [kind: string, label: string];

export interface KdocEditorChrome {
  blockRail?: boolean;
  blockMenu?: boolean;
  /** 块上方上下文浮动工具栏（Callout/折叠块/标签页/公式/Mermaid/附件/复用片段）。 */
  blockToolbar?: boolean;
  /** 表格外缘行列导轨与拖拽/快捷插行插列辅助控件（TableInsertGuide）。 */
  tableGuide?: boolean;
  slashMenu?: boolean;
  selectionBubble?: boolean;
  drag?: boolean;
  uploadOverlay?: boolean;
  imageLightbox?: boolean;
  imageCrop?: boolean;
  /** 是否显示浮动可折叠文档目录（默认 false；编辑与预览均受此开关控制）。 */
  toc?: boolean;
  /** 是否启用文档内查找与替换面板及 Mod-f / Mod-h 快捷键（默认 true）。 */
  findReplace?: boolean;
}

export interface KdocEditorResolvedChrome {
  blockRail: boolean;
  blockMenu: boolean;
  blockToolbar: boolean;
  tableGuide: boolean;
  slashMenu: boolean;
  selectionBubble: boolean;
  drag: boolean;
  uploadOverlay: boolean;
  imageLightbox: boolean;
  imageCrop: boolean;
  toc: boolean;
  findReplace: boolean;
}

export interface KdocAnnotationSidebarContext {
  editor: Editor | null;
  activeThreadId: string | null;
  draftAnchor: AnnotationAnchor | null;
  scrollToAnnotation: (threadId: string) => boolean;
  scrollToDraftAnnotation: () => boolean;
}

/** 宿主选择器请求：引擎只发请求并保留插入锚点，结果经 handle 回填。 */
export interface KdocAssetRequest {
  kind: "image" | "attachment";
  mode: "insert" | "replace";
  blockId: string | null;
  assetId?: string;
  altText?: string;
}

export interface KdocEditorProps {
  /** 编辑器初始/受控输入（支持 Tiptap JSON / KDoc V1 / sanitized HTML 字符串）。 */
  value?: KdocEditorInput;
  /** 非受控初始内容；未传 `value` 时使用。 */
  defaultValue?: KdocEditorInput;
  /** 显式指定输入格式；缺省时按结构自动识别，HTML 字符串请传入 `"html"`。 */
  valueFormat?: KdocEditorValueFormat;
  /** `valueFormat` 的等价别名，兼容规格输入口径。 */
  inputFormat?: KdocEditorValueFormat;
  onChange?: (value: JSONContent) => void;
  /** 多格式变更回调：同步返回 `{ kdoc, tiptap, html }`。 */
  onValueChange?: (value: KdocEditorValue) => void;
  onKdocChange?: (value: KDocDocument) => void;
  onHtmlChange?: (html: string) => void;
  /** HTML 导入时的降级/过滤告警列表。 */
  onImportWarnings?: (warnings: readonly KdocHtmlImportWarning[]) => void;
  /** 编辑器实例挂载就绪回调。 */
  onReady?: () => void;
  editable?: boolean;
  mode?: KdocEditorMode;
  /** 主题："light" | "dark" | "auto"。 */
  theme?: KdocEditorTheme;
  /** 强制隔离宿主 `--console-*` 变量。 */
  isolateTheme?: boolean;
  /** 编辑器交互外壳模式：默认 "block"，支持 "classic" 传统富文本模式。 */
  variant?: KdocEditorVariant;
  /** 传统富文本模式下的能力预设：默认 "classic-standard"，支持 "classic-full"。 */
  preset?: KdocEditorPreset;
  /** 传统模式下顶部工具栏是否吸顶（默认 true）。 */
  stickyHeader?: boolean;
  /** 可选工具栏宽度覆写。 */
  toolbarWidth?: number;
  restriction?: EditorBlockRestriction;
  ariaLabel?: string;
  /** 文档语言标识；缺省使用中文。 */
  locale?: string;

  /** 统一外部资源适配器。 */
  resourceAdapter?: KdocResourceAdapter;
  /** 图片来源策略。 */
  imageSourceMode?: KdocImageSourceMode;
  allowLoopbackHttp?: boolean;
  allowedImageSchemes?: readonly string[];
  ignoredShortcuts?: readonly string[];
  onHostShortcut?: KdocHostShortcutHandler;

  imageDisplay?: ImageDisplayRef;
  attachmentDisplay?: AttachmentDisplayRef;
  attachmentActions?: { current: AttachmentActions | null };
  previewHost?: KdocPreviewHostRef;

  insertKinds?: readonly KdocInsertKind[];
  snippetApproved?: Record<string, number[] | null>;
  uploadImage?: (file: File) => Promise<{
    assetId: string;
    assetVersion: number;
    mediaType?: string;
    width?: number;
    height?: number;
  }>;
  importExternalImage?: (input: { url: string; altText?: string }) => Promise<{
    assetId: string;
    assetVersion: number;
    mediaType?: string;
    width?: number;
    height?: number;
  }>;

  onRequestAsset?: (request: KdocAssetRequest) => void;
  onRequestDocumentRef?: (blockId: string) => void;
  documentLinkProject?: string;
  onRequestDocumentLink?: (request: DocumentLinkRequest) => void;
  onRequestSnippetRef?: (blockId: string) => void;
  onDetachSnippetRef?: (
    blockId: string,
    snippetId: string,
    revision: number,
    body: KDocDocument,
  ) => void;
  onOpenSnippet?: (snippetId: string, locale: string) => void;
  onCopyBlockLink?: (blockId: string) => void;
  onDownloadAttachment?: (assetId: string) => void;

  resetKey?: unknown;
  chrome?: KdocEditorChrome;
  className?: string;
  emptyHint?: string;
  highlightBlockId?: string | null;
  highlightInlineTarget?: InlineHighlightTarget | null;
  aiAssistant?: KdocEditorAiAssistant;
  annotations?: readonly AnnotationThreadInput[];
  draftAnnotationAnchor?: AnnotationAnchor | null;
  activeAnnotationThreadId?: string | null;
  focusedResolvedAnnotationThreadId?: string | null;
  onRequestCreateAnnotation?: (request: AnnotationCreateRequest) => void;
  onSelectAnnotationThreads?: (
    hits: readonly AnnotationClickHit[],
    context: AnnotationSelectContext,
  ) => void;
  onAnnotationAnchorsResolved?: (
    resolved: readonly ResolvedAnnotationAnchor[],
  ) => void;
  onAnnotationsTextDeleted?: (threadIds: readonly string[]) => void;
  onDraftAnnotationTextDeleted?: () => void;
  renderAnnotationSidebar?: (ctx: KdocAnnotationSidebarContext) => ReactNode;
  blockPermissions?: BlockPermissionConfig;
  structureConstraint?: KdocStructureConstraint;
  blockChrome?: BlockChromeAdapter;
  renderBlockHeader?: (ctx: BlockChromeContext) => ReactNode;
  renderBlockFooter?: (ctx: BlockChromeContext) => ReactNode;
  includeEmbeddedHeadings?: boolean;
  onPermissionDenied?: (event: BlockPermissionDeniedEvent) => void;
  onBlockCreated?: (events: BlockCreatedEvent[]) => void;
  onSectionInserted?: (event: SectionLifecycleEvent) => void;
  onSectionUpdated?: (event: SectionLifecycleEvent) => void;
  onSectionDeleted?: (event: SectionLifecycleEvent) => void;
  onTopBlockInserted?: (event: CustomBlockLifecycleEvent) => void;
  onTopBlockUpdated?: (event: CustomBlockLifecycleEvent) => void;
  onTopBlockDeleted?: (event: CustomBlockLifecycleEvent) => void;
  onTopBlockDrop?: (event: TopBlockDragDropEvent) => boolean | void;
  onTopBlockKeyDown?: (ctx: {
    editor: Editor;
    view: EditorView;
    node: NonNullable<ReturnType<typeof safeNodeAt>>;
    pos: number;
    blockId: string | null;
    key: string;
  }) => boolean;
  customBlocks?: readonly KdocReactCustomBlockDefinition[];
  customBlockDataVersion?: unknown;
  getBlockHandleConfig?: (
    ctx: KdocBlockHandleContext,
  ) => CustomBlockHandleMeta | null | undefined;
  getBlockMenuItems?: (
    ctx: KdocBlockMenuContext,
  ) => KdocCustomBlockMenuDescriptor | null | undefined;
  renderCustomBlockMenu?: (
    ctx: KdocBlockMenuContext,
  ) => ReactNode | null | undefined;
  onAiSuggestionReviewChange?: (
    session: AiSuggestionReviewSession | null,
  ) => void;
  /** 受控外部行为扩展与插件注入配置（M3.3 / M3.4 协同 seam）。 */
  externalExtensions?: KdocExternalExtensionConfig;
}

export interface KdocEditorHandle {
  insertImage(
    assetId: string,
    altText?: string,
    assetVersion?: number,
    sizeHint?: ImageAssetSizeHint,
  ): void;
  insertExternalImage(
    src: string,
    altText?: string,
    sizeHint?: ImageAssetSizeHint,
  ): void;
  insertAttachment(assetId: string): void;
  replaceAsset(
    blockId: string,
    assetId: string,
    altText?: string,
    assetVersion?: number,
    sizeHint?: ImageAssetSizeHint,
  ): void;
  insertSnippetRef(snippetId: string, revision: number): void;
  insertSnippetCopy(body: KDocDocument | unknown): SnippetCopyResult;
  detachSnippetRef(
    blockId: string,
    body: KDocDocument | unknown,
  ): SnippetCopyResult;
  insertDocumentRef(documentId: string, blockId: string): void;
  changeDocumentRef(
    referenceId: string,
    target?: { documentId: string; blockId: string },
  ): void;
  updateSnippetRevision(blockId: unknown, revision: number): void;
  scrollToBlock(blockId: string, options?: ScrollToBlockOptions): boolean;
  scrollToAnnotation(threadId: string): boolean;
  scrollToDraftAnnotation(): boolean;
  openFindReplace(mode?: FindReplaceMode): void;
  closeFindReplace(): void;
  setLiveStream(live: { text: string; streaming: boolean } | null): void;
  replaceDocument(
    next: KDocDocument | unknown,
    options?: ReplaceDocumentOptions,
  ): boolean;
  replaceKdocDocument(
    kdocDoc: unknown,
    options?: ReplaceDocumentOptions,
  ): boolean;
  appendKdocDocument(kdocDoc: unknown): boolean;
  getJSON(): JSONContent | null;
  getKdoc(): KDocDocument;
  getHtml(): string;
  getHtmlAsync(): Promise<string>;
  getValue(): KdocEditorValue;
  setValue(input: KdocEditorInput, format?: KdocEditorValueFormat): boolean;
  setHtml(html: string): boolean;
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
}

export interface UploadCard {
  id: string;
  name: string;
  status: "uploading" | "failed";
  error?: string;
}

export interface ChromePortalEntry {
  key: string;
  slot: "header" | "footer" | "custom-header" | "custom-footer" | "custom-leaf";
  container: HTMLElement;
  ctx: BlockChromeContext;
  customDefName?: string;
  customCtx?: CustomBlockNodeViewContext;
}

export const defaultEmptyHint = "从这里开始。输入内容，或输入 “/” 插入内容…";
export const classicEmptyHint = "从这里开始输入正文内容…";

export function resolveChromeOptions(
  variant: KdocEditorVariant,
  chrome?: KdocEditorChrome,
): KdocEditorResolvedChrome {
  const isClassic = variant === "classic";
  return {
    blockRail: !isClassic,
    blockMenu: !isClassic,
    blockToolbar: true,
    tableGuide: true,
    slashMenu: !isClassic,
    selectionBubble: true,
    drag: !isClassic,
    uploadOverlay: true,
    imageLightbox: true,
    imageCrop: true,
    toc: false,
    findReplace: true,
    ...chrome,
  };
}

export const stageOf = (el: HTMLElement | null) =>
  el?.closest<HTMLElement>(".editor-page") ?? el;

/** 测量编辑器正文区域（或容器正文）当前可用于放置新表格的内部宽度（px）。 */
export const availableTableWidthOf = (
  editor:
    | {
        view?: {
          dom?: Element | null;
          domAtPos?: (pos: number) => { node: Node; offset: number };
        };
        state?: { doc?: { content?: { size?: number } } };
      }
    | null
    | undefined,
  anchorPos?: number | null,
): number | undefined => {
  const dom = editor?.view?.dom;
  if (!(dom instanceof HTMLElement) || dom.clientWidth <= 0) return undefined;
  let hostEl: HTMLElement = dom;
  if (
    typeof anchorPos === "number" &&
    editor?.view?.domAtPos &&
    typeof editor?.state?.doc?.content?.size === "number"
  ) {
    try {
      const clamped = Math.max(
        0,
        Math.min(anchorPos, editor.state.doc.content.size),
      );
      const resolved = editor.view.domAtPos(clamped).node;
      const el =
        resolved instanceof HTMLElement ? resolved : resolved.parentElement;
      const container = el?.closest<HTMLElement>(
        ".kdoc-details-body, .kdoc-tab-body, .kdoc-callout-body, .kdoc-step-body, .kdoc-blockquote, .kdoc-column",
      );
      if (container && container.clientWidth > 0) hostEl = container;
    } catch {
      // 忽略测试 DOM 或未挂载边界
    }
  }
  const cs =
    typeof getComputedStyle === "function" ? getComputedStyle(hostEl) : null;
  const padX = cs
    ? (parseFloat(cs.paddingLeft) || 0) + (parseFloat(cs.paddingRight) || 0)
    : 0;
  const inner = Math.floor(hostEl.clientWidth - padX);
  return inner > 0 ? inner : undefined;
};

export function contextualStateKey(editor: Editor): string {
  const parts: string[] = [];
  if (editor.isActive("callout"))
    parts.push(`callout:${String(editor.getAttributes("callout").kind ?? "")}`);
  if (editor.isActive("attachment"))
    parts.push(
      `attachment:${String(editor.getAttributes("attachment").assetId ?? "")}`,
    );
  if (editor.isActive("snippetRef")) {
    const attrs = editor.getAttributes("snippetRef");
    parts.push(
      `snippetRef:${String(attrs.snippetId ?? "")}:${String(attrs.revision ?? "")}`,
    );
  }
  if (editor.isActive("mathBlock")) {
    const attrs = editor.getAttributes("mathBlock");
    parts.push(
      `mathBlock:${String(attrs.id ?? "")}:${String(attrs.align ?? "")}`,
    );
  }
  if (editor.isActive("tab")) {
    const attrs = editor.getAttributes("tab");
    parts.push(`tab:${String(attrs.id ?? "")}:${String(attrs.label ?? "")}`);
  }
  if (editor.isActive("details")) {
    const attrs = editor.getAttributes("details");
    parts.push(
      `details:${String(attrs.id ?? "")}:${String(attrs.summary ?? "")}`,
    );
  }
  const colsCtx = columnsMetrics(editor.state);
  if (colsCtx) {
    parts.push(
      `columns:${colsCtx.columnsPos}:${colsCtx.columnIndex}:${colsCtx.columnCount}:${colsCtx.widths.map((w) => w ?? "eq").join(",")}:${colsCtx.gap ?? "def"}`,
    );
  }
  return parts.join("|");
}
