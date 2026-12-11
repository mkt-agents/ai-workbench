import type { ImAccount, ImConnector, ImProfile, ImProfileApplication } from "./types";

export type ProfilePane = "common" | "resources" | "answers" | "advanced";
export interface ProfileSession {
  draft: ImProfile; baseline: ImProfile; pane: ProfilePane; jobs: string;
  scroll: Partial<Record<ProfilePane, number>>;
  application?: ImProfileApplication | null;
}
function stable(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(stable);
  if (value && typeof value === "object") return Object.fromEntries(Object.entries(value).sort(([a], [b]) => a.localeCompare(b)).map(([key, item]) => [key, stable(item)]));
  return value;
}
export function profileContent(profile: ImProfile): string {
  const { revision: _revision, ...content } = profile;
  return JSON.stringify(stable(content));
}
export function runtimeChanged(before: ImProfile, after: ImProfile): boolean {
  return profileContent({ ...before, name: "" }) !== profileContent({ ...after, name: "" });
}
export function requiresFullConfirmation(before: ImProfile, after: ImProfile): boolean {
  return after.config.permission === "full" && (!before.revision || before.config.permission !== "full");
}
export function retainApplication(previous: ImProfileApplication | null, next: ImProfileApplication, applied: boolean): ImProfileApplication {
  return !applied && previous?.failed.length ? previous : next;
}
export function validJobs(value: string): boolean {
  return /^\d+$/.test(value) && Number(value) >= 1 && Number(value) <= 32;
}
export function selectConnector(ids: string[], id: string, connectors: ImConnector[]): string[] {
  const selected = connectors.find(item => item.id === id);
  if (!selected) return [...new Set([...ids, id])];
  return [...ids.filter(existingId => {
    const existing = connectors.find(item => item.id === existingId);
    return !existing || existing.kind !== selected.kind || existing.kind === "notification" && (existing.config.service || "wecom") !== (selected.config.service || "wecom");
  }), id];
}
export interface ProfileFilters { search: string; engine: string; usage: string }
export function filterProfiles(profiles: ImProfile[], accounts: ImAccount[], filters: ProfileFilters, modelNames: Record<string, string> = {}): ImProfile[] {
  const query = filters.search.trim().toLocaleLowerCase();
  return profiles.filter(profile => {
    const users = accounts.filter(account => account.profileId === profile.id);
    const model = profile.config.engine === "dsh" ? profile.config.dshModel : modelNames[profile.config.tianjiModel || ""];
    return (!filters.engine || profile.config.engine === filters.engine)
      && (!filters.usage || (filters.usage === "used" ? users.length > 0 : users.length === 0))
      && [profile.name, profile.config.repoPath, profile.config.dshModel, profile.config.tianjiModel, model, ...users.map(account => account.name)].join(" ").toLocaleLowerCase().includes(query);
  });
}
const sessions = new Map<string, ProfileSession>();
export const editorMemory = {
  put: (session: ProfileSession) => { sessions.set(session.draft.id, structuredClone(session)); },
  get: (id: string): ProfileSession | undefined => { const session = sessions.get(id); return session && structuredClone(session); },
  clear: (id: string) => { sessions.delete(id); },
};
export const profileListMemory: ProfileFilters = { search: "", engine: "", usage: "" };

let leaveGuard: (() => Promise<boolean>) | null = null;
let navigationCheck: Promise<boolean> | null = null;
let managePass = false;
export function registerProfileLeaveGuard(guard: () => Promise<boolean>) { leaveGuard = guard; return () => { if (leaveGuard === guard) leaveGuard = null; }; }
export function preserveProfileNavigation() { managePass = true; }
export async function allowProfileNavigation() {
  if (managePass) { managePass = false; return true; }
  if (navigationCheck) return navigationCheck;
  const check = leaveGuard ? leaveGuard() : Promise.resolve(true);
  navigationCheck = check;
  try { return await check; } finally { if (navigationCheck === check) navigationCheck = null; }
}
export function setProfileLocation(id?: string) {
  window.history.replaceState(null, "", `#im-bots?view=profiles${id ? `&profile=${encodeURIComponent(id)}` : ""}`);
  window.dispatchEvent(new Event("im-profile-location-changed"));
}
