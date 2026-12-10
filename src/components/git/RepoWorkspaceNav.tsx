import { Folder, Folders, GitBranch } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { RepoGroup } from "../../core/repoGroups";
import { countByFilter } from "../../core/repoStatus";
import type { GitRepoConfig, RepoBatchItem } from "../../core/types";
import GroupedSelect from "../GroupedSelect";

export default function RepoWorkspaceNav({ groups, scope, summaries, presets, disabled, onScope }: {
  groups: RepoGroup[];
  scope: string;
  summaries: Record<string, RepoBatchItem>;
  presets: GitRepoConfig[];
  disabled: boolean;
  onScope: (key: string) => void;
}) {
  const { t } = useTranslation("git");
  const total = groups.reduce((n, g) => n + g.projects.length, 0);
  return (
    <aside className="repo-workspaces" aria-label={t("browser.workspaces")}>
      <div className="repo-workspaces-title">
        <span>{t("browser.workspaces")}</span>
      </div>
      <div className="repo-workspaces-select">
        <GroupedSelect value={scope} onChange={onScope} disabled={disabled}
          ariaLabel={t("browser.workspaces")} className="repo-scope-picker" menuClassName="repo-scope-menu"
          searchPlaceholder={t("browser.searchWorkspaces")} emptyLabel={t("browser.noWorkspacesMatch")}
          groups={[{ key: "workspaces", label: "", options: [
            { value: "all", label: t("browser.allRepos"), badge: total, icon: <Folders size={15} /> },
            ...groups.map((g) => ({ value: g.key, label: g.name, badge: g.projects.length, icon: g.repo ? <GitBranch size={15} /> : <Folder size={15} /> })),
          ] }]} />
      </div>
      <nav className="repo-workspaces-list">
        <button type="button" className={`repo-workspace${scope === "all" ? " is-active" : ""}`} aria-current={scope === "all" ? "page" : undefined} onClick={() => onScope("all")} disabled={disabled}>
          <Folders size={15} /><span className="repo-workspace-name">{t("browser.allRepos")}</span><span className="repo-workspace-count">{total}</span>
        </button>
        {groups.map((g) => {
          const counts = countByFilter(g.projects, summaries, presets);
          return (
            <button key={g.key} type="button" className={`repo-workspace${scope === g.key ? " is-active" : ""}`} aria-current={scope === g.key ? "page" : undefined} onClick={() => onScope(g.key)} disabled={disabled} title={g.path}>
              {g.repo ? <GitBranch size={15} /> : <Folder size={15} />}
              <span className="repo-workspace-info"><span className="repo-workspace-name">{g.name}</span>
                {(counts.dirty > 0 || counts.behind > 0 || counts.ahead > 0 || counts.attention > 0) && <span className="repo-workspace-signals">
                  {counts.dirty > 0 && <span className="is-dirty" title={t("repos.sumDirtyTitle")}>● {counts.dirty}</span>}
                  {counts.behind > 0 && <span title={t("repos.sumBehindTitle")}>↓ {counts.behind}</span>}
                  {counts.ahead > 0 && <span title={t("repos.sumAheadTitle")}>↑ {counts.ahead}</span>}
                  {counts.attention > 0 && <span className="is-attention" title={t("repos.filter.attention")}>! {counts.attention}</span>}
                </span>}
              </span>
              <span className="repo-workspace-count">{g.projects.length}</span>
            </button>
          );
        })}
      </nav>
    </aside>
  );
}
