import Select from "./Select";
/**
 * The "报告" sub-tab: a workspace-grouped repo tree on the left, the regression
 * report panel on the right. Selecting a workspace node = a merged folder report;
 * selecting a repo node = a single-repo report. The panel instance is never
 * remounted on selection change — it resets itself via its target key, so a slow
 * collect/AI from the previous target can't bleed into the new one.
 */
import { useDeferredValue, useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, ChevronRight, ClipboardList, Folder, GitBranch, Search, X } from "lucide-react";
import { useGlobalStore } from "../core/store";
import { getRepoSnapshot, refreshRepos, subscribeRepos } from "../core/gitCache";
import { buildRepoGroups, REPOS_COLLAPSED_KEY } from "../core/repoGroups";
import { readStoredArray, writeStoredArray } from "../core/localState";
import TestReportPanel from "./TestReportPanel";
import type { ReportTarget } from "./testReportTypes";
import "./GitReportsPage.css";

type Props = {
  active?: boolean;
  target: ReportTarget | null;
  onTargetChange: (t: ReportTarget) => void;
};

function sameTarget(a: ReportTarget | null, b: ReportTarget): boolean {
  if (!a) return false;
  if (a.kind === "repo" && b.kind === "repo") return a.path === b.path;
  if (a.kind === "folder" && b.kind === "folder")
    return a.name === b.name && a.paths.length === b.paths.length && a.paths.every((p, i) => p === b.paths[i]);
  return false;
}

export default function GitReportsPage({ active = true, target, onTargetChange }: Props) {
  const { t } = useTranslation("git");

  const recentProjects = useGlobalStore((s) => s.recentProjects);
  const gitWorkspaces = useGlobalStore((s) => s.gitWorkspaces);
  const currentGitRepo = useGlobalStore((s) => s.settings.currentGitRepo);
  const [query, setQuery] = useState("");
  const deferredQuery = useDeferredValue(query);
  const loadRecentProjects = useGlobalStore((s) => s.loadRecentProjects);
  const loadWorkspaces = useGlobalStore((s) => s.loadWorkspaces);
  const summaries = useSyncExternalStore(subscribeRepos, getRepoSnapshot);

  const [collapsed, setCollapsed] = useState<Set<string>>(
    () => new Set(readStoredArray<string>(REPOS_COLLAPSED_KEY))
  );
  useEffect(() => {
    writeStoredArray(REPOS_COLLAPSED_KEY, [...collapsed]);
  }, [collapsed]);

  // Ensure the tree has data + git flags when opened. Cache-first; refreshRepos
  // has a short TTL so re-runs are cheap. No host-identity writes (that's the
  // repos page's job).
  useEffect(() => {
    if (!active) return;
    if (recentProjects.length === 0) void loadRecentProjects().catch(() => {});
    if (gitWorkspaces.length === 0) void loadWorkspaces().catch(() => {});
    const paths = recentProjects.map((p) => p.path);
    if (paths.length > 0) void refreshRepos(paths).catch(() => {});
  }, [active, recentProjects.length, gitWorkspaces.length, loadRecentProjects, loadWorkspaces]);

  const allGroups = useMemo(() => buildRepoGroups(gitWorkspaces, recentProjects), [gitWorkspaces, recentProjects]);
  const groups = useMemo(() => buildRepoGroups(gitWorkspaces, recentProjects, deferredQuery), [gitWorkspaces, recentProjects, deferredQuery]);
  useEffect(() => {
    if (!active || target || !currentGitRepo || summaries[currentGitRepo]?.isGit !== true) return;
    onTargetChange({ kind: "repo", path: currentGitRepo });
  }, [active, target, currentGitRepo, summaries, onTargetChange]);
  const targetGroup = target?.kind === "folder" && target.paths.length > 0 ? allGroups.find((g) => {
    const paths = g.projects.filter((p) => summaries[p.path]?.isGit).map((p) => p.path);
    return !g.repo && g.name === target.name && paths.length === target.paths.length && paths.every((path) => target.paths.includes(path));
  }) : undefined;
  const targetValue = target?.kind === "repo" ? `repo:${target.path}` : targetGroup ? `folder:${targetGroup.key}` : target?.kind === "folder" ? "subset" : "";
  const chooseTarget = (value: string) => {
    if (value.startsWith("repo:")) onTargetChange({ kind: "repo", path: value.slice(5) });
    else {
      const g = allGroups.find((group) => group.key === value.slice(7));
      if (g) onTargetChange(g.repo ? { kind: "repo", path: g.repo.path } : { kind: "folder", name: g.name, paths: g.projects.filter((p) => summaries[p.path]?.isGit).map((p) => p.path) });
    }
  };

  const toggleCollapsed = (key: string) =>
    setCollapsed((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });

  return (
    <div className="git-reports-page">
      <div className="tr-split">
        <aside className="tr-tree">
          <div className="tr-tree-toolbar"><span>{t("studio.reportScope")}</span><div className="git-report-search"><Search size={13} /><input value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("repos.searchRepos")} aria-label={t("studio.searchReportRepos")} />{query && <button type="button" onClick={() => setQuery("")} aria-label={t("repos.clearSearch")}><X size={12} /></button>}</div></div>
          <div className="tr-tree-list">
          {groups.length === 0 && (
            <div className="tr-tree-empty">
              <ClipboardList size={18} />
              {t("workbench.empty")}
            </div>
          )}
          {groups.map((g) => {
            const isCollapsed = collapsed.has(g.key) && !deferredQuery.trim() && !(target?.kind === "repo" && g.projects.some((p) => p.path === target.path));
            const name = g.name;
            const pending = g.projects.some((p) => !summaries[p.path]);
            const gitPaths = g.projects.filter((p) => summaries[p.path]?.isGit).map((p) => p.path);
            const folderTarget: ReportTarget = { kind: "folder", name, paths: gitPaths };
            const folderSelected = sameTarget(target, folderTarget);
            const Chevron = isCollapsed ? ChevronRight : ChevronDown;
            return (
              <div key={g.key} className="tr-tree-group">
                {!g.repo && <div className={`tr-tree-folder${folderSelected ? " is-selected" : ""}`}>
                  <button
                    type="button"
                    className="tr-tree-caret"
                    onClick={() => toggleCollapsed(g.key)}
                    aria-label={isCollapsed ? t("reports.expand") : t("reports.collapse")}
                  >
                    <Chevron size={12} />
                  </button>
                  <button
                    type="button"
                    className="tr-tree-folder-label"
                    disabled={gitPaths.length === 0}
                    title={
                      gitPaths.length === 0
                        ? pending
                          ? t("reports.loadingTree")
                          : t("reports.noGitInFolder")
                        : t("reports.folderNode")
                    }
                    onClick={() => onTargetChange(folderTarget)}
                  >
                    <Folder size={12} />
                    <span className="tr-tree-name">{name}</span>
                    <span className="tr-tree-count">{gitPaths.length}</span>
                  </button>
                </div>}
                {(g.repo || !isCollapsed) && (
                  <div className={g.repo ? "tr-tree-standalone" : "tr-tree-children"}>
                    {g.projects.map((p) => {
                      const summary = summaries[p.path];
                      const isGit = summary?.isGit;
                      const selected = target?.kind === "repo" && target.path === p.path;
                      return (
                        <button
                          key={p.path}
                          type="button"
                          className={`tr-tree-repo${selected ? " is-selected" : ""}`}
                          disabled={isGit === false}
                          title={
                            !summary
                              ? t("reports.loadingTree")
                              : isGit === false
                                ? t("reports.notGit")
                                : p.path
                          }
                          onClick={() => onTargetChange({ kind: "repo", path: p.path })}
                        >
                          <GitBranch size={11} />
                          <span className="tr-tree-name">{p.name || p.path.split(/[\\/]/).filter(Boolean).pop()}</span>
                          {isGit === true ? (
                            <span
                              className={`tr-tree-badge${(summaries[p.path]?.dirtyCount ?? 0) > 0 ? "" : " is-empty"}`}
                              title={t("reports.treeBadge")}
                            >
                              {summaries[p.path]?.dirtyCount ?? 0}
                            </span>
                          ) : null}
                        </button>
                      );
                    })}
                  </div>
                )}
              </div>
            );
          })}
          </div>
        </aside>
        <div className="git-report-target-select"><Select className="input-field" value={targetValue} onValueChange={value => chooseTarget(value)} aria-label={t("studio.reportScope")}><option value="">{t("reports.empty")}</option>{target?.kind === "folder" && !targetGroup && <option value="subset">{t("studio.selectedReportRepos", { count: target.paths.length, name: target.name })}</option>}{allGroups.map((g) => g.repo ? <option key={g.key} value={`repo:${g.repo.path}`} disabled={summaries[g.repo.path]?.isGit === false}>{g.name}</option> : <optgroup key={g.key} label={g.name}><option value={`folder:${g.key}`}>{t("studio.entireWorkspace")}</option>{g.projects.map((p) => <option key={p.path} value={`repo:${p.path}`} disabled={summaries[p.path]?.isGit === false}>{p.name || p.path}</option>)}</optgroup>)}</Select></div>

        <div className="tr-report-main">
          {target ? (
            target.kind === "repo" ? (
              <TestReportPanel repoPath={target.path} />
            ) : (
              <TestReportPanel folderName={target.name} repoPaths={target.paths} />
            )
          ) : (
            <div className="tr-panel tr-panel-empty">
              <span className="tr-empty-icon" aria-hidden>
                <ClipboardList size={20} />
              </span>
              <div className="tr-empty-title">{t("reports.empty")}</div>
              <div className="runtime-muted">{t("reports.emptyHint")}</div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
