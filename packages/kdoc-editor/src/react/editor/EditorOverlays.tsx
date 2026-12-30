import {
  useEffect,
  useState,
  type MutableRefObject,
  type ReactNode,
} from "react";
import type { Editor } from "@tiptap/core";
import { NodeSelection } from "@tiptap/pm/state";
import {
  detectMermaidDiagramType,
  isSafeRenderImageSrc,
  type KdocImageSrcPolicy,
  type KdocUiLabels,
} from "@jacktea/kdoc-renderer";
import {
  allowedConvertTargetsAt,
  applyAiPreviewToEditor,
  applyTextStyle,
  blockAlignOf,
  bubbleView,
  canEditBlockAt,
  canInsertAtPos,
  canMoveBlockAt,
  canMoveBlockStep,
  changeIndent,
  columnsMetrics,
  convertMathBlockToInlineTransaction,
  currentTableBorder,
  distributeTableColumnsEvenly,
  editorJSON,
  extractDocumentToc,
  findNearestScrollParent,
  fontSizeOptions,
  highlightColor,
  imageAlignAttr,
  imageAlignLabels,
  imageAlignOf,
  imageAligns,
  isContractOpacity,
  isConvertibleBlock,
  normalizeIndent,
  resolveBlockPermissionAt,
  safeNodeAt,
  scrollToAnnotationInEditor,
  scrollToDraftAnnotationInEditor,
  selectionDeepestBlockPos,
  setAiLiveStream,
  setAlign,
  setTableBorder,
  supportsBlockAiMenu,
  tableMetrics,
  tiptapJsonToKdocDocument,
  toggleTableHeaderColumn,
  toggleTableHeaderRow,
  UNSET_BORDER,
  type AiApplyMode,
  type AiTriggerMode,
  type AnnotationAnchor,
  type BlockAlign,
  type BlockConvertTarget,
  type BlockInsertPlacement,
  type DocumentTocItem,
  type EditorBlockRestriction,
  type ImageAlign,
  type ImageDisplayRef,
  type KdocAiAction,
  type KdocCustomBlockDefinition,
  type KdocEditorAiAssistant,
  type KdocImageSourceMode,
  type KdocPreviewHostRef,
  type KdocStructureConstraint,
} from "../../core/index.ts";
import {
  acceptAllAiSuggestions,
  clearAiSuggestionReview,
  rejectAllAiSuggestions,
  setAiSuggestionReview,
  stepAiSuggestion,
  type AiSuggestionReviewSession,
} from "../../core/aiSuggestionReview.ts";
import {
  documentLinkRequest,
  documentLinkSelection,
  removeDocumentLink,
  type DocumentLinkRequest,
} from "../../core/documentLinks.ts";
import {
  Button,
  DialogBody,
  DialogFooter,
  Input,
  Label,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../chrome/EditorPrimitives.tsx";
import { AiAuthoringPanel } from "../chrome/AiAuthoringPanel.tsx";
import { AiSuggestionReviewBar } from "../chrome/AiSuggestionReviewBar.tsx";
import {
  BlockHandleMenu,
  type TableMenuControls,
} from "../chrome/BlockHandleMenu.tsx";
import { TextColorControl } from "../chrome/ColorPickerPanels.tsx";
import { ColumnPopToolbar } from "../chrome/ColumnPopToolbar.tsx";
import {
  CustomBlockMenuPanel,
  type KdocCustomBlockMenuDescriptor,
} from "../chrome/CustomBlockMenuPanel.tsx";
import { DocumentToc } from "../chrome/DocumentToc.tsx";
import { EditorDialog } from "../chrome/EditorDialog.tsx";
import { EditorIcon } from "../chrome/EditorIcon.tsx";
import { FindReplacePanel } from "../chrome/FindReplacePanel.tsx";
import { IconButton } from "../chrome/IconButton.tsx";
import {
  ImageCropModal,
  type ImageCropTarget,
} from "../chrome/ImageCropModal.tsx";
import {
  ImageLightbox,
  type ImageLightboxTarget,
} from "../chrome/ImageLightbox.tsx";
import { LinkPreviewPopover } from "../chrome/LinkPreviewPopover.tsx";
import { TablePopToolbar } from "../chrome/TablePopToolbar.tsx";
import type {
  BlockMenuRenderParams,
  SelectionBubbleRenderParams,
} from "../BlockEditorShell.tsx";
import type { useFindReplace } from "../useFindReplace.ts";
import {
  stageOf,
  type AnnotationCreateSource,
  type KdocAnnotationSidebarContext,
  type KdocAssetRequest,
  type KdocBlockMenuContext,
  type KdocEditorResolvedChrome,
  type KdocReactCustomBlockDefinition,
  type UploadCard,
} from "./types.ts";
import type {
  AiSessionState,
  LinkPreviewState,
} from "./useEditorModalsAndPopovers.ts";

function BlockAttrTextField({
  editor,
  nodeName,
  attrName,
  ariaLabel,
  placeholder,
  maxLength = 80,
  className = "kdoc-attr-input",
}: {
  editor: Editor;
  nodeName: string;
  attrName: string;
  ariaLabel: string;
  placeholder?: string;
  maxLength?: number;
  className?: string;
}) {
  const attrs = editor.getAttributes(nodeName);
  const nodeId = typeof attrs.id === "string" ? attrs.id : "";
  const current = typeof attrs[attrName] === "string" ? attrs[attrName] : "";
  const [value, setValue] = useState(current);
  useEffect(() => {
    setValue(current);
  }, [nodeId, current]);
  const commit = () => {
    const next = value.trim();
    if (!next) {
      setValue(current);
      return;
    }
    if (next !== current)
      editor.commands.updateAttributes(nodeName, { [attrName]: next });
  };
  return (
    <Input
      aria-label={ariaLabel}
      placeholder={placeholder}
      value={value}
      maxLength={maxLength}
      onChange={(event) => setValue(event.target.value)}
      onBlur={commit}
      onKeyDown={(event) => {
        if (event.key !== "Enter") return;
        event.preventDefault();
        commit();
        event.currentTarget.blur();
      }}
      className={className}
    />
  );
}

export interface ContextualToolbarFlags {
  showCalloutToolbar: boolean;
  showAttachmentToolbar: boolean;
  showSnippetRefToolbar: boolean;
  showMathBlockToolbar: boolean;
  showTabToolbar: boolean;
  showDetailsToolbar: boolean;
  showColumnsToolbar: boolean;
  contextual: boolean;
}

export function getContextualToolbarFlags(
  editor: Editor,
): ContextualToolbarFlags {
  const findContextNodePos = (typeName: string): number | null => {
    const sel = editor.state.selection;
    if (sel instanceof NodeSelection && sel.node.type.name === typeName) {
      return sel.from;
    }
    const { $from } = sel;
    for (let depth = $from.depth; depth >= 1; depth -= 1) {
      if ($from.node(depth).type.name === typeName) {
        return $from.before(depth);
      }
    }
    return null;
  };
  const canEditContextNode = (typeName: string): boolean => {
    const pos = findContextNodePos(typeName);
    return pos !== null && canEditBlockAt(editor.state, pos);
  };
  const inColumns = Boolean(columnsMetrics(editor.state));
  const showCalloutToolbar =
    editor.isActive("callout") && canEditContextNode("callout");
  const showAttachmentToolbar =
    editor.isActive("attachment") && canEditContextNode("attachment");
  const showSnippetRefToolbar =
    editor.isActive("snippetRef") && canEditContextNode("snippetRef");
  const showMathBlockToolbar =
    editor.isActive("mathBlock") && canEditContextNode("mathBlock");
  const showTabToolbar = editor.isActive("tab") && canEditContextNode("tab");
  const showDetailsToolbar =
    editor.isActive("details") && canEditContextNode("details");
  const showColumnsToolbar = inColumns && canEditContextNode("columns");
  return {
    showCalloutToolbar,
    showAttachmentToolbar,
    showSnippetRefToolbar,
    showMathBlockToolbar,
    showTabToolbar,
    showDetailsToolbar,
    showColumnsToolbar,
    contextual:
      showCalloutToolbar ||
      showAttachmentToolbar ||
      showSnippetRefToolbar ||
      showMathBlockToolbar ||
      showTabToolbar ||
      showDetailsToolbar ||
      showColumnsToolbar,
  };
}

export function EditorContextualToolbar({
  editor,
  flags,
  uiLabels,
  snippetApproved,
  canAnnotate,
  rootRef,
  onAppendSiblingTab,
  onDownloadAttachment,
  onRequestAsset,
  onTriggerBlockAnnotation,
}: {
  editor: Editor;
  flags: ContextualToolbarFlags;
  uiLabels: KdocUiLabels;
  snippetApproved?: Record<string, number[] | null>;
  canAnnotate: boolean;
  rootRef: MutableRefObject<HTMLDivElement | null>;
  onAppendSiblingTab: () => void;
  onDownloadAttachment?: (assetId: string) => void;
  onRequestAsset?: (request: KdocAssetRequest) => void;
  onTriggerBlockAnnotation: (
    target: number | string,
    source: AnnotationCreateSource,
  ) => void;
}) {
  if (!flags.contextual) return null;
  return (
    <>
      {flags.showCalloutToolbar && (
        <div className="kdoc-context-row kdoc-context-row--compact">
          <label className="kdoc-context-select-label">
            提示类型{" "}
            <Select
              value={editor.getAttributes("callout").kind}
              onValueChange={(value) =>
                editor.commands.updateAttributes("callout", { kind: value })
              }
            >
              <SelectTrigger size="sm" aria-label="提示类型">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="info">{uiLabels.callouts.info}</SelectItem>
                <SelectItem value="tip">{uiLabels.callouts.tip}</SelectItem>
                <SelectItem value="warning">
                  {uiLabels.callouts.warning}
                </SelectItem>
                <SelectItem value="danger">
                  {uiLabels.callouts.danger}
                </SelectItem>
              </SelectContent>
            </Select>
          </label>
        </div>
      )}
      {flags.showAttachmentToolbar && (
        <div className="kdoc-context-row" data-testid="attachment-toolbar">
          <span className="kdoc-context-title">附件 Asset:</span>
          <span className="kdoc-context-code">
            {editor.getAttributes("attachment").assetId}
          </span>
          <IconButton
            icon="download"
            label="下载"
            title="下载素材当前版本字节（P2-T026）"
            onClick={() => {
              const attrs = editor.getAttributes("attachment");
              if (typeof attrs.assetId === "string" && attrs.assetId)
                onDownloadAttachment?.(attrs.assetId);
            }}
          />
          <IconButton
            icon="replace"
            label="更换素材"
            title="重选附件素材（仅改 assetId）"
            onClick={() => {
              const attrs = editor.getAttributes("attachment");
              onRequestAsset?.({
                kind: "attachment",
                mode: "replace",
                blockId: typeof attrs.id === "string" ? attrs.id : null,
                assetId:
                  typeof attrs.assetId === "string" ? attrs.assetId : undefined,
              });
            }}
          />
          <span className="kdoc-context-hint">
            显示素材最新版本（重开后口径）
          </span>
        </div>
      )}
      {flags.showTabToolbar && (
        <div className="kdoc-context-row" data-testid="tab-toolbar">
          <span className="kdoc-context-title">标签页</span>
          <BlockAttrTextField
            editor={editor}
            nodeName="tab"
            attrName="label"
            ariaLabel="标签页名称"
            maxLength={80}
            className="kdoc-attr-input"
          />
          <Button
            variant="outline"
            size="xs"
            type="button"
            aria-label="追加标签页"
            onClick={onAppendSiblingTab}
          >
            + 标签页
          </Button>
        </div>
      )}
      {flags.showDetailsToolbar && (
        <div className="kdoc-context-row" data-testid="details-toolbar">
          <span className="kdoc-context-title">折叠块</span>
          <BlockAttrTextField
            editor={editor}
            nodeName="details"
            attrName="summary"
            ariaLabel="折叠块标题"
            placeholder="输入折叠块标题"
            maxLength={120}
            className="kdoc-attr-input--wide"
          />
        </div>
      )}
      {flags.showColumnsToolbar && <ColumnPopToolbar editor={editor} />}
      {flags.showMathBlockToolbar &&
        (() => {
          const attrs = editor.getAttributes("mathBlock");
          const currentAlign =
            attrs.align === "left" ||
            attrs.align === "center" ||
            attrs.align === "right"
              ? attrs.align
              : "center";
          return (
            <div className="kdoc-context-row" data-testid="math-block-toolbar">
              <span className="kdoc-context-title">LaTeX 公式</span>
              <div className="kdoc-context-align-group">
                {(["left", "center", "right"] as const).map((align) => (
                  <Button
                    key={align}
                    type="button"
                    size="icon-xs"
                    variant={currentAlign === align ? "secondary" : "ghost"}
                    aria-pressed={currentAlign === align}
                    aria-label={
                      align === "left"
                        ? "公式左对齐"
                        : align === "center"
                          ? "公式居中"
                          : "公式右对齐"
                    }
                    onMouseDown={(e) => e.preventDefault()}
                    onClick={() =>
                      editor.commands.updateAttributes("mathBlock", {
                        align: align === "center" ? null : align,
                      })
                    }
                  >
                    <EditorIcon name={`align-${align}`} size={13} />
                  </Button>
                ))}
              </div>
              <Button
                type="button"
                variant="outline"
                size="xs"
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => {
                  const id = attrs.id;
                  const page = stageOf(rootRef.current);
                  const el =
                    typeof id === "string" && id && page
                      ? page.querySelector<HTMLElement>(
                          `.tiptap .kdoc-math-block[data-block-id="${id}"]`,
                        )
                      : null;
                  el?.dispatchEvent(new CustomEvent("start-edit-math"));
                }}
              >
                编辑源码
              </Button>
              {editor.schema.nodes.inlineMath && (
                <Button
                  type="button"
                  variant="outline"
                  size="xs"
                  disabled={
                    typeof attrs.latex !== "string" || !attrs.latex.trim()
                  }
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => {
                    const tr = convertMathBlockToInlineTransaction(
                      editor.state,
                      selectionDeepestBlockPos(editor),
                    );
                    if (tr) {
                      editor.view.dispatch(tr.scrollIntoView());
                      editor.commands.focus();
                    }
                  }}
                >
                  转为行内
                </Button>
              )}
            </div>
          );
        })()}
      {flags.showSnippetRefToolbar && (
        <div className="kdoc-context-row">
          <span className="kdoc-context-title">复用片段:</span>
          <span className="kdoc-context-code">
            {editor.getAttributes("snippetRef").snippetId}
          </span>
          {(() => {
            const snippetId = editor.getAttributes("snippetRef").snippetId as
              string | undefined;
            const approved = snippetId
              ? snippetApproved?.[snippetId]
              : undefined;
            const current =
              (editor.getAttributes("snippetRef").revision as
                number | undefined) ?? 1;
            if (approved && approved.length > 0)
              return (
                <label className="kdoc-context-select-label">
                  已批准修订:
                  <Select
                    value={
                      approved.includes(current) ? String(current) : "__missing"
                    }
                    onValueChange={(value) => {
                      const num = parseInt(value, 10);
                      if (Number.isSafeInteger(num) && num >= 1)
                        editor.commands.updateAttributes("snippetRef", {
                          revision: num,
                        });
                    }}
                  >
                    <SelectTrigger size="sm" aria-label="片段修订号">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {!approved.includes(current) && (
                        <SelectItem value="__missing" disabled>
                          #{current} (未批准/不存在)
                        </SelectItem>
                      )}
                      {approved.map((rev) => (
                        <SelectItem key={rev} value={String(rev)}>
                          #{rev}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </label>
              );
            return (
              <span className="kdoc-context-hint">
                修订 #{current}（已批准修订列表不可用）
              </span>
            );
          })()}
        </div>
      )}
      {canAnnotate &&
        (editor.isActive("callout") ||
          editor.isActive("attachment") ||
          editor.isActive("mathBlock") ||
          editor.isActive("snippetRef")) && (
          <div className="kdoc-context-annotate-slot">
            <IconButton
              icon="comment"
              label="添加批注"
              title="对该块添加整块批注"
              data-testid="block-toolbar-annotation-btn"
              onMouseDown={(e) => e.preventDefault()}
              onClick={() =>
                triggerBlockAnnotation(
                  onTriggerBlockAnnotation,
                  selectionDeepestBlockPos(editor),
                  "block_toolbar",
                )
              }
            />
          </div>
        )}
    </>
  );
}

function triggerBlockAnnotation(
  fn: (target: number | string, source: AnnotationCreateSource) => void,
  target: number | string,
  source: AnnotationCreateSource,
) {
  fn(target, source);
}

export function renderEditorBlockMenu({
  editor,
  params,
  restriction,
  structureConstraint,
  aiEnabled,
  canAnnotate,
  customBlocks,
  getBlockMenuItems,
  renderCustomBlockMenu,
  onInsert,
  onConvert,
  onBlockAction,
  onCopyBlockLink,
  onTriggerBlockAnnotation,
}: {
  editor: Editor;
  params: BlockMenuRenderParams;
  restriction?: EditorBlockRestriction;
  structureConstraint?: KdocStructureConstraint;
  aiEnabled: boolean;
  canAnnotate: boolean;
  customBlocks?: readonly KdocReactCustomBlockDefinition[];
  getBlockMenuItems?: (
    ctx: KdocBlockMenuContext,
  ) => KdocCustomBlockMenuDescriptor | null | undefined;
  renderCustomBlockMenu?: (
    ctx: KdocBlockMenuContext,
  ) => ReactNode | null | undefined;
  onInsert: (
    kind: string,
    anchor?: number | null,
    placement?: boolean | BlockInsertPlacement,
  ) => void;
  onConvert: (pos: number, target: BlockConvertTarget) => void;
  onBlockAction: (
    pos: number,
    action: "duplicate" | "delete" | "up" | "down" | "cut" | "copy",
  ) => void;
  onCopyBlockLink: (blockIdOverride?: string) => void;
  onTriggerBlockAnnotation: (
    target: number | string,
    source: AnnotationCreateSource,
  ) => void;
}) {
  const {
    kind,
    blockPos,
    layer,
    menuRef,
    anchor,
    scrollMaxHeight,
    menuFilteredItems,
    onClose,
    onOpenAi,
    onInsertTable,
    onInsertColumns,
  } = params;
  const currentBlock = safeNodeAt(editor.state.doc, blockPos);
  const blockPerm = resolveBlockPermissionAt(editor.state, blockPos);
  if (currentBlock) {
    const clampedPos = Math.min(
      Math.max(0, blockPos),
      editor.state.doc.content.size,
    );
    const $pos = editor.state.doc.resolve(clampedPos);
    const parentType = $pos.depth > 0 ? $pos.node($pos.depth).type.name : "doc";
    const menuCtx: KdocBlockMenuContext = {
      editor,
      layer,
      mode: kind,
      pos: blockPos,
      node: currentBlock,
      blockId:
        typeof currentBlock.attrs?.id === "string"
          ? currentBlock.attrs.id
          : null,
      parentType,
      permission: blockPerm,
      anchor,
      scrollMaxHeight,
      onClose,
    };
    const matchingCustom = customBlocks?.find(
      (def) => def.name === currentBlock.type.name,
    );
    const menuDescriptor =
      matchingCustom?.getMenuItems?.(menuCtx) ?? getBlockMenuItems?.(menuCtx);
    if (menuDescriptor) {
      return (
        <CustomBlockMenuPanel
          descriptor={menuDescriptor}
          menuRef={menuRef}
          anchor={anchor}
          scrollMaxHeight={scrollMaxHeight}
          onClose={onClose}
        />
      );
    }
    const customMenuContent =
      matchingCustom?.renderMenu?.(menuCtx) ?? renderCustomBlockMenu?.(menuCtx);
    if (customMenuContent !== null && customMenuContent !== undefined) {
      return (
        <div
          className={`editor-menu editor-block-menu editor-block-menu--custom editor-block-menu--${kind}`}
          ref={menuRef}
          role="menu"
          tabIndex={-1}
          aria-label="块操作"
          data-menu-mode={kind}
          style={{ top: anchor?.top ?? 0, left: anchor?.left ?? 0 }}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              e.preventDefault();
              e.stopPropagation();
              onClose();
            }
          }}
        >
          <div
            className="editor-menu-scroll"
            style={
              scrollMaxHeight !== undefined
                ? { maxHeight: scrollMaxHeight }
                : undefined
            }
          >
            {customMenuContent}
          </div>
        </div>
      );
    }
  }
  const formattable =
    currentBlock?.type.name === "paragraph" ||
    currentBlock?.type.name === "heading";
  const currentAlign: BlockAlign = blockAlignOf(currentBlock?.attrs.align);
  const currentIndent = normalizeIndent(currentBlock?.attrs.indent);
  const tableControls: TableMenuControls | null = (() => {
    if (kind !== "block") return null;
    if (currentBlock?.type.name !== "table") return null;
    const metrics = tableMetrics(editor.state);
    return {
      headerRow: Boolean(metrics?.headerRow),
      headerCol: Boolean(metrics?.headerCol),
      border: currentTableBorder(editor.state),
      onToggleHeaderRow: () => toggleTableHeaderRow(editor),
      onToggleHeaderColumn: () => toggleTableHeaderColumn(editor),
      onDistributeColumns: () => {
        distributeTableColumnsEvenly(editor, blockPos);
        onClose();
      },
      onSetBorder: (border) => setTableBorder(border)(editor),
      onResetBorder: () => setTableBorder(UNSET_BORDER)(editor),
    };
  })();
  const allowedConvertTargets = allowedConvertTargetsAt(
    editor.state,
    blockPos,
    restriction,
    structureConstraint,
  );
  const isCurrentConvertTarget = (target: BlockConvertTarget) => {
    if (!currentBlock) return true;
    if (
      target === "orderedList" &&
      currentBlock.type.name === "heading" &&
      currentBlock.attrs.numbering === true
    ) {
      return true;
    }
    const [type, level] = target.startsWith("heading-")
      ? (["heading", Number(target.slice(8))] as const)
      : ([target, undefined] as const);
    return (
      currentBlock.type.name === type &&
      (type !== "heading" || currentBlock.attrs.level === level)
    );
  };
  const isToggleConvertTarget = (target: BlockConvertTarget) =>
    target === "orderedList" && currentBlock?.type.name === "heading";

  return (
    <BlockHandleMenu
      mode={kind}
      menuRef={menuRef}
      anchor={anchor}
      scrollMaxHeight={scrollMaxHeight}
      insertItems={menuFilteredItems}
      convertible={isConvertibleBlock(currentBlock?.type.name ?? "")}
      allowedConvertTargets={allowedConvertTargets}
      isCurrentConvertTarget={isCurrentConvertTarget}
      isToggleConvertTarget={isToggleConvertTarget}
      formattable={formattable}
      currentAlign={currentAlign}
      currentIndent={currentIndent}
      tableControls={tableControls}
      canMoveUp={
        canMoveBlockAt(editor.state.doc, blockPos, "up") &&
        canMoveBlockStep(editor.state, blockPos, "up")
      }
      canMoveDown={
        canMoveBlockAt(editor.state.doc, blockPos, "down") &&
        canMoveBlockStep(editor.state, blockPos, "down")
      }
      canEdit={blockPerm.edit}
      canDelete={blockPerm.delete}
      canMove={blockPerm.move}
      canInsertBefore={canInsertAtPos(editor.state, blockPos, "before")}
      canInsertAfter={canInsertAtPos(editor.state, blockPos, "after")}
      aiEnabled={
        aiEnabled &&
        (kind === "insert" || supportsBlockAiMenu(currentBlock?.type.name))
      }
      canAnnotate={canAnnotate}
      onOpenAi={() =>
        onOpenAi(anchor ? { top: anchor.top, left: anchor.left } : undefined)
      }
      onAnnotateBlock={() => {
        onClose(false);
        onTriggerBlockAnnotation(blockPos, "block_menu");
      }}
      onClose={onClose}
      onInsert={(insertKind, forceAfter, placement) =>
        onInsert(insertKind, blockPos, placement ?? forceAfter)
      }
      onInsertTable={onInsertTable}
      onInsertColumns={onInsertColumns}
      onConvert={(target) => onConvert(blockPos, target)}
      onAlign={(align) => {
        const tr = setAlign(editor.state, align);
        if (tr) editor.view.dispatch(tr);
        onClose();
      }}
      onIndent={(delta) => {
        const tr = changeIndent(editor.state, delta);
        if (tr) editor.view.dispatch(tr);
      }}
      onCut={() => onBlockAction(blockPos, "cut")}
      onCopy={() => onBlockAction(blockPos, "copy")}
      onDuplicate={() => onBlockAction(blockPos, "duplicate")}
      onMoveUp={() => onBlockAction(blockPos, "up")}
      onMoveDown={() => onBlockAction(blockPos, "down")}
      onCopyLink={() => {
        const bid = currentBlock?.attrs?.id;
        onCopyBlockLink(typeof bid === "string" ? bid : undefined);
      }}
      onDelete={() => onBlockAction(blockPos, "delete")}
    />
  );
}

export function renderEditorSelectionBubble({
  editor,
  params,
  disabled,
  canAnnotate,
  aiEnabled,
  aiSession,
  chromeOptions,
  imageDisplay,
  rootRef,
  fontSizeMenuOpen,
  fontSizeMenuRef,
  setFontSizeMenuOpen,
  setColorPickerOpen,
  setLinkError,
  setLinkOpen,
  setCropTarget,
  setLightbox,
  setNotice,
  setToolbarVersion,
  onRequestDocumentLink,
  onRequestAsset,
  onDownloadAttachment,
  onOpenInlineMathAtSelection,
  onOpenAiSession,
  onTriggerSelectionAnnotation,
  onTriggerBlockAnnotation,
  onBlockAction,
  onConvertBlock,
}: {
  editor: Editor;
  params: SelectionBubbleRenderParams;
  disabled: boolean;
  canAnnotate: boolean;
  aiEnabled: boolean;
  aiSession: AiSessionState | null;
  chromeOptions: KdocEditorResolvedChrome;
  imageDisplay: ImageDisplayRef;
  rootRef: MutableRefObject<HTMLDivElement | null>;
  fontSizeMenuOpen: boolean;
  fontSizeMenuRef: MutableRefObject<HTMLDivElement | null>;
  setFontSizeMenuOpen: (open: boolean) => void;
  setColorPickerOpen: (open: boolean) => void;
  setLinkError: (err: string) => void;
  setLinkOpen: (open: boolean) => void;
  setCropTarget: (next: ImageCropTarget | null) => void;
  setLightbox: (next: ImageLightboxTarget | null) => void;
  setNotice: (msg: string) => void;
  setToolbarVersion: (updater: (v: number) => number) => void;
  onRequestDocumentLink?: (request: DocumentLinkRequest) => void;
  onRequestAsset?: (request: KdocAssetRequest) => void;
  onDownloadAttachment?: (assetId: string) => void;
  onOpenInlineMathAtSelection: () => void;
  onOpenAiSession: (
    mode: AiTriggerMode,
    opts?: {
      blockPos?: number | null;
      coords?: { top: number; left: number };
      initialAction?: KdocAiAction;
    },
  ) => void;
  onTriggerSelectionAnnotation: (source: AnnotationCreateSource) => void;
  onTriggerBlockAnnotation: (
    target: number | string,
    source: AnnotationCreateSource,
  ) => void;
  onBlockAction: (
    pos: number,
    action: "duplicate" | "delete" | "up" | "down" | "cut" | "copy",
  ) => void;
  onConvertBlock: (pos: number, target: BlockConvertTarget) => void;
}) {
  const {
    bubbleRef,
    bubbleAnchor,
    bubbleIdle,
    hoveredMedia,
    onToolbarMouseEnter,
    onToolbarMouseLeave,
    onBlurOutside,
  } = params;
  const sel = editor.state.selection;
  const view = bubbleView(sel, { editable: !disabled, canAnnotate });
  const hoveredMediaNode =
    hoveredMedia != null
      ? safeNodeAt(editor.state.doc, hoveredMedia.pos)
      : null;
  const isHoveredImage =
    hoveredMedia?.kind === "image" &&
    hoveredMediaNode?.type.name === "image" &&
    !view.annotationOnly;
  const isHoveredMermaid =
    hoveredMedia?.kind === "mermaidBlock" &&
    hoveredMediaNode?.type.name === "mermaidBlock" &&
    !view.annotationOnly;
  const isHoveredMedia = isHoveredImage || isHoveredMermaid;
  const bubbleContext = isHoveredImage
    ? "image"
    : isHoveredMermaid
      ? "mermaid"
      : view.context;
  const inlineMarks = isHoveredMedia ? false : view.inlineMarks;
  const targetImagePos = isHoveredImage
    ? hoveredMedia!.pos
    : sel instanceof NodeSelection && sel.node.type.name === "image"
      ? sel.from
      : null;
  const targetImageNode = isHoveredImage
    ? hoveredMediaNode
    : sel instanceof NodeSelection && sel.node.type.name === "image"
      ? sel.node
      : null;
  const targetMermaidPos = isHoveredMermaid
    ? hoveredMedia!.pos
    : sel instanceof NodeSelection && sel.node.type.name === "mermaidBlock"
      ? sel.from
      : null;
  const targetMermaidNode = isHoveredMermaid
    ? hoveredMediaNode
    : sel instanceof NodeSelection && sel.node.type.name === "mermaidBlock"
      ? sel.node
      : null;
  const labels = {
    text: "文本格式",
    table: "表格操作",
    image: "图片操作",
    mermaid: "Mermaid 图表操作",
    attachment: "附件操作",
    annotation: "添加批注",
  } as const;
  const attrsOf = () => {
    const node = isHoveredImage
      ? targetImageNode
      : sel instanceof NodeSelection
        ? sel.node
        : null;
    return {
      id: node?.attrs?.id,
      assetId: node?.attrs?.assetId,
      altText: node?.attrs?.altText,
      align: node?.attrs?.align,
      src: node?.attrs?.src,
    };
  };
  const deleteSelectedBlock = () =>
    onBlockAction(selectionDeepestBlockPos(editor), "delete");
  const textStyleNow = () =>
    editor.getAttributes("textStyle") as {
      color?: unknown;
      fontSize?: unknown;
    };
  const currentTextColor = () => {
    const color = textStyleNow().color;
    return typeof color === "string" ? color : "";
  };
  const currentFontSize = () => {
    const size = textStyleNow().fontSize;
    return typeof size === "number" ? String(size) : "";
  };
  const currentHighlight = () => {
    const attrs = editor.getAttributes("highlight");
    return {
      color: typeof attrs.color === "string" ? attrs.color : highlightColor,
      opacity: isContractOpacity(attrs.opacity) ? attrs.opacity : 100,
    };
  };
  const setHighlight = (hex: string, opacity: number) => {
    editor
      .chain()
      .setMark("highlight", {
        color: hex,
        ...(opacity < 100 ? { opacity } : {}),
      })
      .run();
  };
  const handleApplyTextStyle = (
    patch: { color?: string | null; fontSize?: number | null },
    options: { focus?: boolean } = {},
  ) => applyTextStyle(editor, patch, options);
  const documentLinkRange = onRequestDocumentLink
    ? documentLinkSelection(editor.state)
    : null;

  const textTools = (
    <>
      {(
        [
          ["bold", "bold", "加粗", "加粗 (Ctrl+B)"],
          ["italic", "italic", "倾斜", "倾斜 (Ctrl+I)"],
          ["underline", "underline", "下划线", "下划线 (Ctrl+U)"],
          ["strike", "strikethrough", "中划线", "中划线"],
          ["code", "code", "行内代码", "行内代码"],
          ["sub", "subscript", "下标", "下标 (Cmd/Ctrl+,)"],
          ["sup", "superscript", "上标", "上标 (Cmd/Ctrl+.)"],
          ["highlight", "highlight", "高亮", "文字高亮"],
        ] as const
      ).map(([mark, icon, label, title]) => (
        <IconButton
          key={mark}
          icon={icon}
          label={label}
          title={title}
          pressed={editor.isActive(mark)}
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => editor.chain().focus().toggleMark(mark).run()}
        />
      ))}
      {editor.schema.nodes.inlineMath && (
        <IconButton
          icon="sigma"
          label="行内公式"
          title="将选中文字转为行内 LaTeX 公式 (Cmd/Ctrl+Shift+E)"
          data-testid="bubble-inline-math-btn"
          onMouseDown={(e) => e.preventDefault()}
          onClick={onOpenInlineMathAtSelection}
        />
      )}
      <span className="editor-bubble-sep" />
      <IconButton
        icon="link"
        label="链接"
        title="添加或编辑链接"
        onMouseDown={(e) => e.preventDefault()}
        disabled={
          editor.state.doc.rangeHasMark(
            sel.from,
            sel.to,
            editor.schema.marks.documentLink,
          ) || Boolean(documentLinkRange?.occurrenceId)
        }
        onClick={() => {
          setLinkError("");
          setLinkOpen(true);
        }}
      />
      {documentLinkRange && onRequestDocumentLink && (
        <IconButton
          icon="file-text"
          label={
            documentLinkRange.occurrenceId ? "更换文档链接" : "插入文档链接"
          }
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => {
            const request = documentLinkRequest(editor.view);
            if (request) onRequestDocumentLink(request);
          }}
        />
      )}
      {documentLinkRange?.occurrenceId && (
        <IconButton
          icon="unlink"
          label="移除文档链接"
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => removeDocumentLink(editor.view)}
        />
      )}
      <span className="editor-bubble-sep" />
      <TextColorControl
        color={currentTextColor()}
        onColor={(hex) =>
          handleApplyTextStyle({ color: hex }, { focus: false })
        }
        highlight={{
          active: editor.isActive("highlight"),
          ...currentHighlight(),
          onColor: setHighlight,
          onOpacity: (opacity) => {
            const current = currentHighlight();
            setHighlight(current.color, opacity);
          },
          onToggle: () => editor.chain().toggleMark("highlight").run(),
          onClear: () => editor.chain().unsetMark("highlight").run(),
        }}
        onOpenChange={setColorPickerOpen}
      />
      <div className="kdoc-bubble-menu-wrap" ref={fontSizeMenuRef}>
        <button
          type="button"
          aria-label="字号"
          aria-haspopup="listbox"
          aria-expanded={fontSizeMenuOpen}
          className="editor-bubble-select"
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => setFontSizeMenuOpen(!fontSizeMenuOpen)}
        >
          <span>{currentFontSize() || "默认字号"}</span>
          <EditorIcon
            name="chevron-down"
            size={10}
            className="kdoc-ui-select-chevron"
          />
        </button>
        {fontSizeMenuOpen && (
          <div
            role="listbox"
            aria-label="字号"
            className="kdoc-bubble-menu"
            onKeyDown={(e) => {
              if (e.key === "Escape") setFontSizeMenuOpen(false);
            }}
          >
            {(
              [
                { value: "", label: "默认字号" },
                ...fontSizeOptions.map((size) => ({
                  value: String(size),
                  label: String(size),
                })),
              ] as const
            ).map(({ value, label }) => {
              const active = currentFontSize() === value;
              return (
                <Button
                  key={value || "default"}
                  variant="ghost"
                  size="xs"
                  type="button"
                  role="option"
                  aria-selected={active}
                  className={`kdoc-bubble-menu-item${active ? " is-active" : ""}`}
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => {
                    handleApplyTextStyle({
                      fontSize: value === "" ? null : Number(value),
                    });
                    setFontSizeMenuOpen(false);
                  }}
                >
                  {label}
                </Button>
              );
            })}
          </div>
        )}
      </div>
      {editor.isActive("link") && (
        <>
          <span className="editor-bubble-sep" />
          <span className="editor-bubble-href" data-testid="bubble-link-href">
            {editor.getAttributes("link").href}
          </span>
          <IconButton
            icon="unlink"
            label="移除链接"
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => editor.chain().focus().unsetMark("link").run()}
          />
          <IconButton
            icon="copy"
            label="复制链接"
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => {
              const href = String(editor.getAttributes("link").href ?? "");
              void navigator.clipboard?.writeText(href).catch(() => {});
            }}
          />
        </>
      )}
      {aiEnabled && (
        <>
          <span className="editor-bubble-sep" />
          <IconButton
            icon="sparkles"
            label="AI 写作与改写"
            title="AI 改写 / 润色 / 扩写 / 精简 / 翻译"
            data-testid="bubble-ai-btn"
            pressed={Boolean(aiSession)}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() =>
              onOpenAiSession("selection", {
                coords: {
                  top: bubbleAnchor.bottom + 8,
                  left: bubbleAnchor.left - 220,
                },
              })
            }
          />
        </>
      )}
      {canAnnotate && (
        <>
          <span className="editor-bubble-sep" />
          <IconButton
            icon="comment"
            label="批注"
            title="对选中文本添加划词批注"
            data-testid="bubble-annotation-btn"
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => onTriggerSelectionAnnotation("selection_bubble")}
          />
        </>
      )}
    </>
  );

  return (
    <div
      className={`editor-bubble${bubbleIdle ? " is-idle" : ""}`}
      ref={bubbleRef}
      role="toolbar"
      aria-label={labels[bubbleContext]}
      data-bubble-context={bubbleContext}
      data-hover-toolbar={isHoveredMedia ? "true" : undefined}
      data-inline-marks={inlineMarks ? "true" : "false"}
      data-font-menu-open={fontSizeMenuOpen ? "true" : undefined}
      style={{ top: bubbleAnchor?.top ?? 0, left: 0 }}
      onMouseEnter={onToolbarMouseEnter}
      onMouseLeave={onToolbarMouseLeave}
      onPointerDownCapture={(e) => {
        const el = e.currentTarget;
        el.dataset.pointerActive = "true";
        const release = () => {
          window.setTimeout(() => {
            delete el.dataset.pointerActive;
          }, 300);
          window.removeEventListener("pointercancel", release, true);
        };
        window.addEventListener("pointerup", release, {
          capture: true,
          once: true,
        });
        window.addEventListener("pointercancel", release, {
          capture: true,
          once: true,
        });
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.preventDefault();
          editor.view.focus();
        }
      }}
      onBlur={(e) => onBlurOutside(e.relatedTarget as Node | null)}
    >
      {view.annotationOnly && canAnnotate && (
        <Button
          type="button"
          variant="ghost"
          size="xs"
          className="editor-bubble-comment-btn"
          data-testid="bubble-annotation-btn"
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => onTriggerSelectionAnnotation("selection_bubble")}
        >
          <EditorIcon name="comment" size={14} />
          <span>批注</span>
        </Button>
      )}
      {!view.annotationOnly &&
        bubbleContext !== "table" &&
        inlineMarks &&
        textTools}
      {!view.annotationOnly && bubbleContext === "table" && (
        <TablePopToolbar
          editor={editor}
          onDone={() => editor.commands.focus()}
          onPickerOpenChange={setColorPickerOpen}
          canAnnotate={canAnnotate}
          onAnnotateSelection={
            inlineMarks
              ? () => onTriggerSelectionAnnotation("table_toolbar")
              : undefined
          }
        />
      )}
      {!view.annotationOnly &&
        bubbleContext === "image" &&
        (() => {
          const attrs = attrsOf();
          const current = imageAlignOf(attrs.align);
          return (
            <div className="kdoc-image-bubble editor-floating-toolbar">
              {chromeOptions.imageCrop && (
                <IconButton
                  icon="crop"
                  label="裁剪"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => {
                    if (attrs.assetId) {
                      setCropTarget({
                        assetId: attrs.assetId,
                        altText: attrs.altText,
                        blockId: String(attrs.id ?? ""),
                      });
                    }
                  }}
                />
              )}
              <IconButton
                icon="edit"
                label="编辑描述"
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => {
                  let dispatched = false;
                  if (targetImagePos !== null) {
                    try {
                      const nodeDOM = editor.view.nodeDOM(
                        targetImagePos,
                      ) as HTMLElement | null;
                      if (nodeDOM) {
                        nodeDOM.dispatchEvent(
                          new CustomEvent("start-edit-caption"),
                        );
                        dispatched = true;
                      }
                    } catch {
                      dispatched = false;
                    }
                  }
                  const page = stageOf(rootRef.current);
                  if (!dispatched && attrs.id && page) {
                    const blockEl = page.querySelector<HTMLElement>(
                      `.tiptap .image-block[data-block-id="${attrs.id}"]`,
                    );
                    blockEl?.dispatchEvent(
                      new CustomEvent("start-edit-caption"),
                    );
                  }
                }}
              />
              <IconButton
                icon="maximize"
                label="全屏查看"
                title="全屏查看图片"
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => {
                  imageDisplay.current.onPreview?.({
                    assetId: String(attrs.assetId ?? ""),
                    ...(typeof attrs.src === "string"
                      ? { src: attrs.src }
                      : {}),
                    altText:
                      typeof attrs.altText === "string"
                        ? attrs.altText
                        : undefined,
                    blockId: String(attrs.id ?? ""),
                  });
                }}
              />
              <span className="kdoc-toolbar-sep" />
              <div className="kdoc-image-align-group" data-image-align-group="">
                {imageAligns.map((align: ImageAlign) => (
                  <Button
                    key={align}
                    type="button"
                    variant="ghost"
                    size="icon-xs"
                    onMouseDown={(e) => e.preventDefault()}
                    aria-pressed={current === align}
                    data-image-align={align}
                    title={`图片${imageAlignLabels[align]}`}
                    aria-label={imageAlignLabels[align]}
                    className={`kdoc-image-align-btn${current === align ? " is-active" : ""}`}
                    onClick={() => {
                      if (targetImagePos !== null) {
                        const liveNode = safeNodeAt(
                          editor.state.doc,
                          targetImagePos,
                        );
                        if (liveNode && liveNode.type.name === "image") {
                          editor.view.dispatch(
                            editor.state.tr.setNodeMarkup(
                              targetImagePos,
                              undefined,
                              {
                                ...liveNode.attrs,
                                align: imageAlignAttr(align),
                              },
                            ),
                          );
                          setToolbarVersion((v) => v + 1);
                          return;
                        }
                      }
                      editor.commands.updateAttributes("image", {
                        align: imageAlignAttr(align),
                      });
                    }}
                  >
                    <EditorIcon name={`align-${align}`} size={14} />
                  </Button>
                ))}
              </div>
              <span className="kdoc-toolbar-sep" />
              <IconButton
                icon="copy"
                label="复制链接"
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => {
                  const page = stageOf(rootRef.current);
                  const imgEl = page?.querySelector<HTMLImageElement>(
                    `.tiptap .image-block[data-block-id="${attrs.id}"] img`,
                  );
                  const url =
                    imgEl?.src ||
                    `${window.location.origin}/assets/${attrs.assetId}`;
                  if (
                    typeof navigator !== "undefined" &&
                    navigator.clipboard?.writeText
                  ) {
                    void navigator.clipboard
                      .writeText(url)
                      .then(() => {
                        setNotice("图片链接已复制到剪贴板");
                        setTimeout(() => setNotice(""), 2500);
                      })
                      .catch(() => {
                        setNotice("当前环境不支持剪贴板写入，请手动复制");
                        setTimeout(() => setNotice(""), 2500);
                      });
                  } else {
                    setNotice("当前环境不支持剪贴板写入，请手动复制");
                    setTimeout(() => setNotice(""), 2500);
                  }
                }}
              />
              <IconButton
                icon="replace"
                label="更换素材"
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => {
                  onRequestAsset?.({
                    kind: "image",
                    mode: "replace",
                    blockId: typeof attrs.id === "string" ? attrs.id : null,
                    assetId:
                      typeof attrs.assetId === "string"
                        ? attrs.assetId
                        : undefined,
                    altText:
                      typeof attrs.altText === "string"
                        ? attrs.altText
                        : undefined,
                  });
                }}
              />
              {canAnnotate && (
                <IconButton
                  icon="comment"
                  label="添加批注"
                  title="对该图片添加整块批注"
                  data-testid="image-bubble-annotation-btn"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => {
                    if (typeof attrs.id === "string") {
                      onTriggerBlockAnnotation(attrs.id, "image_bubble");
                    }
                  }}
                />
              )}
              <IconButton
                icon="trash"
                label="删除图片"
                tone="danger"
                onMouseDown={(e) => e.preventDefault()}
                onClick={() =>
                  targetImagePos !== null
                    ? onBlockAction(targetImagePos, "delete")
                    : deleteSelectedBlock()
                }
              />
            </div>
          );
        })()}
      {!view.annotationOnly &&
        bubbleContext === "attachment" &&
        (() => {
          const attrs = attrsOf();
          return (
            <>
              <span className="editor-bubble-href">附件 · {attrs.assetId}</span>
              <IconButton
                icon="download"
                label="下载"
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => {
                  if (typeof attrs.assetId === "string")
                    onDownloadAttachment?.(attrs.assetId);
                }}
              />
              <IconButton
                icon="replace"
                label="更换"
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => {
                  onRequestAsset?.({
                    kind: "attachment",
                    mode: "replace",
                    blockId: typeof attrs.id === "string" ? attrs.id : null,
                    assetId:
                      typeof attrs.assetId === "string"
                        ? attrs.assetId
                        : undefined,
                  });
                }}
              />
              {canAnnotate && (
                <IconButton
                  icon="comment"
                  label="添加批注"
                  title="对该附件添加整块批注"
                  data-testid="attachment-bubble-annotation-btn"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => {
                    if (typeof attrs.id === "string") {
                      onTriggerBlockAnnotation(attrs.id, "attachment_bubble");
                    }
                  }}
                />
              )}
              <IconButton
                icon="trash"
                label="删除"
                tone="danger"
                onMouseDown={(e) => e.preventDefault()}
                onClick={deleteSelectedBlock}
              />
            </>
          );
        })()}
      {!view.annotationOnly &&
        bubbleContext === "mermaid" &&
        targetMermaidPos !== null &&
        targetMermaidNode &&
        (() => {
          const attrs = targetMermaidNode.attrs as Record<string, unknown>;
          const currentAlign: ImageAlign = imageAlignOf(attrs.align);
          const resolveLiveCode = () => {
            const id = attrs.id;
            const page = stageOf(rootRef.current);
            let el: HTMLElement | null = null;
            try {
              const dom = editor.view.nodeDOM(targetMermaidPos);
              if (dom instanceof HTMLElement) el = dom;
            } catch {
              el = null;
            }
            if (!el && typeof id === "string" && id && page) {
              el = page.querySelector<HTMLElement>(
                `.tiptap .kdoc-mermaid-block[data-block-id="${id}"]`,
              );
            }
            const panel = el?.querySelector<HTMLElement>(
              ".kdoc-mermaid-editor-panel",
            );
            const input = el?.querySelector<HTMLTextAreaElement>(
              ".kdoc-mermaid-source-input",
            );
            if (panel && !panel.hidden && input) {
              return input.value;
            }
            const liveNode = safeNodeAt(editor.state.doc, targetMermaidPos);
            if (
              liveNode?.type.name === "mermaidBlock" &&
              typeof liveNode.attrs?.code === "string"
            ) {
              return liveNode.attrs.code;
            }
            return typeof attrs.code === "string" ? attrs.code : "";
          };
          const liveCode = resolveLiveCode();
          return (
            <div
              className="kdoc-mermaid-bubble editor-floating-toolbar"
              data-testid="mermaid-block-toolbar"
            >
              <IconButton
                icon="edit"
                label="编辑源码"
                title="编辑 Mermaid 源码"
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => {
                  let el: HTMLElement | null = null;
                  try {
                    const dom = editor.view.nodeDOM(targetMermaidPos);
                    if (dom instanceof HTMLElement) el = dom;
                  } catch {
                    el = null;
                  }
                  if (!el) {
                    const id = attrs.id;
                    const page = stageOf(rootRef.current);
                    el =
                      typeof id === "string" && id && page
                        ? page.querySelector<HTMLElement>(
                            `.tiptap .kdoc-mermaid-block[data-block-id="${id}"]`,
                          )
                        : null;
                  }
                  el?.dispatchEvent(new CustomEvent("start-edit-mermaid"));
                }}
              />
              {chromeOptions.imageLightbox && (
                <IconButton
                  icon="maximize"
                  label="全屏查看"
                  title="全屏查看 Mermaid 图表"
                  data-testid="mermaid-fullscreen-btn"
                  disabled={!liveCode.trim()}
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => {
                    const code = resolveLiveCode();
                    if (!code.trim()) return;
                    setLightbox({
                      assetId: "",
                      blockId: String(attrs.id ?? ""),
                      altText: detectMermaidDiagramType(code).labelZh,
                      mermaidCode: code,
                      caliberLabel: "Mermaid 图表",
                    });
                  }}
                />
              )}
              <span className="kdoc-toolbar-sep" />
              <div
                className="kdoc-image-align-group"
                data-mermaid-align-group=""
              >
                {imageAligns.map((align: ImageAlign) => (
                  <Button
                    key={align}
                    type="button"
                    variant="ghost"
                    size="icon-xs"
                    onMouseDown={(e) => e.preventDefault()}
                    aria-pressed={currentAlign === align}
                    data-mermaid-align={align}
                    title={
                      align === "left"
                        ? "图表左对齐"
                        : align === "center"
                          ? "图表居中"
                          : "图表右对齐"
                    }
                    aria-label={
                      align === "left"
                        ? "图表左对齐"
                        : align === "center"
                          ? "图表居中"
                          : "图表右对齐"
                    }
                    className={`kdoc-image-align-btn${currentAlign === align ? " is-active" : ""}`}
                    onClick={() => {
                      const liveNode = safeNodeAt(
                        editor.state.doc,
                        targetMermaidPos,
                      );
                      if (!liveNode || liveNode.type.name !== "mermaidBlock") {
                        return;
                      }
                      editor.view.dispatch(
                        editor.state.tr.setNodeMarkup(
                          targetMermaidPos,
                          undefined,
                          {
                            ...liveNode.attrs,
                            align: align === "center" ? null : align,
                          },
                        ),
                      );
                      setToolbarVersion((v) => v + 1);
                    }}
                  >
                    <EditorIcon name={`align-${align}`} size={14} />
                  </Button>
                ))}
              </div>
              <span className="kdoc-toolbar-sep" />
              <IconButton
                icon="code-block"
                label="转为代码块"
                title="转为代码块"
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => onConvertBlock(targetMermaidPos, "codeBlock")}
              />
              {canAnnotate && (
                <IconButton
                  icon="comment"
                  label="添加批注"
                  title="对该图表添加整块批注"
                  data-testid="mermaid-bubble-annotation-btn"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() =>
                    onTriggerBlockAnnotation(targetMermaidPos, "block_toolbar")
                  }
                />
              )}
              <IconButton
                icon="trash"
                label="删除图表"
                tone="danger"
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => onBlockAction(targetMermaidPos, "delete")}
              />
            </div>
          );
        })()}
    </div>
  );
}

export interface EditorStatusOverlaysProps {
  editor: Editor;
  disabled: boolean;
  chromeOptions: KdocEditorResolvedChrome;
  blockLinkCopied: boolean;
  uploads: UploadCard[];
  setUploads: (updater: (prev: UploadCard[]) => UploadCard[]) => void;
  notice: string;
  setNotice: (msg: string) => void;
  aiSuggestionSession: AiSuggestionReviewSession | null;
  aiSession: AiSessionState | null;
  aiEnabled: boolean;
  aiAssistant?: KdocEditorAiAssistant;
  restriction?: EditorBlockRestriction;
  rootRef: MutableRefObject<HTMLDivElement | null>;
  stageEl: HTMLDivElement | null;
  aiLiveStreamRafRef: MutableRefObject<number>;
  aiLiveStreamPendingRef: MutableRefObject<{
    text: string;
    streaming: boolean;
  } | null>;
  imageSourceModeRef: MutableRefObject<KdocImageSourceMode>;
  coreCustomBlocksRef: MutableRefObject<readonly KdocCustomBlockDefinition[]>;
  imageSrcPolicyRef: MutableRefObject<KdocImageSrcPolicy>;
  findReplace: ReturnType<typeof useFindReplace>;
  linkPreview: LinkPreviewState | null;
  setLinkPreview: (next: LinkPreviewState | null) => void;
  effectivePreviewHostRef: KdocPreviewHostRef;
  onRequestDocumentLink?: (request: DocumentLinkRequest) => void;
  tocItems: DocumentTocItem[];
  renderAnnotationSidebar?: (ctx: KdocAnnotationSidebarContext) => ReactNode;
  activeAnnotationThreadId?: string | null;
  draftAnnotationAnchor?: AnnotationAnchor | null;
  annotationPulseTimerRef: MutableRefObject<number>;
  uploadInputRef: MutableRefObject<HTMLInputElement | null>;
  pendingInsertAnchor: MutableRefObject<number | null>;
  pendingInsertPlacement: MutableRefObject<BlockInsertPlacement | boolean>;
  onRunImageUploads: (
    files: File[],
    anchor?: number | null,
    placement?: boolean | BlockInsertPlacement,
  ) => Promise<void>;
  externalImageDialogOpen: boolean;
  setExternalImageDialogOpen: (open: boolean) => void;
  externalImageError: string;
  setExternalImageError: (err: string) => void;
  onInsertExternalImageAt: (
    src: string,
    altText: string | undefined,
    anchor?: number | null,
    sizeHint?: undefined,
    placement?: boolean | BlockInsertPlacement,
  ) => void;
  linkOpen: boolean;
  setLinkOpen: (open: boolean) => void;
  linkError: string;
  setLinkError: (err: string) => void;
  lightbox: ImageLightboxTarget | null;
  setLightbox: (next: ImageLightboxTarget | null) => void;
  cropTarget: ImageCropTarget | null;
  setCropTarget: (next: ImageCropTarget | null) => void;
  imageDisplay: ImageDisplayRef;
  onCropComplete: (target: ImageCropTarget, dataUrl: string) => void;
  onCloseAiSession: (applied?: boolean) => void;
}

export function EditorStatusOverlays(props: EditorStatusOverlaysProps) {
  const {
    editor,
    disabled,
    chromeOptions,
    blockLinkCopied,
    uploads,
    setUploads,
    notice,
    setNotice,
    aiSuggestionSession,
    aiSession,
    aiEnabled,
    aiAssistant,
    restriction,
    rootRef,
    stageEl,
    aiLiveStreamRafRef,
    aiLiveStreamPendingRef,
    imageSourceModeRef,
    coreCustomBlocksRef,
    imageSrcPolicyRef,
    findReplace,
    linkPreview,
    setLinkPreview,
    effectivePreviewHostRef,
    onRequestDocumentLink,
    tocItems,
    renderAnnotationSidebar,
    activeAnnotationThreadId,
    draftAnnotationAnchor,
    annotationPulseTimerRef,
    uploadInputRef,
    pendingInsertAnchor,
    pendingInsertPlacement,
    onRunImageUploads,
    externalImageDialogOpen,
    setExternalImageDialogOpen,
    externalImageError,
    setExternalImageError,
    onInsertExternalImageAt,
    linkOpen,
    setLinkOpen,
    linkError,
    setLinkError,
    lightbox,
    setLightbox,
    cropTarget,
    setCropTarget,
    imageDisplay,
    onCropComplete,
    onCloseAiSession,
  } = props;

  return (
    <>
      {blockLinkCopied && !disabled && (
        <div
          role="status"
          data-testid="block-link-copied"
          className="block-link-toast"
        >
          已复制块链接 · 打开链接将定位并高亮该块
        </div>
      )}
      {uploads.length > 0 && chromeOptions.uploadOverlay && (
        <div
          className="editor-upload-cards"
          role="status"
          aria-label="图片上传进度"
          data-testid="editor-uploads"
        >
          {uploads.map((upload) => (
            <div
              key={upload.id}
              className="editor-upload-card"
              data-upload-status={upload.status}
            >
              <span className="editor-upload-name">{upload.name}</span>
              {upload.status === "uploading" ? (
                <span className="editor-upload-state">上传中…</span>
              ) : (
                <>
                  <span
                    className="editor-upload-error"
                    data-testid="upload-error"
                  >
                    {upload.error}
                  </span>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-xs"
                    aria-label={`移除失败记录 ${upload.name}`}
                    onClick={() =>
                      setUploads((prev) =>
                        prev.filter((u) => u.id !== upload.id),
                      )
                    }
                  >
                    <EditorIcon name="x" size={12} />
                  </Button>
                </>
              )}
            </div>
          ))}
        </div>
      )}
      {notice && (
        <div role="status" className="kdoc-editor-notice">
          {notice}
        </div>
      )}
      {aiSuggestionSession && (
        <AiSuggestionReviewBar
          session={aiSuggestionSession}
          onStep={(delta) => {
            const next = stepAiSuggestion(editor, delta);
            if (next && !editor.isDestroyed && editor.view) {
              requestAnimationFrame(() => {
                if (editor.isDestroyed || !editor.view) return;
                const el = editor.view.dom.querySelector<HTMLElement>(
                  `[data-suggestion-id="${next.id}"]`,
                );
                el?.scrollIntoView({ block: "nearest", behavior: "smooth" });
              });
            }
          }}
          onAcceptAll={() => {
            const res = acceptAllAiSuggestions(editor);
            if (res.skippedBlockedIds.length > 0) {
              setNotice(
                res.appliedCount > 0
                  ? `已采纳 ${res.appliedCount} 处建议，跳过 ${res.skippedBlockedIds.length} 处只读锁定项。`
                  : res.reason || "所有待审阅建议均受权限保护。",
              );
            }
          }}
          onRejectAll={() => {
            rejectAllAiSuggestions(editor);
          }}
          onClear={() => {
            clearAiSuggestionReview(editor);
          }}
        />
      )}
      {aiSession && aiEnabled && aiAssistant && (
        <AiAuthoringPanel
          assistant={aiAssistant}
          anchor={aiSession.anchor}
          restriction={restriction}
          initialAction={aiSession.initialAction}
          styleAnchor={aiSession.styleAnchor}
          onLiveStreamChange={(live) => {
            const applyLiveStream = (
              next: { text: string; streaming: boolean } | null,
            ) => {
              setAiLiveStream(
                editor,
                next
                  ? {
                      anchor: aiSession.anchor,
                      text: next.text,
                      streaming: next.streaming,
                    }
                  : null,
              );
              if (next?.streaming && !editor.isDestroyed && editor.view) {
                const caret = editor.view.dom.querySelector<HTMLElement>(
                  '[data-testid="kdoc-ai-live-stream"] .kdoc-ai-stream-caret',
                );
                if (caret) {
                  const rect = caret.getBoundingClientRect();
                  const container = findNearestScrollParent(rootRef.current);
                  const viewBottom = container
                    ? container.getBoundingClientRect().bottom
                    : window.innerHeight;
                  if (rect.bottom > viewBottom - 24) {
                    caret.scrollIntoView({ block: "nearest" });
                  }
                }
              }
            };
            if (!live) {
              aiLiveStreamPendingRef.current = null;
              if (aiLiveStreamRafRef.current) {
                window.cancelAnimationFrame(aiLiveStreamRafRef.current);
                aiLiveStreamRafRef.current = 0;
              }
              applyLiveStream(null);
              return;
            }
            aiLiveStreamPendingRef.current = live;
            if (aiLiveStreamRafRef.current) return;
            aiLiveStreamRafRef.current = window.requestAnimationFrame(() => {
              aiLiveStreamRafRef.current = 0;
              const pending = aiLiveStreamPendingRef.current;
              aiLiveStreamPendingRef.current = null;
              if (!pending || editor.isDestroyed) return;
              applyLiveStream(pending);
            });
          }}
          onApply={(kdocPreview, applyMode: AiApplyMode, meta) => {
            const applied = applyAiPreviewToEditor(
              editor,
              aiSession.anchor,
              kdocPreview,
              applyMode,
            );
            if (applied) {
              if (
                aiSession.anchor.mode === "insert" &&
                meta?.contextMeta?.knowledgeRequested &&
                !meta.contextMeta.knowledgeAvailable
              ) {
                setNotice(
                  "项目知识库检索暂不可用，本次已基于当前文档上下文实时写入正文。",
                );
              }
              onCloseAiSession(true);
            }
          }}
          onReviewSuggestions={(kdocPreview) => {
            const previewContent = Array.isArray(
              (kdocPreview as { content?: unknown }).content,
            )
              ? ((kdocPreview as { content: unknown[] }).content ?? [])
              : [];
            if (previewContent.length === 0) return;
            const currentKdoc = tiptapJsonToKdocDocument(editorJSON(editor), {
              imageSourceMode: imageSourceModeRef.current,
              customBlocks: coreCustomBlocksRef.current,
            });
            const totalBlocks = editor.state.doc.childCount;
            const isWholeDoc =
              aiSession.anchor.mode !== "insert" &&
              aiSession.anchor.blockCount >= totalBlocks;
            let candidateKdoc: Record<string, unknown> = kdocPreview;
            if (!isWholeDoc && Array.isArray(currentKdoc.content)) {
              const anchor = aiSession.anchor;
              let startIdx = Math.max(0, totalBlocks - 1);
              let offset = 0;
              for (let i = 0; i < totalBlocks; i += 1) {
                const childSize = editor.state.doc.child(i).nodeSize;
                if (
                  offset <= anchor.blockPos &&
                  anchor.blockPos < offset + childSize
                ) {
                  startIdx = i;
                  break;
                }
                offset += childSize;
              }
              const nextContent = [...currentKdoc.content];
              if (anchor.mode === "insert") {
                nextContent.splice(
                  Math.min(startIdx + 1, nextContent.length),
                  0,
                  ...(previewContent as typeof currentKdoc.content),
                );
              } else {
                nextContent.splice(
                  startIdx,
                  Math.max(1, anchor.blockCount),
                  ...(previewContent as typeof currentKdoc.content),
                );
              }
              candidateKdoc = {
                ...currentKdoc,
                content: nextContent,
              } as unknown as Record<string, unknown>;
            }
            setAiSuggestionReview(editor, candidateKdoc, {
              sourceLabel: "AI 建议审阅",
            });
            onCloseAiSession(false);
          }}
          onClose={() => onCloseAiSession(false)}
        />
      )}
      {chromeOptions.findReplace !== false && findReplace.open && (
        <FindReplacePanel
          mode={findReplace.mode}
          state={findReplace.snapshot}
          editable={!disabled}
          feedback={findReplace.feedback}
          queryInputRef={findReplace.queryInputRef}
          replaceInputRef={findReplace.replaceInputRef}
          onModeChange={findReplace.setMode}
          onQueryChange={findReplace.setQuery}
          onReplacementChange={findReplace.setReplacement}
          onToggleMatchCase={findReplace.toggleMatchCase}
          onToggleWholeWord={findReplace.toggleWholeWord}
          onToggleRegex={findReplace.toggleRegex}
          onFindPrev={findReplace.findPrev}
          onFindNext={findReplace.findNext}
          onReplaceCurrent={findReplace.replaceCurrent}
          onReplaceAll={findReplace.replaceAll}
          onClose={findReplace.closePanel}
        />
      )}
      {linkPreview && (
        <LinkPreviewPopover
          trigger={linkPreview.trigger}
          documentId={linkPreview.documentId}
          blockId={linkPreview.blockId}
          occurrenceId={linkPreview.occurrenceId}
          host={effectivePreviewHostRef}
          editor={editor}
          editable={!disabled}
          onRequestDocumentLink={onRequestDocumentLink}
          onClose={() => setLinkPreview(null)}
        />
      )}
      {chromeOptions.toc && (
        <DocumentToc editor={editor} stageElement={stageEl} items={tocItems} />
      )}
      {renderAnnotationSidebar?.({
        editor,
        activeThreadId: activeAnnotationThreadId ?? null,
        draftAnchor: draftAnnotationAnchor ?? null,
        scrollToAnnotation: (threadId: string) =>
          scrollToAnnotationInEditor(editor, threadId, {
            pulse: true,
            pulseTimerRef: annotationPulseTimerRef,
          }),
        scrollToDraftAnnotation: () =>
          scrollToDraftAnnotationInEditor(editor, {
            pulse: true,
            pulseTimerRef: annotationPulseTimerRef,
          }),
      })}
      {!disabled && (
        <input
          ref={uploadInputRef}
          type="file"
          accept="image/*"
          multiple
          className="editor-hidden-file-input"
          aria-hidden="true"
          tabIndex={-1}
          onChange={(e) => {
            const files = e.target.files;
            if (files && files.length > 0) {
              const anchor = pendingInsertAnchor.current;
              const placement = pendingInsertPlacement.current;
              pendingInsertAnchor.current = null;
              pendingInsertPlacement.current = false;
              void onRunImageUploads(Array.from(files), anchor, placement);
            }
            e.target.value = "";
          }}
        />
      )}
      {externalImageDialogOpen && (
        <EditorDialog
          title="插入外部图片"
          size="sm"
          flushBody
          onClose={() => {
            setExternalImageError("");
            setExternalImageDialogOpen(false);
          }}
        >
          <form
            className="kdoc-link-dialog-form"
            onSubmit={(e) => {
              e.preventDefault();
              const formData = new FormData(e.currentTarget);
              const rawSrc = String(formData.get("src") ?? "").trim();
              const altText = String(formData.get("altText") ?? "").trim();
              const safeSrc = isSafeRenderImageSrc(rawSrc, {
                allowRelative: true,
                ...imageSrcPolicyRef.current,
              });
              if (!safeSrc) {
                setExternalImageError(
                  "请输入合法的 https://、http://、相对路径或 data:image/* 地址",
                );
                return;
              }
              const anchor = pendingInsertAnchor.current;
              const placement = pendingInsertPlacement.current;
              pendingInsertAnchor.current = null;
              pendingInsertPlacement.current = false;
              onInsertExternalImageAt(
                safeSrc,
                altText || undefined,
                anchor,
                undefined,
                placement,
              );
              setExternalImageError("");
              setExternalImageDialogOpen(false);
            }}
          >
            <DialogBody>
              <div className="kdoc-dialog-field-group">
                <div className="kdoc-dialog-field">
                  <Label htmlFor="kdoc-insert-image-src">图片地址</Label>
                  <Input
                    id="kdoc-insert-image-src"
                    name="src"
                    autoFocus
                    required
                    placeholder="https://example.com/image.png"
                    aria-invalid={Boolean(externalImageError) || undefined}
                    onChange={() => {
                      if (externalImageError) setExternalImageError("");
                    }}
                  />
                </div>
                <div className="kdoc-dialog-field">
                  <Label htmlFor="kdoc-insert-image-alt">
                    替代文本 (Alt，可选)
                  </Label>
                  <Input
                    id="kdoc-insert-image-alt"
                    name="altText"
                    placeholder="描述图片内容"
                  />
                </div>
                {externalImageError && (
                  <p role="alert" className="kdoc-dialog-error">
                    {externalImageError}
                  </p>
                )}
              </div>
            </DialogBody>
            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => {
                  setExternalImageError("");
                  setExternalImageDialogOpen(false);
                }}
              >
                取消
              </Button>
              <Button type="submit">插入图片</Button>
            </DialogFooter>
          </form>
        </EditorDialog>
      )}
      {linkOpen &&
        (() => {
          const currentHref = String(editor.getAttributes("link").href ?? "");
          const linkHeadings = extractDocumentToc(editor.state.doc).filter(
            (item): item is DocumentTocItem & { blockId: string } =>
              Boolean(item.blockId),
          );
          return (
            <EditorDialog
              title="插入链接"
              size="sm"
              flushBody
              onClose={() => {
                setLinkError("");
                setLinkOpen(false);
              }}
            >
              <form
                className="kdoc-link-dialog-form"
                onSubmit={(e) => {
                  e.preventDefault();
                  const href = String(
                    new FormData(e.currentTarget).get("href"),
                  ).trim();
                  if (
                    /^(https?:\/\/[^\s<>"\\]+|mailto:[^\s<>"\\]+|#[A-Za-z0-9][A-Za-z0-9_-]{0,127})$/.test(
                      href,
                    )
                  ) {
                    editor.chain().focus().setMark("link", { href }).run();
                    setLinkError("");
                    setLinkOpen(false);
                  } else {
                    setLinkError("链接仅支持 http、https、mailto 与块锚点");
                  }
                }}
              >
                <DialogBody>
                  <div className="kdoc-dialog-field-group">
                    <div className="kdoc-dialog-field">
                      <Label htmlFor="kdoc-insert-link-href">链接地址</Label>
                      <Input
                        id="kdoc-insert-link-href"
                        name="href"
                        autoFocus
                        required
                        defaultValue={currentHref}
                        placeholder="https://example.com"
                        aria-invalid={Boolean(linkError) || undefined}
                        onChange={() => {
                          if (linkError) setLinkError("");
                        }}
                      />
                      {linkError ? (
                        <p role="alert" className="kdoc-dialog-error">
                          {linkError}
                        </p>
                      ) : (
                        <p className="kdoc-link-dialog-hint">
                          {linkHeadings.length > 0
                            ? "输入外部网页（http/https）、邮件地址（mailto:），或直接点击下方本页章节。"
                            : "输入外部网页（http/https）或邮件地址（mailto:）。"}
                        </p>
                      )}
                    </div>
                    {linkHeadings.length > 0 && (
                      <div className="kdoc-link-headings-section">
                        <div className="kdoc-link-headings-title">
                          本页章节（点击直接链接）
                        </div>
                        <div className="kdoc-link-headings-list">
                          {linkHeadings.map((item) => {
                            const active = currentHref === `#${item.blockId}`;
                            return (
                              <Button
                                key={item.id}
                                type="button"
                                variant={active ? "secondary" : "ghost"}
                                size="sm"
                                className="kdoc-link-heading-item"
                                style={{
                                  paddingInlineStart: 8 + item.depth * 12,
                                }}
                                onClick={() => {
                                  editor
                                    .chain()
                                    .focus()
                                    .setMark("link", {
                                      href: `#${item.blockId}`,
                                    })
                                    .run();
                                  setLinkError("");
                                  setLinkOpen(false);
                                }}
                              >
                                <span className="kdoc-link-heading-text">
                                  {item.text}
                                </span>
                              </Button>
                            );
                          })}
                        </div>
                      </div>
                    )}
                  </div>
                </DialogBody>
                <DialogFooter>
                  {currentHref && (
                    <Button
                      type="button"
                      variant="ghost"
                      onClick={() => {
                        editor.chain().focus().unsetMark("link").run();
                        setLinkError("");
                        setLinkOpen(false);
                      }}
                    >
                      移除链接
                    </Button>
                  )}
                  <Button
                    type="button"
                    variant="outline"
                    onClick={() => {
                      setLinkError("");
                      setLinkOpen(false);
                    }}
                  >
                    取消
                  </Button>
                  <Button type="submit">确认链接</Button>
                </DialogFooter>
              </form>
            </EditorDialog>
          );
        })()}
      {lightbox && chromeOptions.imageLightbox && (
        <ImageLightbox
          target={lightbox}
          imageDisplay={imageDisplay}
          onClose={() => setLightbox(null)}
        />
      )}
      {cropTarget && chromeOptions.imageCrop && (
        <ImageCropModal
          target={cropTarget}
          imageDisplay={imageDisplay}
          onClose={() => setCropTarget(null)}
          onCropComplete={(dataUrl) => onCropComplete(cropTarget, dataUrl)}
        />
      )}
    </>
  );
}
