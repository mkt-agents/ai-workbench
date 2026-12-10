import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Cable, Pencil, Plus, ShieldCheck, Trash2 } from "lucide-react";
import type { ImConnector, ImWorkspace } from "../../lib/im/types";
import { protectSecret } from "../../lib/wecomChannel";
import { useConfirm } from "../ConfirmModal";
import Select from "../Select";
import ImField from "./ImField";
import ImModal from "./ImModal";

export default function ImConnectors({ workspace, save, disabled }: { workspace: ImWorkspace; save: (workspace: ImWorkspace) => Promise<void>; disabled: boolean }) {
  const { t } = useTranslation("imBot");
  const confirm = useConfirm();
  const [editing, setEditing] = useState<ImConnector | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const create = () => { setError(""); setEditing({ id: crypto.randomUUID(), name: "", kind: "skywalking", config: { env: "test" } }); };
  const remove = async (connector: ImConnector) => {
    const affected = workspace.profiles.filter(profile => profile.connectorIds.includes(connector.id));
    if (!await confirm({ title: t("connectors.removeTitle"), message: t("connectors.removeConfirm", { name: connector.name, profiles: affected.map(profile => profile.name).join("、") || t("none") }), icon: "danger" })) return;
    setBusy(true); setError("");
    try { await save({ ...workspace, connectors: workspace.connectors.filter(item => item.id !== connector.id), profiles: workspace.profiles.map(profile => affected.some(item => item.id === profile.id) ? { ...profile, revision: profile.revision + 1, connectorIds: profile.connectorIds.filter(id => id !== connector.id) } : profile) }); }
    catch (cause) { setError(String(cause)); } finally { setBusy(false); }
  };
  const submit = async (connector: ImConnector) => {
    const affected = workspace.profiles.filter(profile => profile.connectorIds.includes(connector.id));
    if (affected.length && !await confirm({ title: t("profiles.impactTitle"), message: t("connectors.impactConfirm", { names: affected.map(profile => profile.name).join("\n") }), icon: "warning" })) return;
    setBusy(true); setError("");
    try {
      const config = { ...connector.config };
      for (const key of ["corpSecret", "header", "url"] as const) if (config[key] && !config[key]?.startsWith("enc:v1:")) config[key] = await protectSecret(config[key]!);
      const next = { ...connector, name: connector.name.trim(), config };
      await save({ ...workspace, connectors: workspace.connectors.some(item => item.id === next.id) ? workspace.connectors.map(item => item.id === next.id ? next : item) : [...workspace.connectors, next], profiles: workspace.profiles.map(profile => affected.some(item => item.id === profile.id) ? { ...profile, revision: profile.revision + 1 } : profile) }); setEditing(null);
    } catch (cause) { setError(String(cause)); } finally { setBusy(false); }
  };
  return <>
    <div className="im-section-head"><div><h2>{t("tabs.connectors")}</h2><p>{t("connectors.description")}</p></div><button className="btn btn-primary" disabled={disabled || busy} onClick={create}><Plus size={14} />{t("connectors.add")}</button></div>
    <div className="im-callout"><ShieldCheck size={17} /><div><strong>{t("connectors.isolation")}</strong><p>{t("connectors.isolationHint")}</p></div></div>
    {error && !editing ? <div className="im-alert" role="alert">{error}</div> : null}
    {!workspace.connectors.length ? <div className="im-empty"><Cable size={34} /><h3>{t("connectors.empty")}</h3><p>{t("connectors.emptyHint")}</p><button className="btn btn-primary" disabled={disabled} onClick={create}>{t("connectors.add")}</button></div> : <div className="im-resource-list">{workspace.connectors.map(connector => <article className="im-resource-card" key={connector.id}><div className="im-resource-icon"><Cable size={19} /></div><div className="im-resource-main"><h3>{connector.name}{connector.kind === "skywalking" ? <span className={`im-env ${connector.config.env === "prod" ? "is-prod" : ""}`}>{t(`env.${connector.config.env || "test"}`)}</span> : null}</h3><p>{t(`connectorKinds.${connector.kind}`)}</p><p className="im-path">{connector.kind === "skywalking" ? connector.config.addr : connector.kind === "wecom-business" ? connector.config.corpId : t(`notificationServices.${connector.config.service || "wecom"}`)}</p><div className="im-chips">{workspace.profiles.filter(profile => profile.connectorIds.includes(connector.id)).map(profile => <span className="im-chip" key={profile.id}>{profile.name}</span>)}</div></div><div className="im-actions"><button className="btn btn-secondary btn-small" disabled={disabled || busy} onClick={() => { setError(""); setEditing(connector); }}><Pencil size={12} />{t("edit")}</button><button className="btn btn-ghost btn-small im-danger" title={t("remove")} aria-label={`${t("remove")} ${connector.name}`} disabled={disabled || busy} onClick={() => void remove(connector)}><Trash2 size={13} /></button></div></article>)}</div>}
    {editing ? <ConnectorEditor key={editing.id} connector={editing} busy={busy} error={error} onSave={submit} onClose={() => setEditing(null)} existing={workspace.connectors.some(item => item.id === editing.id)} /> : null}
  </>;
}

function ConnectorEditor({ connector, busy, error, onSave, onClose, existing }: { connector: ImConnector; busy: boolean; error: string; onSave: (connector: ImConnector) => Promise<void>; onClose: () => void; existing: boolean }) {
  const { t } = useTranslation("imBot");
  const [draft, setDraft] = useState(() => structuredClone(connector));
  const patch = (config: Partial<ImConnector["config"]>) => setDraft(current => ({ ...current, config: { ...current.config, ...config } }));
  const secretField = (key: "header" | "corpSecret" | "url", label: string) => <ImField label={label} hint={draft.config[key]?.startsWith("enc:v1:") ? t("connectors.keepSecret") : t("connectors.secretHint")} wide><input type="password" className="input-field im-mono" autoComplete="new-password" value={draft.config[key]?.startsWith("enc:v1:") ? "" : draft.config[key] || ""} placeholder={draft.config[key]?.startsWith("enc:v1:") ? "••••••••" : ""} onChange={event => patch({ [key]: event.target.value })} />{draft.config[key] ? <button className="im-text-button" type="button" onClick={() => patch({ [key]: "" })}>{t("clearCredential")}</button> : null}</ImField>;
  const valid = draft.name.trim() && (draft.kind === "skywalking" ? draft.config.addr?.trim() : draft.kind === "wecom-business" ? draft.config.corpId?.trim() && draft.config.corpSecret?.trim() : draft.config.url?.trim());
  return <ImModal title={t(existing ? "connectors.editTitle" : "connectors.add")} onClose={onClose} onSave={() => void onSave(draft)} busy={busy} canSave={!!valid}>
    <div className="im-form-grid"><ImField label={t("connectors.name")}><input className="input-field" value={draft.name} onChange={event => setDraft(current => ({ ...current, name: event.target.value }))} /></ImField><ImField label={t("connectors.kind")}><Select value={draft.kind} disabled={existing} onValueChange={value => setDraft(current => ({ ...current, kind: value as ImConnector["kind"], config: value === "skywalking" ? { env: "test" } : value === "notification" ? { service: "wecom" } : {} }))}>{["skywalking", "wecom-business", "notification"].map(value => <option key={value} value={value}>{t(`connectorKinds.${value}`)}</option>)}</Select></ImField>
      {draft.kind === "skywalking" ? <><ImField label={t("connectors.environment")}><Select value={draft.config.env || "test"} onValueChange={value => patch({ env: value as "test" | "prod" })}><option value="test">{t("env.test")}</option><option value="prod">{t("env.prod")}</option></Select></ImField><ImField label={t("connectors.timezone")} hint={t("connectors.timezoneHint")}><input className="input-field" type="number" min={-720} max={840} value={draft.config.timezoneOffsetMinutes ?? ""} onChange={event => patch({ timezoneOffsetMinutes: event.target.value ? Number(event.target.value) : undefined })} /></ImField><ImField label={t("connectors.address")} wide><input className="input-field im-mono" placeholder="https://oap.example.com/graphql" value={draft.config.addr || ""} onChange={event => patch({ addr: event.target.value })} /></ImField>{secretField("header", t("connectors.header"))}</> : draft.kind === "wecom-business" ? <><ImField label="Corp ID" wide><input className="input-field im-mono" value={draft.config.corpId || ""} onChange={event => patch({ corpId: event.target.value })} /></ImField>{secretField("corpSecret", "Corp Secret")}</> : <><ImField label={t("connectors.notificationService")} wide><Select value={draft.config.service || "wecom"} onValueChange={value => patch({ service: value as "wecom" | "feishu" | "dingtalk" })}>{["wecom", "feishu", "dingtalk"].map(value => <option key={value} value={value}>{t(`notificationServices.${value}`)}</option>)}</Select></ImField>{secretField("url", t("connectors.webhook"))}</>}
    </div>
    {draft.config.env === "prod" ? <p className="im-warning">{t("connectors.productionHint")}</p> : null}
    {error ? <div className="im-alert" role="alert">{error}</div> : null}
  </ImModal>;
}
