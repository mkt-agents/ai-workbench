import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { AlertTriangle, CalendarDays, CheckCircle2, ChevronDown, Inbox, ListChecks, ListTodo, Target, X } from "lucide-react";
import type { WorkTask } from "../../core/types";
import WorkTodoTaskRow, { type WorkTodoTaskActions } from "./WorkTodoTaskRow";
import WorkTodoSummary from "./WorkTodoSummary";
import { taskListGroups, type TaskListFilter, type TaskDateScope } from "./selectors";
import { shiftDateKey } from "./utils";

export type BulkTaskChange = { workDate: string | null } | { status: "done" };
const FILTERS: TaskListFilter[] = ["open", "today", "overdue", "backlog", "scheduled", "done"];
const ICONS = { open: ListTodo, today: Target, overdue: AlertTriangle, backlog: Inbox, scheduled: CalendarDays, done: CheckCircle2 };

type Props = {
  todayKey: string; locale: string; workTasks: WorkTask[]; query: string; onClearQuery: () => void;
  copiedId: string | null; expanded: Set<string>; onToggleExpand: (id: string) => void;
  actions: WorkTodoTaskActions; onCreate: () => void;
  dateScope: TaskDateScope | null; onDateScope: (scope: TaskDateScope | null) => void;
  onBulkChange: (tasks: WorkTask[], change: BulkTaskChange) => Promise<boolean>;
  addedToken: number;
};

export default function WorkTodoList({ todayKey, locale, workTasks, query, onClearQuery, copiedId,
  expanded, onToggleExpand, actions, dateScope, onDateScope, onCreate, onBulkChange, addedToken }: Props) {
  const { t } = useTranslation("workTodo");
  const [filter, setFilter] = useState<TaskListFilter>("open");
  const [selecting, setSelecting] = useState(false);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const [batchDate, setBatchDate] = useState(todayKey);
  useEffect(() => {
    if (addedToken) { setFilter("open"); setSelected(new Set()); setSelecting(false); }
  }, [addedToken]);
  useEffect(() => {
    if (dateScope) setFilter(dateScope.field === "completed" ? "done" : "open");
    setSelected(new Set());
  }, [dateScope]);
  const activeFilter = dateScope?.field === "completed" ? "done" : filter;
  const groups = useMemo(() => taskListGroups(workTasks, todayKey, activeFilter, query, dateScope?.date, dateScope?.field),
    [workTasks, todayKey, activeFilter, query, dateScope]);
  const counts = useMemo(() => {
    // Category shortcuts leave the date scope; their counts describe that destination.
    const all = taskListGroups(workTasks, todayKey, "open", query);
    const scopedOpen = dateScope?.field === "completed" ? all
      : taskListGroups(workTasks, todayKey, "open", query, dateScope?.date);
    return Object.fromEntries([...all.map(g => [g.id, g.tasks.length]),
      ["open", scopedOpen.reduce((n, g) => n + g.tasks.length, 0)],
      ["done", taskListGroups(workTasks, todayKey, "done", query, dateScope?.date, dateScope?.field)[0].tasks.length]]);
  }, [workTasks, todayKey, query, dateScope]);
  const visible = groups.flatMap(g => g.tasks);
  // Always intersect selection with the live result, including after external updates.
  const chosen = visible.filter(task => selected.has(task.id));
  const changeFilter = (next: TaskListFilter) => {
    setFilter(next); setSelected(new Set());
    if ((next !== "done" && next !== "open") || (next === "open" && dateScope?.field === "completed")) onDateScope(null);
  };
  const selectDate = (date: string) => {
    setFilter("open");
    setSelected(new Set());
    onDateScope(date ? { date, field: "scheduled" } : null);
  };
  const showAll = () => { onDateScope(null); setFilter("open"); setSelected(new Set()); };
  const dateLabel = dateScope ? t(dateScope.field === "completed" ? "completedOn" : "scheduledOn", { date: dateScope.date }) : "";
  const batch = async (change: BulkTaskChange) => {
    if (busy || !chosen.length) return;
    setBusy(true);
    try {
      if (await onBulkChange(chosen, change)) { setSelected(new Set()); setSelecting(false); }
    }
    finally { setBusy(false); }
  };
  const toggle = (id: string) => setSelected(previous => {
    const next = new Set(previous); if (next.has(id)) next.delete(id); else next.add(id); return next;
  });
  return <div className="wt-list-layout">
    <main className="wt-list-main">
      <nav className="wt-filters" aria-label={t("taskFilters")}>
        {FILTERS.map(id => <button key={id} type="button" aria-pressed={activeFilter === id}
          className={`wt-filter${activeFilter === id ? " is-active" : ""}${id === "overdue" && counts.overdue ? " is-warning" : ""}`}
          onClick={() => changeFilter(id)}>{t(`filter.${id}`)}<span>{counts[id] || 0}</span></button>)}
      </nav>
      <div className="wt-date-filter" role="group" aria-label={t("filterDate")}>
        <span className="wt-date-filter-label"><CalendarDays size={13} />{t("filterDate")}</span>
        <button type="button" className="wt-text-button" aria-pressed={dateScope?.date === todayKey && dateScope.field === "scheduled"}
          onClick={() => selectDate(todayKey)}>{t("goToday")}</button>
        <button type="button" className="wt-text-button" aria-pressed={dateScope?.date === shiftDateKey(todayKey, 1) && dateScope.field === "scheduled"}
          onClick={() => selectDate(shiftDateKey(todayKey, 1))}>{t("tomorrow")}</button>
        <input type="date" className="input-field" aria-label={t("filterScheduledDate")}
          value={dateScope?.field === "scheduled" ? dateScope.date : ""} onChange={e => selectDate(e.target.value)} />
        {dateScope && <button type="button" className="wt-text-button" onClick={showAll}><X size={12} />{t("clearDate")}</button>}
      </div>
      <div className="wt-list-toolbar">
        <span>{dateScope ? dateLabel : query ? t("matchedTasks", { count: visible.length }) : t("listHint")}</span>
        <button type="button" className="btn btn-secondary btn-small wt-batch-toggle" disabled={busy}
          aria-pressed={selecting} aria-expanded={selecting} aria-controls="wt-batch-actions"
          onClick={() => { setSelecting(v => !v); setSelected(new Set()); }}>
          {selecting ? <X size={14} aria-hidden /> : <ListChecks size={14} aria-hidden />}
          {t(selecting ? "cancelSelection" : "batchSelect")}
        </button>
      </div>
      {selecting && <div id="wt-batch-actions" className="wt-batch-bar" aria-label={t("batchActions")}>
        <label><input type="checkbox" disabled={busy || !visible.length} aria-label={t("selectAll")}
          checked={!!visible.length && chosen.length === visible.length}
          onChange={e => setSelected(e.target.checked ? new Set(visible.map(x => x.id)) : new Set())} />{t("selectedCount", { count: chosen.length })}</label>
        <button type="button" className="btn btn-secondary btn-small" disabled={busy || !chosen.length}
          onClick={() => void batch({ workDate: todayKey })}>{t("goToday")}</button>
        <button type="button" className="btn btn-secondary btn-small" disabled={busy || !chosen.length}
          onClick={() => void batch({ workDate: shiftDateKey(todayKey, 1) })}>{t("tomorrow")}</button>
        <input type="date" className="input-field" aria-label={t("batchDate")} value={batchDate} disabled={busy}
          onChange={e => setBatchDate(e.target.value)} />
        <button type="button" className="btn btn-secondary btn-small" disabled={busy || !chosen.length || !batchDate}
          onClick={() => void batch({ workDate: batchDate })}>{t("applyDate")}</button>
        <button type="button" className="btn btn-secondary btn-small" disabled={busy || !chosen.length}
          onClick={() => void batch({ workDate: null })}>{t("colBacklog")}</button>
        <button type="button" className="btn btn-secondary btn-small" disabled={busy || !chosen.some(x => x.status === "open")}
          onClick={() => void batch({ status: "done" })}>{t("completeSelected")}</button>
      </div>}
      <div className="wt-list-scroll work-todo-scroll">
        {!visible.length && !query && dateScope && <div className="wt-empty"><CalendarDays size={26} />
          <h3>{t("emptyDate")}</h3><p>{dateLabel}</p>
          <button type="button" className="wt-text-button" onClick={onCreate}>{t("dashQuickAdd")}</button>
          <button type="button" className="wt-text-button" onClick={showAll}>{t("clearDate")}</button></div>}
        {visible.length === 0 && query ? <div className="wt-empty">
          <ListTodo size={26} /><h3>{t("noMatch")}</h3><button type="button" className="wt-text-button" onClick={onClearQuery}>{t("clearSearch")}</button>
          {dateScope && <button type="button" className="wt-text-button" onClick={showAll}>{t("clearDate")}</button>}
        </div> : groups.map(group => {
          if (!visible.length && dateScope) return null;
          if (!group.tasks.length && activeFilter === "open" && (dateScope || group.id !== "today")) return null;
          const Icon = ICONS[group.id];
          return <section key={group.id} className={`wt-group is-${group.id}`} aria-label={t(`filter.${group.id}`)}>
            <header className="wt-group-head"><Icon size={15} /><h2>{t(`filter.${group.id}`)}</h2>
              <span className="wt-group-count">{group.tasks.length}</span>
              {group.id === "overdue" && group.tasks.length > 0 && <span className="wt-group-hint">{t("overdueHint")}</span>}
              {group.id === "today" && <button type="button" className="wt-text-button" onClick={onCreate}>+ {t("add")}</button>}
            </header>
            {!group.tasks.length ? <div className="wt-empty is-inline"><p>{t(group.id === "today" ? "todayUnplanned" : "emptyFilter")}</p>
              {group.id !== "done" && <button type="button" className="wt-text-button" onClick={onCreate}>{t("dashQuickAdd")}</button>}</div>
              : <ul className="work-todo-list wt-task-list">{group.tasks.map(task => <WorkTodoTaskRow key={task.id} task={task}
                variant={group.id === "overdue" ? "overdue" : group.id === "backlog" ? "backlog" : "day"}
                todayKey={todayKey} expanded={expanded.has(task.id)} onToggleExpand={() => onToggleExpand(task.id)}
                copied={copiedId === task.id} actions={actions} selectable={selecting && !busy} selected={selected.has(task.id)} onSelect={() => toggle(task.id)} />)}</ul>}
          </section>;
        })}
        <details className="wt-shortcuts"><summary><ChevronDown size={12} />{t("keyboardShortcuts")}</summary><p>{t("keyboardHints")}</p></details>
      </div>
    </main>
    <WorkTodoSummary todayKey={todayKey} locale={locale} workTasks={workTasks} selectedDate={dateScope?.field === "scheduled" ? dateScope.date : ""}
      onDate={date => { setFilter("open"); setSelected(new Set()); onDateScope({ date, field: "scheduled" }); }}
      onCompletedDate={date => { setFilter("done"); setSelected(new Set()); onDateScope({ date, field: "completed" }); }} />
  </div>;
}
