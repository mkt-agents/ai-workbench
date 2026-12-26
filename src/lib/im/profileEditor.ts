import type { ImAccount, ImAnswerConfig, ImConnector, ImProfile, ImProfileApplication } from "./types";
import type { CapabilityKind, CapabilityResourceSummary, CapabilityStatus } from "../capabilities/types";

export const IM_ENGINES = ["tianji", "dsh", "codex"] as const;

export function engineLabel(engine: string | undefined, tianjiLabel: string): string {
  if (!engine || engine === "tianji") return tianjiLabel;
  if (engine === "codex") return "Codex CLI";
  return engine === "dsh" ? "DSH" : engine;
}

export function effectivePermission(config: ImAnswerConfig): string {
  return config.permission || "read";
}

export type ProfilePane = "common" | "resources" | "answers";
export interface ProfileSession {
  draft: ImProfile; baseline: ImProfile; pane: ProfilePane; jobs: string;
  scroll: Partial<Record<ProfilePane, number>>;
  application?: ImProfileApplication | null;
  resourceKind?: CapabilityKind;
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
  return effectivePermission(after.config) === "full" && (!before.revision || effectivePermission(before.config) !== "full");
}
export function retainApplication(previous: ImProfileApplication | null, next: ImProfileApplication, applied: boolean): ImProfileApplication {
  return !applied && previous?.failed.length ? previous : next;
}
export function validJobs(value: string): boolean {
  return /^\d+$/.test(value) && Number(value) >= 1 && Number(value) <= 32;
}
export function selectConnector(ids: string[], id: string, connectors: ImConnector[], unavailableIds: ReadonlySet<string> = new Set()): string[] {
  if (ids.includes(id) || unavailableIds.has(id)) return ids;
  const selected = connectors.find(item => item.id === id);
  if (!selected) return ids;
  const slot = connectorSlot(selected);
  if (isMultiConnectorSlot(slot)) return [...ids, id];
  const occupied = ids.filter(existingId => connectors.some(item => item.id === existingId && connectorSlot(item) === slot));
  if (occupied.some(existingId => unavailableIds.has(existingId))) return ids;
  return [...ids.filter(existingId => !occupied.includes(existingId)), id];
}

export function connectorSlot(connector: ImConnector): string {
  if (connector.kind === "notification") return `notification.${connector.config.service || "wecom"}`;
  return connector.kind === "skywalking" ? `skywalking.${connector.config.env || "legacy"}` : connector.kind;
}
export function isMultiConnectorSlot(slot: string): boolean {
  return ["skywalking.test", "skywalking.prod", "b1-test"].includes(slot);
}
export function connectorSelector(id: string): string {
  const bytes = new TextEncoder().encode(id);
  return "--connector c_" + btoa(Array.from(bytes, byte => String.fromCharCode(byte)).join(""))
    .replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

export function resourceUnavailable(status: CapabilityStatus): boolean {
  return ["disabled", "missing", "incomplete", "failed"].includes(status);
}

const normalizePath = (path: string) => path.replace(/\\/g, "/").replace(/\/$/, "").toLowerCase();
export function resourceInProfileScope(row: CapabilityResourceSummary, repoPath?: string): boolean {
  return row.source !== "project" || !!row.workspacePath && !!repoPath && normalizePath(row.workspacePath) === normalizePath(repoPath);
}

export function profileBindingSummary(profile: ImProfile, resources: CapabilityResourceSummary[]) {
  const describe = (kind: "skill" | "connector", id: string, version?: string) => {
    const row = resources.find(item => item.kind === kind && item.id === id && Boolean(item.packageSkill) === (version !== undefined));
    return { id, name: row?.name || id, status: row?.status || "missing", needsReview: !!row?.packageSkill && row.packageSkill.version !== version,
      outsideScope: !!row && !resourceInProfileScope(row, profile.config.repoPath) } as const;
  };
  return {
    skills: [
      ...profile.skillNames.map(id => describe("skill", id)),
      ...(profile.skillPackageBindings || []).map(binding => describe("skill", binding.skillId, binding.version)),
    ],
    connectors: profile.connectorIds.map(id => describe("connector", id)),
  };
}
export interface ProfileFilters { search: string; engine: string; usage: string }
export function filterProfiles(profiles: ImProfile[], accounts: ImAccount[], filters: ProfileFilters, modelNames: Record<string, string> = {}): ImProfile[] {
  const query = filters.search.trim().toLocaleLowerCase();
  return profiles.filter(profile => {
    const users = accounts.filter(account => account.profileId === profile.id);
    const { config } = profile;
    const engine = config.engine || "tianji";
    const model = engine === "codex" ? config.codexModel : engine === "dsh" ? config.dshModel : config.tianjiModel;
    return (!filters.engine || engine === filters.engine)
      && (!filters.usage || (filters.usage === "used" ? users.length > 0 : users.length === 0))
      && [profile.name, config.repoPath, engineLabel(engine, "tianji"), model, engine === "tianji" && model ? modelNames[model] : "", ...users.map(account => account.name)].join(" ").toLocaleLowerCase().includes(query);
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
type ProfileManageGuard = () => Promise<{ workspacePath?: string } | false>;
let manageGuard: ProfileManageGuard | null = null;
let navigationCheck: Promise<boolean> | null = null;
let managePass = false;
export function registerProfileLeaveGuard(guard: () => Promise<boolean>, manage?: ProfileManageGuard) {
  leaveGuard = guard;
  manageGuard = manage || null;
  return () => { if (leaveGuard === guard) { leaveGuard = null; manageGuard = null; } };
}
export function preserveProfileNavigation() { managePass = true; }
export async function allowProfileManage() { return manageGuard ? await manageGuard() : {}; }
export async function allowProfileNavigation() {
  if (managePass) { managePass = false; return true; }
  if (navigationCheck) return navigationCheck;
  const check = leaveGuard ? leaveGuard() : Promise.resolve(true);
  navigationCheck = check;
  try { return await check; } finally { if (navigationCheck === check) navigationCheck = null; }
}
export function profileRoute(id?: string, pane?: ProfilePane, kind?: CapabilityKind) {
  const query = new URLSearchParams({ view: "profiles" });
  if (id) query.set("profile", id);
  if (pane) query.set("pane", pane);
  if (pane === "resources" && kind) query.set("kind", kind);
  return "im-bots?" + query;
}
export function readProfileLocation(hash: string) {
  const query = new URLSearchParams(hash.split("?")[1]);
  const pane = query.get("pane");
  const kind = query.get("kind");
  return {
    id: query.get("profile"),
    pane: pane === "resources" || pane === "common" || pane === "answers" ? pane : undefined,
    kind: pane === "resources" && (kind === "skill" || kind === "connector" || kind === "mcp") ? kind : undefined,
  } as const;
}
export function setProfileLocation(id?: string, pane?: ProfilePane, kind?: CapabilityKind) {
  window.history.replaceState(null, "", "#" + profileRoute(id, pane, kind));
  window.dispatchEvent(new Event("im-profile-location-changed"));
}
