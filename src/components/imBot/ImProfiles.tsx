import { useState } from "react";
import { useTranslation } from "react-i18next";
import { ArrowUpRight, BookOpen, Cable, Copy, FolderGit2, Layers3, Pencil, Plug, Plus, Search, ShieldCheck, Trash2, X } from "lucide-react";
import type { ImProfile, ImWorkspace } from "../../lib/im/types";
import { useConfirm } from "../ConfirmModal";
import ImProfileEditor from "./ImProfileEditor";

export default function ImProfiles({ workspace, save, disabled, selectedProfileId }: { workspace: ImWorkspace; save: (workspace: ImWorkspace) => Promise<void>; disabled: boolean; selectedProfileId?: string | null }) {
  const { t } = useTranslation("imBot");
  const confirm = useConfirm();
  const [editing, setEditing] = useState<ImProfile | null>(() => {
    const id = selectedProfileId || new URLSearchParams(window.location.hash.split("?")[1]).get("profile");
    return workspace.profiles.find(profile => profile.id === id) || null;
  });
  const [search, setSearch] = useState("");
  const [error, setError] = useState("");
  const create = () => setEditing({ id: crypto.randomUUID(), name: "", revision: 0, config: { engine: "tianji", permission: "read", answerMode: "auto", maxJobs: 2 }, skillNames: [], mcpServerIds: [], connectorIds: [] });
  const remove = async (profile: ImProfile) => {
    if (!await confirm({ title: t("profiles.removeTitle"), message: t("profiles.removeConfirm", { name: profile.name }), icon: "danger" })) return;
    try { setError(""); await save({ ...workspace, profiles: workspace.profiles.filter(item => item.id !== profile.id) }); }
    catch (cause) { setError(String(cause)); }
  };
  const profiles = workspace.profiles.filter(profile => `${profile.name} ${profile.config.repoPath || ""}`.toLowerCase().includes(search.toLowerCase()));
  return <>
    <div className="im-section-head"><div><h2>{t("polish.profileLibrary")}<span className="im-section-count">{workspace.profiles.length}</span></h2><p>{t("profiles.description")}</p></div><button className="btn btn-primary btn-small" disabled={disabled} onClick={create}><Plus size={14} />{t("profiles.add")}</button></div>
    <div className="im-toolbar im-profile-toolbar"><label className="im-search"><Search size={14} /><input aria-label={t("profiles.search")} placeholder={t("profiles.search")} value={search} onChange={event => setSearch(event.target.value)} />{search ? <button type="button" aria-label={t("polish.clearSearch")} onClick={() => setSearch("")}><X size={12} /></button> : null}</label><span className="im-hint">{t("polish.profileHint")}</span></div>
    {error ? <div className="im-alert" role="alert">{error}</div> : null}
    {!profiles.length ? <div className="im-empty"><Layers3 size={34} /><h3>{t(workspace.profiles.length ? "noMatches" : "profiles.empty")}</h3><p>{t("profiles.emptyHint")}</p><button className="btn btn-primary" disabled={disabled} onClick={create}>{t("profiles.add")}</button></div> : <div className="im-resource-list im-profile-grid">
      {profiles.map(profile => {
        const accounts = workspace.accounts.filter(account => account.profileId === profile.id);
        return <article className="im-resource-card im-profile-card" key={profile.id}><div className="im-profile-card-top"><div className="im-resource-icon"><Layers3 size={19} /></div><div className="im-resource-main"><h3>{profile.name}<span className="im-subtle-badge">v{profile.revision}</span></h3><p><span className="im-engine-tag">{profile.config.engine === "dsh" ? "DSH" : t("tianji")}</span><span className="im-profile-permission"><ShieldCheck size={12} />{t(`permissions.${profile.config.permission || "read"}`)}</span><span>{t(`answerModes.${profile.config.answerMode || "auto"}`)}</span></p></div><button type="button" className="btn btn-secondary btn-small" disabled={disabled} onClick={() => setEditing(profile)}><Pencil size={12} />{t("edit")}<ArrowUpRight size={12} /></button></div><div className="im-profile-workspace"><FolderGit2 size={14} /><span className="im-path" title={profile.config.repoPath}>{profile.config.repoPath || t("profiles.noWorkspace")}</span></div><div className="im-profile-resources"><span><BookOpen size={13} />{t("tabs.skills")} <b>{profile.skillNames.length}</b></span><span><Cable size={13} />{t("tabs.connectors")} <b>{profile.connectorIds.length}</b></span><span><Plug size={13} />MCP <b>{profile.mcpServerIds.length}</b></span></div><footer><div className="im-chips">{accounts.length ? accounts.map(account => <span className="im-chip" key={account.id}>{account.name}</span>) : <span className="im-hint">{t("profiles.unused")}</span>}</div><div className="im-actions"><button className="btn btn-ghost btn-small im-card-icon-btn" aria-label={`${t("duplicate")} ${profile.name}`} title={t("duplicate")} disabled={disabled} onClick={() => setEditing({ ...structuredClone(profile), id: crypto.randomUUID(), revision: 0, name: t("profiles.copyName", { name: profile.name }) })}><Copy size={13} /></button><button className="btn btn-ghost btn-small im-card-icon-btn im-card-delete" disabled={disabled || !!accounts.length} title={t(accounts.length ? "profiles.inUse" : "remove")} aria-label={`${t("remove")} ${profile.name}`} onClick={() => void remove(profile)}><Trash2 size={13} /></button></div></footer></article>;
      })}
    </div>}
    {editing ? <ImProfileEditor key={editing.id} profile={editing} workspace={workspace} onClose={() => setEditing(null)} save={save} /> : null}
  </>;
}
