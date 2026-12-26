import { useEffect, useMemo, useState } from "react";
import { AlertTriangle, CheckCircle2, RefreshCw, Save, ShieldCheck } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { CapabilitySnapshot, B1DesktopBinding } from "../../lib/capabilities/types";
import { capabilityApi } from "../../lib/capabilities/api";

const SKILL_NAMES = ["steel-b1-e2e-test", "steel-b1-prod-compensation", "pmys-skywalking-logs"] as const;
const CONNECTOR_KINDS = ["b1-test", "b1-production", "skywalking"] as const;

function emptyBinding(): B1DesktopBinding { return { revision: 0, operator: "", skills: [], connectorIds: [] }; }

export default function B1DesktopBindingPanel({ snapshot, disabled, onError, onSaved }: {
  snapshot: CapabilitySnapshot; disabled?: boolean; onError: (message: string) => void; onSaved: () => void;
}) {
  const { t } = useTranslation("capabilities");
  const [binding, setBinding] = useState<B1DesktopBinding>(emptyBinding);
  const [busy, setBusy] = useState(true);
  const [message, setMessage] = useState("");
  const [error, setError] = useState("");
  const packages = snapshot.skillPackages || [];
  const skills = useMemo(() => SKILL_NAMES.map(name => ({ name, items: packages.filter(item => item.name === name) })), [packages]);
  const connectors = useMemo(() => CONNECTOR_KINDS.map(kind => ({ kind, items: snapshot.workspace.connectors.filter(item => item.kind === kind) })), [snapshot.workspace.connectors]);
  const read = async () => {
    setBusy(true); setError("");
    try { setBinding(await capabilityApi.b1DesktopBindingGet()); }
    catch (cause) { setError(String(cause)); onError(String(cause)); }
    finally { setBusy(false); }
  };
  useEffect(() => { void read(); }, []);
  const selectedSkill = (name: string) => binding.skills.find(item => packages.find(pkg => pkg.id === item.skillId)?.name === name);
  const selectedConnector = (kind: string) => binding.connectorIds.find(id => snapshot.workspace.connectors.some(item => item.id === id && item.kind === kind)) || "";
  const invalidBinding = useMemo(() => {
    if (!binding.revision) return "";
    const missingSkills = skills.filter(row => !selectedSkill(row.name)).map(row => row.name);
    const missingConnectors = connectors.filter(row => !selectedConnector(row.kind)).map(row => row.kind);
    return missingSkills.length || missingConnectors.length ? t("desktopBinding.invalid") : "";
  }, [binding, packages, snapshot.workspace.connectors, skills, connectors, t]);
  const setSkill = (name: string, skillId: string) => {
    const item = packages.find(pkg => pkg.id === skillId);
    setBinding(current => ({ ...current, skills: [...current.skills.filter(entry => { const pkg = packages.find(candidate => candidate.id === entry.skillId); return pkg && pkg.name !== name; }), ...(item ? [{ skillId: item.id, version: item.version }] : [])] }));
  };
  const setConnector = (kind: string, id: string) => {
    const ids = binding.connectorIds.filter(current => { const item = snapshot.workspace.connectors.find(candidate => candidate.id === current); return item && item.kind !== kind; });
    setBinding(current => ({ ...current, connectorIds: id ? [...ids, id] : ids }));
  };
  const save = async () => {
    if (!binding.operator.trim()) { setError(t("desktopBinding.operatorRequired")); return; }
    const missing: string[] = [...skills.filter(row => !selectedSkill(row.name)).map(row => row.name), ...connectors.filter(row => !selectedConnector(row.kind)).map(row => row.kind)];
    if (missing.length) { setError(t("desktopBinding.missing")); return; }
    setBusy(true); setError(""); setMessage("");
    try { const saved = await capabilityApi.b1DesktopBindingSave({ ...binding, operator: binding.operator.trim() }); setBinding(saved); setMessage(t("desktopBinding.saved")); onSaved(); }
    catch (cause) { setError(String(cause)); onError(String(cause)); }
    finally { setBusy(false); }
  };
  return <section className="cap-binding-panel" aria-busy={busy}>
    <div className="cap-binding-head"><div><ShieldCheck size={18} /><div><h2>{t("desktopBinding.title")}</h2><p>{t("desktopBinding.subtitle")}</p></div></div><button type="button" className="btn btn-secondary btn-small" disabled={busy || disabled} onClick={() => void read()}><RefreshCw size={13} className={busy ? "spin" : undefined} />{t("refresh")}</button></div>
    <div className="cap-binding-notice"><ShieldCheck size={14} /><span>{t("desktopBinding.hostNotice")}</span></div>
    {invalidBinding ? <div className="cap-alert" role="status"><AlertTriangle size={14} />{invalidBinding}</div> : null}
    <div className="cap-binding-grid">
      <label><span>{t("desktopBinding.operator")}</span><input className="input-field" value={binding.operator} disabled={busy || disabled} onChange={event => setBinding(current => ({ ...current, operator: event.target.value }))} placeholder={t("desktopBinding.operatorPlaceholder")} /></label>
      {skills.map(row => <label key={row.name}><span>{t(`desktopBinding.skills.${row.name}`)}</span><select className="input-field" value={selectedSkill(row.name)?.skillId || ""} disabled={busy || disabled} onChange={event => setSkill(row.name, event.target.value)}><option value="">{t("desktopBinding.choose")}</option>{row.items.map(item => <option key={item.id} value={item.id}>{item.version}{item.enabled ? "" : ` · ${t("desktopBinding.disabled")}`}</option>)}</select>{!row.items.length ? <small>{t("desktopBinding.notImported")}</small> : null}</label>)}
      {connectors.map(row => <label key={row.kind}><span>{t(`desktopBinding.connectors.${row.kind}`)}</span><select className="input-field" value={selectedConnector(row.kind)} disabled={busy || disabled} onChange={event => setConnector(row.kind, event.target.value)}><option value="">{t("desktopBinding.choose")}</option>{row.items.map(item => <option key={item.id} value={item.id}>{item.name}{item.enabled === false || item.config.enabled === false ? ` · ${t("desktopBinding.disabled")}` : ""}</option>)}</select>{!row.items.length ? <small>{t("desktopBinding.notConfigured")}</small> : null}</label>)}
    </div>
    {error ? <div className="cap-alert" role="alert"><AlertTriangle size={14} />{error}</div> : null}
    {message ? <div className="cap-notice" role="status"><CheckCircle2 size={14} />{message}</div> : null}
    <div className="cap-binding-foot"><span>{t("desktopBinding.revision", { revision: binding.revision })}</span><button type="button" className="btn btn-primary btn-small" disabled={busy || disabled} onClick={() => void save()}><Save size={13} />{t("save")}</button></div>
  </section>;
}
