/**
 * Minimal overflow menu, shared across pages.
 *
 * A trigger button (the `children`) toggles a floating action list. The menu
 * closes on any outside click or on Escape. Used to keep crowded rows (the
 * project cards' eight action buttons) to a few primary actions.
 */
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { createPortal } from "react-dom";

export type DropdownItem = {
  label: string;
  icon?: ReactNode;
  danger?: boolean;
  disabled?: boolean;
  onClick: () => void;
} | { divider: true };

export default function DropdownMenu({
  label,
  items,
  children,
  triggerClassName = "btn btn-secondary btn-icon",
  disabled,
  align = "end",
  onOpenChange,
  portal = false,
}: {
  /** aria-label for the trigger button. */
  label: string;
  items: DropdownItem[];
  /** The trigger button's inner content (icon). */
  children: ReactNode;
  triggerClassName?: string;
  /** Disables the trigger (open menus stay open; the items keep their own state). */
  disabled?: boolean;
  /**
   * Horizontal anchor: `end` (default) grows left from the trigger's right edge;
   * `start` grows right — use when the trigger sits on the left of an
   * overflow-hidden shell (e.g. the repo-page selection roster).
   */
  align?: "end" | "start";
  /**
   * Called synchronously on every real open/close transition (including the
   * item-click close, before its action runs). Pages whose content is covered
   * by a native window use this to hide it while the menu is up.
   */
  onOpenChange?: (open: boolean) => void;
  /** Escape a scrolling list's clipping boundary; other callers keep inline positioning. */
  portal?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [up, setUp] = useState(false);
  const [portalStyle, setPortalStyle] = useState<CSSProperties>({});
  const ref = useRef<HTMLDivElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const focusMenuOnOpen = useRef(false);
  const restoredFocus = useRef(false);

  const changeOpen = (next: boolean) => {
    if (open && !next && portal && menuRef.current?.contains(document.activeElement)) {
      triggerRef.current?.focus();
    }
    setOpen(next);
    onOpenChange?.(next);
  };

  /**
   * Opening downward is only right when there is room downward: a trigger in the
   * lower half of a short window pushed the 12-row selection list off screen.
   * Flip and cap to the space actually left, measured before paint.
   */
  useLayoutEffect(() => {
    if (!open) return;
    const menu = menuRef.current;
    const box = ref.current;
    if (!menu || !box) return;
    const edge = box.getBoundingClientRect();
    const GAP = 10;
    const below = window.innerHeight - edge.bottom - GAP;
    const above = edge.top - GAP;
    const natural = menu.scrollHeight;
    const flip = natural > below && above > below;
    setUp(flip);
    menu.style.maxHeight = `${Math.max(140, Math.floor(flip ? above : below))}px`;
    if (portal) {
      const width = Math.min(menu.offsetWidth, window.innerWidth - GAP * 2);
      const left = Math.max(GAP, Math.min(align === "start" ? edge.left : edge.right - width, window.innerWidth - width - GAP));
      setPortalStyle({ position: "fixed", left, right: "auto", width, maxWidth: window.innerWidth - GAP * 2,
        top: flip ? "auto" : edge.bottom + 6, bottom: flip ? window.innerHeight - edge.top + 6 : "auto", zIndex: 1000 });
      if (focusMenuOnOpen.current && !restoredFocus.current) {
        menu.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus({ preventScroll: true });
        restoredFocus.current = true;
      }
    }
  }, [open, portal, align]);

  useEffect(() => {
    if (!open) return;
    const onDoc = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node) && !menuRef.current?.contains(e.target as Node)) changeOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") changeOpen(false);
    };
    document.addEventListener("mousedown", onDoc);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDoc);
      document.removeEventListener("keydown", onKey);
    };
  }, [open, onOpenChange]);

  useEffect(() => {
    if (!open || !portal) return;
    const closeOnMove = (e: Event) => {
      if (!(e.target instanceof Node) || !menuRef.current?.contains(e.target)) changeOpen(false);
    };
    window.addEventListener("scroll", closeOnMove, true);
    window.addEventListener("resize", closeOnMove);
    return () => {
      window.removeEventListener("scroll", closeOnMove, true);
      window.removeEventListener("resize", closeOnMove);
    };
  }, [open, portal, onOpenChange]);

  const menu = open && (
    <div
      ref={menuRef}
      className={`dd-menu${up ? " is-up" : ""}${align === "start" ? " is-start" : ""}`}
      style={portal ? portalStyle : undefined}
      role="menu"
      onKeyDown={portal ? (e) => {
        const buttons = [...(menuRef.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? [])];
        const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
        if (e.key === "ArrowDown" || e.key === "ArrowUp" || e.key === "Home" || e.key === "End") {
          e.preventDefault();
          const next = e.key === "Home" ? 0 : e.key === "End" ? buttons.length - 1
            : (index + (e.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length;
          buttons[next]?.focus();
        } else if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          triggerRef.current?.focus();
          changeOpen(false);
        } else if (e.key === "Tab") {
          triggerRef.current?.focus();
          changeOpen(false);
        }
      } : undefined}
    >
      {items.map((item, i) =>
        "divider" in item ? <div key={i} className="dd-divider" role="separator" /> : (
          <button key={i} type="button" role="menuitem" className={`dd-item${item.danger ? " is-danger" : ""}`}
            disabled={item.disabled} onClick={() => { changeOpen(false); item.onClick(); }}>
            {item.icon}{item.label}
          </button>
        )
      )}
    </div>
  );

  return (
    <div className="dd" ref={ref}>
      <button
        ref={triggerRef}
        type="button"
        className={triggerClassName}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={label}
        title={label}
        disabled={disabled}
        onClick={(e) => {
          focusMenuOnOpen.current = portal && e.detail === 0;
          restoredFocus.current = false;
          changeOpen(!open);
        }}
        onKeyDown={portal ? (e) => {
          if (e.key === "ArrowDown" || e.key === "ArrowUp") {
            e.preventDefault();
            focusMenuOnOpen.current = true;
            restoredFocus.current = false;
            changeOpen(true);
          }
        } : undefined}
      >
        {children}
      </button>
      {portal && menu ? createPortal(menu, document.body) : menu}
    </div>
  );
}
