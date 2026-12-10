/**
 * Shared workspace-grouping for the repo list and the regression-report tree.
 * Pure: folds recent projects into their owning workspace. Standalone repos
 * have individual entries; a workspace that is a single repo selects it directly.
 */
import { findWorkspaceForRepo, pathKey, projectNameFromPath } from "./pathUtils";
import type { GitWorkspace, RecentProject } from "./types";

export type RepoGroup = {
  key: string;
  name: string;
  path: string;
  workspace: GitWorkspace | null;
  repo: RecentProject | null;
  projects: RecentProject[];
};

/** localStorage key for collapsed group keys — shared by the repos page and the report tree. */
export const REPOS_COLLAPSED_KEY = "workbench-git-collapsed-groups";

export function buildRepoGroups(
  gitWorkspaces: GitWorkspace[],
  recentProjects: RecentProject[],
  repoQuery = ""
): RepoGroup[] {
  const q = repoQuery.trim().toLowerCase();
  const byWs = new Map<number, RecentProject[]>();
  const others: RecentProject[] = [];
  for (const p of recentProjects) {
    const ws = findWorkspaceForRepo(p.path, gitWorkspaces);
    if (ws) {
      const list = byWs.get(ws.id) || [];
      list.push(p);
      byWs.set(ws.id, list);
    } else {
      others.push(p);
    }
  }
  const result: RepoGroup[] = [];
  for (const ws of gitWorkspaces) {
    const projects = byWs.get(ws.id) || [];
    const rootRepo = projects.find((p) => pathKey(p.path) === pathKey(ws.path));
    result.push({
      key: `ws-${ws.id}`,
      name: rootRepo ? rootRepo.name || projectNameFromPath(rootRepo.path) : ws.name,
      path: ws.path,
      workspace: ws,
      repo: rootRepo && projects.length === 1 ? rootRepo : null,
      projects,
    });
  }
  for (const repo of others) {
    result.push({ key: `repo-${pathKey(repo.path)}`, name: repo.name || projectNameFromPath(repo.path), path: repo.path, workspace: null, repo, projects: [repo] });
  }
  // While searching, groups without matches are just noise.
  return q ? result.map((g) => ({ ...g, projects: g.projects.filter((p) => `${p.name ?? ""} ${p.path}`.toLowerCase().includes(q)) })).filter((g) => g.projects.length > 0) : result;
}

export function repoScopeForPath(repoPath: string | undefined, groups: RepoGroup[]): string | null {
  return groups.find((g) => g.projects.some((p) => pathKey(p.path) === pathKey(repoPath ?? "")))?.key ?? groups[0]?.key ?? null;
}

export function projectsInRepoScope(scope: string, groups: RepoGroup[]): RecentProject[] {
  return scope === "all" ? groups.flatMap((g) => g.projects) : groups.find((g) => g.key === scope)?.projects ?? [];
}
