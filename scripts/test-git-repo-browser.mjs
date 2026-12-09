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
console.log("Git repo browser: status, scope, search, counts and safe selection passed");
