import type { DesktopRunningApp, InstalledAppInfo } from "../../core/types";
import { processNameFromExe, type DesktopAppDef } from "../../lib/desktopApps";

export type AppPhase = "checking" | "idle" | "running" | "attached" | "launching" | "polling" | "returning" | "closing" | "missing" | "error";
export const processKey = (name: string) => name.trim().toLowerCase();
export const isWaiting = (phase: AppPhase) => phase === "launching" || phase === "polling";

/** An interrupted launch is re-probed on return, never restored as a live task. */
export function parkedPhase(phase: AppPhase): AppPhase {
  return isWaiting(phase) || phase === "returning" ? "idle" : phase;
}

export function clampSplitRatio(value: number): number {
  return Number.isFinite(value) ? Math.min(0.7, Math.max(0.3, value)) : 0.5;
}

export interface DirectoryRow {
  key: string;
  app?: DesktopAppDef;
  installed?: InstalledAppInfo;
  running?: DesktopRunningApp;
  processName: string;
}

/** One identity for rendering, searching and keyboard selection, including launcher aliases. */
export function buildDirectory(
  apps: DesktopAppDef[], installed: InstalledAppInfo[], running: DesktopRunningApp[],
  overrides: Record<string, string> = {},
): DirectoryRow[] {
  const rows: DirectoryRow[] = [];
  const byProcess = new Map<string, DirectoryRow>();
  for (const app of apps) {
    const row = { key: app.id, app, processName: overrides[app.id] ?? app.processName };
    rows.push(row);
    byProcess.set(processKey(app.processName), row);
    byProcess.set(processKey(row.processName), row);
  }
  for (const item of running) {
    const key = processKey(item.processName);
    if (!key) continue;
    const row = byProcess.get(key);
    if (row) row.running ??= item;
    else {
      const next = { key: `process:${key}`, processName: item.processName, running: item };
      rows.push(next);
      byProcess.set(key, next);
    }
  }
  for (const info of installed) {
    if (!info.exe_path) continue;
    const name = processNameFromExe(info.exe_path);
    const key = processKey(name);
    if (!key) continue;
    const row = byProcess.get(key);
    if (row) row.installed ??= info;
    else {
      const next = { key: `process:${key}`, processName: name, installed: info };
      rows.push(next);
      byProcess.set(key, next);
    }
  }
  return rows;
}
