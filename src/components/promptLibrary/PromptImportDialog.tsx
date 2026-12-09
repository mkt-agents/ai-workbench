import Select from "../Select";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Loader2, Upload } from "lucide-react";
import type { PromptImportPlan } from "../../lib/promptLibrary";
import ModalTitleRow from "../ModalTitleRow";

export default function PromptImportDialog({ plan, busy, error, onClose, onImport }: {
  plan: PromptImportPlan; busy: boolean; error: string; onClose: () => void; onImport: (mode: "rename" | "skip") => void;
}) {
  const { t } = useTranslation("snippets");
  const [mode, setMode] = useState<"rename" | "skip">("rename");
  const dialog = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const trigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    dialog.current?.focus();
    return () => { if (trigger?.isConnected) trigger.focus(); };
  }, []);
  const count = plan.additions.length + (mode === "rename" ? plan.conflicts.length : 0);
  return <div className="modal-overlay"><div className="modal modal-lg pl-import-dialog" ref={dialog} tabIndex={-1} role="dialog" aria-modal="true" aria-label={t("library.importPreview")}
    onKeyDown={event => {
      if (event.key !== "Tab") return;
      const controls = Array.from(event.currentTarget.querySelectorAll<HTMLElement>("button:not(:disabled), select:not(:disabled)"));
      const first = controls[0], last = controls[controls.length - 1];
      if (!first) event.preventDefault();
      else if (event.shiftKey && (document.activeElement === first || document.activeElement === dialog.current)) { event.preventDefault(); last.focus(); }
      else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first.focus(); }
    }}>
    <ModalTitleRow title={t("library.importPreview")} onClose={onClose} disabled={busy} />
    <div className="pl-import-summary"><span>{t("library.importNew", { count: plan.additions.length })}</span><span>{t("library.importDuplicate", { count: plan.duplicates })}</span>
      <span>{t("library.importConflict", { count: plan.conflicts.length })}</span>{plan.invalid > 0 && <span>{t("library.importInvalid", { count: plan.invalid })}</span>}</div>
    {plan.conflicts.length > 0 && <label className="pl-field"><span>{t("library.conflictPolicy")}</span><Select className="input-field" value={mode} disabled={busy} onValueChange={value => setMode(value as "rename" | "skip")}>
      <option value="rename">{t("library.renameConflicts")}</option><option value="skip">{t("library.skipConflicts")}</option>
    </Select></label>}
    <ul className="pl-import-list">{[...plan.additions, ...plan.conflicts].map((prompt, index) => <li key={index}><b>{prompt.name}</b><span>{t(index < plan.additions.length ? "library.willAdd" : mode === "rename" ? "library.willRename" : "library.willSkip")}</span></li>)}</ul>
    {count === 0 && <p className="pl-muted">{t("library.importNothing")}</p>}
    {error && <p className="pl-error" role="alert">{error}</p>}
    <div className="modal-actions"><button type="button" className="btn btn-secondary" disabled={busy} onClick={onClose}>{t("cancel")}</button>
      <button type="button" className="btn btn-primary" disabled={busy || count === 0} onClick={() => onImport(mode)}>{busy ? <Loader2 className="spin" size={14} /> : <Upload size={14} />}{t("library.confirmImport", { count })}</button>
    </div>
  </div></div>;
}
