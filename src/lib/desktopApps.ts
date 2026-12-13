/**
 * Registry for desktop apps hosted inside the workbench window.
 *
 * A desktop app has no embeddable URL (DeepSeek Harness desktop draws through
 * a private Chromium scheme), so the backend adopts the app's own
 * top-level window instead. Everything it needs to do that is here: the window's
 * image name, and a way to find the executable when the app is not running.
 */
import type { DesktopRunningApp, InstalledAppInfo } from "../core/types";

export interface DesktopAppDef {
  id: string;
  /** Built-ins translate through `desktopApps.providers.<key>`. */
  labelKey?: string;
  /** Custom entries carry their own display label. */
  label?: string;
  /** Window image name, without the `.exe` suffix. */
  processName: string;
  /** Display-name substrings used to locate the executable, lowercased. */
  matchNames: string[];
  /** Extra switches used when we have to launch the app ourselves. */
  args?: string[];
  /** Absolute executable path, when known. */
  exePath?: string;
  custom?: boolean;
}

/** Apps offered out of the box. An Electron shell with its own frame. */
export const BUILTIN_DESKTOP_APPS: DesktopAppDef[] = [
  {
    id: "dsh-desktop",
    labelKey: "providers.dsh",
    processName: "DeepSeek Harness",
    matchNames: ["deepseek harness"],
  },
];

/** localStorage key for the apps the user added by picking an .exe. */
const CUSTOM_APPS_KEY = "desktop-embed-apps";

/**
 * Notified once per failed write. Storage can be full or blocked (private
 * mode, policy); every save used to swallow that, so config silently vanished
 * between restarts. The page registers a listener and says it out loud.
 */
type StorageFailureListener = () => void;
let storageFailureListener: StorageFailureListener | null = null;

export function onStorageFailure(listener: StorageFailureListener | null): void {
  storageFailureListener = listener;
}

function notifyStorageFailure(): void {
  try {
    storageFailureListener?.();
  } catch {
    /* a broken listener must not break the save path */
  }
}

/** SetItem that reports failure instead of pretending it did not happen. */
function writeStorage(key: string, value: string): void {
  try {
    localStorage.setItem(key, value);
  } catch (err) {
    console.error("desktopApps: storage write failed", key, err);
    notifyStorageFailure();
  }
}

export function loadCustomApps(): DesktopAppDef[] {
  try {
    const raw = localStorage.getItem(CUSTOM_APPS_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const apps = parsed
      .filter(
        (item): item is DesktopAppDef =>
          !!item &&
          typeof item === "object" &&
          typeof (item as DesktopAppDef).processName === "string" &&
          typeof (item as DesktopAppDef).id === "string"
      )
      .map((item) => ({ ...item, custom: true }));
    // Legacy ASCII slugs could assign several different processes the same
    // tab. Keep the first ID (and its saved settings); repair only shadows.
    const taken = new Set(BUILTIN_DESKTOP_APPS.map(app => app.id));
    const reserved = new Set(apps.map(app => app.id));
    for (const app of apps) {
      if (taken.has(app.id)) {
        const base = appIdForProcess(app.processName);
        let id = base, suffix = 1;
        while (taken.has(id) || reserved.has(id)) id = `${base}:${suffix++}`;
        app.id = id;
      }
      taken.add(app.id);
    }
    return apps;
  } catch {
    return [];
  }
}

export function saveCustomApps(apps: DesktopAppDef[]): void {
  writeStorage(CUSTOM_APPS_KEY, JSON.stringify(apps.filter((a) => a.custom)));
}

/** `D:\apps\Foo Bar\foo.exe` → `foo`. The image name is what tasklist shows. */
export function processNameFromExe(exePath: string): string {
  const file = exePath.split(/[\\/]/).pop() ?? exePath;
  return file.replace(/\.exe$/i, "");
}

/** Executable for `app`: an explicit path wins, else the first scan hit. */
export function matchExe(app: DesktopAppDef, installed: InstalledAppInfo[]): string | null {
  // A path the user pointed at explicitly beats both the entry and the scan:
  // this is what makes "choose program" work for a built-in app whose
  // executable lives somewhere the scanner did not look.
  const override = loadExePath(app.id);
  if (override) return override;
  if (app.exePath) return app.exePath;
  const needles = app.matchNames.length > 0 ? app.matchNames : [app.processName.toLowerCase()];
  const hit = installed.find((candidate) => {
    const display = candidate.display_name.toLowerCase();
    return needles.some((needle) => needle.length > 0 && display.includes(needle));
  });
  return hit?.exe_path ?? null;
}

/** localStorage key for "I chose this .exe for this app" overrides. */
const EXE_PATHS_KEY = "desktop-embed-exe-paths";

/** In-memory mirror: `matchExe` runs on every tab render. */
let exePathsCache: Record<string, string> | null = null;

function readExePaths(): Record<string, string> {
  if (exePathsCache) return exePathsCache;
  try {
    const raw = localStorage.getItem(EXE_PATHS_KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : null;
    exePathsCache =
      parsed && typeof parsed === "object" && !Array.isArray(parsed)
        ? (parsed as Record<string, string>)
        : {};
  } catch {
    exePathsCache = {};
  }
  return exePathsCache;
}

export function loadExePath(id: string): string | null {
  const path = readExePaths()[id];
  return typeof path === "string" && path.trim() ? path : null;
}

export function saveExePath(id: string, path: string): void {
  const next = { ...readExePaths(), [id]: path };
  exePathsCache = next;
  writeStorage(EXE_PATHS_KEY, JSON.stringify(next));
}

/**
 * localStorage key for "this app's window is owned by *that* image name".
 *
 * The process name an app starts with is derived from its `.exe` file name, but
 * launchers and repackaged Electron builds frequently hand the window to a
 * differently named binary (`App.exe` → `App-bin.exe`). Resolving the real name
 * once and remembering it here is what makes "start" find the window next time.
 */
const PROCESS_NAMES_KEY = "desktop-embed-process-names";

let processNamesCache: Record<string, string> | null = null;

export function loadProcessNames(): Record<string, string> {
  if (processNamesCache) return processNamesCache;
  try {
    const raw = localStorage.getItem(PROCESS_NAMES_KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : null;
    processNamesCache =
      parsed && typeof parsed === "object" && !Array.isArray(parsed)
        ? (parsed as Record<string, string>)
        : {};
  } catch {
    processNamesCache = {};
  }
  return processNamesCache;
}

export function saveProcessName(id: string, processName: string): void {
  const next = { ...loadProcessNames(), [id]: processName };
  processNamesCache = next;
  writeStorage(PROCESS_NAMES_KEY, JSON.stringify(next));
}

/** localStorage key for the app the page last had selected. */
const ACTIVE_APP_KEY = "desktop-embed-active";

/**
 * The tab to land on. The page used to always open on the first built-in app,
 * which is why switching to anything else meant one click every visit.
 */
export function loadActiveId(fallback: string): string {
  try {
    const raw = localStorage.getItem(ACTIVE_APP_KEY);
    return raw && raw.trim() ? raw : fallback;
  } catch {
    return fallback;
  }
}

export function saveActiveId(id: string): void {
  writeStorage(ACTIVE_APP_KEY, id);
}

/** localStorage key for the slot layout: single pane or side-by-side. */
const SPLIT_VIEW_KEY = "desktop-embed-split";
const SPLIT_RATIO_KEY = "desktop-embed-split-ratio";

export function loadSplitRatio(): number {
  try {
    const value = Number(localStorage.getItem(SPLIT_RATIO_KEY) ?? 0.5);
    return Number.isFinite(value) ? Math.max(0.3, Math.min(0.7, value)) : 0.5;
  } catch { return 0.5; }
}

export function saveSplitRatio(value: number): void {
  writeStorage(SPLIT_RATIO_KEY, String(Math.max(0.3, Math.min(0.7, value))));
}

/** localStorage key for the tab strip order (list of app ids, best effort). */
const TAB_ORDER_KEY = "desktop-embed-tab-order";

/** The order the user dragged the tabs into. Unknown ids just sort last. */
export function loadTabOrder(): string[] {
  try {
    const raw = localStorage.getItem(TAB_ORDER_KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : null;
    return Array.isArray(parsed) ? parsed.filter((id): id is string => typeof id === "string") : [];
  } catch {
    return [];
  }
}

export function saveTabOrder(ids: string[]): void {
  writeStorage(TAB_ORDER_KEY, JSON.stringify(ids));
}

export function loadSplitView(): boolean {
  try {
    return localStorage.getItem(SPLIT_VIEW_KEY) === "1";
  } catch {
    return false;
  }
}

export function saveSplitView(split: boolean): void {
  writeStorage(SPLIT_VIEW_KEY, split ? "1" : "0");
}

/** localStorage key for the app parked in the secondary (side-by-side) slot. */
const SLOT_B_KEY = "desktop-embed-slot-b";

export function loadSlotBId(): string {
  try {
    return localStorage.getItem(SLOT_B_KEY) ?? "";
  } catch {
    return "";
  }
}

export function saveSlotBId(id: string): void {
  writeStorage(SLOT_B_KEY, id);
}

const ACTIVE_PANE_SIDE_KEY = "desktop-embed-active-pane-side";
export type DesktopPaneSide = "left" | "right";

export function loadActivePaneSide(): DesktopPaneSide {
  try {
    return localStorage.getItem(ACTIVE_PANE_SIDE_KEY) === "right" ? "right" : "left";
  } catch {
    return "left";
  }
}

export function saveActivePaneSide(side: DesktopPaneSide): void {
  writeStorage(ACTIVE_PANE_SIDE_KEY, side);
}

/** Cached Start Menu / Desktop shortcuts so the library opens instantly. */
const INSTALLED_SHORTCUTS_CACHE_KEY = "desktop-embed-installed-shortcuts";
/** Cached full registry scan — only filled after the user asks for “all programs”. */
const INSTALLED_ALL_CACHE_KEY = "desktop-embed-installed-all";
/** Recently opened / added app ids (tab strip order of use). */
const RECENT_APPS_KEY = "desktop-embed-recent";
const RECENT_APPS_MAX = 8;

function readInstalledList(key: string): InstalledAppInfo[] {
  try {
    const raw = localStorage.getItem(key);
    const parsed: unknown = raw ? JSON.parse(raw) : null;
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(
      (item): item is InstalledAppInfo =>
        !!item &&
        typeof item === "object" &&
        typeof (item as InstalledAppInfo).exe_path === "string" &&
        typeof (item as InstalledAppInfo).display_name === "string"
    );
  } catch {
    return [];
  }
}

export function loadInstalledShortcutsCache(): InstalledAppInfo[] {
  return readInstalledList(INSTALLED_SHORTCUTS_CACHE_KEY);
}

export function saveInstalledShortcutsCache(list: InstalledAppInfo[]): void {
  writeStorage(INSTALLED_SHORTCUTS_CACHE_KEY, JSON.stringify(list));
}

export function loadInstalledAllCache(): InstalledAppInfo[] {
  return readInstalledList(INSTALLED_ALL_CACHE_KEY);
}

export function saveInstalledAllCache(list: InstalledAppInfo[]): void {
  writeStorage(INSTALLED_ALL_CACHE_KEY, JSON.stringify(list));
}

export function loadRecentAppIds(): string[] {
  try {
    const raw = localStorage.getItem(RECENT_APPS_KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : null;
    return Array.isArray(parsed)
      ? parsed.filter((id): id is string => typeof id === "string" && id.trim().length > 0)
      : [];
  } catch {
    return [];
  }
}

/** Remember an app as recently used; newest first, capped. */
export function pushRecentAppId(id: string): string[] {
  const clean = id.trim();
  if (!clean) return loadRecentAppIds();
  const next = [clean, ...loadRecentAppIds().filter((item) => item !== clean)].slice(
    0,
    RECENT_APPS_MAX
  );
  writeStorage(RECENT_APPS_KEY, JSON.stringify(next));
  return next;
}

/**
 * Stable id for an app derived from its process name, so the same app added
 * twice (from the installed list, then from the running list) is one entry.
 */
export function appIdForProcess(processName: string): string {
  // IDs are stored as strings and used as React keys, not as path segments.
  // A separate namespace also avoids collisions with pre-existing proc-* IDs.
  return `process:${processName.trim().toLowerCase()}`;
}

/** True when `processName` is already one of `apps` (case-insensitive). */
export function hasProcess(apps: DesktopAppDef[], processName: string): boolean {
  const needle = processName.trim().toLowerCase();
  return apps.some((app) => app.processName.trim().toLowerCase() === needle);
}

/** Drop duplicates by process name, keeping the first (built-ins stay first). */
export function dedupeApps(apps: DesktopAppDef[]): DesktopAppDef[] {
  const seen = new Set<string>();
  return apps.filter((app) => {
    const key = app.processName.trim().toLowerCase();
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

/** An app entry for something the user picked out of an installed-app scan. */
export function appFromInstalled(info: InstalledAppInfo): DesktopAppDef {
  const processName = processNameFromExe(info.exe_path);
  return {
    id: appIdForProcess(processName),
    label: info.display_name || processName,
    processName,
    matchNames: [info.display_name.toLowerCase(), processName.toLowerCase()].filter(Boolean),
    exePath: info.exe_path,
    custom: true,
  };
}

/**
 * An app entry for a window that is running right now. The window title is
 * a document name ("notes - Cursor"), so it is used only as a fallback label —
 * the process name is what the user recognises in a list of apps.
 */
export function appFromRunningApp(running: DesktopRunningApp): DesktopAppDef {
  const processName = running.processName.trim();
  return {
    id: appIdForProcess(processName),
    label: processName,
    processName,
    matchNames: [processName.toLowerCase()],
    exePath: running.exePath ?? undefined,
    custom: true,
  };
}

/**
 * Win32 COLORREF (`0x00BBGGRR`) for the reactivate veil, from the live
 * `--float-bar-bg` token. Falls back to glass warm charcoal `#2b2a27`.
 */
export function floatBarVeilBgr(): number {
  const raw = getComputedStyle(document.documentElement)
    .getPropertyValue("--float-bar-bg")
    .trim();
  const hex = raw.startsWith("#") ? raw.slice(1) : "";
  const full =
    hex.length === 3
      ? hex
          .split("")
          .map((c) => c + c)
          .join("")
      : hex.length >= 6
        ? hex.slice(0, 6)
        : "2b2a27";
  const r = Number.parseInt(full.slice(0, 2), 16);
  const g = Number.parseInt(full.slice(2, 4), 16);
  const b = Number.parseInt(full.slice(4, 6), 16);
  if ([r, g, b].some((n) => Number.isNaN(n))) return 0x0027_2a_2b;
  return r | (g << 8) | (b << 16);
}
