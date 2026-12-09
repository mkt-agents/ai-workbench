import type { WorkTask } from "./types";

export type WorkTaskChange = { id: string; updates: Partial<WorkTask> };

/** One immutable transformation for single updates, batches, and exact undo snapshots. */
export function applyWorkTaskChanges(tasks: WorkTask[], changes: WorkTaskChange[], now: string): WorkTask[] {
  const byId = new Map(changes.map(change => [change.id, change.updates]));
  return tasks.map(task => {
    const updates = byId.get(task.id);
    if (!updates) return task;
    const touches = ["title", "notes", "tags", "status", "workDate"].some(key => key in updates);
    const merged = { ...task, ...updates, updatedAt: updates.updatedAt ?? (touches ? now : task.updatedAt) };
    if (!("doneAt" in updates)) {
      if (updates.status === "done" && task.status !== "done") merged.doneAt = now;
      else if (updates.status === "open") merged.doneAt = null;
    }
    return merged;
  });
}
