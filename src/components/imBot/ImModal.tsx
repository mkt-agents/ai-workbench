import { useEffect, useRef, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import ModalTitleRow from "../ModalTitleRow";

export default function ImModal({ title, children, onClose, onSave, busy, canSave = true, saveLabel, className }: {
  title: string; children: ReactNode; onClose: () => void; onSave?: () => void; busy?: boolean; canSave?: boolean; saveLabel?: string; className?: string;
}) {
  const { t } = useTranslation("imBot");
  const dialog = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const before = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const root = dialog.current;
    root?.querySelector<HTMLElement>("input:not([disabled]), textarea:not([disabled]), button:not([disabled])")?.focus();
    return () => before?.focus();
  }, []);
  return <div className="modal-overlay" onMouseDown={event => { if (event.target === event.currentTarget && !busy) onClose(); }}>
    <div className={`modal modal-lg im-modal${className ? ` ${className}` : ""}`} role="dialog" aria-modal="true" aria-label={title} ref={dialog}
      onKeyDown={event => {
        if (event.key !== "Tab") return;
        const nodes = [...(dialog.current?.querySelectorAll<HTMLElement>("button:not([disabled]), input:not([disabled]), textarea:not([disabled]), [tabindex='0']") ?? [])].filter(node => node.offsetParent !== null);
        const first = nodes[0], last = nodes[nodes.length - 1];
        if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last?.focus(); }
        else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first?.focus(); }
      }}>
      <ModalTitleRow title={title} onClose={onClose} disabled={busy} />
      <div className="im-modal-body">{children}</div>
      <div className="modal-actions">
        <button type="button" className="btn btn-secondary" onClick={onClose} disabled={busy}>{t("cancel")}</button>
        {onSave ? <button type="button" className="btn btn-primary" onClick={onSave} disabled={busy || !canSave}>{busy ? t("saving") : saveLabel || t("saveApply")}</button> : null}
      </div>
    </div>
  </div>;
}
