import { AlertTriangle, Check, ClipboardList, CloudDownload, Copy, Download, FolderOpen, GitBranch, Link2, Loader2, MoreHorizontal, Pin, Trash2, Upload } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { GitRepoConfig, RecentProject, RepoBatchItem } from "../../core/types";
import { identityMatches, repoFlags } from "../../core/repoStatus";
import { projectNameFromPath } from "../../core/pathUtils";
import DropdownMenu from "../DropdownMenu";
import RepoCheckbox from "./RepoCheckbox";

export default function RepoRow({ project, summary, preset, current, checked, busy, syncing, syncDisabled, applying, onCheck, onSelect, onCommit, onReport, onBind, onUnbind, onApply, onPull, onPush, onFetch, onFolder, onCopy, onRemove }: {
  project: RecentProject;
  summary?: RepoBatchItem;
  preset?: GitRepoConfig;
  current: boolean;
  checked: boolean;
  busy: boolean;
  syncing: boolean;
  syncDisabled: boolean;
  applying: boolean;
  onCheck: () => void;
  onSelect: () => void;
  onCommit: () => void;
  onReport: () => void;
  onBind: () => void;
  onUnbind: () => void;
  onApply: () => void;
  onPull: () => void;
  onPush: () => void;
  onFetch: () => void;
  onFolder: () => void;
  onCopy: () => void;
  onRemove: () => void;
}) {
  const { t } = useTranslation("git");
  const s = summary;
  const name = project.name || projectNameFromPath(project.path);
  const flags = repoFlags(s, preset);
  const blocked = !!s?.operation || (s?.conflictCount ?? 0) > 0;
  const mismatch = !!preset && !!s?.isGit && !identityMatches({ name: s.userName, email: s.userEmail }, preset);
  return (
    <article className={`repo-row${current ? " is-current" : ""}${checked ? " is-checked" : ""}${flags.attention ? " needs-attention" : ""}`} aria-label={name}>
      <div className="repo-row-select"><RepoCheckbox checked={checked} disabled={busy} onChange={onCheck} label={t("browser.selectRepo", { name })} /></div>
      <div className="repo-row-identity">
        <div className="repo-row-name">
          <button type="button" onClick={onSelect} disabled={busy || !s?.isGit} title={t("workbench.use")}>{name}</button>
          {current && <span className="repo-current-label">{t("workbench.current")}</span>}
        </div>
        <span className="repo-row-path" title={project.path}>{project.path}</span>
      </div>
      <div className="repo-row-branch" title={s?.branch}>
        <GitBranch size={13} aria-hidden /><span>{s?.isGit ? s.branch || t("browser.noBranch") : "—"}</span>
      </div>
      <div className="repo-row-state">
        {!s ? <span className="repo-status"><Loader2 size={12} className="spin" />{t("browser.pending")}</span>
          : s.error ? <span className="repo-status is-danger" title={s.error}><AlertTriangle size={12} />{t("browser.readFailed")}</span>
          : !s.isGit ? <span className="repo-status is-danger">{t("workbench.invalid")}</span>
          : blocked ? <button type="button" className="repo-status is-danger is-link" onClick={onCommit} disabled={busy} title={t("browser.resolveHint")}><AlertTriangle size={12} />{(s.conflictCount ?? 0) > 0 ? t("browser.conflicts", { count: s.conflictCount }) : t("browser.operation", { name: t(`browser.operations.${s.operation}`) })}</button>
          : s.dirtyCount > 0 ? <button type="button" className="repo-status is-warn is-link" onClick={onCommit} disabled={busy}>{t("workbench.dirty", { count: s.dirtyCount })}</button>
          : <span className="repo-status is-clean"><Check size={12} />{t("workbench.clean")}</span>}
        {!!s?.isGit && !s.error && (s.ahead > 0 || s.behind > 0) && <span className="repo-sync-count" title={t("browser.syncCounts", { ahead: s.ahead, behind: s.behind })}>{s.behind > 0 && <span>↓{s.behind}</span>}{s.ahead > 0 && <span>↑{s.ahead}</span>}</span>}
        {flags.identityIssue && <button type="button" className="repo-status repo-identity-warning is-danger is-link" onClick={onBind} disabled={busy}>{t(mismatch ? "browser.identityMismatch" : "browser.identityMissing")}</button>}
      </div>
      <div className="repo-row-account">
        {s?.isGit ? <button type="button" className={`repo-account-button${flags.identityIssue ? " is-danger" : ""}`} onClick={onBind} disabled={busy} title={`${s.userName} <${s.userEmail}> · ${t(preset ? "repos.editBinding" : "repos.bind")}`}>
          <span>{s.userName || t("repos.noIdentity")}</span>
          <small>{flags.identityIssue ? t(mismatch ? "browser.identityMismatch" : "browser.identityMissing") : preset ? t("repos.boundShort") : t("browser.gitIdentity")}</small>
        </button> : <span className="runtime-muted">—</span>}
      </div>
      <div className="repo-row-actions">
        {s?.isGit && <>
          {!blocked && s.behind > 0 && s.hasUpstream && <button type="button" className="btn btn-secondary btn-small" onClick={onPull} disabled={busy || syncDisabled} title={t("workbench.pullTitle", { count: s.behind })}>{syncing ? <Loader2 size={12} className="spin" /> : <Download size={12} />}{t("workbench.pull")}</button>}
          {!blocked && (s.ahead > 0 || (!s.hasUpstream && s.hasCommits && !!s.originUrl)) && <button type="button" className="btn btn-secondary btn-small" onClick={onPush} disabled={busy || syncDisabled} title={s.hasUpstream ? t("workbench.pushTitle", { count: s.ahead }) : t("workbench.pushNoUpstream")}>{syncing ? <Loader2 size={12} className="spin" /> : <Upload size={12} />}{t("workbench.push")}</button>}
          <button type="button" className={`btn btn-small ${blocked || s.dirtyCount > 0 ? "btn-primary" : "btn-secondary"}`} onClick={onCommit} disabled={busy}>{t(blocked ? "browser.resolve" : "browser.viewChanges")}</button>
        </>}
        <DropdownMenu label={t("browser.repoActions", { name })} triggerClassName="btn commit-icon-btn" disabled={busy} portal items={[
          { label: t("workbench.openFolder"), icon: <FolderOpen size={13} />, onClick: onFolder },
          { label: t("repos.copyPath"), icon: <Copy size={13} />, onClick: onCopy },
          ...(s?.isGit ? [
            { label: t("workbench.use"), icon: <Pin size={13} />, onClick: onSelect, disabled: current },
            { label: t("testReport.open"), icon: <ClipboardList size={13} />, onClick: onReport },
            { label: t("workbench.fetch"), icon: <CloudDownload size={13} />, onClick: onFetch, disabled: syncDisabled || blocked || !s.originUrl },
            { label: t(preset ? "repos.editBinding" : "repos.bind"), icon: <Link2 size={13} />, onClick: onBind },
            ...(mismatch ? [{ label: t("repos.applyPreset"), icon: <Check size={13} />, onClick: onApply, disabled: applying || blocked }] : []),
            ...(preset ? [{ label: t("repos.unbind"), icon: <Link2 size={13} />, onClick: onUnbind }] : []),
          ] : []),
          { divider: true },
          { label: t("workbench.remove"), icon: <Trash2 size={13} />, danger: true, onClick: onRemove },
        ]}><MoreHorizontal size={14} /></DropdownMenu>
      </div>
      {s?.error && <p className="repo-row-error">{s.error}</p>}
    </article>
  );
}
