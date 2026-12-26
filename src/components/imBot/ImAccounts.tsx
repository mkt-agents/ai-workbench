import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ArrowUpRight, Bot, Check, CircleAlert, Copy, Layers3, Pencil, Plus, RefreshCw, Search, ShieldCheck, Trash2, X } from "lucide-react";
import type { ImAccount, ImRuntimeStatus, ImWorkspace } from "../../lib/im/types";
import { engineLabel } from "../../lib/im/profileEditor";
import { imApi } from "../../lib/im/api";
import { capabilityApi } from "../../lib/capabilities/api";
import { buildCapabilityCatalog } from "../../lib/capabilities/catalog";
import type { CapabilityKind, CapabilityResourceSummary } from "../../lib/capabilities/types";
import { useConfirm } from "../ConfirmModal";
import Select from "../Select";
import ImAccountEditor from "./ImAccountEditor";
import ImAccountResourceSummary from "./ImAccountResourceSummary";
import { useGlobalStore } from "../../core/store";
import wecomIcon from "../../assets/im/wecom.svg";
import weixinIcon from "../../assets/im/wechat.svg";

export default function ImAccounts({ workspace, status, save, disabled, refresh, onOpenProfile }: {
  workspace: ImWorkspace; status: ImRuntimeStatus | null; save: (workspace: ImWorkspace) => Promise<void>;
  disabled: boolean; refresh: () => Promise<void>;
  onOpenProfile: (id: string, kind: CapabilityKind) => void;
}) {
  const { t } = useTranslation("imBot");
  const confirm = useConfirm();
  const [search, setSearch] = useState("");
  const [channel, setChannel] = useState("");
  const [stateFilter, setStateFilter] = useState("");
  const [editing, setEditing] = useState<ImAccount | "new" | null>(null);
  const [working, setWorking] = useState("");
  const [error, setError] = useState("");
  const [copied, setCopied] = useState("");
  const searchRef = useRef<HTMLInputElement>(null);
  const copiedTimer = useRef<ReturnType<typeof setTimeout>>();
  const copyToClipboard = useGlobalStore(state => state.invokeCopyToClipboard);
  useEffect(() => () => clearTimeout(copiedTimer.current), []);
  useEffect(() => {
    const searchShortcut = (event: KeyboardEvent) => {
      if (event.key !== "/" || event.ctrlKey || event.metaKey || event.altKey || event.isComposing || editing || (event.target as HTMLElement | null)?.closest("input, textarea, [contenteditable=true], [role=combobox], .mp-menu")) return;
      event.preventDefault(); searchRef.current?.focus();
    };
    window.addEventListener("keydown", searchShortcut); return () => window.removeEventListener("keydown", searchShortcut);
  }, [editing]);
  const copyIdentity = async (account: ImAccount) => {
    try { await copyToClipboard(account.credentials.botId); setCopied(account.id); clearTimeout(copiedTimer.current); copiedTimer.current = setTimeout(() => setCopied(""), 1800); }
    catch (cause) { setError(String(cause)); }
  };
  const statuses = useMemo(() => new Map(status?.bots.map(bot => [bot.accountId, bot]) ?? []), [status]);
  const profiles = useMemo(() => new Map(workspace.profiles.map(profile => [profile.id, profile])), [workspace.profiles]);
  const summaryScopes = JSON.stringify([...new Set(workspace.accounts.flatMap(account => {
    const profile = profiles.get(account.profileId);
    return profile && (profile.skillNames.length || profile.skillPackageBindings?.length || profile.connectorIds.length) ? [profile.config.repoPath || ""] : [];
  }))].sort());
  const [resourceSummaries, setResourceSummaries] = useState(new Map<string, CapabilityResourceSummary[] | null>());
  useEffect(() => {
    let active = true;
    const scopes = JSON.parse(summaryScopes) as string[];
    const load = () => {
      for (const scope of scopes) {
        const receive = (rows: CapabilityResourceSummary[] | null) => {
          if (active) setResourceSummaries(current => new Map(current).set(scope, rows));
        };
        void capabilityApi.snapshot(scope || undefined).then(snapshot => receive(buildCapabilityCatalog(snapshot))).catch(() => receive(null));
      }
    };
    load();
    window.addEventListener("focus", load);
    return () => { active = false; window.removeEventListener("focus", load); };
  }, [summaryScopes, workspace.revision]);
  const filtered = workspace.accounts.filter(account => {
    const state = account.enabled ? statuses.get(account.id)?.state || "stopped" : "disabled";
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
    <div className="im-section-head im-account-section-head"><div><h2>{t("polish.connectedBots")}<span className="im-section-count">{workspace.accounts.length}</span></h2><p>{t("polish.accountHint")}</p></div><button className="btn btn-primary btn-small" disabled={disabled} onClick={() => setEditing("new")}><Plus size={14} />{t("accounts.add")}</button></div>
    <div className="im-account-toolbar"><div className="im-channel-tabs" role="group" aria-label={t("accounts.channel")}>{(["", "wecom", "weixin"] as const).map(value => <button key={value} type="button" disabled={disabled} aria-pressed={channel === value} className={channel === value ? "is-active" : ""} onClick={() => setChannel(value)}>{value ? <img src={value === "wecom" ? wecomIcon : weixinIcon} alt="" /> : <Bot size={14} />}<span>{t(value ? `channels.${value}` : "allChannels")}</span><b>{workspace.accounts.filter(account => !value || account.channel === value).length}</b></button>)}</div>
      <div className="im-account-filter-tools"><label className="im-search"><Search size={14} /><input ref={searchRef} aria-label={t("accounts.search")} placeholder={t("accounts.search")} value={search} onChange={event => setSearch(event.target.value)} onKeyDown={event => { if (event.key === "Escape" && !event.nativeEvent.isComposing) setSearch(""); }} />{search ? <button type="button" aria-label={t("polish.clearSearch")} onClick={() => { setSearch(""); searchRef.current?.focus(); }}><X size={12} /></button> : <kbd aria-hidden="true">/</kbd>}</label>
      <Select aria-label={t("accounts.status")} value={stateFilter} onValueChange={setStateFilter}><option value="">{t("allStatuses")}</option><option value="connected">{t("states.connected")}</option><option value="enabled">{t("enabled")}</option><option value="disabled">{t("disabled")}</option><option value="degraded">{t("states.degraded")}</option></Select></div>
    </div>
    {search || stateFilter || channel ? <div className="im-filter-feedback"><span>{t("polish.results", { count: filtered.length })}</span><button type="button" onClick={() => { setSearch(""); setStateFilter(""); setChannel(""); }}>{t("polish.resetFilters")}</button></div> : null}
    {error ? <div className="im-alert" role="alert">{error}</div> : null}
    {!workspace.profiles.length ? <div className="im-callout"><ShieldCheck size={17} /><div><strong>{t("accounts.profileFirst")}</strong><p>{t("accounts.profileFirstHint")}</p></div></div> : null}
    {!filtered.length ? <div className="im-empty"><Bot size={34} /><h3>{t(workspace.accounts.length ? "noMatches" : "accounts.empty")}</h3><p>{t(workspace.accounts.length ? "changeFilters" : "accounts.emptyHint")}</p>{!workspace.accounts.length ? <button className="btn btn-primary" disabled={disabled} onClick={() => setEditing("new")}><Plus size={14} />{t("accounts.add")}</button> : null}</div> : <div className="im-account-grid">
      {filtered.map(account => {
        const runtime = statuses.get(account.id);
        const state = !account.enabled ? "disabled" : runtime?.state || "stopped";
        const profile = profiles.get(account.profileId);
        const accountBusy = disabled || !!working;
        return <article className={`im-account-card${state === "connected" ? " is-connected" : !account.enabled ? " is-disabled" : ""}`} key={account.id}>
          <div className="im-account-top"><div className={`im-channel-mark is-${account.channel}`}><img src={account.channel === "wecom" ? wecomIcon : weixinIcon} alt="" /></div><div className="im-account-title"><h3 title={account.name}>{account.name}</h3><span>{t(`channels.${account.channel}`)}</span></div><span className={`im-state is-${state === "connected" ? "online" : state === "degraded" || state === "error" ? "error" : "idle"}`} title={runtime?.detail}><i />{t(`states.${state}`, { defaultValue: state })}</span></div>
          <button type="button" className="im-profile-binding" disabled={!profile || accountBusy} title={t("accounts.openProfileResources")} onClick={() => profile && onOpenProfile(profile.id, profile.skillNames.length || profile.skillPackageBindings?.length || !profile.connectorIds.length ? "skill" : "connector")}><Layers3 size={15} /><span><small>{t("accounts.profile")}</small><strong>{profile?.name || t("accounts.missingProfile")}</strong></span><ArrowUpRight size={13} /></button>
          {profile ? <ImAccountResourceSummary profile={profile} resources={resourceSummaries.get(profile.config.repoPath || "") || undefined} failed={resourceSummaries.get(profile.config.repoPath || "") === null} /> : null}
          <dl className="im-account-details"><div><dt>{t("accounts.access")}</dt><dd title={t(`policies.${account.access.dmPolicy}`)}>{t(`policies.${account.access.dmPolicy}`, { defaultValue: account.access.dmPolicy })}{account.channel === "wecom" ? ` · ${t("accounts.group")} ${t(`policies.${account.access.groupPolicy}`, { defaultValue: account.access.groupPolicy })}` : ""}</dd></div><div><dt>{t("accounts.identity")}</dt><dd className="im-account-identity"><code title={account.credentials.botId}>{account.credentials.botId || t("accounts.unbound")}</code><button type="button" disabled={!account.credentials.botId} title={t(copied === account.id ? "copied" : "polish.copyIdentity")} aria-label={`${t("polish.copyIdentity")} ${account.name}`} onClick={() => void copyIdentity(account)}>{copied === account.id ? <Check size={12} /> : <Copy size={12} />}</button></dd></div></dl>
          {runtime?.lastError ? <p className="im-card-error"><CircleAlert size={13} />{runtime.lastError}</p> : null}
          <div className="im-account-capacity"><div><span>{t("accounts.jobs")}</span><strong>{runtime?.activeJobs ?? 0}<small> / {runtime?.maxJobs ?? profile?.config.maxJobs ?? 2}</small></strong></div><div><span>{t("accounts.waiting")}</span><strong>{runtime?.waitingJobs ?? 0}</strong></div>{(runtime?.engine || profile) && <span className="im-engine-tag">{engineLabel(runtime?.engine || profile?.config.engine, t("tianji"))}</span>}</div>
          <footer><label className="im-account-enable"><span className="toggle" title={t(account.enabled ? "disable" : "enable")}><input aria-label={`${account.name} ${t("enabled")}`} type="checkbox" checked={account.enabled} disabled={accountBusy || !profile || !account.credentials.botId} onChange={event => { const enabled = event.target.checked; void act(account.id, () => save({ ...workspace, accounts: workspace.accounts.map(item => item.id === account.id ? { ...item, enabled } : item) })); }} /><span className="toggle-slider" /></span><span>{t(account.enabled ? "enabled" : "disabled")}</span></label><div className="im-actions"><button className="btn btn-secondary btn-small" disabled={accountBusy} onClick={() => setEditing(account)}><Pencil size={12} />{t("manage")}</button><button className="btn btn-ghost btn-small im-card-icon-btn" title={t("accounts.restart")} aria-label={`${t("accounts.restart")} ${account.name}`} disabled={accountBusy || !account.enabled} onClick={() => void act(account.id, async () => { await imApi.restart(account.id); await refresh(); })}><RefreshCw size={13} className={working === account.id ? "spin" : ""} /></button><button className="btn btn-ghost btn-small im-card-icon-btn im-card-delete" title={t("remove")} aria-label={`${t("remove")} ${account.name}`} disabled={accountBusy} onClick={() => void remove(account)}><Trash2 size={13} /></button></div></footer>
        </article>;
      })}
    </div>}
    {editing ? <ImAccountEditor key={editing === "new" ? "new" : editing.id} account={editing === "new" ? undefined : editing} workspace={workspace} onClose={() => setEditing(null)} save={save} /> : null}
  </>;
}
