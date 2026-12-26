import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ArrowLeft, Check, CircleAlert, FolderOpen, Layers3, MessageSquareText, Save, Settings2, SlidersHorizontal, Users } from "lucide-react";
import { useGlobalStore } from "../../core/store";
import { useImStore } from "../../lib/im/store";
import { imApi } from "../../lib/im/api";
import type { ImAnswerConfig, ImProfile, ImProfileApplication, ImWorkspace } from "../../lib/im/types";
import { editorMemory, preserveProfileNavigation, profileContent, readProfileLocation, registerProfileLeaveGuard, requiresFullConfirmation, retainApplication, runtimeChanged, setProfileLocation, validJobs, type ProfilePane } from "../../lib/im/profileEditor";
import type { CapabilityKind } from "../../lib/capabilities/types";
import { useConfirm } from "../ConfirmModal";
import ImField from "./ImField";
import ImEngineSettings from "./ImEngineSettings";
import ImProfileAnswers from "./ImProfileAnswers";
import ImProfileResources from "./ImProfileResources";
import ImProfileMaintenance from "./ImProfileMaintenance";

const PANES = [{ id: "common", icon: SlidersHorizontal }, { id: "resources", icon: Layers3 }, { id: "answers", icon: MessageSquareText }] as const;
const COMMON = ["repoPath", "docDir", "engine", "permission", "dshModel", "dshEffort", "codexModel", "codexEffort", "tianjiModel", "tianjiThinking"] as const;
const ANSWERS = ["answerMode", "selfIntro", "enhanceDmEnabled", "enhanceGroupEnabled", "enhanceDm", "enhanceGroup"] as const;
export default function ImProfileEditor({ profile, workspace, onClose }: { profile: ImProfile; workspace: ImWorkspace; onClose: () => void }) {
  const { t } = useTranslation("imBot");
  const confirm = useConfirm();
  const pickDirectory = useGlobalStore(state => state.invokePickDirectory);
  const statuses = useImStore(state => state.status);
  const [initial] = useState(() => editorMemory.get(profile.id));
  const [location] = useState(() => readProfileLocation(window.location.hash));
  const [draft, setDraft] = useState(() => initial?.draft || structuredClone(profile));
  const [baseline, setBaseline] = useState(() => initial?.baseline || structuredClone(profile));
  const [pane, setPane] = useState<ProfilePane>(() => location.pane || initial?.pane || "common");
  const [resourceKind, setResourceKind] = useState<CapabilityKind>(() => location.kind || initial?.resourceKind || "skill");
  const [jobs, setJobs] = useState(initial?.jobs ?? String(profile.config.maxJobs ?? 2));
  const [busy, setBusy] = useState(false);
  const [maintenanceBusy, setMaintenanceBusy] = useState(false);
  const [error, setError] = useState("");
  const [fieldError, setFieldError] = useState<ProfilePane | null>(null);
  const [application, setApplication] = useState<ImProfileApplication | null>(initial?.application || null);
  const [refreshVersion, setRefreshVersion] = useState(0);
  const [usersOpen, setUsersOpen] = useState(false);
  const [resourceVisited, setResourceVisited] = useState(pane === "resources");
  const scroll = useRef(initial?.scroll || {});
  const scroller = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const operation = useRef(false);
  const departing = useRef(false);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const dirty = !baseline.revision || profileContent(draft) !== profileContent(baseline) || jobs !== String(baseline.config.maxJobs ?? 2);
  const blocked = busy || maintenanceBusy;
  const current = workspace.profiles.find(item => item.id === profile.id);
  const conflict = baseline.revision ? !current || profileContent(current) !== profileContent(baseline) : Boolean(current);
  const affected = workspace.accounts.filter(account => account.profileId === draft.id);
  const live = affected.filter(account => account.enabled && statuses?.bots.some(bot => bot.accountId === account.id && ["connected", "connecting", "reconnecting"].includes(bot.state)));
  const patch = (config: Partial<ImAnswerConfig>) => setDraft(value => ({ ...value, config: { ...value.config, ...config } }));
  const remember = useCallback(() => { if (!departing.current) editorMemory.put({ draft, baseline, pane, resourceKind, jobs, application, scroll: scroll.current }); }, [draft, baseline, pane, resourceKind, jobs, application]);
  useEffect(() => { remember(); return remember; }, [remember]);
  const allowLeave = useCallback(async () => {
    if (departing.current) return true;
    if (operation.current || maintenanceBusy) return false;
    const requestedHash = window.location.hash;
    if (dirty && !await confirm({ title: t("workbench.unsavedTitle"), message: t("workbench.unsavedMessage"), confirmText: t("workbench.discard"), icon: "warning" })) return false;
    if (window.location.hash !== requestedHash) return false;
    departing.current = true; editorMemory.clear(profile.id); return true;
  }, [confirm, dirty, maintenanceBusy, profile.id, t]);
  const leave = async () => { if (await allowLeave()) onClose(); };
  const showPane = useCallback((next: ProfilePane, focus?: string) => {
    scroll.current[pane] = scroller.current?.scrollTop || 0;
    if (next === "resources") setResourceVisited(true);
    setPane(next);
    requestAnimationFrame(() => { if (scroller.current) scroller.current.scrollTop = scroll.current[next] || 0; if (focus) panel.current?.querySelector<HTMLElement>(`[name="${focus}"]`)?.focus(); });
  }, [pane]);
  const goPane = (next: ProfilePane, focus?: string) => {
    showPane(next, focus);
    setProfileLocation(profile.id, next, resourceKind);
  };
  const goResourceKind = (kind: CapabilityKind) => {
    setResourceKind(kind);
    setProfileLocation(profile.id, "resources", kind);
  };
  useEffect(() => {
    const sync = () => {
      if (!/^#\/?im-bots(?:\?|$)/.test(window.location.hash)) return;
      const next = readProfileLocation(window.location.hash);
      if (next.id !== profile.id || !next.pane) return;
      showPane(next.pane);
      if (next.kind) setResourceKind(next.kind);
    };
    window.addEventListener("hashchange", sync);
    return () => window.removeEventListener("hashchange", sync);
  }, [profile.id, showPane]);
  useEffect(() => { if (scroller.current) scroller.current.scrollTop = scroll.current[pane] || 0; }, [pane]);
  const refreshWorkspace = useCallback(async () => {
    try { const next = await imApi.load(); if (next && mounted.current && next.revision >= (useImStore.getState().workspace?.revision ?? 0)) useImStore.setState({ workspace: next }); }
    catch (cause) { if (mounted.current) setError(String(cause)); }
  }, []);
  useEffect(() => { const focus = () => { if (!operation.current) void refreshWorkspace(); }; window.addEventListener("focus", focus); return () => window.removeEventListener("focus", focus); }, [refreshWorkspace]);
  const chooseDirectory = async (key: "repoPath" | "docDir") => {
    try { const path = await pickDirectory(); if (path) patch({ [key]: path }); } catch (cause) { setError(String(cause)); }
  };
  const save = async (retry = false) => {
    if (operation.current || maintenanceBusy || !retry && !dirty) return;
    setError(""); setFieldError(null);
    if (!retry) {
      if (!draft.name.trim()) { setError(t("workbench.nameRequired")); panel.current?.querySelector<HTMLInputElement>('[name="profileName"]')?.focus(); return; }
      if (!validJobs(jobs)) { setError(t("workbench.jobsInvalid")); setFieldError("common"); goPane("common", "maxJobs"); return; }
      if ((draft.config.engine === "dsh" || draft.config.engine === "codex") && !/^(?:[a-z]:[\\/]|\\\\[^\\]+\\[^\\]+)/i.test((draft.config.repoPath || "").trim())) {
        setError(t(draft.config.engine === "codex" ? "codex.workspaceInvalid" : "workbench.workspaceInvalid"));
        setFieldError("common"); goPane("common", "repoPath"); return;
      }
    }
    operation.current = true; setBusy(true);
    try {
      const latest = await imApi.load();
      if (!latest) throw new Error(t("loadFailed"));
      if (latest.revision >= (useImStore.getState().workspace?.revision ?? 0)) useImStore.setState({ workspace: latest });
      const saved = latest.profiles.find(item => item.id === draft.id);
      if (!retry && (baseline.revision ? !saved || profileContent(saved) !== profileContent(baseline) : Boolean(saved))) throw new Error(t("workbench.conflict"));
      if (retry && dirty && !await confirm({ title: t("workbench.retry"), message: t("workbench.retrySaved"), icon: "info" })) return;
      const candidate = { ...draft, name: draft.name.trim(), config: { ...draft.config, ...(jobs !== String(baseline.config.maxJobs ?? 2) ? { maxJobs: Number(jobs) } : {}) } };
      const needsFull = !retry && requiresFullConfirmation(baseline, candidate);
      const changed = runtimeChanged(baseline, candidate);
      const bindings = latest.accounts.filter(account => account.profileId === draft.id);
      if (!retry && (needsFull || changed && bindings.length)) {
        const running = bindings.filter(account => account.enabled && statuses?.bots.some(bot => bot.accountId === account.id && ["connected", "connecting", "reconnecting"].includes(bot.state)));
        const message = [t("workbench.impactScope", { names: bindings.map(account => `${account.name} · ${t(`channels.${account.channel}`)}`).join("\n") || t("profiles.unused") }), t("workbench.impactLive", { names: running.map(account => account.name).join("、") || t("none") }), t("workbench.impactStopped"), needsFull ? t("profiles.fullConfirm") : ""].filter(Boolean).join("\n\n");
        if (!await confirm({ title: t(needsFull ? "profiles.fullTitle" : "profiles.impactTitle"), message, confirmText: t("saveApply"), icon: "warning", size: "md" })) return;
      }
      const result = retry ? await imApi.applyProfile(draft.id, latest.revision) : await imApi.saveProfile(candidate, latest.revision);
      if (result.workspace.revision >= (useImStore.getState().workspace?.revision ?? 0)) useImStore.setState({ workspace: result.workspace });
      if (!retry) {
        const next = result.workspace.profiles.find(item => item.id === draft.id)!;
        setDraft(structuredClone(next)); setBaseline(structuredClone(next)); setJobs(String(next.config.maxJobs ?? 2));
      }
      setApplication(previous => retainApplication(previous, result.application, retry || changed));
      void useImStore.getState().refreshStatus();
    } catch (cause) { setError(String(cause)); void refreshWorkspace(); }
    finally { operation.current = false; setBusy(false); }
  };
  const saveRef = useRef(save); saveRef.current = save;
  useEffect(() => {
    const key = (event: KeyboardEvent) => { if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") { event.preventDefault(); void saveRef.current(); } };
    window.addEventListener("keydown", key); return () => window.removeEventListener("keydown", key);
  }, []);
  const reload = async () => {
    if (blocked || dirty && !await confirm({ title: t("workbench.reload"), message: t("workbench.reloadMessage"), confirmText: t("workbench.reload"), icon: "warning" })) return;
    if (current) { setDraft(structuredClone(current)); setBaseline(structuredClone(current)); setJobs(String(current.config.maxJobs ?? 2)); setError(""); setApplication(null); }
    else { departing.current = true; editorMemory.clear(profile.id); onClose(); }
  };
  const manage = useCallback(async () => {
    if (blocked || dirty && !await confirm({ title: t("workbench.unsavedTitle"), message: t("workbench.manageDraftMessage"), confirmText: t("workbench.manageDraftContinue") })) return false;
    remember();
    preserveProfileNavigation();
    return true;
  }, [blocked, dirty, confirm, remember, t]);
  const workspacePath = draft.config.repoPath;
  useEffect(() => registerProfileLeaveGuard(allowLeave, async () => await manage() ? { workspacePath } : false), [allowLeave, manage, workspacePath]);
  const changedPane = (id: ProfilePane) => id === "common" ? draft.name !== baseline.name || COMMON.some(key => draft.config[key] !== baseline.config[key]) || jobs !== String(baseline.config.maxJobs ?? 2) : id === "answers" ? ANSWERS.some(key => draft.config[key] !== baseline.config[key]) : (["skillNames", "connectorIds", "mcpServerIds", "skillPackageBindings"] as const).some(key => JSON.stringify(draft[key] || []) !== JSON.stringify(baseline[key] || []));
  const stateLabel = maintenanceBusy ? "engine.syncing" : busy ? "saving" : dirty ? "workbench.unsaved" : application?.failed.length ? "workbench.savedPartial" : application?.applied.length ? "workbench.savedApplied" : "workbench.saved";
  return <div className="ip-editor" ref={panel}>
    <header className="ip-editor-header"><button type="button" className="btn btn-ghost ip-back" disabled={blocked} onClick={() => void leave()}><ArrowLeft size={15} />{t("workbench.back")}</button><span className="ip-header-divider" /><div className="ip-editor-name"><span>{t(baseline.revision ? "profiles.editTitle" : "profiles.add")}</span><input name="profileName" aria-label={t("profiles.name")} placeholder={t("profiles.namePlaceholder")} value={draft.name} disabled={blocked} onChange={event => setDraft(value => ({ ...value, name: event.target.value }))} /></div><button type="button" className="ip-users-button" aria-expanded={usersOpen} onClick={() => setUsersOpen(value => !value)}><Users size={14} />{t("workbench.usedBy", { count: affected.length })}</button></header>
    {usersOpen ? <div className="ip-users-list">{affected.length ? affected.map(account => { const state = !account.enabled ? "disabled" : statuses?.bots.find(bot => bot.accountId === account.id)?.state || "stopped"; return <span key={account.id}><strong>{account.name}</strong><small>{t(`channels.${account.channel}`)}</small><span>{t(`states.${state}`, { defaultValue: state })}</span></span>; }) : <p>{t("profiles.unused")}</p>}</div> : null}
    <div className="ip-editor-layout"><nav className="ip-editor-nav" aria-label={t("workbench.configNavigation")}>{PANES.map(({ id, icon: Icon }) => <button type="button" key={id} aria-current={pane === id ? "page" : undefined} onClick={() => goPane(id)}><Icon size={16} /><span><strong>{t(`workbench.panes.${id}`)}</strong><small>{t(`workbench.paneHints.${id}`)}</small></span>{fieldError === id ? <CircleAlert size={13} className="im-danger" /> : changedPane(id) ? <i aria-label={t("workbench.unsaved")} /> : null}</button>)}<div className="ip-nav-foot"><Settings2 size={14} /><span>{t("workbench.scopeHint")}</span></div></nav>
      <div className="ip-editor-scroll" ref={scroller} onScroll={event => { scroll.current[pane] = event.currentTarget.scrollTop; }}><div className="ip-editor-form">
        <div className="ip-section-title"><h2>{t(`workbench.panes.${pane}`)}</h2><p>{t(`workbench.descriptions.${pane}`)}</p></div>
        {conflict ? <div className="ip-conflict" role="alert"><CircleAlert size={16} /><span>{t("workbench.conflict")}</span><button type="button" className="btn btn-secondary btn-small" disabled={blocked} onClick={() => void reload()}>{t("workbench.reload")}</button></div> : null}
        {error ? <div className="im-alert" role="alert">{error}</div> : null}
        <div hidden={pane !== "common"}>
          <div className="im-form-grid">
            {(["repoPath", "docDir"] as const).map(key => <ImField key={key} label={t(`profiles.${key}`)} hint={t(`profiles.${key}Hint`)}><div className="im-input-action"><input name={key} aria-label={t(`profiles.${key}`)} className="input-field im-mono" value={draft.config[key] || ""} placeholder={key === "repoPath" ? "D:\\workspace\\project" : "doc"} disabled={blocked} onChange={event => patch({ [key]: event.target.value })} /><button type="button" className="btn btn-secondary" aria-label={`${t("browse")} · ${t(`profiles.${key}`)}`} disabled={blocked} onClick={() => void chooseDirectory(key)}><FolderOpen size={14} />{t("workbench.choose")}</button></div></ImField>)}
          </div>
          <ImEngineSettings profileId={draft.id} config={draft.config} jobs={jobs} onJobsChange={setJobs} disabled={blocked} onChange={patch} refreshVersion={refreshVersion} />
          {draft.config.engine === "dsh" ? <ImProfileMaintenance disabled={busy} onBusyChange={setMaintenanceBusy} onSynced={() => setRefreshVersion(value => value + 1)} /> : null}
        </div>
        <div hidden={pane !== "resources"}>{resourceVisited ? <ImProfileResources draft={draft} active={pane === "resources"} kind={resourceKind} onKindChange={goResourceKind} disabled={blocked} onChange={value => setDraft(before => ({ ...before, ...value }))} onManage={manage} /> : null}</div>
        <div hidden={pane !== "answers"}><ImProfileAnswers config={draft.config} disabled={blocked} patch={patch} /></div>
      </div></div>
    </div>
    {application?.failed.length ? <div className="ip-application" role="status"><CircleAlert size={15} /><div><strong>{t("workbench.savedPartial")}</strong>{application.failed.map((item, index) => <p key={`${item.id}:${index}`}>{workspace.accounts.find(account => account.id === item.id)?.name}{item.id ? " · " : ""}{item.message}</p>)}</div><button type="button" className="btn btn-secondary btn-small" disabled={blocked || conflict} onClick={() => void save(true)}>{t("workbench.retry")}</button></div> : null}
    <footer className="ip-savebar"><div className={`ip-save-state${dirty ? " is-dirty" : ""}`} aria-live="polite">{!dirty && !blocked ? <Check size={15} /> : <span className="ip-state-dot" />}<div><strong>{t(stateLabel)}</strong><small>{application && !dirty ? t("workbench.appliedCount", { count: application.applied.length }) : t("workbench.saveHint", { count: live.length })}</small></div></div><button type="button" className="btn btn-secondary" disabled={blocked} onClick={() => void leave()}>{t("workbench.back")}</button><button type="button" className="btn btn-primary" disabled={blocked || !dirty || conflict} onClick={() => void save()}><Save size={14} />{t(blocked ? "saving" : "saveApply")}<kbd>Ctrl S</kbd></button></footer>
  </div>;
}
