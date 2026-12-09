import { useTranslation } from "react-i18next";
import { Check, ChevronDown, Pin, RotateCcw } from "lucide-react";
import type { WorkTask } from "../../core/types";
import { splitTags } from "../../lib/snippets";
import { localDateKey, localDateKeyFromIso } from "./utils";
import WorkTodoTaskMenu from "./WorkTodoTaskMenu";

export type WorkTodoTaskActions = {
  onToggleDone: (task: WorkTask) => void;
  onReschedule: (task: WorkTask, date: string | null) => void;
  onTogglePin: (task: WorkTask) => void;
  onEdit: (task: WorkTask) => void;
  onInsertAiHub: (task: WorkTask) => void;
  onCopy: (task: WorkTask) => void;
  onDelete: (task: WorkTask) => void;
};

type Props = {
  task: WorkTask; variant?: "backlog" | "day" | "overdue";
  expanded: boolean; onToggleExpand: () => void; copied: boolean; actions: WorkTodoTaskActions;
  todayKey?: string; selectable?: boolean; selected?: boolean; onSelect?: () => void;
};

export default function WorkTodoTaskRow({ task, variant = "day", expanded, onToggleExpand, copied, actions,
  todayKey = localDateKey(), selectable, selected, onSelect }: Props) {
  const { t } = useTranslation("workTodo");
  const tags = splitTags(task.tags || "");
  const hasNotes = !!task.notes.trim();
  return <li className={`work-todo-row wt-task-row${task.pinned ? " is-pinned" : ""}${task.status === "done" ? " is-done" : ""}${variant === "overdue" ? " is-overdue" : ""}${selected ? " is-selected" : ""}`}>
    {selectable && <input type="checkbox" className="wt-select-check" checked={!!selected} onChange={onSelect}
      aria-label={t("selectTask", { title: task.title })} />}
    <div className="work-todo-row-main">
      <div className="wt-task-title-line">
        {task.pinned && <Pin size={11} className="wt-pin" aria-label={t("pinned")} />}
        <button type="button" className={`work-todo-title${task.status === "done" ? " is-done" : ""}`}
          onClick={() => actions.onEdit(task)} title={task.title}>{task.title || t("untitled")}</button>
        {hasNotes && <button type="button" className="wt-row-tool wt-expand" aria-expanded={expanded}
          aria-label={t(expanded ? "hideNotes" : "showNotes")} onClick={onToggleExpand}><ChevronDown size={14} /></button>}
      </div>
      <div className="wt-task-meta">
        <span className={variant === "overdue" ? "wt-date is-overdue" : "wt-date"}>
          {task.workDate || t("colBacklog")}</span>
        {task.status === "done" && <span className="wt-date">{t("completedDate", { date: localDateKeyFromIso(task.doneAt || task.updatedAt) })}</span>}
        {tags.map(tag => <span key={tag} className="work-todo-tag-chip">{tag}</span>)}
      </div>
      {hasNotes && expanded && <pre className="work-todo-notes-preview">{task.notes}</pre>}
    </div>
    <div className="wt-task-tools">
      <button type="button" className="btn btn-secondary btn-small wt-complete-btn"
        onClick={() => actions.onToggleDone(task)}
        aria-label={t(task.status === "done" ? "markIncomplete" : "markComplete", { title: task.title.trim() || t("untitled") })}>
        {task.status === "done" ? <RotateCcw size={13} aria-hidden /> : <Check size={13} aria-hidden />}
        <span>{t(task.status === "done" ? "reopenTask" : "completeTask")}</span>
      </button>
      <WorkTodoTaskMenu task={task} actions={actions} todayKey={todayKey} copied={copied} kind="schedule" />
      <WorkTodoTaskMenu task={task} actions={actions} todayKey={todayKey} copied={copied} kind="more" />
    </div>
  </li>;
}
