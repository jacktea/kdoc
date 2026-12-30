// 客户端一等自定义块（Custom Block）核心契约、NodeView 与 KDoc V1 无损转换器。
// 零 React 依赖：可直接在 Vanilla / Web Component / React / Node 单测中复用。
//
// 架构边界：
// - 编辑器运行时允许宿主声明强业务语义的 container / leaf 块（挂载于独立 NodeSpec 元数据）；
// - 跨边界导出 KDoc（PDF / Word / ReqIF / Renderer / Diff）时，经 `toKdoc` 映射回严格合法的
//   KDoc V1 封闭 Schema，绝不向持久层或导出引擎泄漏私有节点类型。

import type { JSONContent } from "@tiptap/core";
import type { Node as ProseMirrorNode, Schema } from "@tiptap/pm/model";
import { Plugin, type EditorState } from "@tiptap/pm/state";
import { getSharedPluginKey } from "./pluginKeyRegistry.ts";
import type { EditorView, NodeView } from "@tiptap/pm/view";
import type { KDocNode } from "@jacktea/kdoc-tiptap";
import type { BlockPermissionBits } from "@jacktea/kdoc-tiptap/permissions";
import type { BlockMenuIconName, InsertItemTone } from "./blockMenu.ts";
import {
  getBlockPermissionVersion,
  resolveBlockPermissionAt,
} from "./blockPermission.ts";

export type CustomBlockPlacement = "root-only" | "body" | "any";
export type CustomBlockKind = "container" | "leaf";

export interface CustomBlockAttrSpec {
  default?: unknown;
  parseHTML?: (element: HTMLElement) => unknown;
}

export interface CustomBlockHandleMeta {
  icon?: BlockMenuIconName;
  tone?: InsertItemTone;
  label?: string;
  draggable?: boolean;
  hideInnerHandles?: boolean;
  keepHandleOnType?: boolean;
}

export interface CustomBlockNodeViewContext {
  blockId: string;
  nodeType: string;
  node: ProseMirrorNode;
  attrs: Record<string, unknown>;
  permission: BlockPermissionBits;
  effectiveReadOnly: boolean;
  dom: HTMLElement;
  view: EditorView;
  getPos: () => number | undefined;
  updateAttrs: (patch: Record<string, unknown>) => boolean;
}

export interface CustomBlockConvertHelpers {
  convertChildToKdoc: (node: JSONContent) => KDocNode | KDocNode[] | null;
  convertChildToTiptap: (node: KDocNode) => JSONContent | JSONContent[] | null;
  newBlockId: () => string;
}

export interface CustomBlockLifecycleEvent {
  type: "inserted" | "updated" | "deleted";
  blockId: string;
  nodeType: string;
  index: number;
  node: JSONContent;
  previousNode?: JSONContent;
  origin: "user" | "paste" | "drop" | "host" | "remote" | "system";
}

export interface KdocCustomBlockDefinition {
  name: string;
  kind: CustomBlockKind;
  placement: CustomBlockPlacement;
  attrs?: Record<string, CustomBlockAttrSpec>;
  isolating?: boolean;
  defining?: boolean;
  expandedInnerHandles?: boolean;
  forbiddenChildTypes?: readonly string[];
  allowedChildTypes?: readonly string[];
  preventSplitAndMerge?: boolean;
  handle?:
    | CustomBlockHandleMeta
    | ((ctx: {
        node: ProseMirrorNode;
        pos: number;
        state: EditorState;
      }) => CustomBlockHandleMeta);
  insertable?: {
    label: string;
    keywords?: string;
    createDefault: (newId: () => string) => JSONContent;
  };
  toKdoc?: (
    node: JSONContent,
    helpers: CustomBlockConvertHelpers,
  ) => KDocNode | KDocNode[] | null;
  fromKdoc?: (
    node: KDocNode,
    helpers: CustomBlockConvertHelpers,
  ) => JSONContent | null | undefined;
  getDomAttributes?: (
    ctx: CustomBlockNodeViewContext,
  ) => Record<string, string> | undefined;
  renderHeader?: (ctx: CustomBlockNodeViewContext) => HTMLElement | null | void;
  updateHeader?: (el: HTMLElement, ctx: CustomBlockNodeViewContext) => void;
  destroyHeader?: (el: HTMLElement, ctx: CustomBlockNodeViewContext) => void;
  renderFooter?: (ctx: CustomBlockNodeViewContext) => HTMLElement | null | void;
  updateFooter?: (el: HTMLElement, ctx: CustomBlockNodeViewContext) => void;
  destroyFooter?: (el: HTMLElement, ctx: CustomBlockNodeViewContext) => void;
  renderLeaf?: (ctx: CustomBlockNodeViewContext) => HTMLElement | null | void;
  updateLeaf?: (el: HTMLElement, ctx: CustomBlockNodeViewContext) => void;
  destroyLeaf?: (el: HTMLElement, ctx: CustomBlockNodeViewContext) => void;
}

export interface CustomBlockNodeSpecMeta {
  kind: CustomBlockKind;
  placement: CustomBlockPlacement;
  expandedInnerHandles: boolean;
  preventSplitAndMerge: boolean;
  forbiddenChildTypes: readonly string[];
  allowedChildTypes?: readonly string[];
  handle?: KdocCustomBlockDefinition["handle"];
  definition: KdocCustomBlockDefinition;
}

const CUSTOM_BLOCK_NAME_RE = /^[a-zA-Z][a-zA-Z0-9_-]*$/;

export const BUILTIN_KDOC_NODE_NAMES: ReadonlySet<string> = new Set([
  "doc",
  "text",
  "hardBreak",
  "mention",
  "inlineMath",
  "section",
  "paragraph",
  "heading",
  "blockquote",
  "codeBlock",
  "horizontalRule",
  "divider",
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
  "steps",
  "step",
  "tabs",
  "tab",
  "details",
  "columns",
  "column",
  "image",
  "attachment",
  "snippetRef",
  "documentRef",
  "documentInclude",
  "apiRef",
  "embed",
  "mathBlock",
  "mermaidBlock",
  "drawingBlock",
]);

/** 校验自定义块定义集合的名称合法性与唯一性。 */
export function validateCustomBlockDefinitions(
  customBlocks: readonly KdocCustomBlockDefinition[] | undefined,
): void {
  if (!customBlocks || customBlocks.length === 0) return;
  const seen = new Set<string>();
  for (const def of customBlocks) {
    if (!def.name || !CUSTOM_BLOCK_NAME_RE.test(def.name)) {
      throw new Error(`Invalid custom block name: "${String(def.name)}"`);
    }
    if (BUILTIN_KDOC_NODE_NAMES.has(def.name)) {
      throw new Error(
        `Custom block name "${def.name}" conflicts with built-in KDoc/Tiptap node`,
      );
    }
    if (seen.has(def.name)) {
      throw new Error(`Duplicate custom block name: "${def.name}"`);
    }
    seen.add(def.name);
  }
}

/** 从 Schema 节点规格读取自定义块元数据（按 Schema 实例隔离）。 */
export function getCustomBlockSpec(
  nodeType: string,
  schema?: Schema | null,
): CustomBlockNodeSpecMeta | undefined {
  if (!schema) return undefined;
  const spec = schema.nodes[nodeType]?.spec as
    { kdocCustomBlock?: CustomBlockNodeSpecMeta } | undefined;
  return spec?.kdocCustomBlock;
}

/** 构造写入 ProseMirror NodeSpec 的自定义块元数据。 */
export function buildCustomBlockNodeSpecMeta(
  def: KdocCustomBlockDefinition,
): CustomBlockNodeSpecMeta {
  const isContainer = def.kind === "container";
  return {
    kind: def.kind,
    placement: def.placement,
    expandedInnerHandles: isContainer && def.expandedInnerHandles !== false,
    preventSplitAndMerge:
      def.preventSplitAndMerge ??
      (def.placement === "root-only" && isContainer),
    forbiddenChildTypes: def.forbiddenChildTypes ?? [],
    allowedChildTypes: def.allowedChildTypes,
    handle: def.handle,
    definition: def,
  };
}

/** 解析自定义块在指定文档位置处的有效手柄配置。 */
export function resolveCustomBlockHandleMeta(
  node: ProseMirrorNode,
  pos: number,
  state: EditorState,
): CustomBlockHandleMeta | undefined {
  const spec = node.type.spec as
    { kdocCustomBlock?: CustomBlockNodeSpecMeta } | undefined;
  const handle = spec?.kdocCustomBlock?.handle;
  if (!handle) return undefined;
  if (typeof handle === "function") {
    return handle({ node, pos, state });
  }
  return handle;
}

/** 判断节点是否具备类似 `section` 的防拆分/防跨边界合并语义。 */
export function isSectionLikeNode(
  node: ProseMirrorNode | null | undefined,
): boolean {
  if (!node) return false;
  if (node.type.name === "section") return true;
  const spec = node.type.spec as
    { kdocCustomBlock?: CustomBlockNodeSpecMeta } | undefined;
  return Boolean(spec?.kdocCustomBlock?.preventSplitAndMerge);
}

/** 判断节点是否为容器型顶层块（`section` 或 `container` 类自定义块）。 */
export function isContainerLikeTopNode(
  node: ProseMirrorNode | null | undefined,
): boolean {
  if (!node) return false;
  if (node.type.name === "section") return true;
  const spec = node.type.spec as
    { kdocCustomBlock?: CustomBlockNodeSpecMeta } | undefined;
  return spec?.kdocCustomBlock?.kind === "container";
}

const customBlockViewRegistry = new WeakMap<
  EditorView,
  Set<CustomBlockNodeView>
>();

function registerCustomBlockView(view: EditorView, nv: CustomBlockNodeView) {
  let set = customBlockViewRegistry.get(view);
  if (!set) {
    set = new Set();
    customBlockViewRegistry.set(view, set);
  }
  set.add(nv);
}

function unregisterCustomBlockView(view: EditorView, nv: CustomBlockNodeView) {
  const set = customBlockViewRegistry.get(view);
  if (!set) return;
  set.delete(nv);
  if (set.size === 0) customBlockViewRegistry.delete(view);
}

/** 宿主业务数据版本变化时，主动刷新当前视图内所有自定义块的属性与插槽。 */
export function syncCustomBlockViews(
  view: EditorView | null | undefined,
): void {
  if (!view || view.isDestroyed) return;
  const views = customBlockViewRegistry.get(view);
  if (!views) return;
  for (const nv of views) {
    nv.syncChrome();
  }
}

export const customBlockChromeSyncKey = getSharedPluginKey(
  "kdocCustomBlockChromeSync",
);

export function createCustomBlockChromeSyncPlugin(): Plugin {
  return new Plugin({
    key: customBlockChromeSyncKey,
    view() {
      return {
        update(view, prevState) {
          if (
            getBlockPermissionVersion(view.state) ===
            getBlockPermissionVersion(prevState)
          ) {
            return;
          }
          syncCustomBlockViews(view);
        },
      };
    },
  });
}

export class CustomBlockNodeView implements NodeView {
  dom: HTMLElement;
  contentDOM?: HTMLElement;

  private node: ProseMirrorNode;
  private view: EditorView;
  private getPos: () => number | undefined;
  private def: KdocCustomBlockDefinition;
  private headerSlot: HTMLElement | null = null;
  private footerSlot: HTMLElement | null = null;
  private leafSlot: HTMLElement | null = null;
  private headerEl: HTMLElement | null = null;
  private footerEl: HTMLElement | null = null;
  private leafEl: HTMLElement | null = null;
  private appliedAttrKeys = new Set<string>();
  private lastVersion = -1;

  constructor(props: {
    node: ProseMirrorNode;
    view: EditorView;
    getPos: () => number | undefined;
    definition: KdocCustomBlockDefinition;
  }) {
    this.node = props.node;
    this.view = props.view;
    this.getPos = props.getPos;
    this.def = props.definition;

    this.dom = document.createElement("div");
    this.dom.className = `kdoc-custom-block kdoc-custom-block--${this.def.kind}`;
    this.dom.setAttribute("data-node", this.def.name);
    this.dom.setAttribute("data-custom-block", this.def.name);
    const blockId =
      typeof props.node.attrs?.id === "string" ? props.node.attrs.id : "";
    if (blockId) {
      this.dom.setAttribute("data-block-id", blockId);
    }

    if (this.def.kind === "container") {
      this.headerSlot = document.createElement("div");
      this.headerSlot.className = "kdoc-custom-block-header";
      this.headerSlot.setAttribute("data-kdoc-chrome-slot", "header");
      this.headerSlot.setAttribute("contenteditable", "false");

      this.contentDOM = document.createElement("div");
      this.contentDOM.className = "kdoc-custom-block-body";

      this.footerSlot = document.createElement("div");
      this.footerSlot.className = "kdoc-custom-block-footer";
      this.footerSlot.setAttribute("data-kdoc-chrome-slot", "footer");
      this.footerSlot.setAttribute("contenteditable", "false");

      this.dom.append(this.headerSlot, this.contentDOM, this.footerSlot);
    } else {
      this.dom.setAttribute("contenteditable", "false");
      this.leafSlot = document.createElement("div");
      this.leafSlot.className = "kdoc-custom-block-leaf";
      this.leafSlot.setAttribute("data-kdoc-chrome-slot", "leaf");
      this.leafSlot.setAttribute("contenteditable", "false");
      this.dom.append(this.leafSlot);
    }

    registerCustomBlockView(this.view, this);
    this.mountChrome();
  }

  private safePos(): number | undefined {
    try {
      const pos = this.getPos();
      return typeof pos === "number" ? pos : undefined;
    } catch {
      return undefined;
    }
  }

  private buildContext(): CustomBlockNodeViewContext | null {
    const pos = this.safePos();
    if (pos === undefined) return null;
    const permission = resolveBlockPermissionAt(this.view.state, pos);
    const attrs = (this.node.attrs ?? {}) as Record<string, unknown>;
    const blockId = typeof attrs.id === "string" ? attrs.id : "";
    return {
      blockId,
      nodeType: this.node.type.name,
      node: this.node,
      attrs,
      permission,
      effectiveReadOnly: !permission.edit,
      dom: this.dom,
      view: this.view,
      getPos: this.getPos,
      updateAttrs: (patch: Record<string, unknown>) => {
        const currentPos = this.safePos();
        if (currentPos === undefined || this.view.isDestroyed) return false;
        const currentNode = this.view.state.doc.nodeAt(currentPos);
        if (!currentNode || currentNode.type !== this.node.type) return false;
        const nextAttrs = {
          ...(currentNode.attrs as Record<string, unknown>),
          ...patch,
        };
        const tr = this.view.state.tr.setNodeMarkup(
          currentPos,
          undefined,
          nextAttrs,
        );
        this.view.dispatch(tr);
        return true;
      },
    };
  }

  private applyDomAttrs(ctx: CustomBlockNodeViewContext) {
    const nextAttrs = this.def.getDomAttributes?.(ctx);
    const nextKeys = new Set<string>(nextAttrs ? Object.keys(nextAttrs) : []);
    for (const prevKey of this.appliedAttrKeys) {
      if (!nextKeys.has(prevKey)) {
        this.dom.removeAttribute(prevKey);
      }
    }
    if (nextAttrs) {
      for (const [k, v] of Object.entries(nextAttrs)) {
        this.dom.setAttribute(k, v);
      }
    }
    this.appliedAttrKeys = nextKeys;
  }

  private mountChrome() {
    this.lastVersion = getBlockPermissionVersion(this.view.state);
    const ctx = this.buildContext();
    if (!ctx) {
      if (this.headerSlot) this.headerSlot.hidden = true;
      if (this.footerSlot) this.footerSlot.hidden = true;
      if (this.leafSlot) this.leafSlot.hidden = true;
      return;
    }
    this.applyDomAttrs(ctx);

    if (this.headerSlot) {
      const rendered = this.def.renderHeader?.(ctx);
      if (rendered instanceof HTMLElement) {
        this.headerEl = rendered;
        this.headerSlot.replaceChildren(rendered);
        this.headerSlot.hidden = false;
      } else {
        if (this.headerEl) {
          this.def.destroyHeader?.(this.headerEl, ctx);
          this.headerEl = null;
        }
        this.headerSlot.replaceChildren();
        this.headerSlot.hidden = true;
      }
    }

    if (this.footerSlot) {
      const rendered = this.def.renderFooter?.(ctx);
      if (rendered instanceof HTMLElement) {
        this.footerEl = rendered;
        this.footerSlot.replaceChildren(rendered);
        this.footerSlot.hidden = false;
      } else {
        if (this.footerEl) {
          this.def.destroyFooter?.(this.footerEl, ctx);
          this.footerEl = null;
        }
        this.footerSlot.replaceChildren();
        this.footerSlot.hidden = true;
      }
    }

    if (this.leafSlot) {
      const rendered = this.def.renderLeaf?.(ctx);
      if (rendered instanceof HTMLElement) {
        this.leafEl = rendered;
        this.leafSlot.replaceChildren(rendered);
        this.leafSlot.hidden = false;
      } else {
        if (this.leafEl) {
          this.def.destroyLeaf?.(this.leafEl, ctx);
          this.leafEl = null;
        }
        this.leafSlot.replaceChildren();
        this.leafSlot.hidden = true;
      }
    }
  }

  syncChrome() {
    this.lastVersion = getBlockPermissionVersion(this.view.state);
    const ctx = this.buildContext();
    if (!ctx) return;
    this.applyDomAttrs(ctx);
    if (this.headerEl) {
      this.def.updateHeader?.(this.headerEl, ctx);
    }
    if (this.footerEl) {
      this.def.updateFooter?.(this.footerEl, ctx);
    }
    if (this.leafEl) {
      this.def.updateLeaf?.(this.leafEl, ctx);
    }
  }

  update(node: ProseMirrorNode): boolean {
    if (node.type !== this.node.type) return false;
    const prevId =
      typeof this.node.attrs?.id === "string" ? this.node.attrs.id : "";
    const attrsChanged = node.attrs !== this.node.attrs;
    this.node = node;
    const nextId = typeof node.attrs?.id === "string" ? node.attrs.id : "";
    if (nextId !== prevId) {
      if (nextId) this.dom.setAttribute("data-block-id", nextId);
      else this.dom.removeAttribute("data-block-id");
    }
    if (
      nextId !== prevId ||
      attrsChanged ||
      getBlockPermissionVersion(this.view.state) !== this.lastVersion
    ) {
      this.syncChrome();
    }
    return true;
  }

  stopEvent(event: Event): boolean {
    if (
      event.type === "dragenter" ||
      event.type === "dragover" ||
      event.type === "dragleave" ||
      event.type === "drop" ||
      event.type === "dragend"
    ) {
      return false;
    }
    const target = event.target as globalThis.Node | null;
    if (!target) return false;
    return Boolean(
      this.headerSlot?.contains(target) ||
      this.footerSlot?.contains(target) ||
      this.leafSlot?.contains(target),
    );
  }

  ignoreMutation(mutation: { type: string; target: globalThis.Node }): boolean {
    if (mutation.type === "attributes" && mutation.target === this.dom) {
      return true;
    }
    return Boolean(
      this.headerSlot?.contains(mutation.target) ||
      this.footerSlot?.contains(mutation.target) ||
      this.leafSlot?.contains(mutation.target),
    );
  }

  destroy() {
    unregisterCustomBlockView(this.view, this);
    const ctx = this.buildContext();
    if (this.headerEl) {
      if (ctx) this.def.destroyHeader?.(this.headerEl, ctx);
      this.headerEl = null;
    }
    if (this.footerEl) {
      if (ctx) this.def.destroyFooter?.(this.footerEl, ctx);
      this.footerEl = null;
    }
    if (this.leafEl) {
      if (ctx) this.def.destroyLeaf?.(this.leafEl, ctx);
      this.leafEl = null;
    }
  }
}

function kdocNodeToTiptapNode(node: KDocNode): JSONContent {
  const { id, attrs, content, ...rest } = node;
  const out: JSONContent = {
    ...(rest as Record<string, unknown>),
    type: node.type === "divider" ? "horizontalRule" : node.type,
  };
  if (id !== undefined || attrs !== undefined) {
    out.attrs = {
      ...((attrs ?? {}) as Record<string, unknown>),
      ...(id !== undefined ? { id } : {}),
    };
  }
  if (Array.isArray(content)) {
    out.content = content.map(kdocNodeToTiptapNode);
  }
  return out;
}

function tiptapNodeToLooseKdocNode(node: JSONContent): KDocNode {
  const type = (
    node.type === "horizontalRule" ? "divider" : (node.type ?? "paragraph")
  ) as KDocNode["type"];
  const out: KDocNode = { type };
  if (node.attrs && typeof node.attrs === "object") {
    const attrsCopy = { ...(node.attrs as Record<string, unknown>) };
    if (typeof attrsCopy.id === "string" && attrsCopy.id) {
      out.id = attrsCopy.id;
    }
    delete attrsCopy.id;
    const cleaned = Object.fromEntries(
      Object.entries(attrsCopy).filter(
        ([, val]) => val !== null && val !== undefined,
      ),
    );
    if (Object.keys(cleaned).length > 0) {
      out.attrs = cleaned as KDocNode["attrs"];
    }
  }
  if (Array.isArray(node.content)) {
    out.content = node.content.map(tiptapNodeToLooseKdocNode);
  }
  if (typeof node.text === "string") {
    out.text = node.text;
  }
  if (Array.isArray(node.marks) && node.marks.length > 0) {
    out.marks = node.marks as KDocNode["marks"];
  }
  return out;
}

function toArray<T>(val: T | T[] | null | undefined): T[] {
  if (val === null || val === undefined) return [];
  return Array.isArray(val) ? val : [val];
}

/**
 * 将 Tiptap JSON 文档中的所有客户端自定义块确定性地映射为标准 KDoc V1 等效 Tiptap 节点，
 * 保障后续 `tiptapToKdoc` / `validateKdocDocument` / PDF / Word / ReqIF 导出 100% 合法封闭。
 */
export function convertTiptapCustomBlocksToKdocJson(
  tiptapDoc: JSONContent,
  customBlocks: readonly KdocCustomBlockDefinition[] | undefined,
  allocateId: () => string,
): JSONContent {
  if (!customBlocks || customBlocks.length === 0) return tiptapDoc;
  const byName = new Map(customBlocks.map((def) => [def.name, def]));

  const convertChildToKdoc = (
    child: JSONContent,
  ): KDocNode | KDocNode[] | null => {
    const mapped = mapNode(child, false);
    if (mapped.length === 0) return null;
    if (mapped.length === 1) return tiptapNodeToLooseKdocNode(mapped[0]);
    return mapped.map(tiptapNodeToLooseKdocNode);
  };

  const convertChildToTiptap = (
    child: KDocNode,
  ): JSONContent | JSONContent[] | null => {
    return kdocNodeToTiptapNode(child);
  };

  const helpers: CustomBlockConvertHelpers = {
    convertChildToKdoc,
    convertChildToTiptap,
    newBlockId: allocateId,
  };

  const mapNode = (node: JSONContent, isTopLevel: boolean): JSONContent[] => {
    const typeName = node.type ?? "";
    const def = byName.get(typeName);
    if (def) {
      if (def.toKdoc) {
        const result = def.toKdoc(node, helpers);
        return toArray(result).map(kdocNodeToTiptapNode);
      }
      const id =
        typeof node.attrs?.id === "string" && node.attrs.id
          ? node.attrs.id
          : allocateId();
      if (def.kind === "container") {
        const children = Array.isArray(node.content)
          ? node.content.flatMap((c) => mapNode(c, false))
          : [];
        if (isTopLevel) {
          return [
            {
              type: "section",
              attrs: { id },
              content:
                children.length > 0
                  ? children
                  : [{ type: "paragraph", attrs: { id: allocateId() } }],
            },
          ];
        }
        return children;
      }
      return [
        {
          type: "paragraph",
          attrs: { id },
          content: [{ type: "text", text: `[${def.name}]` }],
        },
      ];
    }

    if (!Array.isArray(node.content)) return [node];
    return [
      {
        ...node,
        content: node.content.flatMap((c) => mapNode(c, false)),
      },
    ];
  };

  const topChildren = Array.isArray(tiptapDoc.content)
    ? tiptapDoc.content.flatMap((c) => mapNode(c, true))
    : [];
  return {
    ...tiptapDoc,
    content: topChildren,
  };
}

/**
 * 将标准 KDoc V1 节点列表按自定义块注册顺序经 `fromKdoc` 还原为 Tiptap JSON 节点。
 */
export function convertKdocNodesWithCustomBlocks(
  nodes: readonly KDocNode[],
  customBlocks: readonly KdocCustomBlockDefinition[] | undefined,
  allocateId: () => string,
): JSONContent[] {
  const byName = new Map((customBlocks ?? []).map((def) => [def.name, def]));

  const convertChildToTiptap = (node: KDocNode): JSONContent => {
    for (const def of customBlocks ?? []) {
      if (def.fromKdoc) {
        const claimed = def.fromKdoc(node, helpers);
        if (claimed) return claimed;
      }
    }
    const { id, attrs, content, ...rest } = node;
    const out: JSONContent = {
      ...(rest as Record<string, unknown>),
      type: node.type === "divider" ? "horizontalRule" : node.type,
    };
    if (id !== undefined || attrs !== undefined) {
      out.attrs = {
        ...((attrs ?? {}) as Record<string, unknown>),
        ...(id !== undefined ? { id } : {}),
      };
    }
    if (Array.isArray(content)) {
      out.content = content.map(convertChildToTiptap);
    }
    return out;
  };

  const convertChildToKdoc = (
    child: JSONContent,
  ): KDocNode | KDocNode[] | null => {
    const def = byName.get(child.type ?? "");
    if (def?.toKdoc) return def.toKdoc(child, helpers);
    return tiptapNodeToLooseKdocNode(child);
  };

  const helpers: CustomBlockConvertHelpers = {
    convertChildToKdoc,
    convertChildToTiptap,
    newBlockId: allocateId,
  };

  return nodes.map(convertChildToTiptap);
}
