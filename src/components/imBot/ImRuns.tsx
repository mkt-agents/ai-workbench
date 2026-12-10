import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Activity, Play, RefreshCw, Square } from "lucide-react";
import { imApi } from "../../lib/im/api";
import { useImStore } from "../../lib/im/store";
import type { ImRuntimeStatus, ImWorkspace } from "../../lib/im/types";
import { fetchWecomStatus, type WecomStatus } from "../../lib/wecomChannel";
import Select from "../Select";
import WecomDiagnosticsPage from "../WecomDiagnosticsPage";
import WecomChannelSnapshot from "../WecomChannelSnapshot";
import ImField from "./ImField";

export default function ImRuns({ workspace, status }: { workspace: ImWorkspace; status: ImRuntimeStatus | null }) {
  const { t } = useTranslation("imBot");
  const [channel, setChannel] = useState("");
  const [accountId, setAccountId] = useState("");
  const [profileId, setProfileId] = useState("");
  const [pane, setPane] = useState("status");
  const [taskProfile, setTaskProfile] = useState("");
  const [text, setText] = useState("");
  const task = useImStore(state => state.activeTask);
  const setTask = useImStore(state => state.setActiveTask);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [approvalCode, setApprovalCode] = useState("");
  const [approvalChoice, setApprovalChoice] = useState("");
  const [diagnosticStatus, setDiagnosticStatus] = useState<WecomStatus | null>(null);
  const [diagnosticView, setDiagnosticView] = useState<"requests" | "logs">("requests");
  const [requestSelection, setRequestSelection] = useState<{ requestId: string; revision: number } | null>(null);
  const running = task && !["completed", "done", "failed", "error", "cancelled", "canceled", "timeout", "busy", "ended"].includes(task.state);
  useEffect(() => {
    if (pane !== "diagnostics") return;
    let alive = true;
    void fetchWecomStatus().then(value => { if (alive) setDiagnosticStatus(value); }).catch(cause => { if (alive) setError(String(cause)); });
    return () => { alive = false; };
  }, [pane]);
  useEffect(() => {
    if (!task?.runId || !running) return;
    let alive = true; let pending = false;
    const timer = window.setInterval(() => {
      if (pending) return;
      pending = true;
      void imApi.taskStatus(task.runId).then(value => { if (alive) setTask(value); }).catch(cause => { if (alive) setError(String(cause)); }).finally(() => { pending = false; });
    }, 2000);
    return () => { alive = false; window.clearInterval(timer); };
  }, [task?.runId, running]);
  const start = async () => {
    setBusy(true); setError("");
    try { setTask(await imApi.taskStart({ profileId: taskProfile, text: text.trim() })); }
    catch (cause) { setError(String(cause)); } finally { setBusy(false); }
  };
  const cancel = async () => {
    if (!task) return;
    setBusy(true); setError("");
    try { await imApi.taskCancel(task.runId); setTask(await imApi.taskStatus(task.runId)); }
    catch (cause) { setError(String(cause)); } finally { setBusy(false); }
  };
  const respond = async () => {
    if (!task) return;
    setBusy(true); setError("");
    try {
      await imApi.taskRespond(task.runId, `${approvalCode.trim()} ${approvalChoice}`);
      setTask(await imApi.taskStatus(task.runId)); setApprovalCode(""); setApprovalChoice("");
    } catch (cause) { setError(String(cause)); } finally { setBusy(false); }
  };
  const accounts = workspace.accounts.filter(account => (!channel || account.channel === channel) && (!accountId || account.id === accountId) && (!profileId || account.profileId === profileId));
  const openRequest = (requestId: string) => {
    // A global snapshot can belong to another account than the current filters.
    // Opening its exact request explicitly resets the filters to keep it visible.
    setChannel(""); setAccountId(""); setProfileId("");
    setDiagnosticView("requests");
    setRequestSelection(current => ({ requestId, revision: (current?.revision ?? 0) + 1 }));
  };
  return <>
    <div className="im-section-head"><div><h2>{t("tabs.runs")}</h2><p>{t("runs.description")}</p></div></div>
    <div className="im-segmented"><button className={pane === "status" ? "is-active" : ""} onClick={() => setPane("status")}>{t("runs.runtime")}</button><button className={pane === "tasks" ? "is-active" : ""} onClick={() => setPane("tasks")}>{t("runs.tasks")}</button><button className={pane === "diagnostics" ? "is-active" : ""} onClick={() => setPane("diagnostics")}>{t("runs.diagnostics")}</button></div>
    {pane === "status" ? <><div className="im-toolbar"><Select aria-label={t("accounts.channel")} value={channel} onValueChange={value => { setChannel(value); setAccountId(""); }}><option value="">{t("allChannels")}</option><option value="wecom">{t("channels.wecom")}</option><option value="weixin">{t("channels.weixin")}</option></Select><Select aria-label={t("tabs.accounts")} value={accountId} onValueChange={setAccountId}><option value="">{t("runs.allAccounts")}</option>{workspace.accounts.filter(account => !channel || account.channel === channel).map(account => <option key={account.id} value={account.id}>{account.name}</option>)}</Select><Select aria-label={t("tabs.profiles")} value={profileId} onValueChange={setProfileId}><option value="">{t("runs.allProfiles")}</option>{workspace.profiles.map(profile => <option key={profile.id} value={profile.id}>{profile.name}</option>)}</Select></div>
      {!accounts.length ? <div className="im-empty"><Activity size={30} /><h3>{t("runs.empty")}</h3><p>{t("runs.emptyHint")}</p></div> : <div className="im-runtime-list">{accounts.map(account => {
        const runtime = status?.bots.find(bot => bot.accountId === account.id);
        const state = account.enabled ? runtime?.state || "stopped" : "disabled";
        return <article className="im-runtime-row" key={account.id}><div className="im-runtime-name"><strong>{account.name}</strong><span>{t(`channels.${account.channel}`)} · {workspace.profiles.find(profile => profile.id === account.profileId)?.name}</span></div><span className={`im-state ${state === "connected" ? "is-online" : state === "error" || state === "degraded" ? "is-error" : "is-idle"}`}><i />{t(`states.${state}`, { defaultValue: state })}</span><div className="im-runtime-stats"><span>{t("accounts.jobs")} <b>{runtime?.activeJobs ?? 0}/{runtime?.maxJobs ?? "–"}</b></span><span>{t("accounts.waiting")} <b>{runtime?.waitingJobs ?? 0}</b></span><span>{t("runs.sharedTasks")} <b>{runtime?.sharedTasks ?? 0}</b></span></div>{runtime?.detail || runtime?.lastError ? <p className={runtime.lastError ? "im-danger" : "im-hint"}>{runtime.lastError || runtime.detail}</p> : null}</article>;
      })}</div>}</> : null}
    {pane === "tasks" ? <section className="im-task-panel"><p className="im-hint">{t("runs.taskHint")}</p><ImField label={t("accounts.profile")}><Select value={taskProfile} onValueChange={setTaskProfile} disabled={Boolean(running)}><option value="">{t("accounts.chooseProfile")}</option>{workspace.profiles.map(profile => <option key={profile.id} value={profile.id}>{profile.name}</option>)}</Select></ImField><ImField label={t("runs.taskText")}><textarea className="input-field" rows={5} value={text} disabled={Boolean(running)} placeholder={t("runs.taskPlaceholder")} onChange={event => setText(event.target.value)} /></ImField><div className="im-actions"><button className="btn btn-primary" disabled={busy || !!running || !taskProfile || !text.trim()} onClick={() => void start()}><Play size={13} />{t("runs.start")}</button>{running ? <button className="btn btn-secondary" disabled={busy} onClick={() => void cancel()}><Square size={12} />{t("runs.cancel")}</button> : null}</div>{task ? <div className="im-task-result"><div><strong>{t(`taskStates.${task.state}`, { defaultValue: task.state })}</strong><code>{task.runId}</code>{running ? <RefreshCw size={13} className="spin" /> : null}</div><pre>{task.text || task.error || t("runs.waitingResult")}</pre></div> : null}
      {task?.state === "waiting_approval" ? <div className="im-task-approval"><h3>{t("runs.approvalTitle")}</h3><pre>{task.approval || t("runs.approvalMissing")}</pre><p className="im-hint">{t("runs.approvalHint")}</p><div className="im-form-grid"><ImField label={t("runs.approvalCode")}><input className="input-field im-mono" value={approvalCode} maxLength={4} autoComplete="off" onChange={event => setApprovalCode(event.target.value)} /></ImField><ImField label={t("runs.approvalChoice")}><Select value={approvalChoice} onValueChange={setApprovalChoice}><option value="">{t("runs.chooseResponse")}</option><option value="1">{t("runs.choiceOne")}</option><option value="2">{t("runs.choiceTwo")}</option><option value="3">{t("runs.choiceThree")}</option></Select></ImField></div><button className="btn btn-primary" disabled={busy || approvalCode.trim().length !== 4 || !approvalChoice} onClick={() => void respond()}>{t("runs.sendApproval")}</button></div> : null}
      {error ? <div className="im-alert" role="alert">{error}</div> : null}</section> : null}
    {pane === "diagnostics" ? <section className="im-diagnostics"><div className="im-toolbar"><Select aria-label={t("accounts.channel")} value={channel} onValueChange={value => { setChannel(value); setAccountId(""); }}><option value="">{t("allChannels")}</option><option value="wecom">{t("channels.wecom")}</option><option value="weixin">{t("channels.weixin")}</option></Select><Select aria-label={t("tabs.accounts")} value={accountId} onValueChange={setAccountId}><option value="">{t("runs.allAccounts")}</option>{workspace.accounts.filter(account => !channel || account.channel === channel).map(account => <option key={account.id} value={account.id}>{account.name}</option>)}</Select><Select aria-label={t("tabs.profiles")} value={profileId} onValueChange={setProfileId}><option value="">{t("runs.allProfiles")}</option>{workspace.profiles.map(profile => <option key={profile.id} value={profile.id}>{profile.name}</option>)}</Select></div><div className="im-callout"><Activity size={16} /><div><strong>{t("runs.sharedScope")}</strong><p>{t("runs.sharedScopeHint")}</p></div></div><p className="im-hint">{t("runs.snapshotScope")}</p><WecomChannelSnapshot status={diagnosticStatus} onOpenRequest={openRequest} /><div className="im-segmented" role="tablist" aria-label={t("runs.diagnostics")}><button id="im-runs-requests-tab" role="tab" aria-controls="im-runs-requests-panel" aria-selected={diagnosticView === "requests"} className={diagnosticView === "requests" ? "is-active" : ""} onClick={() => setDiagnosticView("requests")}>{t("runs.requestEvents")}</button><button id="im-runs-logs-tab" role="tab" aria-controls="im-runs-logs-panel" aria-selected={diagnosticView === "logs"} className={diagnosticView === "logs" ? "is-active" : ""} onClick={() => setDiagnosticView("logs")}>{t("runs.sessionLogs")}</button></div><WecomDiagnosticsPage scope={{ channel: channel || undefined, accountId: accountId || undefined, profileId: profileId || undefined }} status={diagnosticStatus} view={diagnosticView} tabsId="im-runs" requestSelection={requestSelection} onOpenRequest={openRequest} />{error ? <div className="im-alert" role="alert">{error}</div> : null}</section> : null}
  </>;
}

