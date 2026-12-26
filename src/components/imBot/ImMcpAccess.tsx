import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Ban, Check, Copy, KeyRound, Plug, Plus, RefreshCw, ShieldCheck, Trash2 } from "lucide-react";
import { useGlobalStore } from "../../core/store";
import { imApi, type ImMcpStatus } from "../../lib/im/api";
import type { ImWorkspace } from "../../lib/im/types";
import { useConfirm } from "../ConfirmModal";
import ImField from "./ImField";
import ImModal from "./ImModal";

const TOOLS = ["profiles_list", "bots_status", "diagnostics_query", "skills_list", "doc_search", "code_search", "log_query", "wecom_business", "task_start", "task_status", "task_cancel", "task_respond", "reverse_doc_start", "reverse_doc_status", "reverse_doc_cancel"] as const;
type Grant = { id: string; name: string; profileIds: string[]; connectorIds: string[]; tools: string[]; allowWrite: boolean; createdAt: number; revokedAt?: number | null };
export default function ImMcpAccess({ workspace }: { workspace: ImWorkspace }) {
  const { t } = useTranslation("imBot");
  const confirm = useConfirm();
  const copyToClipboard = useGlobalStore(state => state.invokeCopyToClipboard);
  const [grants, setGrants] = useState<Grant[]>([]);
  const [status, setStatus] = useState<ImMcpStatus | null>(null);
  const [editing, setEditing] = useState(false);
  const [config, setConfig] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [copied, setCopied] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const refresh = useCallback(async () => {
    setBusy(true); setError("");
    try { const [nextGrants, nextStatus] = await Promise.all([imApi.grants(), imApi.mcpStatus()]); setGrants(nextGrants); setStatus(nextStatus); setLoaded(true); }
    catch (cause) { setError(String(cause)); } finally { setBusy(false); }
  }, []);
  useEffect(() => { void refresh(); }, [refresh]);
  const revoke = async (grant: Grant) => {
    if (!await confirm({ title: t("mcp.revokeTitle"), message: t("mcp.revokeConfirm", { name: grant.name }), icon: "danger", confirmText: t("revoke") })) return;
    setBusy(true); setError("");
    try { await imApi.revokeGrant(grant.id); await refresh(); } catch (cause) { setError(String(cause)); setBusy(false); }
  };
  const deleteRecord = async (grant: Grant) => {
    if (busy || grant.revokedAt == null) return;
    if (!await confirm({ title: t("mcp.deleteTitle"), message: t("mcp.deleteConfirm", { name: grant.name }), warning: t("mcp.deleteHint"), icon: "danger", confirmText: t("mcp.deleteRecord") })) return;
    setBusy(true); setError("");
    try {
      await imApi.deleteGrant(grant.id);
      setGrants(current => current.filter(item => item.id !== grant.id));
      await refresh();
    } catch (cause) { setError(String(cause)); }
    finally { setBusy(false); }
  };
  const create = async (request: Omit<Grant, "id" | "createdAt" | "revokedAt">) => {
    setBusy(true); setError("");
    try { const result = await imApi.createGrant(request); setConfig(JSON.stringify(result.clientConfig, null, 2)); setEditing(false); setCopied(false); await refresh(); }
    catch (cause) { setError(String(cause)); } finally { setBusy(false); }
  };
  const copy = async () => { try { await copyToClipboard(config); setCopied(true); } catch (cause) { setError(String(cause)); } };
  const showConfig = async (id: string) => {
    setBusy(true); setError("");
    try { setConfig(JSON.stringify(await imApi.clientConfig(id), null, 2)); setCopied(false); }
    catch (cause) { setError(String(cause)); } finally { setBusy(false); }
  };
  return <>
    <div className="im-section-head"><div><h2>{t("tabs.mcp")}</h2><p>{t("mcp.description")}</p></div><button className="btn btn-primary" disabled={busy} onClick={() => setEditing(true)}><Plus size={14} />{t("mcp.add")}</button></div>
    <div className="im-mcp-status"><Plug size={20} /><div><strong>{t(status?.running ? "mcp.running" : "mcp.stopped")}</strong><p>{status?.detail || t("mcp.statusHint")}</p></div><span className="im-hint">{t("mcp.clients", { count: status?.clients ?? 0 })}</span><button className="btn btn-secondary btn-small" disabled={busy} onClick={() => void refresh()}><RefreshCw size={13} className={busy ? "spin" : ""} />{t("refresh")}</button></div>
    <div className="im-callout"><ShieldCheck size={17} /><div><strong>{t("mcp.localTitle")}</strong><p>{t("mcp.localHint")}</p></div></div>
    {error && !editing ? <div className="im-alert" role="alert">{error}</div> : null}
    {!grants.length && loaded ? <div className="im-empty"><KeyRound size={32} /><h3>{t("mcp.empty")}</h3><p>{t("mcp.emptyHint")}</p></div> : <div className="im-resource-list">{grants.map(grant => {
      const revoked = grant.revokedAt != null;
      return <article className={`im-resource-card${revoked ? " is-revoked" : ""}`} key={grant.id}>
        <div className="im-resource-icon"><KeyRound size={18} /></div>
        <div className="im-resource-main">
          <h3>{grant.name}<span className="im-subtle-badge">{t(revoked ? "mcp.revoked" : grant.allowWrite ? "mcp.canWrite" : "mcp.readonly")}</span></h3>
          <p>{grant.profileIds.map(id => workspace.profiles.find(profile => profile.id === id)?.name || id).join(" · ") || t("mcp.noProfiles")}</p>
          <div className="im-chips">{grant.tools.map(tool => <span className="im-chip" key={tool}>{t(`mcp.tools.${tool}`)}</span>)}</div>
          <p className="im-hint">{t("mcp.createdAt", { date: new Date(grant.createdAt).toLocaleString() })}</p>
          {revoked && <p className="im-hint">{t("mcp.revokedAt", { date: new Date(grant.revokedAt!).toLocaleString() })}</p>}
        </div>
        <div className="im-actions">{revoked ?
          <button className="btn btn-ghost btn-small im-danger" disabled={busy} onClick={() => void deleteRecord(grant)}><Trash2 size={12} />{t("mcp.deleteRecord")}</button> : <>
            <button className="btn btn-secondary btn-small" disabled={busy} onClick={() => void showConfig(grant.id)}><Copy size={12} />{t("mcp.copyConfig")}</button>
            <button className="btn btn-ghost btn-small im-danger" disabled={busy} onClick={() => void revoke(grant)}><Ban size={12} />{t("revoke")}</button>
          </>}
        </div>
      </article>;
    })}</div>}
    {editing ? <GrantEditor workspace={workspace} busy={busy} error={error} onClose={() => setEditing(false)} onCreate={create} /> : null}
    {config ? <ImModal title={t("mcp.configTitle")} onClose={() => setConfig("")}><p className="im-hint">{t("mcp.configHint")}</p><pre className="im-config">{config}</pre><button className="btn btn-primary" onClick={() => void copy()}>{copied ? <Check size={13} /> : <Copy size={13} />}{t(copied ? "copied" : "mcp.copyConfig")}</button></ImModal> : null}
  </>;
}

function GrantEditor({ workspace, busy, error, onClose, onCreate }: { workspace: ImWorkspace; busy: boolean; error: string; onClose: () => void; onCreate: (request: Omit<Grant, "id" | "createdAt" | "revokedAt">) => Promise<void> }) {
  const { t } = useTranslation("imBot");
  const confirm = useConfirm();
  const [name, setName] = useState("");
  const [profileIds, setProfileIds] = useState<string[]>([]);
  const [connectorIds, setConnectorIds] = useState<string[]>([]);
  const [tools, setTools] = useState<string[]>(["profiles_list", "skills_list", "doc_search", "code_search"]);
  const [allowWrite, setAllowWrite] = useState(false);
  const change = (values: string[], id: string, checked: boolean) => checked ? [...values, id] : values.filter(value => value !== id);
  const submit = async () => {
    if (allowWrite && !await confirm({ title: t("mcp.writeTitle"), message: t("mcp.writeConfirm"), icon: "warning" })) return;
    const effectiveTools = [...new Set([...tools, ...(tools.includes("task_start") ? ["task_status", "task_cancel", "task_respond"] : []), ...(tools.includes("reverse_doc_start") ? ["reverse_doc_status", "reverse_doc_cancel"] : [])])];
    await onCreate({ name: name.trim(), profileIds, connectorIds, tools: effectiveTools, allowWrite });
  };
  const valid = name.trim() && tools.length && (!tools.some(tool => ["doc_search", "code_search", "task_start", "bots_status", "diagnostics_query"].includes(tool)) || profileIds.length)
    && (!tools.includes("log_query") || workspace.connectors.some(connector => connector.kind === "skywalking" && connectorIds.includes(connector.id)))
    && (!tools.includes("wecom_business") || workspace.connectors.some(connector => connector.kind === "wecom-business" && connectorIds.includes(connector.id)))
    && (!tools.includes("reverse_doc_start") || (allowWrite && profileIds.length > 0 && profileIds.every(id => {
      const profile = workspace.profiles.find(item => item.id === id);
      const root = profile?.config.repoPath?.trim() || "";
      return /^(?:[a-z]:[\\/]|\\\\[^\\]+\\[^\\]+)/i.test(root) && ["workspace", "review", "full"].includes(profile?.config.permission || "read");
    })));
  return <ImModal title={t("mcp.add")} onClose={onClose} onSave={() => void submit()} saveLabel={t("mcp.create")} busy={busy} canSave={!!valid}>
    <ImField label={t("mcp.name")}><input className="input-field" value={name} placeholder={t("mcp.namePlaceholder")} onChange={event => setName(event.target.value)} /></ImField>
    <section className="im-form-section"><h3>{t("mcp.profiles")}</h3><p className="im-hint">{t("mcp.profilesHint")}</p>{workspace.profiles.map(profile => <label className="im-choice" key={profile.id}><input type="checkbox" checked={profileIds.includes(profile.id)} onChange={event => setProfileIds(current => change(current, profile.id, event.target.checked))} /><span><strong>{profile.name}</strong><small>{profile.config.repoPath || t("profiles.noWorkspace")}</small></span></label>)}</section>
    <section className="im-form-section"><h3>{t("mcp.connectors")}</h3>{workspace.connectors.filter(connector => connector.kind === "skywalking" || connector.kind === "wecom-business").map(connector => <label className="im-choice" key={connector.id}><input type="checkbox" checked={connectorIds.includes(connector.id)} onChange={event => setConnectorIds(current => change(current, connector.id, event.target.checked))} /><span><strong>{connector.name}</strong><small>{connector.kind === "skywalking" ? t("workbench.skywalkingEnvironments." + (connector.config.env || "legacy")) : t("connectorKinds.wecom-business")}</small></span></label>)}</section>
    <section className="im-form-section"><h3>{t("mcp.allowedTools")}</h3><div className="im-tool-grid">{TOOLS.map(tool => <label className="im-check" key={tool}><input type="checkbox" checked={tools.includes(tool)} onChange={event => setTools(current => change(current, tool, event.target.checked))} /><span>{t(`mcp.tools.${tool}`)}</span></label>)}</div></section>
    <label className="im-check"><input type="checkbox" checked={allowWrite} onChange={event => setAllowWrite(event.target.checked)} /><span>{t("mcp.allowWrite")}</span></label><p className="im-hint">{t("mcp.writeHint")}</p>
    {tools.includes("reverse_doc_start") ? <p className="im-hint">{t("mcp.reverseDocHint")}</p> : null}
    {error ? <div className="im-alert" role="alert">{error}</div> : null}
  </ImModal>;
}
