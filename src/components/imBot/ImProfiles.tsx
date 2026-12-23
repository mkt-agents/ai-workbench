import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ArrowUpRight, BookOpen, Cable, Copy, Cpu, FolderGit2, Layers3, MoreHorizontal, Pencil, Plug, Plus, Search, ShieldCheck, Trash2, X } from "lucide-react";
import type { ImProfile, ImWorkspace } from "../../lib/im/types";
import { useGlobalStore } from "../../core/store";
import { useImStore } from "../../lib/im/store";
import { imApi } from "../../lib/im/api";
import { friendlyDshModel } from "../../lib/im/engineModels";
import { IM_ENGINES, effectivePermission, engineLabel, allowProfileNavigation, editorMemory, filterProfiles, profileListMemory, setProfileLocation } from "../../lib/im/profileEditor";
import { useConfirm } from "../ConfirmModal";
import Select from "../Select";
import ImProfileEditor from "./ImProfileEditor";

export default function ImProfiles({ workspace, disabled, selectedProfileId, onEditingChange }: { workspace: ImWorkspace; disabled: boolean; selectedProfileId?: string | null; onEditingChange: (value: boolean) => void }) {
  const { t } = useTranslation("imBot");
  const confirm = useConfirm();
  const models = useGlobalStore(state => state.aiModels);
  const [editing, setEditing] = useState<ImProfile | null>(() => {
    const id = selectedProfileId || new URLSearchParams(window.location.hash.split("?")[1]).get("profile");
    return id ? editorMemory.get(id)?.draft || workspace.profiles.find(profile => profile.id === id) || null : null;
  });
  const [filters, setFilters] = useState(() => ({ ...profileListMemory }));
  const [error, setError] = useState(() => new URLSearchParams(window.location.hash.split("?")[1]).has("profile") && !editing ? t("workbench.draftMissing") : "");
  const [working, setWorking] = useState(false);
  const [menu, setMenu] = useState("");
  const searchRef = useRef<HTMLInputElement>(null);
  useEffect(() => { if (error && !editing) setProfileLocation(); }, []);
  useEffect(() => { Object.assign(profileListMemory, filters); }, [filters]);
  useEffect(() => { onEditingChange(!!editing); return () => onEditingChange(false); }, [!!editing, onEditingChange]);
  useEffect(() => {
    if (!selectedProfileId || editing?.id === selectedProfileId) return;
    const profile = editorMemory.get(selectedProfileId)?.draft || workspace.profiles.find(item => item.id === selectedProfileId);
    if (profile) { setEditing(profile); setProfileLocation(profile.id); }
  }, [selectedProfileId]);
  useEffect(() => {
    let generation = 0;
    const hash = () => {
      if (!/^#\/?im-bots(?:\?|$)/.test(window.location.hash)) return;
      const query = new URLSearchParams(window.location.hash.split("?")[1]);
      if (!query.has("profile") && query.get("view") !== "profiles") return;
      const id = query.get("profile");
      const location = window.location.hash;
      const request = ++generation;
      if (id === editing?.id || !id && !editing) return;
      void (async () => {
        if (!await allowProfileNavigation()) { if (request === generation) setProfileLocation(editing?.id); return; }
        if (request !== generation || window.location.hash !== location) return;
        const profile = id ? editorMemory.get(id)?.draft || useImStore.getState().workspace?.profiles.find(item => item.id === id) : null;
        setEditing(profile || null); if (id && !profile) { setError(t("workbench.draftMissing")); setProfileLocation(); }
      })();
    };
    window.addEventListener("hashchange", hash); return () => { generation++; window.removeEventListener("hashchange", hash); };
  }, [editing?.id, t]);
  useEffect(() => {
    const key = (event: KeyboardEvent) => { if (event.key === "/" && !event.ctrlKey && !event.metaKey && !event.altKey && !event.isComposing && !editing && !(event.target as HTMLElement)?.closest("input,textarea,[contenteditable=true],.mp-menu")) { event.preventDefault(); searchRef.current?.focus(); } };
    window.addEventListener("keydown", key); return () => window.removeEventListener("keydown", key);
  }, [editing]);
  useEffect(() => {
    if (!menu) return;
    const close = (event: PointerEvent) => { if (!(event.target as HTMLElement)?.closest(".ip-card-menu")) setMenu(""); };
    const key = (event: KeyboardEvent) => { if (event.key === "Escape") { setMenu(""); document.getElementById(`profile-menu-${menu}`)?.focus(); } };
    document.addEventListener("pointerdown", close); window.addEventListener("keydown", key);
    return () => { document.removeEventListener("pointerdown", close); window.removeEventListener("keydown", key); };
  }, [menu]);
  const open = (profile: ImProfile) => { setError(""); setMenu(""); setEditing(profile); setProfileLocation(profile.id); };
  const create = () => open({ id: crypto.randomUUID(), name: "", revision: 0, config: { engine: "tianji", permission: "read", answerMode: "auto", maxJobs: 2 }, skillNames: [], mcpServerIds: [], connectorIds: [] });
  const remove = async (profile: ImProfile) => {
    setMenu("");
    if (working || !await confirm({ title: t("profiles.removeTitle"), message: t("profiles.removeConfirm", { name: profile.name }), confirmText: t("remove"), icon: "danger" })) return;
    setWorking(true);
    try { setError(""); useImStore.setState({ workspace: await imApi.deleteProfile(profile.id, useImStore.getState().workspace?.revision ?? workspace.revision) }); }
    catch (cause) { setError(String(cause)); } finally { setWorking(false); }
  };
  if (editing) return <ImProfileEditor key={editing.id} profile={editing} workspace={workspace} onClose={() => { setEditing(null); setProfileLocation(); }} />;
  const profiles = filterProfiles(workspace.profiles, workspace.accounts, filters, Object.fromEntries(models.map(model => [model.id, `${model.name} ${model.model}`])));
  const filtering = !!(filters.search || filters.engine || filters.usage);
  const reset = () => setFilters({ search: "", engine: "", usage: "" });
  return <div className="ip-library">
    <div className="im-section-head"><div><h2>{t("polish.profileLibrary")}<span className="im-section-count">{workspace.profiles.length}</span></h2><p>{t("profiles.description")}</p></div><button type="button" className="btn btn-primary btn-small" disabled={disabled || working} onClick={create}><Plus size={14} />{t("profiles.add")}</button></div>
    <div className="ip-list-controls"><label className="im-search"><Search size={14} /><input ref={searchRef} aria-label={t("profiles.search")} placeholder={t("workbench.searchProfiles")} value={filters.search} onChange={event => setFilters(value => ({ ...value, search: event.target.value }))} onKeyDown={event => { if (event.key === "Escape") setFilters(value => ({ ...value, search: "" })); }} />{filters.search ? <button type="button" aria-label={t("polish.clearSearch")} onClick={() => setFilters(value => ({ ...value, search: "" }))}><X size={12} /></button> : <kbd>/</kbd>}</label><Select aria-label={t("profiles.engine")} value={filters.engine} onValueChange={engine => setFilters(value => ({ ...value, engine }))}><option value="">{t("workbench.allEngines")}</option>{IM_ENGINES.map(engine => <option key={engine} value={engine}>{engineLabel(engine, t("tianji"))}</option>)}</Select><Select aria-label={t("workbench.usage")} value={filters.usage} onValueChange={usage => setFilters(value => ({ ...value, usage }))}><option value="">{t("workbench.allUsage")}</option><option value="used">{t("workbench.used")}</option><option value="unused">{t("workbench.unused")}</option></Select></div>
    {filtering ? <div className="im-filter-feedback"><span>{t("workbench.results", { count: profiles.length })}</span><button type="button" onClick={reset}>{t("polish.resetFilters")}</button></div> : null}
    {error ? <div className="im-alert" role="alert">{error}</div> : null}
    {!profiles.length ? <div className="im-empty"><Layers3 size={34} /><h3>{t(workspace.profiles.length ? "noMatches" : "profiles.empty")}</h3><p>{t(workspace.profiles.length ? "changeFilters" : "profiles.emptyHint")}</p><button type="button" className="btn btn-primary" disabled={disabled || working} onClick={workspace.profiles.length ? reset : create}>{t(workspace.profiles.length ? "polish.resetFilters" : "profiles.add")}</button></div> : <div className="im-resource-list im-profile-grid">
      {profiles.map(profile => {
        const accounts = workspace.accounts.filter(account => account.profileId === profile.id);
        const { config } = profile;
        const selected = models.find(model => model.id === config.tianjiModel);
        let model = selected?.name || selected?.model || t("profiles.sceneDefault");
        if (config.engine === "dsh") model = config.dshModel ? friendlyDshModel(config.dshModel) : t("engine.dshAutomatic");
        if (config.engine === "codex") model = config.codexModel || t("codex.defaultModel");
        return <article className="im-resource-card im-profile-card" key={profile.id}><div className="im-profile-card-top"><div className="im-resource-icon"><Layers3 size={19} /></div><div className="im-resource-main"><h3>{profile.name}</h3><p><span className="im-engine-tag">{engineLabel(config.engine, t("tianji"))}</span><span className="im-profile-permission"><ShieldCheck size={12} />{t(`permissions.${effectivePermission(config)}`)}</span></p></div><div className="ip-card-menu"><button id={`profile-menu-${profile.id}`} type="button" className="btn btn-ghost btn-small" aria-label={`${t("workbench.more")} ${profile.name}`} aria-expanded={menu === profile.id} onClick={() => setMenu(value => value === profile.id ? "" : profile.id)}><MoreHorizontal size={16} /></button>{menu === profile.id ? <div className="ip-card-popover"><button type="button" disabled={disabled || working} onClick={() => open({ ...structuredClone(profile), id: crypto.randomUUID(), revision: 0, name: t("profiles.copyName", { name: profile.name }) })}><Copy size={13} />{t("duplicate")}</button><button type="button" disabled={disabled || working || !!accounts.length} title={t(accounts.length ? "profiles.inUse" : "remove")} onClick={() => void remove(profile)}><Trash2 size={13} />{t("remove")}</button>{accounts.length ? <small>{t("profiles.inUse")}</small> : null}</div> : null}</div></div>
          <div className="ip-card-model"><Cpu size={14} /><span title={model}>{model}</span></div><div className="im-profile-workspace"><FolderGit2 size={14} /><span className="im-path" title={profile.config.repoPath}>{profile.config.repoPath || t("profiles.noWorkspace")}</span></div><div className="im-profile-resources"><span><BookOpen size={13} />{t("tabs.skills")} <b>{profile.skillNames.length}</b></span><span><Cable size={13} />{t("tabs.connectors")} <b>{profile.connectorIds.length}</b></span><span><Plug size={13} />MCP <b>{profile.mcpServerIds.length}</b></span></div>
          <footer><div className="ip-card-users"><span title={accounts.map(account => account.name).join(" · ")}>{accounts.length ? accounts.map(account => account.name).join(" · ") : t("profiles.unused")}</span><small>v{profile.revision}</small></div><button type="button" className="btn btn-secondary btn-small" disabled={disabled || working} onClick={() => open(profile)}><Pencil size={12} />{t("edit")}<ArrowUpRight size={12} /></button></footer></article>;
      })}
    </div>}
  </div>;
}
