import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import { Check, Plus, Search, Undo2, X } from "lucide-react";
import { useGlobalStore } from "../core/store";
import type { WorkTask } from "../core/types";
import type { WorkTaskChange } from "../core/workTaskChanges";
import { useConfirm } from "./ConfirmModal";
import WorkTodoList, { type BulkTaskChange } from "./workTodo/WorkTodoList";
import type { TaskDateScope } from "./workTodo/selectors";
import WorkTodoComposer from "./workTodo/WorkTodoComposer";
import WorkTodoEditor, { type WorkTodoTaskInput } from "./workTodo/WorkTodoEditor";
import type { WorkTodoTaskActions } from "./workTodo/WorkTodoTaskRow";
import { localDateKey, taskText, UNDO_MS } from "./workTodo/utils";

type Undo = { text: string } & ({ kind: "delete"; items: WorkTask[] } | { kind: "change"; changes: WorkTaskChange[] });
export default function DraftsManager() {
  const { t, i18n } = useTranslation("workTodo");
  const { t: tNav } = useTranslation("navigation");
  const confirm = useConfirm();
  const [todayKey, setTodayKey] = useState(localDateKey);
  const [dateScope, setDateScope] = useState<TaskDateScope | null>(null);
  const workTasks = useGlobalStore(s => s.workTasks);
  const addWorkTask = useGlobalStore(s => s.addWorkTask);
  const updateWorkTask = useGlobalStore(s => s.updateWorkTask);
  const updateWorkTasks = useGlobalStore(s => s.updateWorkTasks);
  const deleteWorkTask = useGlobalStore(s => s.deleteWorkTask);
  const restoreWorkTasks = useGlobalStore(s => s.restoreWorkTasks);
  const copyToClipboard = useGlobalStore(s => s.invokeCopyToClipboard);
  const [query, setQuery] = useState("");
  const [addedToken, setAddedToken] = useState(0);
  const [editing, setEditing] = useState<WorkTask | null>(null);
  const [creating, setCreating] = useState<WorkTodoTaskInput | null>(null);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [undo, setUndo] = useState<Undo | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const undoTimer = useRef<ReturnType<typeof setTimeout>>();
  const messageTimer = useRef<ReturnType<typeof setTimeout>>();
  const searchRef = useRef<HTMLInputElement>(null);
  const quickRef = useRef<HTMLInputElement>(null);
  const newButtonRef = useRef<HTMLButtonElement>(null);
  const locale = i18n.language || "zh-CN";
  const openCreate = () => setCreating({ title: "", notes: "", tags: "", status: "open", pinned: false,
    workDate: dateScope?.field === "scheduled" ? dateScope.date : todayKey });
  const closeCreate = () => { setCreating(null); window.requestAnimationFrame(() => newButtonRef.current?.focus()); };
  const taskAdded = (workDate: WorkTask["workDate"]) => {
    setQuery("");
    setAddedToken(value => value + 1);
    if (dateScope) setDateScope(workDate ? { date: workDate, field: "scheduled" } : null);
  };
  useEffect(() => {
    // Old view preferences no longer select a separate surface.
    try { localStorage.removeItem("work-todo-view"); } catch { /* UI preference only */ }
  }, []);
  useEffect(() => {
    const tick = () => setTodayKey(localDateKey());
    const visible = () => { if (document.visibilityState === "visible") tick(); };
    document.addEventListener("visibilitychange", visible);
    const timer = window.setInterval(tick, 60_000);
    return () => { document.removeEventListener("visibilitychange", visible); clearInterval(timer); };
  }, []);
  useEffect(() => () => { clearTimeout(undoTimer.current); clearTimeout(messageTimer.current); }, []);
  const showError = (error: string) => {
    setMessage(error); clearTimeout(messageTimer.current);
    messageTimer.current = setTimeout(() => setMessage(null), 5000);
  };
  const offerUndo = (value: Undo) => {
    clearTimeout(undoTimer.current); setMessage(null); setUndo(value);
    undoTimer.current = setTimeout(() => setUndo(null), UNDO_MS);
  };
  const changeTasks = async (tasks: WorkTask[], updates: Partial<WorkTask>, text: string) => {
    const snapshots = tasks.map(task => ({ id: task.id, updates: Object.fromEntries([
      ...Object.keys(updates).map(key => [key, task[key as keyof WorkTask]]),
      ["doneAt", task.doneAt ?? null], ["updatedAt", task.updatedAt],
    ]) as Partial<WorkTask> }));
    await updateWorkTasks(tasks.map(task => ({ id: task.id, updates })));
    offerUndo({ kind: "change", changes: snapshots, text });
  };
  const toggleExpand = useCallback((id: string) => setExpanded(previous => {
    const next = new Set(previous); if (next.has(id)) next.delete(id); else next.add(id); return next;
  }), []);
  const reschedule = async (task: WorkTask, date: string | null) => {
    try { await changeTasks([task], { workDate: date }, t("rescheduledToast", { count: 1 })); }
    catch (error) { showError(String(error)); }
  };
  const actions: WorkTodoTaskActions = {
    onToggleDone: task => {
      void changeTasks([task], { status: task.status === "done" ? "open" : "done" },
        t(task.status === "done" ? "reopenedToast" : "completedToast", { name: task.title }))
        .catch(error => showError(String(error)));
    },
    onReschedule: (task, date) => { void reschedule(task, date); },
    onTogglePin: task => { void updateWorkTask(task.id, { pinned: !task.pinned }).catch(error => showError(String(error))); },
    onEdit: task => setEditing({ ...task }),
    onInsertAiHub: task => { void invoke("open_ai_hub_with_text", { text: taskText(task) }).catch(error => showError(String(error))); },
    onCopy: task => { void copyToClipboard(taskText(task)).then(() => {
      setCopiedId(task.id); window.setTimeout(() => setCopiedId(current => current === task.id ? null : current), 1500);
    }).catch(error => showError(String(error))); },
    onDelete: task => {
      void (async () => {
        if (!await confirm({ title: t("deleteTaskTitle"), message: t("deleteTaskConfirm", { title: task.title }),
          confirmText: t("delete"), icon: "danger" })) return;
        try { await deleteWorkTask(task.id); offerUndo({ kind: "delete", items: [task], text: t("deletedToast", { name: task.title }) }); }
        catch (error) { showError(String(error)); }
      })();
    },
  };
  const bulkChange = async (tasks: WorkTask[], change: BulkTaskChange) => {
    try {
      const affected = "status" in change ? tasks.filter(task => task.status !== change.status) : tasks;
      if (!affected.length) return true;
      await changeTasks(affected, change, t("status" in change ? "batchCompletedToast" : "rescheduledToast", { count: affected.length }));
      return true;
    } catch (error) { showError(String(error)); return false; }
  };
  const undoChange = async () => {
    if (!undo) return;
    const value = undo; clearTimeout(undoTimer.current); setUndo(null);
    try { if (value.kind === "delete") await restoreWorkTasks(value.items); else await updateWorkTasks(value.changes); }
    catch (error) { showError(String(error)); }
  };
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229 || event.ctrlKey || event.metaKey || event.altKey) return;
      const target = event.target as HTMLElement;
      if (["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName) || target.isContentEditable || document.querySelector('.modal-overlay, .wt-task-menu')) return;
      if (event.key === "/") { event.preventDefault(); searchRef.current?.focus(); }
      if (event.key.toLowerCase() === "n") { event.preventDefault(); quickRef.current?.focus(); }
      if (event.key.toLowerCase() === "t") { event.preventDefault(); setDateScope({ date: todayKey, field: "scheduled" }); }
    };
    window.addEventListener("keydown", onKey); return () => window.removeEventListener("keydown", onKey);
  }, [todayKey]);
  return <div className="drafts-page work-todo-page wt-page">
    <header className="work-todo-shell-bar wt-shell">
      <h1 className="work-todo-page-title">{tNav("drafts")}</h1>
      <div className="wt-shell-actions">
        <div className="work-todo-search"><Search size={13} className="work-todo-search-icon" />
          <input ref={searchRef} className="input-field" aria-label={t("search")} placeholder={t("search")} value={query}
            onChange={e => setQuery(e.target.value)} />
          {query && <button type="button" className="snippets-search-clear" aria-label={t("clearSearch")} onClick={() => setQuery("")}><X size={12} /></button>}
        </div>
        <button ref={newButtonRef} type="button" className="btn btn-secondary btn-small wt-new-button" onClick={openCreate}>
          <Plus size={14} />{t("newTask")}</button>
      </div>
    </header>
    <WorkTodoComposer todayKey={todayKey} defaultDate={dateScope?.field === "scheduled" ? dateScope.date : todayKey} inputRef={quickRef}
      onAdd={async (title, workDate, extras) => {
        await addWorkTask({ title, workDate, ...extras, status: "open", pinned: false });
        taskAdded(workDate);
      }} onError={showError} />
    <WorkTodoList todayKey={todayKey} locale={locale} workTasks={workTasks} query={query}
      dateScope={dateScope} onDateScope={setDateScope}
      onClearQuery={() => setQuery("")} copiedId={copiedId} expanded={expanded} onToggleExpand={toggleExpand} actions={actions}
      onCreate={openCreate} addedToken={addedToken} onBulkChange={bulkChange} />
    {creating && <WorkTodoEditor mode="create" task={creating} onSave={async values => {
      await addWorkTask(values);
      taskAdded(values.workDate);
    }} onClose={closeCreate} onError={showError} />}
    {editing && <WorkTodoEditor key={editing.id} task={editing} onSave={async values => {
      const { pinned: _pinned, ...updates } = values;
      await changeTasks([editing], updates, t("savedToast"));
    }} onClose={() => setEditing(null)} onError={showError} />}
    {undo && !message && createPortal(<div className="toast toast-success" role="status"><Check size={16} /><span className="toast-text">{undo.text}</span>
      <button type="button" className="btn btn-secondary btn-small toast-action" onClick={() => void undoChange()}><Undo2 size={12} />{t("undo")}</button></div>, document.body)}
    {message && createPortal(<div className="toast toast-error" role="alert"><X size={16} />{message}</div>, document.body)}
  </div>;
}
