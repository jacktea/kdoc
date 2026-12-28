// 声明式业务块菜单面板：100% 复用原生飞书风格 BlockHandleMenu 视觉与交互
// （独立右侧悬浮二级菜单、自动左翻、悬停安全桥、chevron-right 箭头与键盘导航）。
import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type RefObject,
} from "react";
import type { InsertItemTone } from "../../core/index.ts";
import { getActiveElementInRoot } from "../../core/domRoot.ts";
import { Button } from "./EditorPrimitives.tsx";
import { EditorIcon, type EditorIconName } from "./EditorIcon.tsx";
import { placeFlyoutRelative } from "./BlockHandleMenu.tsx";

export interface KdocBlockMenuActionItem {
  type: "action";
  id: string;
  label: string;
  icon?: EditorIconName;
  tone?: InsertItemTone;
  badge?: string;
  danger?: boolean;
  disabled?: boolean;
  onSelect: () => void;
}

export interface KdocBlockMenuSubmenuItem {
  type: "submenu";
  id: string;
  label: string;
  icon?: EditorIconName;
  tone?: InsertItemTone;
  disabled?: boolean;
  ariaLabel?: string;
  items: readonly KdocBlockMenuActionItem[];
}

export interface KdocBlockMenuDividerItem {
  type: "divider";
  id?: string;
}

export type KdocBlockMenuItem =
  KdocBlockMenuActionItem | KdocBlockMenuSubmenuItem | KdocBlockMenuDividerItem;

export interface KdocBlockMenuHeader {
  label: string;
  icon?: EditorIconName;
  tone?: InsertItemTone;
  meta?: string;
}

export interface KdocCustomBlockMenuDescriptor {
  header?: KdocBlockMenuHeader;
  title?: string;
  ariaLabel?: string;
  testId?: string;
  items: readonly KdocBlockMenuItem[];
}

export interface CustomBlockMenuPanelProps {
  descriptor: KdocCustomBlockMenuDescriptor;
  menuRef: RefObject<HTMLDivElement | null>;
  anchor: { top: number; left: number; flipTop: number } | null;
  scrollMaxHeight?: number;
  onClose: (focusEditor?: boolean) => void;
}

export function CustomBlockMenuPanel({
  descriptor,
  menuRef,
  anchor,
  scrollMaxHeight,
  onClose,
}: CustomBlockMenuPanelProps) {
  const [openSubmenuId, setOpenSubmenuId] = useState<string | null>(null);
  const subMenuRef = useRef<HTMLDivElement>(null);
  const triggerRefs = useRef<Record<string, HTMLButtonElement | null>>({});
  const closeTimerRef = useRef<number>(0);

  useEffect(() => {
    return () => {
      if (closeTimerRef.current) window.clearTimeout(closeTimerRef.current);
    };
  }, []);

  const cancelPendingClose = () => {
    if (closeTimerRef.current) {
      window.clearTimeout(closeTimerRef.current);
      closeTimerRef.current = 0;
    }
  };

  const scheduleSubmenuClose = () => {
    cancelPendingClose();
    closeTimerRef.current = window.setTimeout(() => {
      setOpenSubmenuId(null);
    }, 110);
  };

  const activeSubmenu = openSubmenuId
    ? descriptor.items.find(
        (item): item is KdocBlockMenuSubmenuItem =>
          item.type === "submenu" && item.id === openSubmenuId,
      )
    : undefined;

  useLayoutEffect(() => {
    const panel = menuRef.current;
    const sub = subMenuRef.current;
    if (!panel || !sub || !activeSubmenu) return;
    placeFlyoutRelative(
      sub,
      triggerRefs.current[activeSubmenu.id] ?? null,
      panel,
    );
  }, [activeSubmenu, menuRef]);

  const moveFocusIn = (container: HTMLElement | null, delta: 1 | -1) => {
    if (!container) return;
    const buttons = [
      ...container.querySelectorAll<HTMLButtonElement>(
        "button:not([disabled])",
      ),
    ];
    if (buttons.length === 0) return;
    const activeEl = getActiveElementInRoot(container);
    const current =
      activeEl instanceof HTMLButtonElement ? buttons.indexOf(activeEl) : -1;
    const next =
      current === -1
        ? delta === 1
          ? 0
          : buttons.length - 1
        : (current + delta + buttons.length) % buttons.length;
    buttons[next]?.focus();
  };

  const handleKeyDown = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    const activeTarget = e.target as HTMLElement | null;
    const inSub = Boolean(subMenuRef.current?.contains(activeTarget));

    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      if (inSub && openSubmenuId) {
        const trigger = triggerRefs.current[openSubmenuId];
        setOpenSubmenuId(null);
        trigger?.focus();
        return;
      }
      onClose();
      return;
    }

    if (e.key === "ArrowLeft" && inSub && openSubmenuId) {
      e.preventDefault();
      const trigger = triggerRefs.current[openSubmenuId];
      setOpenSubmenuId(null);
      trigger?.focus();
      return;
    }

    if (e.key === "ArrowRight" && !inSub) {
      const matched = descriptor.items.find(
        (item): item is KdocBlockMenuSubmenuItem =>
          item.type === "submenu" &&
          !item.disabled &&
          triggerRefs.current[item.id] === activeTarget,
      );
      if (matched) {
        e.preventDefault();
        cancelPendingClose();
        setOpenSubmenuId(matched.id);
        requestAnimationFrame(() =>
          subMenuRef.current
            ?.querySelector<HTMLButtonElement>("button:not([disabled])")
            ?.focus(),
        );
        return;
      }
    }

    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const container = inSub ? subMenuRef.current : menuRef.current;
      moveFocusIn(container, e.key === "ArrowDown" ? 1 : -1);
    }
  };

  return (
    <div
      className="editor-menu editor-block-menu editor-block-menu--custom"
      ref={menuRef}
      role="menu"
      tabIndex={-1}
      aria-label={descriptor.ariaLabel ?? "块操作"}
      data-testid={descriptor.testId}
      data-menu-mode="block"
      style={{
        top: anchor?.top ?? 0,
        left: anchor?.left ?? 0,
      }}
      onKeyDown={handleKeyDown}
    >
      <div
        className="editor-menu-scroll"
        style={
          scrollMaxHeight !== undefined
            ? { maxHeight: scrollMaxHeight }
            : undefined
        }
      >
        {descriptor.header && (
          <>
            <div
              className="editor-menu-header"
              role="presentation"
              data-testid="editor-menu-header"
            >
              {descriptor.header.icon && (
                <span
                  className={`editor-menu-item-icon tone-${descriptor.header.tone ?? "slate"}`}
                >
                  <EditorIcon name={descriptor.header.icon} size={15} />
                </span>
              )}
              <span className="editor-menu-header-label">
                {descriptor.header.label}
              </span>
              {descriptor.header.meta && (
                <span className="editor-menu-header-meta">
                  {descriptor.header.meta}
                </span>
              )}
            </div>
            <div className="editor-menu-divider" role="separator" />
          </>
        )}
        {descriptor.title && (
          <div className="editor-menu-section-title" role="presentation">
            {descriptor.title}
          </div>
        )}
        <div className="editor-menu-list">
          {descriptor.items.map((item, idx) => {
            if (item.type === "divider") {
              return (
                <div
                  key={item.id ?? `divider-${idx}`}
                  className="editor-menu-divider"
                  role="separator"
                />
              );
            }
            if (item.type === "submenu") {
              const isOpen = !item.disabled && openSubmenuId === item.id;
              return (
                <Button
                  key={item.id}
                  ref={(el) => {
                    triggerRefs.current[item.id] = el;
                  }}
                  variant="ghost"
                  type="button"
                  role="menuitem"
                  aria-haspopup="menu"
                  aria-expanded={isOpen}
                  disabled={item.disabled || item.items.length === 0}
                  className={`editor-menu-list-btn${
                    isOpen ? " is-submenu-open" : ""
                  }`}
                  onMouseDown={(e) => e.preventDefault()}
                  onMouseEnter={() => {
                    if (item.disabled || item.items.length === 0) return;
                    cancelPendingClose();
                    setOpenSubmenuId(item.id);
                  }}
                  onMouseLeave={scheduleSubmenuClose}
                  onClick={() => {
                    if (item.disabled || item.items.length === 0) return;
                    cancelPendingClose();
                    setOpenSubmenuId((prev) =>
                      prev === item.id ? null : item.id,
                    );
                  }}
                >
                  {item.icon && (
                    <span
                      className={`editor-menu-item-icon tone-${item.tone ?? "slate"}`}
                    >
                      <EditorIcon name={item.icon} size={16} />
                    </span>
                  )}
                  <span className="editor-menu-item-label">{item.label}</span>
                  <span className="editor-menu-item-chevron">
                    <EditorIcon name="chevron-right" size={14} />
                  </span>
                </Button>
              );
            }
            return (
              <Button
                key={item.id}
                variant="ghost"
                type="button"
                role="menuitem"
                disabled={item.disabled}
                className={`editor-menu-list-btn${
                  item.danger ? " is-danger" : ""
                }`}
                onMouseEnter={scheduleSubmenuClose}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => {
                  onClose(false);
                  item.onSelect();
                }}
              >
                {item.icon && (
                  <span
                    className={`editor-menu-item-icon tone-${item.tone ?? "slate"}`}
                  >
                    <EditorIcon name={item.icon} size={16} />
                  </span>
                )}
                <span className="editor-menu-item-label">{item.label}</span>
                {item.badge && (
                  <span className="editor-menu-item-badge">{item.badge}</span>
                )}
              </Button>
            );
          })}
        </div>
      </div>

      {activeSubmenu && (
        <div
          ref={subMenuRef}
          className="editor-menu editor-block-menu editor-submenu"
          role="menu"
          aria-label={activeSubmenu.ariaLabel ?? activeSubmenu.label}
          data-submenu={activeSubmenu.id}
          onMouseEnter={cancelPendingClose}
          onMouseLeave={scheduleSubmenuClose}
        >
          <div className="editor-menu-scroll">
            <div className="editor-menu-list">
              {activeSubmenu.items.map((sub) => (
                <Button
                  key={sub.id}
                  variant="ghost"
                  type="button"
                  role="menuitem"
                  disabled={sub.disabled}
                  className={`editor-menu-list-btn${
                    sub.danger ? " is-danger" : ""
                  }`}
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => {
                    onClose(false);
                    sub.onSelect();
                  }}
                >
                  {sub.icon && (
                    <span
                      className={`editor-menu-item-icon tone-${sub.tone ?? "slate"}`}
                    >
                      <EditorIcon name={sub.icon} size={16} />
                    </span>
                  )}
                  <span className="editor-menu-item-label">{sub.label}</span>
                  {sub.badge && (
                    <span className="editor-menu-item-badge">{sub.badge}</span>
                  )}
                </Button>
              ))}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
