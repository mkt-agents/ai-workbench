import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { buildSync } from "esbuild";

const require = createRequire(import.meta.url);
function load(file) {
  const { outputFiles } = buildSync({
    entryPoints: [file], bundle: true, platform: "node", format: "cjs", write: false,
  });
  const module = { exports: {} };
  new Function("module", "exports", "require", outputFiles[0].text)(module, module.exports, require);
  return module.exports;
}
const status = load("src/core/repoStatus.ts");
const clean = {
  path: "D:/work/api", name: "api", branch: "main", dirtyCount: 0, ahead: 0, behind: 0,
  hasUpstream: true, hasCommits: true, userName: "Dev", userEmail: "dev@example.com",
  isGit: true, originUrl: "https://example.com/api.git", status: [],
};
assert.equal(status.matchesFilter(status.repoFlags(clean), "attention"), false,
  "A clean repo with a complete identity must not need attention");
for (const patch of [{ conflictCount: 1 }, { operation: "merge" }, { error: "Access denied" },
  { isGit: false }, { userEmail: "" }, { userName: "" }]) {
  assert.equal(status.matchesFilter(status.repoFlags({ ...clean, ...patch }), "attention"), true,
    `Attention must include ${JSON.stringify(patch)}`);
}
assert.equal(status.matchesFilter(status.repoFlags(undefined), "attention"), false,
  "A not-yet-read repo is pending, not an error");

const { buildRepoBrowser, partitionRepoSelection } = load("src/core/repoBrowser.ts");
const workspaces = [
  { id: 1, name: "work", path: "D:/work" },
  { id: 2, name: "nested", path: "D:/work/nested" },
];
const projects = [
  { id: 1, name: "api", path: "D:/work/api" },
  { id: 2, name: "web", path: "D:/work/web" },
  { id: 3, name: "worker", path: "D:/work/nested/worker" },
  { id: 4, name: "notes", path: "D:/else/notes" },
];
const summaries = Object.fromEntries(projects.map((p) => [p.path, { ...clean, ...p }]));
summaries[projects[0].path].behind = 3;
summaries[projects[1].path].dirtyCount = 2;
summaries[projects[2].path].conflictCount = 1;
summaries[projects[3].path].branch = "feature/docs";
const input = { projects, workspaces, summaries, presets: [], scope: "all", query: "", filter: "all" };
let view = buildRepoBrowser({ ...input, scope: "ws-1" });
assert.deepEqual([...view.visiblePaths].sort(), [projects[0].path, projects[1].path]);
assert.equal(view.counts.all, 2);
assert.equal(view.counts.behind, 1);
assert.equal(view.counts.dirty, 1);
assert.equal(view.workspaceGroups.find((g) => g.key === "ws-2").projects.length, 1,
  "Nested repos belong only to their deepest workspace");
view = buildRepoBrowser({ ...input, scope: "ws-1", query: "web", filter: "behind" });
assert.equal(view.visiblePaths.size, 0);
assert.equal(view.counts.all, 1, "Counts follow search and scope before status filtering");
assert.equal(view.counts.behind, 0);
assert.equal(buildRepoBrowser({ ...input, query: "feature/docs" }).visiblePaths.size, 1);
assert.equal(buildRepoBrowser({ ...input, query: "D:\\work\\api" }).visiblePaths.size, 1);
assert.equal(buildRepoBrowser({ ...input, query: "API DEV@EXAMPLE.COM" }).visiblePaths.size, 1);
assert.equal(buildRepoBrowser({ ...input, scope: "ws-missing" }).scopeKey, "all",
  "Deleted workspaces must fall back to all repos");
assert.equal(buildRepoBrowser({ ...input, filter: "attention" }).visiblePaths.size, 1);
assert.deepEqual(partitionRepoSelection(new Set(projects.map((p) => p.path)), new Set([projects[1].path])),
  { paths: [projects[1].path], hiddenCount: 3 }, "Hidden repos must never enter a batch");
assert.equal(projects[0].name, "api", "Browsing must not mutate persisted projects");

const { buildRepoGroups, repoScopeForPath, projectsInRepoScope } = load("src/core/repoGroups.ts");
const { findWorkspaceForRepo } = load("src/core/pathUtils.ts");
const rootWorkspace = { id: 9, name: "workspace alias", path: "D:/standalone/root" };
const rootRepo = { id: 9, name: "root-repo", path: "d:\\standalone\\root\\" };
assert.equal(findWorkspaceForRepo(rootRepo.path, [rootWorkspace])?.id, 9,
  "A workspace that is itself a repository owns that root repository");
const grouped = buildRepoGroups([...workspaces, rootWorkspace], [...projects, rootRepo]);
assert.equal(grouped.some((g) => g.key === "other"), false, "There is no other-repositories group");
const rootGroup = grouped.find((g) => g.key === "ws-9");
assert.equal(rootGroup.name, "root-repo", "A repository workspace uses the repository name");
assert.equal(rootGroup.repo?.path, rootRepo.path, "A repository workspace can be selected directly");
assert.deepEqual(rootGroup.projects, [rootRepo]);
const standalone = grouped.find((g) => g.repo?.path === projects[3].path);
assert.equal(standalone.name, "notes", "Unassigned repositories get individual named entries");
assert.deepEqual(standalone.projects, [projects[3]]);
assert.equal(new Set(grouped.flatMap((g) => g.projects.map((p) => p.path))).size, projects.length + 1,
  "Every repository remains reachable exactly once");
assert.equal(repoScopeForPath(rootRepo.path, grouped), rootGroup.key);
assert.equal(repoScopeForPath(projects[3].path, grouped), standalone.key);
assert.deepEqual(projectsInRepoScope(standalone.key, grouped), [projects[3]],
  "A standalone commit scope cannot include other unassigned repositories");
assert.deepEqual(buildRepoGroups([], []), [], "An empty database has no synthetic other entry");
assert.equal(buildRepoGroups([], [projects[3]])[0].name, "notes");
const unassigned = [projects[3], { id: 10, path: "D:/else/readme" }];
assert.deepEqual(buildRepoGroups([], unassigned).map((g) => g.name), ["notes", "readme"],
  "Each standalone repository has a name, including path-derived names");
assert.equal(buildRepoBrowser({ ...input, scope: "other" }).scopeKey, standalone.key,
  "A saved other scope migrates to the only standalone repository");
assert.equal(buildRepoBrowser({ ...input, projects: [...projects, rootRepo], workspaces: [...workspaces, rootWorkspace], scope: "other", currentPath: rootRepo.path }).scopeKey, "ws-9",
  "A formerly ungrouped root repository migrates to its matching workspace");
assert.deepEqual([...buildRepoBrowser({ ...input, scope: standalone.key }).visiblePaths], [projects[3].path]);
const rootAndChild = buildRepoGroups([rootWorkspace], [rootRepo, { id: 11, name: "child", path: "D:/standalone/root/child" }]);
assert.equal(rootAndChild[0].name, "root-repo");
assert.equal(rootAndChild[0].repo, null, "A workspace containing multiple repos keeps folder scope");
assert.equal(buildRepoGroups(workspaces, projects, "api").flatMap((g) => g.projects).length, 1);
console.log("Git repo browser: status, scope, search, counts and safe selection passed");
