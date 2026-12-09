import { ChevronDown, CloudDownload, Download, GitBranch, GitBranchPlus, MoreHorizontal, RefreshCw, Trash2, Upload, User, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import DropdownMenu from "../DropdownMenu";

export default function RepoBatchBar({ count, hiddenCount, roster, busy, hasAccounts, progress, canceling, onToggle, onClear, onCancel, onBind, onCreateBranch, onSwitchBranch, onFetch, onPull, onPush, onRefresh, onRemove }: {
  count: number;
  hiddenCount: number;
  roster: { path: string; label: string; branch: string; hidden: boolean }[];
  busy: boolean;
  hasAccounts: boolean;
  progress: { done: number; total: number; indeterminate?: boolean } | null;
  canceling: boolean;
  onToggle: (path: string) => void;
  onClear: () => void;
  onCancel: () => void;
  onBind: () => void;
  onCreateBranch: () => void;
  onSwitchBranch: () => void;
  onFetch: () => void;
  onPull: () => void;
  onPush: () => void;
  onRefresh: () => void;
  onRemove: () => void;
}) {
  const { t } = useTranslation("git");
  const disabled = busy || count === 0;
  return (
    <div className="repo-batch-bar" aria-label={t("browser.batchActions")}>
      <div className="repo-batch-selection">
        <DropdownMenu label={t("batch.rosterTitle")} triggerClassName="repos-batch-count" disabled={busy} align="start" items={roster.map((row) => ({
          label: `${row.label}${row.branch ? ` · ${row.branch}` : ""}${row.hidden ? ` · ${t("batch.rosterHidden")}` : ""}`,
          icon: <X size={12} />, onClick: () => onToggle(row.path),
        }))}>{t("batch.selected", { count })}<ChevronDown size={12} /></DropdownMenu>
        {hiddenCount > 0 && <span className="repo-selection-hidden" title={t("batch.hiddenSelected", { count: hiddenCount })}>{t("browser.hiddenSelection", { count: hiddenCount })}</span>}
        <button type="button" className="repo-text-button" onClick={onClear} disabled={busy}>{t("batch.clear")}</button>
      </div>
      {progress ? <div className="repo-batch-progress" role="status">
        <span>{canceling ? t("batch.canceling", { count: progress.total - progress.done }) : t("batch.running", { done: progress.done, total: progress.total })}</span>
        <progress max={Math.max(1, progress.total)} value={progress.done} aria-label={t("batch.running", { done: progress.done, total: progress.total })} />
        <button type="button" className="btn btn-secondary btn-small" onClick={onCancel} disabled={canceling} title={t("batch.cancelTip")}>{t("batch.cancel")}</button>
      </div> : <div className="repo-batch-actions">
        <button type="button" className="btn btn-secondary btn-small" onClick={onFetch} disabled={disabled} title={t("batch.fetchTip")}><CloudDownload size={13} />{t("browser.fetch")}</button>
        <button type="button" className="btn btn-secondary btn-small" onClick={onPull} disabled={disabled} title={t("batch.pullTip")}><Download size={13} />{t("workbench.pull")}</button>
        <button type="button" className="btn btn-secondary btn-small" onClick={onPush} disabled={disabled} title={t("batch.pushTip")}><Upload size={13} />{t("workbench.push")}</button>
        <DropdownMenu label={t("browser.moreBatch")} triggerClassName="btn btn-secondary btn-small" disabled={disabled} items={[
          { label: t("batch.bind"), icon: <User size={13} />, disabled: !hasAccounts, onClick: onBind },
          { label: t("batch.createBranch"), icon: <GitBranchPlus size={13} />, onClick: onCreateBranch },
          { label: t("batch.switchBranch"), icon: <GitBranch size={13} />, onClick: onSwitchBranch },
          { label: t("batch.refresh"), icon: <RefreshCw size={13} />, onClick: onRefresh },
          { divider: true },
          { label: t("batch.remove"), icon: <Trash2 size={13} />, danger: true, onClick: onRemove },
        ]}><MoreHorizontal size={13} />{t("browser.moreBatch")}</DropdownMenu>
      </div>}
    </div>
  );
}
