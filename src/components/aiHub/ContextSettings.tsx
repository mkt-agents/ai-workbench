import { useId, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Eye, SlidersHorizontal, X } from "lucide-react";
import type { AiHubChips } from "../../core/types";

const PART_KEYS: (keyof AiHubChips)[] = ["dirty", "git", "workspace"];

/** Only configures the summaries sent with a question. Workspace selection lives in the sidebar. */
export default function ContextSettings({
  open, onToggleOpen, chips, setChip, onPreview, previewLoading,
  included, locked, includeTip, onToggleInclude,
}: {
  open: boolean;
  onToggleOpen: () => void;
  chips: AiHubChips;
  setChip: (key: keyof AiHubChips, value: boolean) => void;
  onPreview: () => void;
  previewLoading: boolean;
  included: boolean;
  locked: boolean;
  includeTip: string;
  onToggleInclude: () => void;
}) {
  const { t } = useTranslation("aihub");
  const panelId = useId();
  const rootRef = useRef<HTMLDivElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const closeRef = useRef<HTMLButtonElement | null>(null);
  const [maxHeight, setMaxHeight] = useState(320);
  useLayoutEffect(() => {
    if (!open) return;
    const clamp = () => {
      const bottom = rootRef.current?.getBoundingClientRect().bottom ?? 80;
      setMaxHeight(Math.max(120, window.innerHeight - bottom - 24));
    };
    clamp();
    closeRef.current?.focus();
    window.addEventListener("resize", clamp);
    return () => window.removeEventListener("resize", clamp);
  }, [open]);
  const close = () => {
    onToggleOpen();
    triggerRef.current?.focus();
  };
  return (
    <div ref={rootRef} className="qa-focus qa-context-settings">
      <button
        ref={triggerRef}
        type="button"
        className={`qa-context-settings-trigger${open ? " is-open" : ""}`}
        onClick={onToggleOpen}
        title={t("historyView.configureContext")}
        aria-label={t("historyView.configureContext")}
        aria-expanded={open}
        aria-haspopup="dialog"
        aria-controls={open ? panelId : undefined}
      ><SlidersHorizontal size={14} /></button>
      {open && (
        <div
          id={panelId}
          className="qa-focus-pop qa-ctx-pop is-left"
          style={{ maxHeight }}
          role="dialog"
          aria-label={t("historyView.configureContext")}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing || event.keyCode === 229 || event.key !== "Escape") return;
            event.preventDefault();
            event.stopPropagation();
            close();
          }}
        >
          <div className="qa-focus-pop-head qa-ctx-head">
            <span className="qa-ctx-head-title">{t("historyView.configureContext")}</span>
            <button ref={closeRef} type="button" className="qa-ctx-head-btn" onClick={close} title={t("close")} aria-label={t("close")}><X size={14} /></button>
          </div>
          <label className="qa-ctx-summary-toggle" title={includeTip}>
            <input type="checkbox" checked={included} disabled={locked} onChange={onToggleInclude} />
            <span>{t("ctx.includeSummary")}</span>
          </label>
          <div className="qa-focus-pop-head"><span>{t("ctx.partsHead")}</span></div>
          <div className="qa-ctx-parts">
            {PART_KEYS.map((key) => (
              <button key={key} type="button" className={`qa-chip${chips[key] ? " on" : ""}`} aria-pressed={chips[key]} onClick={() => setChip(key, !chips[key])} title={t(`chipTip.${key}`)}>{t(`chip.${key}`)}</button>
            ))}
          </div>
          <p className="qa-ctx-note">{t("ctx.note")}</p>
          <button type="button" className="btn btn-secondary btn-small qa-focus-scan" onClick={onPreview} disabled={previewLoading}>
            {previewLoading ? <span className="qa-spinner" /> : <Eye size={13} />}{t("showContext")}
          </button>
        </div>
      )}
    </div>
  );
}
