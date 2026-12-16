import type { Theme } from "@tauri-apps/api/window";
import type { AppTheme } from "../core/types";

export const APP_THEMES: readonly AppTheme[] = ["silver", "light", "dark", "system"];
export const DEFAULT_THEME = "light";

function resolveTheme(theme: string | null | undefined): AppTheme | null {
  if (theme === "ice" || theme === "glass") return DEFAULT_THEME;
  return APP_THEMES.find(id => id === theme) ?? null;
}

export function normalizeAppTheme(theme: string | null | undefined): AppTheme {
  return resolveTheme(theme) ?? DEFAULT_THEME;
}

/**
 * Map app themes to the native window chrome theme (Windows title bar only
 * knows light/dark). `null` = follow OS.
 */
export function toNativeTheme(theme: AppTheme): Theme | null {
  const next = normalizeAppTheme(theme);
  if (next === "system") return null;
  return next === "dark" || next === "silver" ? "dark" : "light";
}

/** Sync the current window's native title-bar theme (no-op outside Tauri). */
export async function syncNativeWindowTheme(theme: AppTheme): Promise<void> {
  try {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().setTheme(toNativeTheme(theme));
  } catch {
    /* browser / permission / unsupported */
  }
}

/** Apply theme to the current document (each Tauri webview has its own). */
export function applyDocumentTheme(theme: AppTheme): void {
  const next = normalizeAppTheme(theme);
  if (next === "system") {
    document.documentElement.removeAttribute("data-theme");
  } else {
    document.documentElement.setAttribute("data-theme", next);
  }
  void syncNativeWindowTheme(next);
}

const SETTINGS_STORAGE_KEY = "workbench-settings";

/** Read persisted theme from localStorage (cross-window sync for AI Hub). */
export function readPersistedTheme(): AppTheme | null {
  try {
    const raw = localStorage.getItem(SETTINGS_STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as { state?: { settings?: { theme?: string } } };
    return resolveTheme(parsed?.state?.settings?.theme);
  } catch {
    /* ignore */
  }
  return null;
}

export const APP_THEME_CHANGED_EVENT = "app-theme-changed";
