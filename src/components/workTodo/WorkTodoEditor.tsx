import Select from "../Select";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { WorkTask } from "../../core/types";
import { useConfirm } from "../ConfirmModal";
import ModalTitleRow from "../ModalTitleRow";

export type WorkTodoTaskInput = Pick<WorkTask, "title" | "notes" | "tags" | "workDate" | "status" | "pinned">;

/** Creation and editing share one full form; the quick capture bar stays separate. */
export default function WorkTodoEditor({ task, mode = "edit", onSave, onClose, onError }: {
  task: WorkTodoTaskInput;
  mode?: "create" | "edit";
  onSave: (values: WorkTodoTaskInput) => Promise<void>;
  onClose: () => void;
  onError: (error: string) => void;
}) {
  const { t } = useTranslation("workTodo");
  const confirm = useConfirm();
  const [draft, setDraft] = useState({ ...task });
  const [busy, setBusy] = useState(false);
  const dialogTitle = t(mode === "create" ? "createTaskTitle" : "editTask");
  const dirty = draft.title !== task.title || draft.notes !== task.notes || draft.tags !== task.tags
    || (draft.workDate || "") !== (task.workDate || "") || draft.status !== task.status;
  const close = async () => {
    if (busy) return;
    if (dirty && !await confirm({ title: t("discardTitle"), message: t("discardConfirm"),
      confirmText: t("discard"), icon: "warning" })) return;
    onClose();
  };
  const save = async () => {
    if (busy || !draft.title.trim()) return;
    if (mode === "edit" && !dirty) { onClose(); return; }
    setBusy(true);
    try {
      await onSave({ title: draft.title.trim(), notes: draft.notes, tags: draft.tags,
        workDate: draft.workDate || null, status: draft.status, pinned: draft.pinned });
      onClose();
    } catch (error) { onError(String(error)); }
    finally { setBusy(false); }
  };
  return <div className="modal-overlay">
    <form className="modal drafts-modal wt-editor" role="dialog" aria-modal="true" aria-label={dialogTitle}
      onKeyDown={e => { if (e.key === "Enter" && (e.nativeEvent.isComposing || e.keyCode === 229)) e.preventDefault(); }}
      onSubmit={e => { e.preventDefault(); void save(); }}>
      <ModalTitleRow title={dialogTitle} onClose={() => void close()} disabled={busy} />
      <div className="work-todo-task-editor">
        <label className="work-todo-edit-field"><span className="work-todo-edit-label">{t("title")}</span>
          <input className="input-field" value={draft.title} autoFocus disabled={busy} required
            aria-label={t("title")} placeholder={t("taskTitlePlaceholder")}
            onKeyDown={e => { if (e.nativeEvent.isComposing || e.keyCode === 229) { if (e.key === "Enter") e.preventDefault(); } }}
            onChange={e => setDraft({ ...draft, title: e.target.value })} /></label>
        <div className={`wt-editor-fields${mode === "create" ? " is-create" : ""}`}>
          <label className="work-todo-edit-field"><span className="work-todo-edit-label">{t("workDate")}</span>
            <input className="input-field" type="date" value={draft.workDate || ""} disabled={busy}
              aria-label={t("workDate")} aria-describedby="wt-editor-date-hint"
              onChange={e => setDraft({ ...draft, workDate: e.target.value || null })} />
            <span id="wt-editor-date-hint" className="setting-hint">{t("noDateHint")}</span></label>
          {mode === "edit" && <label className="work-todo-edit-field"><span className="work-todo-edit-label">{t("status")}</span>
            <Select className="input-field" value={draft.status} disabled={busy} aria-label={t("status")}
              onValueChange={value => setDraft({ ...draft, status: value as WorkTask["status"] })}>
              <option value="open">{t("statusOpen")}</option><option value="done">{t("colDone")}</option>
            </Select></label>}
        </div>
        <label className="work-todo-edit-field"><span className="work-todo-edit-label">{t("tags")}</span>
          <input className="input-field" value={draft.tags} disabled={busy} aria-label={t("tags")} placeholder={t("tagsPlaceholder")}
            onChange={e => setDraft({ ...draft, tags: e.target.value })} /></label>
        <label className="work-todo-edit-field work-todo-edit-field-grow"><span className="work-todo-edit-label">{t("notes")}</span>
          <textarea className="input-field work-todo-edit-textarea" value={draft.notes} disabled={busy} rows={6} aria-label={t("notes")}
            placeholder={t("notesPlaceholder")} onChange={e => setDraft({ ...draft, notes: e.target.value })} /></label>
      </div>
      <div className="modal-actions"><button type="button" className="btn btn-secondary" disabled={busy}
        onClick={() => void close()}>{t("cancel")}</button>
        <button type="submit" className="btn btn-primary" disabled={busy || !draft.title.trim()}>
          {t(mode === "create" ? "createTask" : "save")}
        </button></div>
    </form>
  </div>;
}
