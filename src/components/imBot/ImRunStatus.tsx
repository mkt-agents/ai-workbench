import { Activity, ArrowUpRight, Bot, Clock3, Layers3, ListOrdered, Radio } from "lucide-react";
import { useTranslation } from "react-i18next";
import { engineLabel } from "../../lib/im/profileEditor";
import type { ImAccount, ImRuntimeStatus, ImWorkspace } from "../../lib/im/types";
import wecomIcon from "../../assets/im/wecom.svg";
import weixinIcon from "../../assets/im/wechat.svg";

export default function ImRunStatus({ workspace, accounts, status, onOpenDiagnostics }: {
  workspace: ImWorkspace; accounts: ImAccount[]; status: ImRuntimeStatus | null;
  onOpenDiagnostics: (account: ImAccount) => void;
}) {
  const { t } = useTranslation("imBot");
  const live = status?.bots.filter(bot => accounts.some(account => account.id === bot.accountId && account.enabled));
  const metrics = [
    { id: "online", icon: Radio, value: live ? `${live.filter(bot => bot.state === "connected").length} / ${accounts.length}` : "—", label: t("runView.online") },
    { id: "active", icon: Activity, value: live ? live.reduce((sum, bot) => sum + bot.activeJobs, 0) : "—", label: t("accounts.jobs") },
    { id: "waiting", icon: ListOrdered, value: live ? live.reduce((sum, bot) => sum + bot.waitingJobs, 0) : "—", label: t("accounts.waiting") },
    { id: "shared", icon: Layers3, value: live ? live.reduce((sum, bot) => sum + bot.sharedTasks, 0) : "—", label: t("runs.sharedTasks") },
  ];
  return <div className="im-run-status-view">
    <div className="im-run-metrics" aria-label={t("runView.overview")}>
      {metrics.map(({ id, icon: Icon, value, label }) => <div className={`im-run-metric is-${id}`} key={id}><span className="im-run-metric-icon"><Icon size={16} /></span><div><span>{label}</span><strong>{value}</strong></div></div>)}
    </div>
    <div className="im-run-list-heading"><strong>{t("runView.connections")}</strong><span>{t("runView.filteredCount", { count: accounts.length })}</span></div>
    {!accounts.length ? <div className="im-empty"><Bot size={28} /><h3>{t("runs.empty")}</h3><p>{t("runView.emptyFilter")}</p></div> : <div className="im-run-connections">{accounts.map(account => {
      const runtime = status?.bots.find(bot => bot.accountId === account.id);
      const state = account.enabled ? runtime?.state || "stopped" : "disabled";
      const profile = workspace.profiles.find(profile => profile.id === account.profileId);
      const showMetrics = account.enabled && runtime;
      return <article className={`im-run-connection${runtime?.lastError && account.enabled ? " has-error" : ""}`} key={account.id}>
        <div className={`im-channel-mark is-${account.channel}`}><img src={account.channel === "wecom" ? wecomIcon : weixinIcon} alt="" /></div>
        <div className="im-run-connection-name"><strong>{account.name}</strong><span>{t(`channels.${account.channel}`)}<span aria-hidden="true"> · </span>{profile?.name || t("accounts.missingProfile")}{(runtime?.engine || profile) && ` · ${engineLabel(runtime?.engine || profile?.config.engine, t("tianji"))}`}</span></div>
        <span className={`im-state is-${state === "connected" ? "online" : ["error", "degraded"].includes(state) ? "error" : "idle"}`}><i />{t(`states.${state}`, { defaultValue: state })}</span>
        <div className="im-run-connection-load"><span>{t("accounts.jobs")}<b>{showMetrics ? runtime.activeJobs : account.enabled ? "—" : "0"}<small> / {runtime?.maxJobs ?? profile?.config.maxJobs ?? "—"}</small></b></span><span>{t("accounts.waiting")}<b>{showMetrics ? runtime.waitingJobs : account.enabled ? "—" : "0"}</b></span></div>
        <button type="button" className="btn btn-secondary btn-small" onClick={() => onOpenDiagnostics(account)}><span>{t("runView.inspect")}</span><ArrowUpRight size={13} /></button>
        {account.enabled && runtime?.lastError ? <p className="im-run-connection-error" role="status">{runtime.lastError}</p> : null}
        {account.enabled && !runtime ? <p className="im-run-connection-note"><Clock3 size={12} />{t("runView.notReported")}</p> : null}
      </article>;
    })}</div>}
  </div>;
}
