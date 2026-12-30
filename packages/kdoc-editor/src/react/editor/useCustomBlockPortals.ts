import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import type {
  BlockChromeAdapter,
  BlockChromeContext,
  CustomBlockNodeViewContext,
  KdocCustomBlockDefinition,
} from "../../core/index.ts";
import type {
  ChromePortalEntry,
  KdocReactCustomBlockDefinition,
} from "./types.ts";

export interface UseCustomBlockPortalsOptions {
  blockChrome?: BlockChromeAdapter;
  renderBlockHeader?: (ctx: BlockChromeContext) => ReactNode;
  renderBlockFooter?: (ctx: BlockChromeContext) => ReactNode;
  customBlocks?: readonly KdocReactCustomBlockDefinition[];
}

export function useCustomBlockPortals({
  blockChrome,
  renderBlockHeader,
  renderBlockFooter,
  customBlocks,
}: UseCustomBlockPortalsOptions) {
  const blockChromeRef = useRef(blockChrome);
  blockChromeRef.current = blockChrome;
  const renderBlockHeaderRef = useRef(renderBlockHeader);
  renderBlockHeaderRef.current = renderBlockHeader;
  const renderBlockFooterRef = useRef(renderBlockFooter);
  renderBlockFooterRef.current = renderBlockFooter;

  const isRenderingRef = useRef(true);
  isRenderingRef.current = true;
  const mountedRef = useRef(false);
  const portalSeqRef = useRef(0);
  const portalFlushScheduledRef = useRef(false);
  const portalEntriesMapRef = useRef(new Map<string, ChromePortalEntry>());
  const portalElToKeyRef = useRef(new WeakMap<HTMLElement, string>());
  const [portalEntries, setPortalEntries] = useState<ChromePortalEntry[]>([]);

  const flushChromePortals = useCallback(() => {
    if (!mountedRef.current) return;
    if (isRenderingRef.current) {
      if (portalFlushScheduledRef.current) return;
      portalFlushScheduledRef.current = true;
      queueMicrotask(() => {
        portalFlushScheduledRef.current = false;
        if (!mountedRef.current) return;
        setPortalEntries(Array.from(portalEntriesMapRef.current.values()));
      });
      return;
    }
    setPortalEntries(Array.from(portalEntriesMapRef.current.values()));
  }, []);

  useEffect(() => {
    isRenderingRef.current = false;
    mountedRef.current = true;
    setPortalEntries(Array.from(portalEntriesMapRef.current.values()));
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    isRenderingRef.current = false;
  });

  const chromeAdapterProxy = useMemo<BlockChromeAdapter>(
    () => ({
      renderHeader(ctx) {
        if (renderBlockHeaderRef.current) {
          const container = ctx.dom.ownerDocument.createElement("div");
          container.className = "kdoc-block-chrome-portal";
          container.setAttribute("data-chrome-slot", "header");
          const key = `hdr-${++portalSeqRef.current}`;
          portalElToKeyRef.current.set(container, key);
          portalEntriesMapRef.current.set(key, {
            key,
            slot: "header",
            container,
            ctx,
          });
          flushChromePortals();
          return container;
        }
        return blockChromeRef.current?.renderHeader?.(ctx);
      },
      updateHeader(el, ctx) {
        const key = portalElToKeyRef.current.get(el);
        if (key) {
          const existing = portalEntriesMapRef.current.get(key);
          if (existing) {
            portalEntriesMapRef.current.set(key, { ...existing, ctx });
            flushChromePortals();
          }
          return;
        }
        blockChromeRef.current?.updateHeader?.(el, ctx);
      },
      destroyHeader(el, ctx) {
        const key = portalElToKeyRef.current.get(el);
        if (key) {
          portalElToKeyRef.current.delete(el);
          portalEntriesMapRef.current.delete(key);
          flushChromePortals();
          return;
        }
        blockChromeRef.current?.destroyHeader?.(el, ctx);
      },
      renderFooter(ctx) {
        if (renderBlockFooterRef.current) {
          const container = ctx.dom.ownerDocument.createElement("div");
          container.className = "kdoc-block-chrome-portal";
          container.setAttribute("data-chrome-slot", "footer");
          const key = `ftr-${++portalSeqRef.current}`;
          portalElToKeyRef.current.set(container, key);
          portalEntriesMapRef.current.set(key, {
            key,
            slot: "footer",
            container,
            ctx,
          });
          flushChromePortals();
          return container;
        }
        return blockChromeRef.current?.renderFooter?.(ctx);
      },
      updateFooter(el, ctx) {
        const key = portalElToKeyRef.current.get(el);
        if (key) {
          const existing = portalEntriesMapRef.current.get(key);
          if (existing) {
            portalEntriesMapRef.current.set(key, { ...existing, ctx });
            flushChromePortals();
          }
          return;
        }
        blockChromeRef.current?.updateFooter?.(el, ctx);
      },
      destroyFooter(el, ctx) {
        const key = portalElToKeyRef.current.get(el);
        if (key) {
          portalElToKeyRef.current.delete(el);
          portalEntriesMapRef.current.delete(key);
          flushChromePortals();
          return;
        }
        blockChromeRef.current?.destroyFooter?.(el, ctx);
      },
      getBlockAttributes(ctx) {
        return blockChromeRef.current?.getBlockAttributes?.(ctx);
      },
    }),
    [flushChromePortals],
  );

  const customBlocksRef = useRef(customBlocks);
  customBlocksRef.current = customBlocks;
  const customBlockNamesKey = (customBlocks ?? [])
    .map((def) => `${def.name}:${def.kind}:${def.placement}`)
    .join("|");

  const coreCustomBlocks = useMemo<readonly KdocCustomBlockDefinition[]>(() => {
    const list = customBlocksRef.current;
    if (!list || list.length === 0) return [];
    const registerCustomPortal = (
      slot: "custom-header" | "custom-footer" | "custom-leaf",
      defName: string,
      customCtx: CustomBlockNodeViewContext,
    ): HTMLElement => {
      const container = customCtx.dom.ownerDocument.createElement("div");
      container.className = "kdoc-block-chrome-portal";
      container.setAttribute("data-custom-block-slot", slot);
      const key = `cb-${++portalSeqRef.current}`;
      portalElToKeyRef.current.set(container, key);
      portalEntriesMapRef.current.set(key, {
        key,
        slot,
        container,
        ctx: {
          blockId: customCtx.blockId,
          nodeType: customCtx.nodeType,
          permission: customCtx.permission,
          effectiveReadOnly: customCtx.effectiveReadOnly,
          dom: customCtx.dom,
        },
        customDefName: defName,
        customCtx,
      });
      flushChromePortals();
      return container;
    };
    const updateCustomPortal = (
      el: HTMLElement,
      customCtx: CustomBlockNodeViewContext,
    ) => {
      const key = portalElToKeyRef.current.get(el);
      if (!key) return;
      const existing = portalEntriesMapRef.current.get(key);
      if (!existing) return;
      portalEntriesMapRef.current.set(key, {
        ...existing,
        ctx: {
          blockId: customCtx.blockId,
          nodeType: customCtx.nodeType,
          permission: customCtx.permission,
          effectiveReadOnly: customCtx.effectiveReadOnly,
          dom: customCtx.dom,
        },
        customCtx,
      });
      flushChromePortals();
    };
    const destroyCustomPortal = (el: HTMLElement) => {
      const key = portalElToKeyRef.current.get(el);
      if (!key) return;
      portalElToKeyRef.current.delete(el);
      portalEntriesMapRef.current.delete(key);
      flushChromePortals();
    };
    return list.map((def): KdocCustomBlockDefinition => {
      const {
        renderHeader: _rh,
        renderFooter: _rf,
        renderLeaf: _rl,
        getMenuItems: _gm,
        renderMenu: _rm,
        ...rest
      } = def;
      const defName = def.name;
      const liveDef = () =>
        customBlocksRef.current?.find((item) => item.name === defName);
      return {
        ...rest,
        getDomAttributes: (ctx) => liveDef()?.getDomAttributes?.(ctx),
        renderHeader: def.renderHeader
          ? (ctx) => registerCustomPortal("custom-header", defName, ctx)
          : undefined,
        updateHeader: def.renderHeader
          ? (el, ctx) => updateCustomPortal(el, ctx)
          : undefined,
        destroyHeader: def.renderHeader
          ? (el) => destroyCustomPortal(el)
          : undefined,
        renderFooter: def.renderFooter
          ? (ctx) => registerCustomPortal("custom-footer", defName, ctx)
          : undefined,
        updateFooter: def.renderFooter
          ? (el, ctx) => updateCustomPortal(el, ctx)
          : undefined,
        destroyFooter: def.renderFooter
          ? (el) => destroyCustomPortal(el)
          : undefined,
        renderLeaf: def.renderLeaf
          ? (ctx) => registerCustomPortal("custom-leaf", defName, ctx)
          : undefined,
        updateLeaf: def.renderLeaf
          ? (el, ctx) => updateCustomPortal(el, ctx)
          : undefined,
        destroyLeaf: def.renderLeaf
          ? (el) => destroyCustomPortal(el)
          : undefined,
      };
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [customBlockNamesKey, flushChromePortals]);

  const coreCustomBlocksRef = useRef(coreCustomBlocks);
  coreCustomBlocksRef.current = coreCustomBlocks;

  return {
    portalEntries,
    chromeAdapterProxy,
    customBlocksRef,
    coreCustomBlocks,
    coreCustomBlocksRef,
    renderBlockHeaderRef,
    renderBlockFooterRef,
  };
}
