import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Blocks, Search, TriangleAlert, X } from "lucide-react";
import type { ImProfile } from "../../lib/im/types";
import type { CapabilityKind } from "../../lib/capabilities/types";
import { useCapabilityStore } from "../../lib/capabilities/store";
import { openCapabilityCenter } from "../../lib/capabilities/navigation";
import { selectConnector } from "../../lib/im/profileEditor";

const FIELDS = { skill: "skillNames", connector: "connectorIds", mcp: "mcpServerIds" } as const;
const normalize = (path: string) => path.replace(/\\/g, "/").replace(/\/$/, "").toLowerCase();
export default function ImProfileResources({ draft, disabled, onChange, onManage }: { draft: ImProfile; disabled: boolean; onChange: (patch: Partial<ImProfile>) => void; onManage: () => Promise<boolean> }) {
  const { t } = useTranslation("imBot");
  const { t: tc } = useTranslation("capabilities");
  const resources = useCapabilityStore(state => state.resources);
  const load = useCapabilityStore(state => state.load);
  const loading = useCapabilityStore(state => state.loading);
  const [kind, setKind] = useState<CapabilityKind>("skill");
  const [query, setQuery] = useState("");
  const [selectedOnly, setSelectedOnly] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => { let alive = true; void load(draft.config.repoPath).catch(cause => { if (alive) setError(String(cause)); }); return () => { alive = false; }; }, [load, draft.config.repoPath]);
  const field = FIELDS[kind];
  const values = draft[field];
  const rows = resources.filter(row => row.kind === kind);
  const inScope = (row: typeof rows[number]) => row.source !== "project" || !!draft.config.repoPath && !!row.workspacePath && normalize(row.workspacePath) === normalize(draft.config.repoPath);
  const filtered = rows.filter(row => (inScope(row) || values.includes(row.id)) && (!selectedOnly || values.includes(row.id)) && `${row.name} ${row.description} ${row.capabilities.join(" ")}`.toLowerCase().includes(query.trim().toLowerCase()));
  const missing = values.filter(id => !rows.some(row => row.id === id));
  const remove = (id: string) => onChange({ [field]: values.filter(value => value !== id) });
  const toggle = (id: string, checked: boolean) => {
    if (!checked) { remove(id); return; }
    onChange({ [field]: kind === "connector" ? selectConnector(values, id, rows.flatMap(row => row.connector ? [row.connector] : [])) : [...new Set([...values, id])] });
  };
  const manage = async () => { if (!disabled && await onManage()) openCapabilityCenter({ kind, returnTo: `im-bots?view=profiles&profile=${encodeURIComponent(draft.id)}` }); };
  const groups = kind === "connector" ? [...new Set(filtered.map(row => row.connector?.kind === "notification" ? `notification.${row.connector.config.service || "wecom"}` : row.connector?.kind || ""))] : [""];
  return <div className="ip-section-stack">
    <p className={draft.config.engine === "codex" ? "im-warning" : "im-hint"}>{t(draft.config.engine === "codex" ? "codex.resources" : "profiles.resourcesHint")}</p>
    <div className="ip-resource-tabs" role="group" aria-label={t("workbench.resourceTypes")}>{(["skill", "connector", "mcp"] as const).map(value => <button type="button" key={value} aria-pressed={kind === value} onClick={() => { setKind(value); setQuery(""); }}><span>{tc(`types.${value}`)}</span><b>{draft[FIELDS[value]].length}</b></button>)}<button type="button" className="ip-resource-manage" disabled={disabled} onClick={() => void manage()}><Blocks size={13} />{tc("picker.manage")}</button></div>
    <div className="ip-resource-controls"><label className="im-search"><Search size={14} /><input aria-label={t("workbench.resourceSearch")} value={query} onChange={event => setQuery(event.target.value)} placeholder={t("workbench.resourceSearch")} />{query ? <button type="button" aria-label={t("polish.clearSearch")} onClick={() => setQuery("")}><X size={12} /></button> : null}</label><label className="im-check"><input type="checkbox" checked={selectedOnly} onChange={event => setSelectedOnly(event.target.checked)} />{t("workbench.selectedOnly")}</label></div>
    {values.length ? <div className="im-chips ip-selected-chips">{values.map(id => <span className="im-chip" key={id}>{rows.find(row => row.id === id)?.name || id}<button type="button" disabled={disabled} aria-label={`${t("workbench.unbind")} ${rows.find(row => row.id === id)?.name || id}`} onClick={() => remove(id)}><X size={12} /></button></span>)}</div> : null}
    {kind === "connector" ? <p className="im-hint">{t("workbench.connectorSlots")}</p> : null}
    {error ? <p className="im-alert" role="alert">{error}</p> : null}
    {loading ? <p className="im-hint" role="status">{t("loading")}</p> : null}
    {!loading && !filtered.length && !missing.length ? <div className="ip-resource-empty"><p>{t("noMatches")}</p><button type="button" className="btn btn-secondary" onClick={() => { setQuery(""); setSelectedOnly(false); }}>{t("polish.resetFilters")}</button><button type="button" className="btn btn-ghost" disabled={disabled} onClick={() => void manage()}>{tc("picker.manage")}</button></div> : null}
    {groups.map(group => <section className="ip-resource-group" key={group}>{kind === "connector" ? <h3>{group.startsWith("notification.") ? `${t(`notificationServices.${group.split(".")[1]}`)} · ${t("connectorKinds.notification")}` : t(`connectorKinds.${group}`)}</h3> : null}{filtered.filter(row => kind !== "connector" || (row.connector?.kind === "notification" ? `notification.${row.connector.config.service || "wecom"}` : row.connector?.kind || "") === group).map(row => {
      const unavailable = !inScope(row) || row.status === "missing" || row.status === "disabled";
      return <label className={`ip-resource-option${values.includes(row.id) ? " is-selected" : ""}`} key={row.key}><input type={kind === "connector" ? "radio" : "checkbox"} name={kind === "connector" ? `ip-slot-${group}` : undefined} checked={values.includes(row.id)} disabled={disabled || unavailable && !values.includes(row.id)} onChange={event => toggle(row.id, event.target.checked)} /><span><strong>{row.name}</strong><small>{row.description}</small>{!inScope(row) ? <em>{t("workbench.outsideWorkspace")}</em> : null}</span><span className={`ip-resource-status${unavailable ? " is-warning" : ""}`}>{tc(`statuses.${row.status}`)}</span></label>;
    })}</section>)}
    {missing.map(id => <div className="ip-resource-option is-missing" key={id}><TriangleAlert size={16} /><span><strong>{id}</strong><small>{tc("picker.missing")}</small></span><button type="button" className="btn btn-ghost btn-small" disabled={disabled} onClick={() => remove(id)}>{tc("picker.unbind")}</button></div>)}
    {draft.config.engine === "dsh" && kind === "connector" && rows.some(row => values.includes(row.id) && row.connector?.kind === "wecom-business") ? <p className="im-warning">{t("profiles.dshBusinessHint")}</p> : null}
  </div>;
}
