import type { WorkTask } from "../../core/types";
import {
  bucketTask,
  localDateKeyFromIso,
  shiftDateKey,
  taskSort,
} from "./utils";

export function matchesTaskQuery(task: WorkTask, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  return (
    task.title.toLowerCase().includes(q) ||
    task.notes.toLowerCase().includes(q) ||
    (task.tags || "").toLowerCase().includes(q)
  );
}

export type TaskListFilter = "open" | "today" | "overdue" | "backlog" | "scheduled" | "done";
export type TaskListGroup = { id: Exclude<TaskListFilter, "open">; tasks: WorkTask[] };
export type TaskDateField = "scheduled" | "completed";
export type TaskDateScope = { date: string; field: TaskDateField };

/** The actionable list is exhaustive, including completed history when requested. */
export function taskListGroups(
  tasks: WorkTask[], todayKey: string, filter: TaskListFilter, query = "",
  date = "", dateField: TaskDateField = "scheduled"
): TaskListGroup[] {
  const ids: TaskListGroup["id"][] = filter === "open"
    ? ["overdue", "today", "backlog", "scheduled"] : [filter];
  return ids.map(id => ({
    id,
    tasks: tasks.filter(task => bucketTask(task, todayKey) === id && matchesTaskQuery(task, query)
      && (!date || (dateField === "completed"
        ? task.status === "done" && localDateKeyFromIso(task.doneAt || task.updatedAt) === date
        : task.workDate === date)))
      .sort((a, b) => {
        if (id === "done") return (b.doneAt || b.updatedAt).localeCompare(a.doneAt || a.updatedAt);
        if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;
        if (id === "overdue" || id === "scheduled") {
          const byDate = (a.workDate || "").localeCompare(b.workDate || "");
          if (byDate) return byDate;
        }
        return taskSort(a, b);
      }),
  }));
}

export function openCountByDate(tasks: WorkTask[]): Map<string, number> {
  const map = new Map<string, number>();
  for (const t of tasks) {
    if (t.status !== "open" || !t.workDate) continue;
    map.set(t.workDate, (map.get(t.workDate) ?? 0) + 1);
  }
  return map;
}

export type DashboardCounts = {
  openTotal: number;
  todayOpen: number;
  todayDone: number;
  todayTotal: number;
  backlog: number;
  overdue: number;
};

export function countsForDashboard(tasks: WorkTask[], todayKey: string): DashboardCounts {
  let openTotal = 0;
  let todayOpen = 0;
  let todayDone = 0;
  let backlog = 0;
  let overdue = 0;
  for (const t of tasks) {
    if (t.status === "open") {
      openTotal += 1;
      if (t.workDate == null) backlog += 1;
      else if (t.workDate === todayKey) todayOpen += 1;
      else if (t.workDate < todayKey) overdue += 1;
    } else {
      const doneDay = localDateKeyFromIso(t.doneAt || t.updatedAt);
      if (doneDay === todayKey) todayDone += 1;
    }
  }
  return {
    openTotal,
    todayOpen,
    todayDone,
    todayTotal: todayOpen + todayDone,
    backlog,
    overdue,
  };
}

/** Local-date buckets of completions for the last `days` days ending today. */
export function completedInRange(
  tasks: WorkTask[],
  todayKey: string,
  days: number
): { date: string; count: number }[] {
  const start = shiftDateKey(todayKey, -(days - 1));
  const counts = new Map<string, number>();
  for (let i = 0; i < days; i++) {
    counts.set(shiftDateKey(start, i), 0);
  }
  for (const t of tasks) {
    if (t.status !== "done" || !t.doneAt) continue;
    const day = localDateKeyFromIso(t.doneAt);
    if (!counts.has(day)) continue;
    counts.set(day, (counts.get(day) ?? 0) + 1);
  }
  return Array.from(counts.entries()).map(([date, count]) => ({ date, count }));
}

export function sumCompletedInRange(
  tasks: WorkTask[],
  todayKey: string,
  days: number
): number {
  return completedInRange(tasks, todayKey, days).reduce((n, d) => n + d.count, 0);
}
