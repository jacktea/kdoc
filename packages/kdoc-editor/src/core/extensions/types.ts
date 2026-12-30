import type { AnyExtension, Editor } from "@tiptap/core";
import type { Node as ProseMirrorNode } from "@tiptap/pm/model";
import type { Plugin, Transaction } from "@tiptap/pm/state";
import type { EditorView } from "@tiptap/pm/view";
import type {
  BlockPermissionConfig,
  KdocStructureConstraint,
} from "@jacktea/kdoc-tiptap/permissions";
import type {
  KdocImageSourceMode,
  KdocImageSrcPolicy,
  KdocResourceAdapter,
  KdocUiLabels,
} from "@jacktea/kdoc-renderer";
import type {
  AnnotationClickHit,
  AnnotationSelectContext,
} from "../annotationHighlight.ts";
import type { AttachmentDisplayRef } from "../attachmentDisplay.ts";
import type { AttachmentActions } from "../attachmentNodeView.ts";
import type {
  BlockChromeAdapter,
  BlockCreatedEvent,
  BlockPermissionBypassSource,
  BlockPermissionDeniedEvent,
  SectionLifecycleEvent,
} from "../blockPermission.ts";
import type {
  CustomBlockLifecycleEvent,
  KdocCustomBlockDefinition,
} from "../customBlock.ts";
import type { TopBlockDragDropEvent } from "../dragReorder.ts";
import type { ImageDisplayRef } from "../imageDisplay.ts";
import type { PastedExternalImage } from "../imageImport.ts";
import type { KdocPreviewHostRef } from "../kdocPreview.ts";
import type { KdocHostShortcutHandler } from "../shortcuts.ts";

/**
 * 外部历史控制器契约（如 M3.4 Yjs UndoManager）。
 * 当 `historyStrategy` 为 `{ mode: "external", controller }` 时，编辑器快捷键与
 * 命令句柄（Handle）将把撤销/重做委托给此控制器。
 */
export interface KdocHistoryController {
  undo(): boolean | void;
  redo(): boolean | void;
  canUndo?(): boolean;
  canRedo?(): boolean;
  clearHistory?(): boolean;
}

/** 历史栈策略：内置 PM history、完全禁用，或委托给外部控制器。 */
export type KdocHistoryStrategy =
  | "builtin"
  | "disabled"
  | {
      mode: "external";
      controller: KdocHistoryController;
      /** 是否将 Mod-z / Mod-Shift-z / Mod-y 绑定到 controller；默认 true。 */
      bindShortcuts?: boolean;
    };

/**
 * 外部 ProseMirror Plugin 挂载槽位：
 * - `before-guards`：权限总闸之前（低层只读元信息或遥测监听）
 * - `after-guards`：权限总闸与内置 history 之后（裸 `Plugin` 默认槽位，适合 ySyncPlugin / yUndoPlugin）
 * - `before-id-repair`：内置表格/装饰插件之后、内置 blockId 自愈之前（适合 CRDT 确定性 ID 修复）
 * - `after-all`：所有内置插件之后（适合协同光标 / Awareness 装饰）
 */
export type KdocPluginSlot =
  "before-guards" | "after-guards" | "before-id-repair" | "after-all";

export interface KdocExternalPluginEntry {
  slot?: KdocPluginSlot;
  plugin: Plugin;
}

/** 受控外部扩展与插件注入配置（封闭 Schema：禁止注入自定义 Node/Mark）。 */
export interface KdocExternalExtensionConfig {
  /** 仅允许行为型 Tiptap `Extension`；`Node` 与 `Mark` 会被显式拒绝。 */
  extensions?: readonly AnyExtension[];
  /** 待挂载的外部 ProseMirror 插件（裸 Plugin 默认进入 `after-guards` 槽位）。 */
  plugins?: readonly (Plugin | KdocExternalPluginEntry)[];
  /** 撤销/重做历史策略；缺省为 `"builtin"`。 */
  historyStrategy?: KdocHistoryStrategy;
  /** 关闭内置随机 blockId 自愈（保留粘贴/拖放/点击等 DOM 事件处理器）。 */
  disableBuiltinBlockIdRepair?: boolean;
  /** 事务旁路来源分类器（例如协同插件对远端事务返回 `"remote"`）。 */
  classifyTransactionBypass?: (
    tr: Transaction,
  ) => BlockPermissionBypassSource | null | undefined;
}

export interface PartitionedExternalPlugins {
  beforeGuards: Plugin[];
  afterGuards: Plugin[];
  beforeIdRepair: Plugin[];
  afterAll: Plugin[];
}

/** 校验外部扩展仅包含行为型 `Extension`，维护 KDoc V1 封闭 Schema。 */
export function validateExternalExtensions(
  extensions?: readonly AnyExtension[],
): void {
  if (!extensions || extensions.length === 0) return;
  for (const ext of extensions) {
    const extType = (ext as { type?: string } | null | undefined)?.type;
    const extName = (ext as { name?: string } | null | undefined)?.name ?? "";
    if (extType === "node" || extType === "mark") {
      throw new Error(
        `KDoc closed schema rejects external ${extType} extension "${extName}". Register business blocks via customBlocks instead.`,
      );
    }
  }
}

/** 将外部插件列表按槽位分区，裸 `Plugin` 默认进入 `after-guards`。 */
export function partitionExternalPlugins(
  plugins?: readonly (Plugin | KdocExternalPluginEntry)[],
): PartitionedExternalPlugins {
  const result: PartitionedExternalPlugins = {
    beforeGuards: [],
    afterGuards: [],
    beforeIdRepair: [],
    afterAll: [],
  };
  if (!plugins || plugins.length === 0) return result;
  for (const entry of plugins) {
    if ("plugin" in entry) {
      const slot = entry.slot ?? "after-guards";
      if (slot === "before-guards") result.beforeGuards.push(entry.plugin);
      else if (slot === "before-id-repair")
        result.beforeIdRepair.push(entry.plugin);
      else if (slot === "after-all") result.afterAll.push(entry.plugin);
      else result.afterGuards.push(entry.plugin);
    } else {
      result.afterGuards.push(entry);
    }
  }
  return result;
}

/** 组合多个受控外部扩展配置：列表按序拼接，historyStrategy 后者覆盖，idRepair 任一 true 即 true，分类器按序短路。 */
export function composeExternalExtensions(
  ...configs: readonly (KdocExternalExtensionConfig | undefined)[]
): KdocExternalExtensionConfig {
  const extensions: AnyExtension[] = [];
  const plugins: (Plugin | KdocExternalPluginEntry)[] = [];
  const classifiers: Array<
    (tr: Transaction) => BlockPermissionBypassSource | null | undefined
  > = [];
  let historyStrategy: KdocHistoryStrategy | undefined;
  let disableBuiltinBlockIdRepair: boolean | undefined;

  for (const cfg of configs) {
    if (!cfg) continue;
    if (cfg.extensions?.length) extensions.push(...cfg.extensions);
    if (cfg.plugins?.length) plugins.push(...cfg.plugins);
    if (cfg.historyStrategy !== undefined) {
      historyStrategy = cfg.historyStrategy;
    }
    if (cfg.disableBuiltinBlockIdRepair === true) {
      disableBuiltinBlockIdRepair = true;
    } else if (
      cfg.disableBuiltinBlockIdRepair === false &&
      disableBuiltinBlockIdRepair === undefined
    ) {
      disableBuiltinBlockIdRepair = false;
    }
    if (cfg.classifyTransactionBypass) {
      classifiers.push(cfg.classifyTransactionBypass);
    }
  }

  const out: KdocExternalExtensionConfig = {};
  if (extensions.length > 0) out.extensions = extensions;
  if (plugins.length > 0) out.plugins = plugins;
  if (historyStrategy !== undefined) out.historyStrategy = historyStrategy;
  if (disableBuiltinBlockIdRepair !== undefined) {
    out.disableBuiltinBlockIdRepair = disableBuiltinBlockIdRepair;
  }
  if (classifiers.length === 1) {
    out.classifyTransactionBypass = classifiers[0];
  } else if (classifiers.length > 1) {
    out.classifyTransactionBypass = (tr) => {
      for (const classify of classifiers) {
        const result = classify(tr);
        if (result !== null && result !== undefined) return result;
      }
      return undefined;
    };
  }
  return out;
}

/**
 * 编辑器宿主钩子（P2-T025）：粘贴/拖入的图片文件经此交回宿主直传流程。
 * 经稳定 ref 转发，未接线（单测/离线）时一律拦截。
 */
export interface EditorHostHooks {
  documentLinkProject?: string;
  onImageFiles?: (files: File[]) => void;
  onExternalImages?: (items: PastedExternalImage[]) => void;
  /** 编辑或操作文档末尾非空块时自动在末尾生成下一个空段落块。 */
  ensureTrailingBlock?: boolean;
  /** 代码块/画板等块级工具条「添加批注」回调。 */
  onRequestBlockAnnotation?: (blockId: string) => void;
  /** 块级浮层工具条「复制块链接」回调。 */
  onCopyBlockLink?: (blockId: string) => void;
  /** 点击只读画板或「放大查看」时打开 Lightbox 预览。 */
  onPreviewDrawing?: (target: {
    blockId: string;
    drawingId: string;
    version: number;
    title?: string;
    src?: string;
  }) => void;
  /** 点击正文批注高亮区间/整块时回调（支持多条重叠候选）。 */
  onSelectAnnotationThreads?: (
    hits: readonly AnnotationClickHit[],
    context: AnnotationSelectContext,
  ) => void;
}

/**
 * 受限块集合：同一扩展工厂按白名单裁剪块节点与插件，避免复制平行编辑器。
 * 未指定的成员保持全量（文档/片段编辑器不受影响）。
 */
export interface EditorBlockRestriction {
  /** 允许的容器块名（缺省 = 全部）；listItem 等内部节点也在此白名单内。 */
  containers?: readonly string[];
  /** 允许的叶子引用块名（缺省 = 全部）。 */
  leaves?: readonly string[];
  allowHorizontalRule?: boolean;
  allowMention?: boolean;
  /** false 时排除表格编辑与列宽插件（无表格节点时必须为 false）。 */
  allowTables?: boolean;
  /** 领域无关的父节点 -> 允许直接子节点类型白名单（如 { doc: ["section"] }）。 */
  allowedChildTypesByParent?: Readonly<Record<string, readonly string[]>>;
}

export interface EditorPermissionOptions {
  blockPermissions?: BlockPermissionConfig;
  structureConstraint?: KdocStructureConstraint;
  onPermissionDenied?: (event: BlockPermissionDeniedEvent) => void;
  onBlockCreated?: (events: BlockCreatedEvent[]) => void;
  onSectionInserted?: (event: SectionLifecycleEvent) => void;
  onSectionUpdated?: (event: SectionLifecycleEvent) => void;
  onSectionDeleted?: (event: SectionLifecycleEvent) => void;
  onTopBlockInserted?: (event: CustomBlockLifecycleEvent) => void;
  onTopBlockUpdated?: (event: CustomBlockLifecycleEvent) => void;
  onTopBlockDeleted?: (event: CustomBlockLifecycleEvent) => void;
  onTopBlockDrop?: (event: TopBlockDragDropEvent) => boolean | void;
  blockChrome?: BlockChromeAdapter;
  includeEmbeddedHeadingsRef?: { current: boolean };
  externalExtensions?: KdocExternalExtensionConfig;
}

/** 编辑器扩展工厂参数：显示期解析上下文与宿主钩子均为可选。 */
export interface EditorExtensionOptions extends KdocImageSrcPolicy {
  imageDisplay?: ImageDisplayRef;
  attachmentDisplay?: AttachmentDisplayRef;
  attachmentActions?: { current: AttachmentActions | null };
  hostHooks?: EditorHostHooks;
  /** P2-T034：snippetRef/documentRef 的显示期解析上下文。 */
  previewHost?: KdocPreviewHostRef;
  /** P5-T003：受限块集合（缺省 = 全量文档/片段编辑器）。 */
  restriction?: EditorBlockRestriction;
  /** 文档语言标识（缺省沿用中文兜底；传入非中文时按对应国际化标签渲染块壳文案）。 */
  locale?: string;
  /** 共享 UI 标签容器（供宿主切换 locale 时就地刷新，无需重建编辑器）。 */
  uiLabelsRef?: { current: KdocUiLabels };
  /** 双轨图片模式：默认 "asset-only"；外部嵌入可选 "external-allowed"。 */
  imageSourceMode?: KdocImageSourceMode;
  /** 统一外部资源适配器（P2-T132）；缺省保持原有 assetService / previewHost 口径。 */
  resourceAdapter?: KdocResourceAdapter | null;
  /** 动态图片协议白名单引用（供宿主切换白名单时就地生效，无需重建编辑器）。 */
  imageSrcPolicyRef?: { current: KdocImageSrcPolicy };
  /** 交由宿主处理的快捷键列表（如 ["Mod-k", "Mod-p", "Mod-s"]）。 */
  ignoredShortcuts?: readonly string[];
  /** 动态 ignoredShortcuts 引用。 */
  ignoredShortcutsRef?: { current: readonly string[] | undefined };
  /** 命中 ignoredShortcuts 时的宿主回调。 */
  onHostShortcut?: KdocHostShortcutHandler;
  /** 动态 onHostShortcut 引用。 */
  onHostShortcutRef?: { current: KdocHostShortcutHandler | undefined };
  /** Block 级运行时权限配置（缺省全可写）。 */
  blockPermissions?: BlockPermissionConfig;
  /** 领域无关的通用结构约束回调。 */
  structureConstraint?: KdocStructureConstraint;
  /** 块头/块尾 DOM 定制插槽适配器。 */
  blockChrome?: BlockChromeAdapter;
  /** 事务被权限总闸拦截时回调（内部轻量节流）。 */
  onPermissionDenied?: (event: BlockPermissionDeniedEvent) => void;
  /** 事务放行后产生新 blockId 时回调。 */
  onBlockCreated?: (events: BlockCreatedEvent[]) => void;
  /** 顶层 section 插入/更新/删除生命周期回调。 */
  onSectionInserted?: (event: SectionLifecycleEvent) => void;
  onSectionUpdated?: (event: SectionLifecycleEvent) => void;
  onSectionDeleted?: (event: SectionLifecycleEvent) => void;
  /** 全部顶层块（含 heading / section / customBlocks）插入/更新/删除生命周期回调。 */
  onTopBlockInserted?: (event: CustomBlockLifecycleEvent) => void;
  onTopBlockUpdated?: (event: CustomBlockLifecycleEvent) => void;
  onTopBlockDeleted?: (event: CustomBlockLifecycleEvent) => void;
  /** 顶层块拖拽落点拦截回调（返回 true 表示由宿主接管大纲持久化重排）。 */
  onTopBlockDrop?: (event: TopBlockDragDropEvent) => boolean | void;
  /** 顶层块按键拦截钩子（如顶层 heading 回车自定义跳转）。 */
  onTopBlockKeyDown?: (ctx: {
    editor: Editor;
    view: EditorView;
    node: ProseMirrorNode;
    pos: number;
    blockId: string | null;
    key: string;
  }) => boolean;
  /** 客户端注册的一等自定义块定义（零污染 KDoc V1 Schema）。 */
  customBlocks?: readonly KdocCustomBlockDefinition[];
  /** 是否将已解析 documentInclude 内标题汇入 TOC 与连续编号（默认 true）。 */
  includeEmbeddedHeadings?: boolean;
  /** 动态 includeEmbeddedHeadings 引用。 */
  includeEmbeddedHeadingsRef?: { current: boolean };
  /** 受控外部行为扩展与插件注入配置（M3.3 / M3.4 协同 seam）。 */
  externalExtensions?: KdocExternalExtensionConfig;
}

export interface ContainerNodeSpec {
  content: string;
  tag: string;
  attrs?: string[];
  defaults?: Record<string, unknown>;
}

export interface ContainerNodeRenderContext {
  effectiveLabelsRef: { current: KdocUiLabels };
  hostHooks?: EditorHostHooks;
  restriction?: EditorBlockRestriction;
}
