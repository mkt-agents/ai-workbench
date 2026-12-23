import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Activity, ArrowUpRight, Check, CheckCircle2, Copy, FileText, Layers3, Play, RefreshCw, ShieldCheck, Square } from "lucide-react";
import { useGlobalStore } from "../../core/store";
import { effectivePermission, engineLabel } from "../../lib/im/profileEditor";
import { imApi } from "../../lib/im/api";
import { useImStore } from "../../lib/im/store";
import type { ImWorkspace } from "../../lib/im/types";
import Select from "../Select";
import ImField from "./ImField";

export const taskIsActive = (state: string) => !["completed", "done", "failed", "error", "cancelled", "canceled", "timeout", "busy", "ended"].includes(state);

export default function ImRunTaskPanel({ workspace, onOpenRequest }: { workspace: ImWorkspace; onOpenRequest: (requestId: string) => void }) {
  const { t } = useTranslation("imBot");
  const task = useImStore(state => state.activeTask);
  const setTask = useImStore(state => state.setActiveTask);
  const draft = useImStore(state => state.runTaskDraft);
  const setDraft = useImStore(state => state.setRunTaskDraft);
  const copyToClipboard = useGlobalStore(state => state.invokeCopyToClipboard);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [pollError, setPollError] = useState("");
  const [copied, setCopied] = useState(false);
  const [approvalCode, setApprovalCode] = useState("");
  const [approvalChoice, setApprovalChoice] = useState("");
  const copiedTimer = useRef<ReturnType<typeof setTimeout>>();
  const mounted = useRef(true);
  const actionPending = useRef(false);
  const statusGeneration = useRef(0);
  const running = !!task && taskIsActive(task.state);
  const profile = workspace.profiles.find(profile => profile.id === draft.profileId);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; clearTimeout(copiedTimer.current); }; }, []);
  useEffect(() => { setApprovalCode(""); setApprovalChoice(""); setCopied(false); setPollError(""); }, [task?.runId, task?.approval]);
  useEffect(() => {
    if (!task?.runId || !running) return;
    let alive = true; let pending = false;
    const refresh = async () => {
      if (pending || actionPending.current) return; pending = true;
      const generation = ++statusGeneration.current;
      try { const value = await imApi.taskStatus(task.runId); if (alive && generation === statusGeneration.current) { setTask(value); setPollError(""); } }
      catch (cause) { if (alive && generation === statusGeneration.current) setPollError(String(cause)); }
      finally { pending = false; }
    };
    void refresh();
    const timer = window.setInterval(() => { if (!document.hidden) void refresh(); }, 2000);
    window.addEventListener("focus", refresh);
    return () => { alive = false; window.clearInterval(timer); window.removeEventListener("focus", refresh); };
  }, [task?.runId, running, setTask]);
  const act = async (action: () => Promise<void>) => {
    if (actionPending.current) return;
    actionPending.current = true; statusGeneration.current++;
    setBusy(true); setError("");
    try { await action(); } catch (cause) { if (mounted.current) setError(String(cause)); }
    finally { actionPending.current = false; if (mounted.current) setBusy(false); }
  };
  const start = () => void act(async () => { setTask(await imApi.taskStart({ profileId: draft.profileId, text: draft.text.trim() })); });
  const refresh = () => task && void act(async () => { setTask(await imApi.taskStatus(task.runId)); setPollError(""); });
  const cancel = () => task && void act(async () => { await imApi.taskCancel(task.runId); setTask(await imApi.taskStatus(task.runId)); });
  const copy = () => task && void act(async () => {
    await copyToClipboard(task.text || task.error || ""); setCopied(true); clearTimeout(copiedTimer.current); copiedTimer.current = setTimeout(() => setCopied(false), 1800);
  });
  const respond = () => task && void act(async () => {
    await imApi.taskRespond(task.runId, `${approvalCode.trim()} ${approvalChoice}`);
    setTask(await imApi.taskStatus(task.runId)); setApprovalCode(""); setApprovalChoice("");
  });
  return <div className="im-run-task-workspace">
    <section className="im-run-task-compose" aria-label={t("runView.taskCompose")}>
      <div className="im-run-panel-heading"><span><Layers3 size={16} /></span><div><h3>{t("runView.taskCompose")}</h3><p>{t("runView.taskComposeHint")}</p></div></div>
      <ImField label={t("accounts.profile")}><Select aria-label={t("accounts.profile")} value={draft.profileId} onValueChange={profileId => setDraft({ ...draft, profileId })} disabled={running || busy}><option value="">{t("accounts.chooseProfile")}</option>{workspace.profiles.map(profile => <option key={profile.id} value={profile.id}>{profile.name}</option>)}</Select></ImField>
      {profile ? <div className="im-run-profile-summary"><span className="im-engine-tag">{engineLabel(profile.config.engine, t("tianji"))}</span><span><ShieldCheck size={12} />{t(`permissions.${effectivePermission(profile.config)}`)}</span><p title={profile.config.repoPath}>{profile.config.repoPath || t("profiles.noWorkspace")}</p></div> : null}
      {draft.profileId && !profile ? <p className="im-warning">{t("runView.missingTaskProfile")}</p> : null}
      <ImField label={t("runs.taskText")}><textarea className="input-field im-run-task-input" aria-label={t("runs.taskText")} rows={8} value={draft.text} disabled={running || busy} placeholder={t("runs.taskPlaceholder")} onChange={event => setDraft({ ...draft, text: event.target.value })} /></ImField>
      <div className="im-run-task-submit"><span>{t("runView.draftMemory")}</span><button type="button" className="btn btn-primary" disabled={busy || running || !profile || !draft.text.trim()} onClick={start}><Play size={13} />{t("runs.start")}</button></div>
    </section>
    <section className="im-run-task-output" aria-label={t("runView.taskResult")}>
      <div className="im-run-output-head"><div><FileText size={16} /><strong>{t("runView.taskResult")}</strong>{task ? <span className={`im-run-task-state is-${task.state}`}><i />{t(`taskStates.${task.state}`, { defaultValue: task.state })}</span> : null}</div><div className="im-actions">{task ? <><button type="button" className="btn btn-ghost btn-small" disabled={busy} onClick={refresh} title={t("refresh")} aria-label={t("runView.refreshTask")}><RefreshCw size={13} className={busy ? "spin" : ""} /></button><button type="button" className="btn btn-secondary btn-small" disabled={busy || !task.text && !task.error} onClick={copy}>{copied ? <Check size={13} /> : <Copy size={13} />}{t(copied ? "copied" : "runView.copyResult")}</button>{running ? <button type="button" className="btn btn-secondary btn-small" disabled={busy} onClick={cancel}><Square size={12} />{t("runs.cancel")}</button> : null}</> : null}</div></div>
      {task ? <div className="im-run-task-reference"><code title={task.runId}>{task.runId}</code><button type="button" disabled={busy} onClick={() => onOpenRequest(`wecom-${task.runId}`)}>{t("runView.taskDiagnostics")}<ArrowUpRight size={12} /></button></div> : null}
      {error || pollError ? <div className="im-alert" role="alert">{error || `${t("runView.pollFailed")} ${pollError}`}</div> : null}
      {task?.state === "waiting_approval" ? <div className="im-run-approval" role="region" aria-label={t("runs.approvalTitle")}><h3><ShieldCheck size={16} />{t("runs.approvalTitle")}</h3><pre>{task.approval || t("runs.approvalMissing")}</pre><p>{t("runs.approvalHint")}</p><div className="im-form-grid"><ImField label={t("runs.approvalCode")}><input className="input-field im-mono" aria-label={t("runs.approvalCode")} value={approvalCode} maxLength={4} autoComplete="off" onChange={event => setApprovalCode(event.target.value)} /></ImField><ImField label={t("runs.approvalChoice")}><Select aria-label={t("runs.approvalChoice")} value={approvalChoice} onValueChange={setApprovalChoice}><option value="">{t("runs.chooseResponse")}</option><option value="1">{t("runs.choiceOne")}</option><option value="2">{t("runs.choiceTwo")}</option><option value="3">{t("runs.choiceThree")}</option></Select></ImField></div><button type="button" className="btn btn-primary btn-small" disabled={busy || approvalCode.trim().length !== 4 || !approvalChoice} onClick={respond}>{t("runs.sendApproval")}</button></div> : null}
      {task?.text || task?.error ? <pre className="im-run-result-text">{task.text || task.error}</pre> : <div className="im-run-result-empty">{running ? <Activity size={25} className="im-run-working" /> : task ? <CheckCircle2 size={27} /> : <FileText size={29} />}<h3>{t(task ? running ? "runs.waitingResult" : "runView.noTaskText" : "runView.noTask")}</h3><p>{t(running ? "runView.runningHint" : "runView.resultHint")}</p></div>}
      {running ? <div className="im-run-polling"><span />{t("runView.autoTask")}</div> : null}
    </section>
  </div>;
}
