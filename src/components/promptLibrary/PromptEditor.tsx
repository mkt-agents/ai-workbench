import { useTranslation } from "react-i18next";
import { ArrowLeft, Check, Loader2, Save, Trash2, X } from "lucide-react";
import type { PromptInput } from "../../lib/promptLibrary";
import { parseParamNames } from "../../lib/snippets";

export interface PromptDraft extends PromptInput { baseUpdatedAt?: string; savedAt: string }

export default function PromptEditor({ draft, isNew, saving, error, storageError, onChange, onSave, onClose, onDiscard, onSaveCopy }: {
  draft: PromptDraft; isNew: boolean; saving: boolean; error: string; storageError: string;
  onChange: (draft: PromptDraft) => void; onSave: () => void; onClose: () => void; onDiscard: () => void; onSaveCopy: () => void;
}) {
  const { t } = useTranslation("snippets");
  const params = parseParamNames("", draft.content);
  return <section className="pl-editor" aria-label={t(isNew ? "addTitle" : "editTitle")} onKeyDown={event => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") { event.preventDefault(); if (!saving) onSave(); }
    if (event.key === "Escape" && !saving) { event.stopPropagation(); onClose(); }
  }}>
    <header className="pl-editor-heading"><button type="button" className="pl-icon-btn pl-back" onClick={onClose} disabled={saving} aria-label={t("library.back")}><ArrowLeft size={16} /></button>
      <h2>{t(isNew ? "addTitle" : "editTitle")}</h2>
      <span className={`pl-draft-state${storageError ? " pl-error" : ""}`} role="status"><Check size={12} />{t(storageError ? "library.draftNotSaved" : "library.draftSaved")}</span>
      <button type="button" className="pl-icon-btn" onClick={onClose} disabled={saving} aria-label={t("library.closeEditor")} title={t("library.closeEditor")}><X size={16} /></button>
    </header>
    <div className="pl-editor-scroll">
      <label className="pl-field"><span>{t("name")}</span>
        <input className="input-field" autoFocus value={draft.name} disabled={saving} onChange={event => onChange({ ...draft, name: event.target.value })} /></label>
      <label className="pl-field"><span>{t("tags")}</span><input className="input-field" aria-label={t("tags")} placeholder={t("library.tagsPlaceholder")} value={draft.tags} disabled={saving} onChange={event => onChange({ ...draft, tags: event.target.value })} />
        <small className="pl-muted">{t("library.tagsHint")}</small>
      </label>
      <label className="pl-field pl-body-field"><span>{t("library.body")}</span>
        <textarea className="input-field pl-body-editor" spellCheck={false} value={draft.content} disabled={saving} onChange={event => onChange({ ...draft, content: event.target.value })} />
      </label>
      <div className="pl-variable-help"><b>{t("library.detectedVariables")}</b>
        {params.length ? params.map(param => <code key={param}>{`{{${param}}}`}</code>) : <span>{t("library.variableSyntax")}</span>}
      </div>
    </div>
    <footer className="pl-editor-footer"><div className="pl-action-message" role={error || storageError ? "alert" : undefined}>
      {error || storageError ? <span className="pl-error">{error || storageError}</span> : t("library.editorHint")}</div>
      <div className="pl-editor-actions"><button type="button" className="btn btn-ghost btn-small" disabled={saving} onClick={onDiscard}><Trash2 size={13} />{t("library.discardDraft")}</button>
        {!isNew && <button type="button" className="btn btn-secondary btn-small" disabled={saving || !draft.name.trim() || !draft.content.trim()} onClick={onSaveCopy}>{t("library.saveCopy")}</button>}
        <button type="button" className="btn btn-primary" disabled={saving || !draft.name.trim() || !draft.content.trim()} onClick={onSave}>{saving ? <Loader2 size={14} className="spin" /> : <Save size={14} />}{t("save")}</button>
      </div>
    </footer>
  </section>;
}
