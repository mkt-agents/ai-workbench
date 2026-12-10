import { useEffect, useId, useRef, useState } from "react";
import { Check, Search } from "lucide-react";
import { useTranslation } from "react-i18next";

export type QuickOption = { value: string; label: string; short?: string };

type Props = {
  value: string;
  options: QuickOption[];
  onChange: (v: string) => void;
  title?: string;
  placeholder?: string;
  /** Extra class on the wrapper (e.g. sizing the trigger for another page). */
  className?: string;
  /** Anchor the popover to the left edge of the trigger (default: right). */
  alignLeft?: boolean;
  /** Open the menu above the trigger. The ai-hub composer sits at the bottom of the window. */
  dropUp?: boolean;
  /** Light chip trigger, for a control that lives inside the composer. */
  ghost?: boolean;
  /** Controlled by the shell so opening one popover closes the others. */
  open: boolean;
  onToggle: () => void;
};

/**
 * Single-select popover styled like FocusPicker's frosted panel — native
 * <select> popups are OS-drawn and can't match the window's glass surface.
 */
export default function QuickSelect({
  value,
  options,
  onChange,
  title,
  placeholder,
  className,
  alignLeft,
  dropUp,
  ghost,
  open,
  onToggle,
}: Props) {
  const { t } = useTranslation("aihub");
  const [query, setQuery] = useState("");
  const searchRef = useRef<HTMLInputElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const listId = useId();
  const normalizedQuery = query.trim().toLowerCase();
  const visible = options.filter((option) => option.label.toLowerCase().includes(normalizedQuery));
  const current = options.find((o) => o.value === value);
  const triggerLabel = (current?.short ?? current?.label) || placeholder || "";
  const selectedRef = useRef<HTMLButtonElement | null>(null);
  useEffect(() => {
    if (!open) return;
    setQuery("");
    searchRef.current?.focus();
  }, [open]);
  // Long model lists scroll the current pick into view when the popover opens.
  useEffect(() => {
    const el = selectedRef.current;
    const list = el?.parentElement;
    if (!open || !el || !list) return;
    const top = el.offsetTop;
    const bottom = top + el.offsetHeight;
    if (top < list.scrollTop) list.scrollTop = top;
    else if (bottom > list.scrollTop + list.clientHeight) {
      list.scrollTop = bottom - list.clientHeight;
    }
  }, [open, query]);
  return (
    <div className={className ? `qa-focus ${className}` : "qa-focus"}>
      <button
        type="button"
        ref={triggerRef}
        className={`${ghost ? "qa-chip-btn" : "input-field qa-focus-btn"}${open ? " is-open" : ""}`}
        onClick={onToggle}
        title={title || current?.label || placeholder}
        aria-haspopup="listbox"
        aria-expanded={open}
      >
        <span className="qa-focus-btn-label">{triggerLabel}</span>
        <span className="qa-focus-caret">▾</span>
      </button>
      {open && (
        <div
          className={`qa-focus-pop${alignLeft ? " is-left" : ""}${dropUp ? " is-up" : ""}`}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing || e.keyCode === 229) return;
            if (e.key === "Escape") {
              e.preventDefault();
              e.stopPropagation();
              onToggle();
              triggerRef.current?.focus();
            }
            if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
            e.preventDefault();
            const items = Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>('[role="option"]'));
            if (items.length === 0) return;
            const index = items.indexOf(document.activeElement as HTMLButtonElement);
            const next = index < 0 ? (e.key === "ArrowDown" ? 0 : items.length - 1)
              : (index + (e.key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
            items[next]?.focus();
          }}
        >
          <label className="qa-ctx-filter">
            <Search size={12} />
            <input
              ref={searchRef}
              className="input-field"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={t("modelSearch")}
              aria-label={t("modelSearch")}
              aria-controls={listId}
            />
          </label>
          <div id={listId} className="qa-focus-list" role="listbox">
            {visible.map((o) => {
              const on = o.value === value;
              return (
                <button
                  key={o.value}
                  type="button"
                  role="option"
                  aria-selected={on}
                  ref={on ? selectedRef : undefined}
                  className={`qa-focus-item is-row${on ? " on" : ""}`}
                  onClick={() => {
                    onChange(o.value);
                    onToggle();
                    triggerRef.current?.focus();
                  }}
                >
                  <span className={`qa-focus-check${on ? " on" : ""}`}>{on && <Check size={11} />}</span>
                  <span className="qa-focus-name" title={o.label}>
                    {o.label}
                  </span>
                </button>
              );
            })}
            {visible.length === 0 && <span className="ai-hub-hint">{t("modelNoMatch")}</span>}
          </div>
        </div>
      )}
    </div>
  );
}
