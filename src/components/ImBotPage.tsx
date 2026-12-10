import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Activity, BookOpen, Bot, Cable, Layers3, Plug, RefreshCw, ShieldCheck } from "lucide-react";
import { useImStore } from "../lib/im/store";
import type { ImWorkspace } from "../lib/im/types";
import ImAccounts from "./imBot/ImAccounts";
import ImProfiles from "./imBot/ImProfiles";
import ImSkills from "./imBot/ImSkills";
import ImConnectors from "./imBot/ImConnectors";
import ImRuns from "./imBot/ImRuns";
import ImMcpAccess from "./imBot/ImMcpAccess";

const TABS = [
  { id: "accounts", icon: Bot }, { id: "profiles", icon: Layers3 }, { id: "skills", icon: BookOpen },
  { id: "connectors", icon: Cable }, { id: "runs", icon: Activity }, { id: "mcp", icon: Plug },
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
  const [tab, setTab] = useState<Tab>("accounts");
  const [actionError, setActionError] = useState("");
  const [refreshing, setRefreshing] = useState(false);
  useEffect(() => {
    void initialize().catch(cause => setActionError(String(cause)));
    void refreshStatus().catch(() => {});
    const timer = window.setInterval(() => { if (!document.hidden) void refreshStatus().catch(() => {}); }, 5000);
    return () => window.clearInterval(timer);
  }, [initialize, refreshStatus]);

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
      <div><div className="im-page-title"><Bot size={21} /><h1>{t("title")}</h1><span className="im-local"><ShieldCheck size={12} />{t("local")}</span></div><p>{t("subtitle")}</p></div>
      <div className="im-head-actions"><span className="im-online-count"><i className={online ? "is-online" : ""} />{t("onlineCount", { online, total: enabled })}</span>
        <button className="btn btn-secondary btn-small" onClick={() => void refresh()} disabled={refreshing || loading} title={t("refresh")}><RefreshCw size={13} className={refreshing ? "spin" : ""} /><span>{t("refresh")}</span></button>
      </div>
    </header>
    <nav className="im-tabs" aria-label={t("navigation")}>
      {TABS.map(({ id, icon: Icon }) => <button type="button" key={id} className={tab === id ? "is-active" : ""} aria-current={tab === id ? "page" : undefined} onClick={() => setTab(id)}><Icon size={15} /><span>{t(`tabs.${id}`)}</span>{id === "accounts" && workspace?.accounts.length ? <span className="im-tab-count">{workspace.accounts.length}</span> : null}</button>)}
    </nav>
    {actionError || error ? <div className="im-alert" role="alert">{actionError || error}</div> : null}
    <main className="im-content">
      {loading && !workspace ? <div className="im-empty"><RefreshCw className="spin" size={24} /><h2>{t("loading")}</h2></div> : !workspace ? <div className="im-empty"><h2>{t("loadFailed")}</h2><button className="btn btn-primary" onClick={() => void initialize().catch(cause => setActionError(String(cause)))}>{t("retry")}</button></div> : <>
        {tab === "accounts" ? <ImAccounts workspace={workspace} status={status} save={save} disabled={busy} refresh={refreshStatus} /> : null}
        {tab === "profiles" ? <ImProfiles workspace={workspace} save={save} disabled={busy} /> : null}
        {tab === "skills" ? <ImSkills workspace={workspace} save={save} disabled={busy} /> : null}
        {tab === "connectors" ? <ImConnectors workspace={workspace} save={save} disabled={busy} /> : null}
        {tab === "runs" ? <ImRuns workspace={workspace} status={status} /> : null}
        {tab === "mcp" ? <ImMcpAccess workspace={workspace} /> : null}
      </>}
    </main>
  </div>;
}
