import {
  KDOC_ZH_LABELS,
  kdocUiLabels,
  resolveImageSrcPolicy,
  type KdocImageSourceMode,
  type KdocImageSrcPolicy,
  type KdocUiLabels,
} from "@jacktea/kdoc-renderer";
import { validateCustomBlockDefinitions } from "../customBlock.ts";
import { createImageDisplayRef } from "../imageDisplay.ts";
import { createMarkdownInputExtension } from "../markdownInput.ts";
import { newBlockId } from "./helpers.ts";
import { createMarkExtensions } from "./marks.ts";
import { createBasicNodes } from "./nodes-basic.ts";
import {
  createContainerNodes,
  createCustomBlockNodes,
} from "./nodes-containers.ts";
import {
  createInlineRefNodes,
  createMediaAndRefNodes,
} from "./nodes-media-refs.ts";
import { createTableExtensions } from "./nodes-table.ts";
import {
  createCopyButtonExtension,
  createDraftHistoryAndIdsExtension,
} from "./plugins.ts";
import {
  validateExternalExtensions,
  type EditorBlockRestriction,
  type EditorExtensionOptions,
} from "./types.ts";

export const createEditorExtensions = (
  options: EditorExtensionOptions = {},
) => {
  const {
    imageDisplay,
    attachmentDisplay,
    attachmentActions,
    hostHooks,
    previewHost,
    restriction,
    locale,
    uiLabelsRef,
    imageSourceMode,
    resourceAdapter,
    allowLoopbackHttp,
    allowedImageSchemes,
    imageSrcPolicyRef,
    ignoredShortcuts,
    ignoredShortcutsRef,
    blockPermissions,
    structureConstraint,
    blockChrome,
    onPermissionDenied,
    onBlockCreated,
    onSectionInserted,
    onSectionUpdated,
    onSectionDeleted,
    onTopBlockInserted,
    onTopBlockUpdated,
    onTopBlockDeleted,
    onTopBlockDrop,
    onTopBlockKeyDown,
    customBlocks = [],
    includeEmbeddedHeadings,
    includeEmbeddedHeadingsRef,
    externalExtensions,
  } = options;

  validateCustomBlockDefinitions(customBlocks);
  validateExternalExtensions(externalExtensions?.extensions);

  const rootCustomNames = customBlocks
    .filter((def) => def.placement === "root-only")
    .map((def) => def.name);
  const docContentExpr =
    rootCustomNames.length > 0
      ? `(section | ${rootCustomNames.join(" | ")} | block)+`
      : "(section | block)+";
  const effectiveIncludeHeadingsRef: { current: boolean } =
    includeEmbeddedHeadingsRef ?? {
      current: includeEmbeddedHeadings !== false,
    };
  const effectiveImageSourceMode: KdocImageSourceMode =
    imageSourceMode ?? resourceAdapter?.imageSourceMode ?? "asset-only";
  const staticImageSrcPolicy = resolveImageSrcPolicy(
    { allowLoopbackHttp, allowedImageSchemes },
    resourceAdapter,
  );
  const currentImageSrcPolicy = (): KdocImageSrcPolicy =>
    resolveImageSrcPolicy(imageSrcPolicyRef?.current, staticImageSrcPolicy);
  const currentIgnoredShortcuts = (): readonly string[] | undefined =>
    ignoredShortcutsRef ? ignoredShortcutsRef.current : ignoredShortcuts;
  const effectiveImageDisplay =
    imageDisplay ??
    (resourceAdapter
      ? createImageDisplayRef(null, {
          resourceAdapter,
          imageSourceMode: effectiveImageSourceMode,
          ...staticImageSrcPolicy,
        })
      : undefined);
  const effectiveLabelsRef: { current: KdocUiLabels } = uiLabelsRef ?? {
    current: locale ? kdocUiLabels(locale) : KDOC_ZH_LABELS,
  };

  const containerCtx = {
    effectiveLabelsRef,
    hostHooks,
    restriction,
  };

  return [
    ...createBasicNodes({
      ...containerCtx,
      docContentExpr,
      blockChrome,
    }),
    ...createCustomBlockNodes(customBlocks),
    ...createInlineRefNodes(restriction),
    ...createContainerNodes(containerCtx),
    ...createTableExtensions(containerCtx),
    ...createMediaAndRefNodes({
      restriction,
      hostHooks,
      previewHost,
      effectiveImageDisplay,
      attachmentDisplay,
      attachmentActions,
      resourceAdapter,
      effectiveImageSourceMode,
      currentImageSrcPolicy,
      effectiveIncludeHeadingsRef,
      effectiveLabelsRef,
    }),
    ...createMarkExtensions(),
    createCopyButtonExtension(),
    createDraftHistoryAndIdsExtension({
      hostHooks,
      restriction,
      permissionOptions: {
        blockPermissions,
        structureConstraint,
        blockChrome,
        onPermissionDenied,
        onBlockCreated,
        onSectionInserted,
        onSectionUpdated,
        onSectionDeleted,
        onTopBlockInserted,
        onTopBlockUpdated,
        onTopBlockDeleted,
        onTopBlockDrop,
        includeEmbeddedHeadingsRef: effectiveIncludeHeadingsRef,
        externalExtensions,
      },
      structureConstraint,
      currentIgnoredShortcuts,
      onTopBlockKeyDown,
      externalExtensions,
    }),
    createMarkdownInputExtension(newBlockId, restriction),
    ...(externalExtensions?.extensions ?? []),
  ];
};

/** 无显示期上下文的扩展集（叶子保持文本卡；测试/离线路径使用）。 */
export const editorExtensions = createEditorExtensions();

/** FAQ 受限块集合：同一扩展工厂按白名单裁剪块节点与插件。 */
export const FAQ_ANSWER_RESTRICTION: EditorBlockRestriction = {
  containers: [
    "paragraph",
    "heading",
    "blockquote",
    "bulletList",
    "orderedList",
    "listItem",
    "taskList",
    "taskItem",
    "table",
    "tableRow",
    "tableCell",
    "tableHeader",
    "callout",
    "codeBlock",
    "steps",
    "step",
    "tabs",
    "tab",
  ],
  leaves: [
    "image",
    "documentRef",
    "attachment",
    "mathBlock",
    "mermaidBlock",
    "drawingBlock",
  ],
  allowHorizontalRule: true,
  allowMention: false,
  allowTables: true,
};

/** FAQ 编辑器扩展集：同一工厂 + 受限块集合。 */
export const createFaqEditorExtensions = (
  options: Omit<EditorExtensionOptions, "restriction"> = {},
) =>
  createEditorExtensions({ ...options, restriction: FAQ_ANSWER_RESTRICTION });

export {
  applyTextStyle,
  fontSizeOptions,
  leaves,
  newBlockId,
  type TextStylePatch,
} from "./helpers.ts";
export { tableScrollTabIndexKey } from "./nodes-table.ts";
export { editorStatePlugins } from "./plugins.ts";
export {
  blockContent,
  contentForEditor,
  createColumnsContent,
  createTableContent,
  editorJSON,
  insertKinds,
  selectBlock,
  toKdocInput,
} from "./serialization.ts";
export {
  composeExternalExtensions,
  partitionExternalPlugins,
  validateExternalExtensions,
  type EditorBlockRestriction,
  type EditorExtensionOptions,
  type EditorHostHooks,
  type EditorPermissionOptions,
  type KdocExternalExtensionConfig,
  type KdocExternalPluginEntry,
  type KdocHistoryController,
  type KdocHistoryStrategy,
  type KdocPluginSlot,
  type PartitionedExternalPlugins,
} from "./types.ts";
