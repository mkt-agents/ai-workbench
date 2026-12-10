import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Bot, CircleAlert, Pencil, Plus, RefreshCw, Search, ShieldCheck, Trash2 } from "lucide-react";
import type { ImAccount, ImRuntimeStatus, ImWorkspace } from "../../lib/im/types";
import { imApi } from "../../lib/im/api";
import { useConfirm } from "../ConfirmModal";
import Select from "../Select";
import ImAccountEditor from "./ImAccountEditor";

export default function ImAccounts({ workspace, status, save, disabled, refresh }: {
  workspace: ImWorkspace; status: ImRuntimeStatus | null; save: (workspace: ImWorkspace) => Promise<void>;
  disabled: boolean; refresh: () => Promise<void>;
}) {
  const { t } = useTranslation("imBot");
  const confirm = useConfirm();
  const [search, setSearch] = useState("");
  const [channel, setChannel] = useState("");
  const [stateFilter, setStateFilter] = useState("");
  const [editing, setEditing] = useState<ImAccount | "new" | null>(null);
  const [working, setWorking] = useState("");
  const [error, setError] = useState("");
  const statuses = useMemo(() => new Map(status?.bots.map(bot => [bot.accountId, bot]) ?? []), [status]);
  const profiles = useMemo(() => new Map(workspace.profiles.map(profile => [profile.id, profile])), [workspace.profiles]);
  const filtered = workspace.accounts.filter(account => {
    const state = statuses.get(account.id)?.state || (account.enabled ? "stopped" : "disabled");
    return (!channel || account.channel === channel) && (!stateFilter || (stateFilter === "enabled" ? account.enabled : stateFilter === "disabled" ? !account.enabled : state === stateFilter))
      && `${account.name} ${account.credentials.botId} ${profiles.get(account.profileId)?.name ?? ""}`.toLowerCase().includes(search.toLowerCase());
  });
  const act = async (id: string, action: () => Promise<unknown>) => {
    setWorking(id); setError("");
    try { await action(); } catch (cause) { setError(String(cause)); } finally { setWorking(""); }
  };
  const remove = async (account: ImAccount) => {
    if (!await confirm({ title: t("accounts.removeTitle"), message: t("accounts.removeConfirm", { name: account.name }), icon: "danger", confirmText: t("remove") })) return;
    await act(account.id, () => save({ ...workspace, accounts: workspace.accounts.filter(item => item.id !== account.id) }));
  };
  return <>
    <div className="im-section-head"><div><h2>{t("tabs.accounts")}</h2><p>{t("accounts.description")}</p></div><button className="btn btn-primary" disabled={disabled} onClick={() => setEditing("new")}><Plus size={14} />{t("accounts.add")}</button></div>
    <div className="im-toolbar"><label className="im-search"><Search size={14} /><input aria-label={t("accounts.search")} placeholder={t("accounts.search")} value={search} onChange={event => setSearch(event.target.value)} /></label>
      <Select aria-label={t("accounts.channel")} value={channel} onValueChange={setChannel}><option value="">{t("allChannels")}</option><option value="wecom">{t("channels.wecom")}</option><option value="weixin">{t("channels.weixin")}</option></Select>
      <Select aria-label={t("accounts.status")} value={stateFilter} onValueChange={setStateFilter}><option value="">{t("allStatuses")}</option><option value="connected">{t("states.connected")}</option><option value="enabled">{t("enabled")}</option><option value="disabled">{t("disabled")}</option><option value="degraded">{t("states.degraded")}</option></Select>
    </div>
    {error ? <div className="im-alert" role="alert">{error}</div> : null}
    {!workspace.profiles.length ? <div className="im-callout"><ShieldCheck size={17} /><div><strong>{t("accounts.profileFirst")}</strong><p>{t("accounts.profileFirstHint")}</p></div></div> : null}
    {!filtered.length ? <div className="im-empty"><Bot size={34} /><h3>{t(workspace.accounts.length ? "noMatches" : "accounts.empty")}</h3><p>{t(workspace.accounts.length ? "changeFilters" : "accounts.emptyHint")}</p>{!workspace.accounts.length ? <button className="btn btn-primary" disabled={disabled} onClick={() => setEditing("new")}><Plus size={14} />{t("accounts.add")}</button> : null}</div> : <div className="im-account-grid">
      {filtered.map(account => {
        const runtime = statuses.get(account.id);
        const state = !account.enabled ? "disabled" : runtime?.state || "stopped";
        const profile = profiles.get(account.profileId);
        const accountBusy = disabled || !!working;
        return <article className="im-account-card" key={account.id}>
          <div className="im-account-top"><div className={`im-channel-mark is-${account.channel}`}><Bot size={21} /></div><div className="im-account-title"><h3 title={account.name}>{account.name}</h3><span>{t(`channels.${account.channel}`)}</span></div><span className={`im-state is-${state === "connected" ? "online" : state === "degraded" || state === "error" ? "error" : "idle"}`} title={runtime?.detail}><i />{t(`states.${state}`, { defaultValue: state })}</span></div>
          <dl className="im-account-details"><div><dt>{t("accounts.profile")}</dt><dd>{profile?.name || t("accounts.missingProfile")}</dd></div><div><dt>{t("accounts.identity")}</dt><dd className="im-mono" title={account.credentials.botId}>{account.credentials.botId || t("accounts.unbound")}</dd></div><div><dt>{t("accounts.access")}</dt><dd>{t(`policies.${account.access.dmPolicy}`, { defaultValue: account.access.dmPolicy })}{account.channel === "wecom" ? ` · ${t("accounts.group")} ${t(`policies.${account.access.groupPolicy}`, { defaultValue: account.access.groupPolicy })}` : ""}</dd></div></dl>
          {runtime?.lastError ? <p className="im-card-error"><CircleAlert size={13} />{runtime.lastError}</p> : null}
          <div className="im-account-capacity"><span>{t("accounts.jobs")} <b>{runtime?.activeJobs ?? 0}</b> / {runtime?.maxJobs ?? profile?.config.maxJobs ?? 2}</span><span>{t("accounts.waiting")} <b>{runtime?.waitingJobs ?? 0}</b></span><span>{profile?.config.engine === "dsh" ? "DSH" : t("tianji")}</span></div>
          <footer><label className="toggle" title={t(account.enabled ? "disable" : "enable")}><input aria-label={`${account.name} ${t("enabled")}`} type="checkbox" checked={account.enabled} disabled={accountBusy || !profile || !account.credentials.botId} onChange={event => { const enabled = event.target.checked; void act(account.id, () => save({ ...workspace, accounts: workspace.accounts.map(item => item.id === account.id ? { ...item, enabled } : item) })); }} /><span className="toggle-slider" /></label><div className="im-actions"><button className="btn btn-secondary btn-small" disabled={accountBusy} onClick={() => setEditing(account)}><Pencil size={12} />{t("manage")}</button><button className="btn btn-ghost btn-small" title={t("accounts.restart")} aria-label={`${t("accounts.restart")} ${account.name}`} disabled={accountBusy || !account.enabled} onClick={() => void act(account.id, async () => { await imApi.restart(account.id); await refresh(); })}><RefreshCw size={13} /></button><button className="btn btn-ghost btn-small im-danger" title={t("remove")} aria-label={`${t("remove")} ${account.name}`} disabled={accountBusy} onClick={() => void remove(account)}><Trash2 size={13} /></button></div></footer>
        </article>;
      })}
    </div>}
    {editing ? <ImAccountEditor key={editing === "new" ? "new" : editing.id} account={editing === "new" ? undefined : editing} workspace={workspace} onClose={() => setEditing(null)} save={save} /> : null}
  </>;
}
