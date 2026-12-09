/**
 * Status derivation for the repo list: filter chips, in-group ordering and the
 * per-group summary all read the same flags, so they can never disagree.
 * Pure — no store access, no IO.
 */
import { isPushable } from "./gitPushScope";
import { pathKey, projectNameFromPath } from "./pathUtils";
import type { GitRepoConfig, RecentProject, RepoBatchItem } from "./types";

/**
 * `behind` (要拉) and `ahead` (要推) are separate chips: lumping them into one
 * 「待同步」 made it impossible to pick the repos a batch pull or batch push should
 * target. A stored `sync` value from before the split falls back to `all`.
 */
export type RepoFilter = "all" | "dirty" | "behind" | "ahead" | "identity" | "attention";

export const REPO_FILTERS: RepoFilter[] = ["all", "dirty", "behind", "ahead", "attention"];

export type RepoFlags = {
  dirty: boolean;
  behind: boolean;
  ahead: boolean;
  identityIssue: boolean;
  invalid: boolean;
  attention: boolean;
};

export function identityMatches(
  actual: { name: string; email: string },
  preset: { userName: string; email: string }
): boolean {
  return (
    actual.name.trim().toLowerCase() === preset.userName.trim().toLowerCase() &&
    actual.email.trim().toLowerCase() === preset.email.trim().toLowerCase()
  );
}

export function findPreset(
  path: string,
  presets: GitRepoConfig[]
): GitRepoConfig | undefined {
  const key = pathKey(path);
  return presets.find((c) => pathKey(c.path) === key);
}

export function repoFlags(
  s: RepoBatchItem | undefined,
  preset: GitRepoConfig | undefined
): RepoFlags {
  if (!s) return { dirty: false, behind: false, ahead: false, identityIssue: false, invalid: false, attention: false };
  if (!s.isGit) return { dirty: false, behind: false, ahead: false, identityIssue: false, invalid: true, attention: true };
  const actual = { name: s.userName || "", email: s.userEmail || "" };
  const identityIssue = !actual.name.trim() || !actual.email.trim() || (!!preset && !identityMatches(actual, preset));
  return {
    dirty: s.dirtyCount > 0,
    behind: s.behind > 0 && s.hasUpstream,
    ahead: isPushable(s),
    identityIssue,
    invalid: false,
    attention: identityIssue || !!s.error || !!s.operation || (s.conflictCount ?? 0) > 0,
  };
}

export function matchesFilter(flags: RepoFlags, filter: RepoFilter): boolean {
  switch (filter) {
    case "dirty":
      return flags.dirty;
    case "behind":
      return flags.behind;
    case "ahead":
      return flags.ahead;
    case "identity":
      return flags.identityIssue;
    case "attention":
      return flags.attention;
    default:
      return true;
  }
}

function rank(flags: RepoFlags, isCurrent: boolean): number {
  if (isCurrent) return 0;
  if (flags.attention) return 1;
  if (flags.dirty) return 2;
  if (flags.behind || flags.ahead) return 3;
  return 4;
}

const displayName = (p: RecentProject) => p.name || projectNameFromPath(p.path);

/** Current repo → needs attention → dirty → needs sync → the rest; ties by name. */
export function sortProjects(
  projects: RecentProject[],
  summaries: Record<string, RepoBatchItem>,
  presets: GitRepoConfig[],
  currentPath: string | undefined
): RecentProject[] {
  const current = currentPath ? pathKey(currentPath) : null;
  const keyed = projects.map((p) => ({
    p,
    r: rank(repoFlags(summaries[p.path], findPreset(p.path, presets)), pathKey(p.path) === current),
    n: displayName(p).toLowerCase(),
  }));
  keyed.sort((a, b) => a.r - b.r || a.n.localeCompare(b.n));
  return keyed.map((k) => k.p);
}

export type GroupSummary = { dirty: number; behind: number; ahead: number; identity: number };

export function summarizeGroup(
  projects: RecentProject[],
  summaries: Record<string, RepoBatchItem>,
  presets: GitRepoConfig[]
): GroupSummary {
  const out: GroupSummary = { dirty: 0, behind: 0, ahead: 0, identity: 0 };
  for (const p of projects) {
    const f = repoFlags(summaries[p.path], findPreset(p.path, presets));
    if (f.dirty) out.dirty++;
    if (f.behind) out.behind++;
    if (f.ahead) out.ahead++;
    if (f.identityIssue) out.identity++;
  }
  return out;
}

/** Per-filter counts over the caller's scoped and searched list, before status filtering. */
export function countByFilter(
  projects: RecentProject[],
  summaries: Record<string, RepoBatchItem>,
  presets: GitRepoConfig[]
): Record<RepoFilter, number> {
  const out: Record<RepoFilter, number> = {
    all: projects.length,
    dirty: 0,
    behind: 0,
    ahead: 0,
    identity: 0,
    attention: 0,
  };
  for (const p of projects) {
    const f = repoFlags(summaries[p.path], findPreset(p.path, presets));
    if (matchesFilter(f, "dirty")) out.dirty++;
    if (matchesFilter(f, "behind")) out.behind++;
    if (matchesFilter(f, "ahead")) out.ahead++;
    if (matchesFilter(f, "identity")) out.identity++;
    if (matchesFilter(f, "attention")) out.attention++;
  }
  return out;
}
