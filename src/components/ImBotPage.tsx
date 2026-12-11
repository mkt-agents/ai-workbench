import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Activity, Bot, Layers3, RefreshCw, ShieldCheck, Blocks } from "lucide-react";
import { useImStore } from "../lib/im/store";
import type { ImWorkspace } from "../lib/im/types";
import ImAccounts from "./imBot/ImAccounts";
import ImProfiles from "./imBot/ImProfiles";
import ImRuns from "./imBot/ImRuns";
import { openCapabilityCenter } from "../lib/capabilities/navigation";
import { allowProfileNavigation, setProfileLocation } from "../lib/im/profileEditor";
import useTauriEvent from "../hooks/useTauriEvent";

const TABS = [
  { id: "accounts", icon: Bot }, { id: "profiles", icon: Layers3 }, { id: "runs", icon: Activity },
] as const;
type Tab = typeof TABS[number]["id"];

export default function ImBotPage() {
  const { t } = useTranslation("imBot");
  const workspace = useImStore(state => state.workspace);
  const status = useImStore(state => state.status);
  const loading = useImStore(state => state.loading);
  const busy = useImStore(state => state.busy);
  const error = useImStore(state => state.error);
  const initialize = useImStore(state => state.initialize);
  const refreshStatus = useImStore(state => state.refreshStatus);
  const saveWorkspace = useImStore(state => state.saveWorkspace);
  const apply = useImStore(state => state.apply);
  const [tab, setTab] = useState<Tab>(() => { const query = new URLSearchParams(window.location.hash.split("?")[1]); return query.has("profile") || query.get("view") === "profiles" ? "profiles" : "accounts"; });
  const [editingProfile, setEditingProfile] = useState(false);
  const editingChanged = useCallback((value: boolean) => setEditingProfile(value), []);
  const [profileToOpen, setProfileToOpen] = useState<string | null>(null);
  const [actionError, setActionError] = useState("");
  const [refreshing, setRefreshing] = useState(false);
  const acceptedHash = useRef(window.location.hash);
  useEffect(() => {
    void initialize().catch(cause => setActionError(String(cause)));
    void refreshStatus().catch(() => {});
    const timer = window.setInterval(() => { if (!document.hidden) void refreshStatus().catch(() => {}); }, 5000);
    return () => window.clearInterval(timer);
  }, [initialize, refreshStatus]);
  useTauriEvent("im-profiles-changed", () => { void initialize().catch(cause => setActionError(String(cause))); });
  useEffect(() => {
    let generation = 0;
    const syncTab = () => {
      if (!/^#\/?im-bots(?:\?|$)/.test(window.location.hash)) return;
      const query = new URLSearchParams(window.location.hash.split("?")[1]);
      const id = query.get("profile");
      const requested = id ? "profiles" : query.get("view");
      if (requested !== "accounts" && requested !== "profiles" && requested !== "runs") return;
      if (requested === tab) return;
      const hash = window.location.hash, request = ++generation;
      void (async () => {
        if (!await allowProfileNavigation()) { if (request === generation) window.history.replaceState(null, "", acceptedHash.current); return; }
        if (request !== generation) return;
        acceptedHash.current = hash; setTab(requested); setProfileToOpen(id);
      })();
    };
    const rememberLocation = () => { acceptedHash.current = window.location.hash; };
    acceptedHash.current = window.location.hash;
    window.addEventListener("im-profile-location-changed", rememberLocation);
    window.addEventListener("hashchange", syncTab);
    return () => { generation++; window.removeEventListener("hashchange", syncTab); window.removeEventListener("im-profile-location-changed", rememberLocation); };
  }, [tab]);

  const save = async (next: ImWorkspace) => {
    setActionError("");
    try { await saveWorkspace(next); await apply(); }
    catch (cause) { setActionError(String(cause)); throw cause; }
  };
  const refresh = async () => {
    setRefreshing(true); setActionError("");
    try { await initialize(); await refreshStatus(); } catch (cause) { setActionError(String(cause)); }
    finally { setRefreshing(false); }
  };
  const online = status?.bots.filter(bot => bot.state === "connected").length ?? 0;
  const enabled = workspace?.accounts.filter(account => account.enabled).length ?? 0;
  return <div className="im-page">
    <header className="im-page-head">
      <div className="im-page-mark" aria-hidden="true"><Bot size={23} /></div><div className="im-page-heading"><div className="im-page-title"><h1>{t("polish.title")}</h1></div><p>{t("polish.subtitle")}</p></div>
      <div className="im-head-actions">
        <button className="btn btn-secondary btn-small" onClick={() => { void (async () => { if (await allowProfileNavigation()) openCapabilityCenter({ returnTo: "im-bots" }); })(); }}><Blocks size={13} />{t("capabilityCenter")}</button>
        <button className="btn btn-secondary btn-small im-refresh" onClick={() => void refresh()} disabled={refreshing || loading} title={t("refresh")} aria-label={t("refresh")}><RefreshCw size={13} className={refreshing ? "spin" : ""} /></button>
      </div>
    </header>
    <nav className="im-tabs" aria-label={t("navigation")}>
      <div className="im-tab-switch">{TABS.map(({ id, icon: Icon }) => <button type="button" key={id} className={tab === id ? "is-active" : ""} aria-current={tab === id ? "page" : undefined} onClick={() => { if (id === tab) return; void (async () => { if (!await allowProfileNavigation()) return; setTab(id); setProfileToOpen(null); if (id === "profiles") setProfileLocation(); else window.history.replaceState(null, "", `#im-bots?view=${id}`); })(); }}><Icon size={14} /><span>{t(`tabs.${id}`)}</span>{id === "accounts" && workspace?.accounts.length ? <span className="im-tab-count">{workspace.accounts.length}</span> : id === "profiles" && workspace?.profiles.length ? <span className="im-tab-count">{workspace.profiles.length}</span> : null}</button>)}</div>
      <div className="im-page-status"><span className="im-online-count"><i className={online ? "is-online" : ""} />{t("onlineCount", { online, total: enabled })}</span><span className="im-local"><ShieldCheck size={12} />{t("local")}</span></div>
    </nav>
    {actionError || error ? <div className="im-alert" role="alert">{actionError || error}</div> : null}
    <main className={`im-content${tab === "profiles" && editingProfile ? " is-profile-editing" : ""}`}>
      {loading && !workspace ? <div className="im-empty"><RefreshCw className="spin" size={24} /><h2>{t("loading")}</h2></div> : !workspace ? <div className="im-empty"><h2>{t("loadFailed")}</h2><button className="btn btn-primary" onClick={() => void initialize().catch(cause => setActionError(String(cause)))}>{t("retry")}</button></div> : <>
        {tab === "accounts" ? <ImAccounts workspace={workspace} status={status} save={save} disabled={busy} refresh={refreshStatus} onOpenProfile={id => { setProfileToOpen(id); setProfileLocation(id); setTab("profiles"); }} /> : null}
        {tab === "profiles" ? <ImProfiles workspace={workspace} disabled={busy} selectedProfileId={profileToOpen} onEditingChange={editingChanged} /> : null}
        {tab === "runs" ? <ImRuns workspace={workspace} status={status} /> : null}
      </>}
    </main>
  </div>;
}
