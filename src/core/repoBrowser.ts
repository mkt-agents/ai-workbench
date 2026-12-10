import { pathKey } from "./pathUtils";
import { buildRepoGroups, repoScopeForPath } from "./repoGroups";
import { countByFilter, findPreset, matchesFilter, repoFlags, sortProjects, type RepoFilter } from "./repoStatus";
import type { GitRepoConfig, GitWorkspace, RecentProject, RepoBatchItem } from "./types";

export const REPO_SCOPE_KEY = "workbench-git-repo-scope";

/** Scope, search and counters share one pipeline, so an action always sees the rendered set. */
export function buildRepoBrowser({
  projects, workspaces, summaries, presets, scope, query, filter, currentPath,
}: {
  projects: RecentProject[];
  workspaces: GitWorkspace[];
  summaries: Record<string, RepoBatchItem>;
  presets: GitRepoConfig[];
  scope: string;
  query: string;
  filter: RepoFilter;
  currentPath?: string;
}) {
  const workspaceGroups = buildRepoGroups(workspaces, projects);
  const standaloneGroups = workspaceGroups.filter((g) => !g.workspace);
  const legacyScope = scope === "other"
    ? currentPath && workspaceGroups.some((g) => g.projects.some((p) => pathKey(p.path) === pathKey(currentPath)))
      ? repoScopeForPath(currentPath, workspaceGroups)
      : standaloneGroups.length === 1 ? standaloneGroups[0].key : "all"
    : scope;
  const scopeKey = legacyScope && (legacyScope === "all" || workspaceGroups.some((g) => g.key === legacyScope)) ? legacyScope : "all";
  const terms = query.trim().toLowerCase().replace(/\\/g, "/").split(/\s+/).filter(Boolean);
  const searchedGroups = workspaceGroups
    .filter((g) => scopeKey === "all" || g.key === scopeKey)
    .map((g) => ({
      ...g,
      projects: g.projects.filter((p) => {
        const s = summaries[p.path];
        const text = `${p.name ?? ""} ${pathKey(p.path)} ${g.name} ${g.workspace?.name ?? ""} ${s?.branch ?? ""} ${s?.userName ?? ""} ${s?.userEmail ?? ""}`.toLowerCase();
        return terms.every((term) => text.includes(term));
      }),
    }));
  const searchedProjects = searchedGroups.flatMap((g) => g.projects);
  const counts = countByFilter(searchedProjects, summaries, presets);
  const groups = searchedGroups.map((g) => ({
    ...g,
    projects: sortProjects(g.projects.filter((p) => matchesFilter(repoFlags(summaries[p.path], findPreset(p.path, presets)), filter)), summaries, presets, currentPath),
  })).filter((g) => g.projects.length > 0);
  const visiblePaths = new Set(groups.flatMap((g) => g.projects.map((p) => p.path)));
  return { workspaceGroups, scopeKey, groups, counts, visiblePaths };
}

export function partitionRepoSelection(selected: Set<string>, visiblePaths: Set<string>) {
  const paths = [...selected].filter((path) => visiblePaths.has(path));
  return { paths, hiddenCount: selected.size - paths.length };
}
