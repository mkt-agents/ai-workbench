import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import GitReposPage from "./GitReposPage";
import GitCommitPanel from "./GitCommitPanel";
import GitReportsPage from "./GitReportsPage";
import type { ReportTarget } from "./testReportTypes";
import { ChartNoAxesCombined, FolderGit2, GitBranch, GitCommitHorizontal, User } from "lucide-react";
import AccountManagerModal from "./AccountManagerModal";

type GitSubTab = "repos" | "commit" | "report";

/** AI Hub writes this, then opens the Git tab. Consumed once. */
export const GIT_SUBTAB_KEY = "workbench-git-subtab";

function readGitSubtab(value: string | null): GitSubTab | null {
  if (value === "repos" || value === "commit" || value === "report") return value;
  return null;
}

const SUB_TABS: { id: GitSubTab; labelKey: string }[] = [
  { id: "repos", labelKey: "tabs.repos" },
  { id: "commit", labelKey: "tabs.commit" },
  { id: "report", labelKey: "tabs.report" },
];
const TAB_ICONS = { repos: FolderGit2, commit: GitCommitHorizontal, report: ChartNoAxesCombined };

type Props = {
  /** Sidebar Git tab is visible */
  active?: boolean;
};

function GitManager({ active = true }: Props) {
  const { t } = useTranslation("git");
  const [subTab, setSubTab] = useState<GitSubTab>("repos");
  const [commitFocus, setCommitFocus] = useState<{ path: string; id: number } | undefined>();
  const [showAccounts, setShowAccounts] = useState(false);

  useEffect(() => {
    const apply = () => {
      const pending = readGitSubtab(localStorage.getItem(GIT_SUBTAB_KEY));
      if (!pending) return;
      setSubTab(pending);
      localStorage.removeItem(GIT_SUBTAB_KEY);
    };
    const onStorage = (event: StorageEvent) => {
      if (event.key !== GIT_SUBTAB_KEY) return;
      apply();
    };
    apply();
    window.addEventListener("storage", onStorage);
    window.addEventListener("workbench-git-subtab", apply);
    return () => {
      window.removeEventListener("storage", onStorage);
      window.removeEventListener("workbench-git-subtab", apply);
    };
  }, []);
  // Which repo/folder the report panel is pointed at. Lives here (not in the
  // repos page) so a card/group-header jump and a tree click drive one source.
  const [reportTarget, setReportTarget] = useState<ReportTarget | null>(null);

  return (
    <div className="git-manager">
      <div className="git-manager-column is-wide">
        <header className="git-studio-header">
          <h1><span className="git-studio-mark"><GitBranch size={19} /></span>{t("studio.title")}</h1>
          <div className="git-subnav" role="tablist" aria-label={t("studio.views")}>
          {SUB_TABS.map((tab) => {
            const Icon = TAB_ICONS[tab.id];
            return (
            <button
              key={tab.id}
              id={`git-view-${tab.id}`}
              type="button"
              role="tab"
              aria-controls={`git-panel-${tab.id}`}
              aria-selected={subTab === tab.id}
              className={`git-subnav-item ${subTab === tab.id ? "active" : ""}`}
              onClick={() => setSubTab(tab.id)}
            >
              <Icon size={15} aria-hidden />
              {t(tab.labelKey)}
            </button>
          ); })}
          </div>
          <button type="button" className="btn btn-secondary btn-small git-studio-accounts" onClick={() => setShowAccounts(true)}><User size={14} />{t("repos.manageAccounts")}</button>
        </header>
        <div className="git-manager-body">
          <div id="git-panel-repos" role="tabpanel" aria-labelledby="git-view-repos" className={subTab === "repos" ? "git-tab-panel is-active" : "git-tab-panel"}>
            <GitReposPage
              active={active && subTab === "repos"}
              onOpenCommit={(path) => {
                setCommitFocus((prev) => ({ path, id: (prev?.id ?? 0) + 1 }));
                setSubTab("commit");
              }}
              onOpenReport={(target) => {
                setReportTarget(target);
                setSubTab("report");
              }}
            />
          </div>
          <div id="git-panel-commit" role="tabpanel" aria-labelledby="git-view-commit" className={subTab === "commit" ? "git-tab-panel is-active" : "git-tab-panel"}>
            <GitCommitPanel
              active={active && subTab === "commit"}
              focusRequest={commitFocus}
              onOpenRepos={() => setSubTab("repos")}
            />
          </div>
          <div id="git-panel-report" role="tabpanel" aria-labelledby="git-view-report" className={subTab === "report" ? "git-tab-panel is-active" : "git-tab-panel"}>
            <GitReportsPage
              active={active && subTab === "report"}
              target={reportTarget}
              onTargetChange={setReportTarget}
            />
          </div>
        </div>
      </div>
      {showAccounts && <AccountManagerModal onClose={() => setShowAccounts(false)} />}
    </div>
  );
}

export default GitManager;
