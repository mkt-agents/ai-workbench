import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Activity, ChevronDown, CircleHelp, FilterX, Gauge, ListFilter, MessagesSquare, Radio, RefreshCw, Search, Terminal, Workflow } from "lucide-react";
import { useImStore } from "../../lib/im/store";
import type { ImAccount, ImRuntimeStatus, ImWorkspace } from "../../lib/im/types";
import { fetchWecomStatus, type WecomStatus } from "../../lib/wecomChannel";
import Select from "../Select";
import WecomDiagnosticsPage from "../WecomDiagnosticsPage";
import WecomChannelSnapshot from "../WecomChannelSnapshot";
import ImRunStatus from "./ImRunStatus";
import ImRunTaskPanel, { taskIsActive } from "./ImRunTaskPanel";

type RunPane = "status" | "tasks" | "diagnostics";
const PANES = [{ id: "status", label: "runs.runtime", icon: Radio }, { id: "tasks", label: "runs.tasks", icon: Workflow }, { id: "diagnostics", label: "runs.diagnostics", icon: ListFilter }] as const;

export default function ImRuns({ workspace, status }: { workspace: ImWorkspace; status: ImRuntimeStatus | null }) {
  const { t } = useTranslation("imBot");
  const [channel, setChannel] = useState("");
  const [accountId, setAccountId] = useState("");
  const [profileId, setProfileId] = useState("");
  const [pane, setPane] = useState<RunPane>("status");
  const [diagnosticsVisited, setDiagnosticsVisited] = useState(false);
  const task = useImStore(state => state.activeTask);
  const refreshStatus = useImStore(state => state.refreshStatus);
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState("");
  const [diagnosticStatus, setDiagnosticStatus] = useState<WecomStatus | null>(null);
  const [diagnosticView, setDiagnosticView] = useState<"requests" | "logs">("requests");
  const [requestSelection, setRequestSelection] = useState<{ requestId: string; revision: number } | null>(null);
  const diagnosticsRef = useRef<HTMLDivElement>(null);
  const mounted = useRef(true);
  const fetchGeneration = useRef(0);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; fetchGeneration.current++; }; }, []);
  const loadDiagnostics = useCallback(async () => {
    const generation = ++fetchGeneration.current;
    try { const value = await fetchWecomStatus(); if (mounted.current && generation === fetchGeneration.current) { setDiagnosticStatus(value); setError(""); } }
    catch (cause) { if (mounted.current && generation === fetchGeneration.current) setError(String(cause)); }
  }, []);
  useEffect(() => { if (pane === "diagnostics") { setDiagnosticsVisited(true); void loadDiagnostics(); } }, [pane, loadDiagnostics]);
  const refresh = async () => {
    setRefreshing(true); setError("");
    try { await Promise.all([refreshStatus(), pane === "diagnostics" ? loadDiagnostics() : Promise.resolve()]); }
    catch (cause) { if (mounted.current) setError(String(cause)); }
    finally { if (mounted.current) setRefreshing(false); }
  };
  const resetFilters = () => { setChannel(""); setAccountId(""); setProfileId(""); };
  const accounts = workspace.accounts.filter(account => (!channel || account.channel === channel) && (!accountId || account.id === accountId) && (!profileId || account.profileId === profileId));
  const filteredAccounts = workspace.accounts.filter(account => (!channel || account.channel === channel) && (!profileId || account.profileId === profileId));
  const openRequest = (requestId: string) => {
    resetFilters(); setPane("diagnostics"); setDiagnosticView("requests"); setDiagnosticsVisited(true);
    setRequestSelection(current => ({ requestId, revision: (current?.revision ?? 0) + 1 }));
    requestAnimationFrame(() => diagnosticsRef.current?.scrollIntoView({ block: "nearest", behavior: "auto" }));
  };
  const inspectAccount = (account: ImAccount) => {
    setChannel(account.channel); setProfileId(account.profileId); setAccountId(account.id);
    setRequestSelection(null); setDiagnosticView("requests"); setPane("diagnostics");
  };
  const filters = !!(channel || accountId || profileId);
  const hasSnapshot = !!(diagnosticStatus?.lastPerformance || diagnosticStatus?.lastInvestigation || diagnosticStatus?.lastCrossQuery);
  return <div className="im-run-center">
    <header className="im-run-header"><div><h2>{t("tabs.runs")}</h2><p>{t("runView.description")}</p></div><div className="im-run-header-tools"><span><i />{t("runView.liveStatus")}</span><button type="button" className="btn btn-secondary btn-small" disabled={refreshing} onClick={() => void refresh()}><RefreshCw size={13} className={refreshing ? "spin" : ""} />{t("refresh")}</button></div></header>
    <nav className="im-run-nav" aria-label={t("runView.navigation")}>{PANES.map(({ id, label, icon: Icon }) => <button key={id} type="button" className={pane === id ? "is-active" : ""} aria-current={pane === id ? "page" : undefined} onClick={() => setPane(id)}><Icon size={16} /><span>{t(label)}</span>{id === "tasks" && task && taskIsActive(task.state) ? <i className={`im-run-task-dot${task.state === "waiting_approval" ? " is-waiting" : ""}`} title={t(`taskStates.${task.state}`)} /> : null}</button>)}</nav>
    {pane !== "tasks" ? <div className="im-run-filters"><span className="im-run-filter-label"><ListFilter size={14} />{t("runView.scope")}</span><Select aria-label={t("accounts.channel")} value={channel} onValueChange={value => { setChannel(value); setAccountId(""); setRequestSelection(null); }}><option value="">{t("allChannels")}</option><option value="wecom">{t("channels.wecom")}</option><option value="weixin">{t("channels.weixin")}</option></Select><Select aria-label={t("tabs.accounts")} value={accountId} onValueChange={value => { setAccountId(value); setRequestSelection(null); }}><option value="">{t("runs.allAccounts")}</option>{filteredAccounts.map(account => <option key={account.id} value={account.id}>{account.name}</option>)}</Select><Select aria-label={t("tabs.profiles")} value={profileId} onValueChange={value => { setProfileId(value); setAccountId(""); setRequestSelection(null); }}><option value="">{t("runs.allProfiles")}</option>{workspace.profiles.map(profile => <option key={profile.id} value={profile.id}>{profile.name}</option>)}</Select>{filters ? <button type="button" className="btn btn-ghost btn-small" onClick={() => { resetFilters(); setRequestSelection(null); }}><FilterX size={12} />{t("polish.resetFilters")}</button> : null}</div> : null}
    {error ? <div className="im-alert" role="alert">{error}</div> : null}
    <section hidden={pane !== "status"} aria-label={t("runs.runtime")}><ImRunStatus workspace={workspace} accounts={accounts} status={status} onOpenDiagnostics={inspectAccount} /></section>
    <section hidden={pane !== "tasks"} aria-label={t("runs.tasks")}><ImRunTaskPanel workspace={workspace} onOpenRequest={openRequest} /></section>
    {diagnosticsVisited ? <section className="im-diagnostics wecom-diagnostics-surface" hidden={pane !== "diagnostics"} aria-label={t("runs.diagnostics")}>
      <div className="im-run-diagnostic-intro"><CircleHelp size={14} /><span>{t("runView.diagnosticHint")}</span><details className="im-run-scope-help"><summary>{t("runView.scopeInfo")}<ChevronDown size={12} /></summary><p>{t("runs.sharedScopeHint")}</p></details></div>
      <div className="im-run-diagnostic-heading"><div className="im-run-record-tabs" role="tablist" aria-label={t("runs.diagnostics")}><button type="button" id="im-runs-requests-tab" role="tab" aria-controls="im-runs-requests-panel" aria-selected={diagnosticView === "requests"} className={diagnosticView === "requests" ? "is-active" : ""} onClick={() => setDiagnosticView("requests")}><Search size={13} />{t("runs.requestEvents")}</button><button type="button" id="im-runs-logs-tab" role="tab" aria-controls="im-runs-logs-panel" aria-selected={diagnosticView === "logs"} className={diagnosticView === "logs" ? "is-active" : ""} onClick={() => setDiagnosticView("logs")}><MessagesSquare size={13} />{t("runs.sessionLogs")}</button></div><span className="im-run-record-scope"><Terminal size={12} />{t(diagnosticView === "requests" ? "runView.scopedEvents" : "runView.globalLogs")}</span></div>
      <div ref={diagnosticsRef}><WecomDiagnosticsPage scope={{ channel: channel || undefined, accountId: accountId || undefined, profileId: profileId || undefined }} status={diagnosticStatus} view={pane === "diagnostics" ? diagnosticView : null} tabsId="im-runs" requestSelection={requestSelection} onOpenRequest={openRequest} /></div>
      <details className="im-run-snapshot-fold" onToggle={event => { if (event.currentTarget.open && !diagnosticStatus) void loadDiagnostics(); }}><summary><Gauge size={15} /><span><strong>{t("runView.snapshots")}</strong><small>{t("runView.snapshotHint")}</small></span><ChevronDown size={14} /></summary><div><p className="im-hint">{t("runs.snapshotScope")}</p>{hasSnapshot ? <WecomChannelSnapshot status={diagnosticStatus} onOpenRequest={openRequest} /> : <div className="im-run-snapshot-empty"><Activity size={17} />{t("runView.noSnapshots")}</div>}</div></details>
    </section> : null}
  </div>;
}