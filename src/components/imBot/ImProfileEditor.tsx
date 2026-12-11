import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { FolderOpen, RefreshCw, ShieldCheck } from "lucide-react";
import { useGlobalStore } from "../../core/store";
import type { DshModelCatalog } from "../../core/types";
import type { ImAnswerConfig, ImProfile, ImWorkspace } from "../../lib/im/types";
import { fetchWecomWorkspaceSyncStatus, setWecomWorkspaceSyncEnabled, type WecomWorkspaceSyncStatus } from "../../lib/wecomChannel";
import { imApi } from "../../lib/im/api";
import { useConfirm } from "../ConfirmModal";
import GroupedSelect from "../GroupedSelect";
import Select from "../Select";
import ImField from "./ImField";
import ImModal from "./ImModal";
import CapabilityResourcePicker from "../capabilities/CapabilityResourcePicker";

export default function ImProfileEditor({ profile, workspace, onClose, save }: { profile: ImProfile; workspace: ImWorkspace; onClose: () => void; save: (workspace: ImWorkspace) => Promise<void> }) {
  const { t } = useTranslation("imBot");
  const confirm = useConfirm();
  const aiModels = useGlobalStore(state => state.aiModels);
  const pickDirectory = useGlobalStore(state => state.invokePickDirectory);
  const [draft, setDraft] = useState(() => structuredClone(profile));
  const openedRevision = useRef(workspace.revision);
  const openedProfile = useRef(JSON.stringify(profile));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [catalog, setCatalog] = useState<DshModelCatalog | null>(null);
  const [catalogBusy, setCatalogBusy] = useState(false);
  const [pane, setPane] = useState("engine");
  const [workspaceSync, setWorkspaceSync] = useState<WecomWorkspaceSyncStatus | null>(null);
  const [notice, setNotice] = useState("");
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
  const loadModels = async (sync = false) => {
    setCatalogBusy(true); setError("");
    try {
      if (sync) { const result = await imApi.dshSync(); setNotice(result.warning || t("profiles.synced")); }
      setCatalog(await imApi.dshModels(profile.id, true, draft.config.repoPath));
    } catch (cause) { setError(String(cause)); } finally { setCatalogBusy(false); }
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
    if (busy || catalogBusy) return false;
    return JSON.stringify(draft) === openedProfile.current || await confirm({ title: t("profiles.manageDraftTitle"), message: t("profiles.manageDraftMessage"), confirmText: t("profiles.manageDiscard"), icon: "warning" });
  };
  return <ImModal title={t(profile.revision ? "profiles.editTitle" : "profiles.add")} onClose={onClose} busy={busy || catalogBusy} onSave={() => void submit()} canSave={!!draft.name.trim()}>
    <ImField label={t("profiles.name")}><input className="input-field" value={draft.name} placeholder={t("profiles.namePlaceholder")} onChange={event => setDraft(current => ({ ...current, name: event.target.value }))} /></ImField>
    {affected.length ? <div className="im-callout im-compact"><ShieldCheck size={15} /><div><strong>{t("profiles.sharedCount", { count: affected.length })}</strong><p>{affected.map(account => account.name).join(" · ")}</p></div></div> : null}
    <div className="im-segmented im-editor-tabs">{["engine", "context", "resources", "prompts"].map(id => <button key={id} type="button" onClick={() => setPane(id)} className={pane === id ? "is-active" : ""}>{t(`profiles.panes.${id}`)}</button>)}</div>
    <div hidden={pane !== "engine"} className="im-form-grid">
      <ImField label={t("profiles.engine")}><Select value={draft.config.engine || "tianji"} onValueChange={value => patch({ engine: value })}><option value="tianji">{t("tianji")}</option><option value="dsh">DeepSeek Harness (DSH)</option></Select></ImField>
      <ImField label={t("profiles.permission")} hint={t("profiles.permissionHint")}><Select value={draft.config.permission || "read"} onValueChange={value => patch({ permission: value })}>{["read", "workspace", "review", "full"].map(value => <option key={value} value={value}>{t(`permissions.${value}`)}</option>)}</Select></ImField>
      {draft.config.engine === "dsh" ? <><ImField wide label={t("profiles.model")}><GroupedSelect value={draft.config.dshModel || ""} groups={(catalog?.groups || []).map(group => ({ key: group.group, label: group.name, options: group.options.map(option => ({ value: option.value, label: option.name, hint: option.description })) }))} fallbackLabel={t("profiles.modelDefault")} staleLabel={draft.config.dshModel || undefined} searchPlaceholder={t("search")} emptyLabel={t("profiles.loadModelsHint")} onChange={value => patch({ dshModel: value })} /><div className="im-actions"><button className="btn btn-secondary btn-small" disabled={catalogBusy} onClick={() => void loadModels()}><RefreshCw size={12} className={catalogBusy ? "spin" : ""} />{t("profiles.loadModels")}</button><button className="btn btn-ghost btn-small" disabled={catalogBusy} onClick={() => void loadModels(true)}>{t("profiles.syncDsh")}</button></div></ImField><ImField label={t("profiles.thinking")}><Select value={draft.config.dshEffort || ""} onValueChange={value => patch({ dshEffort: value })}><option value="">{t("profiles.modelDefault")}</option>{(catalog?.effort?.options || ["low", "medium", "high", "max"].map(value => ({ value, name: value }))).map(option => <option key={option.value} value={option.value}>{option.name}</option>)}</Select></ImField></> : <><ImField label={t("profiles.model")}><Select value={draft.config.tianjiModel || ""} onValueChange={value => patch({ tianjiModel: value })}><option value="">{t("profiles.sceneDefault")}</option>{aiModels.map(model => <option key={model.id} value={model.id}>{model.name} · {model.model}</option>)}</Select></ImField><ImField label={t("profiles.thinking")}><Select value={draft.config.tianjiThinking || ""} onValueChange={value => patch({ tianjiThinking: value })}><option value="">{t("profiles.modelDefault")}</option>{["low", "medium", "high"].map(value => <option key={value} value={value}>{t(`thinking.${value}`)}</option>)}</Select></ImField></>}
      <ImField label={t("profiles.maxJobs")} hint={t("profiles.maxJobsHint")}><input type="number" min={1} max={32} className="input-field" value={draft.config.maxJobs ?? 2} onChange={event => patch({ maxJobs: Math.min(32, Math.max(1, Number(event.target.value) || 1)) })} /></ImField>
      <ImField label={t("profiles.answerMode")}><Select value={draft.config.answerMode || "auto"} onValueChange={value => patch({ answerMode: value })}>{["auto", "doc", "doc_code", "code", "linked"].map(value => <option key={value} value={value}>{t(`answerModes.${value}`)}</option>)}</Select></ImField>
    </div>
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
    {notice ? <p className="im-hint" role="status">{notice}</p> : null}
    {error ? <div className="im-alert" role="alert">{error}</div> : null}
  </ImModal>;
}
