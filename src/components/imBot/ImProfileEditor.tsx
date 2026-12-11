import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { FolderOpen, ShieldCheck } from "lucide-react";
import { useGlobalStore } from "../../core/store";
import type { ImAnswerConfig, ImProfile, ImWorkspace } from "../../lib/im/types";
import { fetchWecomWorkspaceSyncStatus, setWecomWorkspaceSyncEnabled, type WecomWorkspaceSyncStatus } from "../../lib/wecomChannel";
import { useConfirm } from "../ConfirmModal";
import ImField from "./ImField";
import ImModal from "./ImModal";
import CapabilityResourcePicker from "../capabilities/CapabilityResourcePicker";
import ImEngineSettings from "./ImEngineSettings";

export default function ImProfileEditor({ profile, workspace, onClose, save }: { profile: ImProfile; workspace: ImWorkspace; onClose: () => void; save: (workspace: ImWorkspace) => Promise<void> }) {
  const { t } = useTranslation("imBot");
  const confirm = useConfirm();
  const pickDirectory = useGlobalStore(state => state.invokePickDirectory);
  const [draft, setDraft] = useState(() => structuredClone(profile));
  const openedRevision = useRef(workspace.revision);
  const openedProfile = useRef(JSON.stringify(profile));
  const [busy, setBusy] = useState(false);
  const [engineBusy, setEngineBusy] = useState(false);
  const [error, setError] = useState("");
  const [catalogBusy, setCatalogBusy] = useState(false);
  const [pane, setPane] = useState("engine");
  const [workspaceSync, setWorkspaceSync] = useState<WecomWorkspaceSyncStatus | null>(null);
  const affected = workspace.accounts.filter(account => account.profileId === profile.id);
  const patch = (config: Partial<ImAnswerConfig>) => setDraft(current => ({ ...current, config: { ...current.config, ...config } }));
  useEffect(() => {
    if (draft.config.engine !== "dsh") return;
    let alive = true;
    void fetchWecomWorkspaceSyncStatus().then(value => { if (alive) setWorkspaceSync(value); }).catch(cause => { if (alive) setError(String(cause)); });
    return () => { alive = false; };
  }, [draft.config.engine]);
  const toggleWorkspaceSync = async (enabled: boolean) => {
    if (!await confirm({ title: t("profiles.syncTitle"), message: t("profiles.syncConfirm"), icon: "warning" })) return;
    setCatalogBusy(true); setError("");
    try { setWorkspaceSync(await setWecomWorkspaceSyncEnabled(enabled)); }
    catch (cause) { setError(String(cause)); } finally { setCatalogBusy(false); }
  };
  const changeSelection = (key: "skillNames" | "connectorIds" | "mcpServerIds", id: string, checked: boolean) => setDraft(current => {
    if (key !== "connectorIds" || !checked) return { ...current, [key]: checked ? [...new Set([...current[key], id])] : current[key].filter(item => item !== id) };
    const selected = workspace.connectors.find(connector => connector.id === id);
    // The runtime takes one resource per capability (and one notification per service).
    const retained = current.connectorIds.filter(existingId => {
      const existing = workspace.connectors.find(connector => connector.id === existingId);
      return !existing || existing.kind !== selected?.kind || (existing.kind === "notification" && existing.config.service !== selected?.config.service);
    });
    return { ...current, connectorIds: [...retained, id] };
  });
  const chooseDirectory = async (key: "repoPath" | "docDir") => {
    try { const path = await pickDirectory(); if (path) patch({ [key]: path }); } catch (cause) { setError(String(cause)); }
  };
  const submit = async () => {
    setError("");
    if (workspace.revision !== openedRevision.current) { setError(t("profiles.staleDraft")); return; }
    if (draft.config.permission === "full" && profile.config.permission !== "full" && !await confirm({ title: t("profiles.fullTitle"), message: t("profiles.fullConfirm"), icon: "warning" })) return;
    if (affected.length && !await confirm({ title: t("profiles.impactTitle"), message: t("profiles.impactConfirm", { names: affected.map(account => `${account.name} (${t(`channels.${account.channel}`)})`).join("\n") }), icon: "warning", confirmText: t("saveApply") })) return;
    setBusy(true);
    try {
      const next = { ...draft, name: draft.name.trim(), revision: profile.revision + 1 };
      await save({ ...workspace, profiles: workspace.profiles.some(item => item.id === next.id) ? workspace.profiles.map(item => item.id === next.id ? next : item) : [...workspace.profiles, next] }); onClose();
    } catch (cause) { setError(String(cause)); } finally { setBusy(false); }
  };
  const allowManage = async () => {
    if (busy || catalogBusy || engineBusy) return false;
    return JSON.stringify(draft) === openedProfile.current || await confirm({ title: t("profiles.manageDraftTitle"), message: t("profiles.manageDraftMessage"), confirmText: t("profiles.manageDiscard"), icon: "warning" });
  };
  return <ImModal title={t(profile.revision ? "profiles.editTitle" : "profiles.add")} onClose={onClose} busy={busy || catalogBusy || engineBusy} onSave={() => void submit()} canSave={!!draft.name.trim()}>
    <ImField label={t("profiles.name")}><input className="input-field" value={draft.name} placeholder={t("profiles.namePlaceholder")} onChange={event => setDraft(current => ({ ...current, name: event.target.value }))} /></ImField>
    {affected.length ? <div className="im-callout im-compact"><ShieldCheck size={15} /><div><strong>{t("profiles.sharedCount", { count: affected.length })}</strong><p>{affected.map(account => account.name).join(" · ")}</p></div></div> : null}
    <div className="im-segmented im-editor-tabs">{["engine", "context", "resources", "prompts"].map(id => <button key={id} type="button" onClick={() => setPane(id)} className={pane === id ? "is-active" : ""}>{t(`profiles.panes.${id}`)}</button>)}</div>
    <div hidden={pane !== "engine"}><ImEngineSettings profileId={profile.id} config={draft.config} disabled={busy || catalogBusy} onChange={patch} onBusyChange={setEngineBusy} /></div>
    <div hidden={pane !== "context"} className="im-form-grid">
      {(["repoPath", "docDir"] as const).map(key => <ImField key={key} wide label={t(`profiles.${key}`)} hint={t(`profiles.${key}Hint`)}><div className="im-input-action"><input className="input-field im-mono" value={draft.config[key] || ""} onChange={event => patch({ [key]: event.target.value })} /><button className="btn btn-secondary" aria-label={t("browse")} title={t("browse")} onClick={() => void chooseDirectory(key)}><FolderOpen size={14} /></button></div></ImField>)}
      <ImField wide label={t("profiles.selfIntro")}><textarea className="input-field" rows={3} value={draft.config.selfIntro || ""} onChange={event => patch({ selfIntro: event.target.value })} /></ImField>
      {draft.config.engine === "dsh" ? <div className="im-field is-wide"><label className="im-check"><input type="checkbox" checked={workspaceSync?.installed ?? false} disabled={!workspaceSync || catalogBusy} onChange={event => void toggleWorkspaceSync(event.target.checked)} /><strong>{t("profiles.workspaceSync")}</strong></label><span className="im-hint">{t("profiles.workspaceSyncHint")}</span><span className="im-hint">{workspaceSync?.detail || (workspaceSync?.installed ? t(workspaceSync.active ? "profiles.syncActive" : "profiles.syncRestart") : "")}</span></div> : null}
    </div>
    <div hidden={pane !== "resources"}>
      <p className="im-hint">{t("profiles.resourcesHint")}</p>
      {draft.config.engine === "dsh" && draft.connectorIds.some(id => workspace.connectors.some(connector => connector.id === id && connector.kind === "wecom-business")) ? <p className="im-callout">{t("profiles.dshBusinessHint")}</p> : null}
      {(["skillNames", "connectorIds", "mcpServerIds"] as const).map(key => <CapabilityResourcePicker key={key} kind={key === "skillNames" ? "skill" : key === "connectorIds" ? "connector" : "mcp"} value={draft[key]} workspacePath={draft.config.repoPath} returnTo={`im-bots?profile=${encodeURIComponent(profile.id)}`} disabled={busy || catalogBusy} onManage={allowManage} onChange={ids => {
        if (key !== "connectorIds") { setDraft(current => ({ ...current, [key]: ids })); return; }
        const selected = ids.find(id => !draft.connectorIds.includes(id));
        if (selected) changeSelection("connectorIds", selected, true);
        else setDraft(current => ({ ...current, connectorIds: ids }));
      }} />)}
    </div>
    <div hidden={pane !== "prompts"}>
      {(["enhanceDm", "enhanceGroup"] as const).map(key => <section className="im-form-section" key={key}><label className="im-check"><input type="checkbox" checked={Boolean(draft.config[key === "enhanceDm" ? "enhanceDmEnabled" : "enhanceGroupEnabled"])} onChange={event => patch({ [key === "enhanceDm" ? "enhanceDmEnabled" : "enhanceGroupEnabled"]: event.target.checked })} /><strong>{t(`profiles.${key}`)}</strong></label><textarea className="input-field im-prompt" rows={7} value={draft.config[key] || ""} onChange={event => patch({ [key]: Array.from(event.target.value).slice(0, 2000).join("") })} placeholder={t("profiles.promptPlaceholder")} /><p className="im-hint">{t("profiles.promptCount", { count: Array.from(draft.config[key] || "").length, max: 2000 })}</p></section>)}
    </div>
    {error ? <div className="im-alert" role="alert">{error}</div> : null}
  </ImModal>;
}
