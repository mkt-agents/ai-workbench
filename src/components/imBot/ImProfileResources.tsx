import { useEffect, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { Blocks, Check, Copy, ExternalLink, RefreshCw, Search, TriangleAlert, X } from "lucide-react";
import type { ImProfile } from "../../lib/im/types";
import type { CapabilityKind, CapabilityResourceSummary, ManagedSkill } from "../../lib/capabilities/types";
import { useCapabilityStore } from "../../lib/capabilities/store";
import { openCapabilityCenter } from "../../lib/capabilities/navigation";
import type { CapabilityLocation } from "../../lib/capabilities/navigation";
import { matchesPackageConnector, packageConnectorRequirement } from "../../lib/capabilities/packageConnectors";
import { useGlobalStore } from "../../core/store";
import { connectorSelector, connectorSlot, isMultiConnectorSlot, profileRoute, resourceInProfileScope, resourceUnavailable, selectConnector } from "../../lib/im/profileEditor";

const FIELDS = { skill: "skillNames", connector: "connectorIds", mcp: "mcpServerIds" } as const;
const EMPTY_RESOURCES: CapabilityResourceSummary[] = [];

export default function ImProfileResources({ draft, active, kind, onKindChange, disabled, onChange, onManage }: {
  draft: ImProfile; active: boolean; kind: CapabilityKind; onKindChange: (kind: CapabilityKind) => void;
  disabled: boolean; onChange: (patch: Partial<ImProfile>) => void; onManage: () => Promise<boolean>;
}) {
  const { t } = useTranslation("imBot");
  const { t: tc } = useTranslation("capabilities");
  const resources = useCapabilityStore(state => state.snapshotWorkspacePath === draft.config.repoPath ? state.resources : EMPTY_RESOURCES);
  const load = useCapabilityStore(state => state.load);
  const loading = useCapabilityStore(state => state.loading);
  const idPrefix = useId();
  const copy = useGlobalStore(state => state.invokeCopyToClipboard);
  const [copied, setCopied] = useState("");
  const [refresh, setRefresh] = useState(0);
  const [query, setQuery] = useState("");
  const [selectedOnly, setSelectedOnly] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    if (!active) return;
    let current = true;
    setError("");
    void load(draft.config.repoPath).catch(cause => { if (current) setError(String(cause)); });
    return () => { current = false; };
  }, [active, load, draft.config.repoPath, refresh]);
  useEffect(() => { setQuery(""); setSelectedOnly(false); setCopied(""); }, [kind]);

  const field = FIELDS[kind];
  const values = draft[field];
  const bindings = draft.skillPackageBindings || [];
  const findBinding = (id: string) => bindings.find(binding => binding.skillId === id);
  const rows = resources.filter(row => row.kind === kind);
  const chosen = (row: CapabilityResourceSummary) => row.packageSkill ? !!findBinding(row.id) : values.includes(row.id);
  const inScope = (row: CapabilityResourceSummary) => resourceInProfileScope(row, draft.config.repoPath);
  const unavailable = (row: CapabilityResourceSummary) => !inScope(row) || resourceUnavailable(row.status);
  const filtered = rows.filter(row => (inScope(row) || chosen(row)) && (!selectedOnly || chosen(row))
    && (chosen(row) && unavailable(row) || [row.name, row.description, row.environment, ...row.capabilities].join(" ").toLowerCase().includes(query.trim().toLowerCase())));
  const missing = values.filter(id => !rows.some(row => row.id === id && !row.packageSkill));
  const missingPackages = kind === "skill" ? bindings.filter(binding => !rows.some(row => row.id === binding.skillId && row.packageSkill)) : [];
  const remove = (id: string) => onChange({ [field]: values.filter(value => value !== id) });
  const removePackage = (id: string) => onChange({ skillPackageBindings: bindings.filter(binding => binding.skillId !== id) });
  const bindPackage = (skill: ManagedSkill, entryIds: string[] = []) => onChange({
    skillPackageBindings: [...bindings.filter(binding => binding.skillId !== skill.id), { skillId: skill.id, version: skill.version, entryIds }],
  });
  const connectorRows = resources.filter(row => row.kind === "connector");
  const unavailableIds = new Set(connectorRows.filter(unavailable).map(row => row.id));
  const connectors = connectorRows.flatMap(row => row.connector ? [row.connector] : []);
  const toggle = (id: string, checked: boolean) => {
    if (!checked) { remove(id); return; }
    onChange({ [field]: kind === "connector" ? selectConnector(values, id, connectors, unavailableIds) : [...new Set([...values, id])] });
  };
  const manage = async (location?: Pick<CapabilityLocation, "kind" | "id" | "action" | "connectorKind">) => {
    if (!disabled && await onManage()) openCapabilityCenter({ kind, ...location, workspacePath: draft.config.repoPath, returnTo: profileRoute(draft.id, "resources", kind) });
  };
  const getSlot = (row: CapabilityResourceSummary) => row.connector ? connectorSlot(row.connector) : "";
  const groups = kind === "connector" ? [...new Set(filtered.map(getSlot))] : [""];
  const slotLabel = (slot: string) => {
    const [connector, qualifier] = slot.split(".");
    if (connector === "notification") return t("notificationServices." + qualifier) + " · " + t("connectorKinds.notification");
    if (connector === "skywalking" && qualifier) return t("connectorKinds.skywalking") + " · " + t("workbench.skywalkingEnvironments." + qualifier);
    return t("connectorKinds." + connector);
  };
  const usableConnector = (id: string) => draft.connectorIds.includes(id) && connectorRows.some(row => row.id === id && !unavailable(row));
  const readOnly = !["workspace", "review", "full"].includes(draft.config.permission || "read");
  const workflow = (name: string) => {
    const requirement = packageConnectorRequirement(name);
    if (!requirement) return null;
    const matches = connectorRows.filter(row => row.connector && matchesPackageConnector(requirement.kind, row.connector));
    const bound = matches.filter(row => usableConnector(row.id));
    const configurable = matches.filter(row => draft.connectorIds.includes(row.id) || unavailable(row));
    return {
      ...requirement, matches, configurable, configured: bound.length > 0,
      uploadsConfigured: bound.some(row => row.connector?.config.uploadAddr),
      sendEnabled: bound.some(row => row.connector?.config.sendEnabled),
    };
  };
  const packages = resources.flatMap(row => row.packageSkill ? [row.packageSkill] : []);
  const describePackage = (skill: ManagedSkill) => {
    const binding = findBinding(skill.id);
    const oldVersion = !!binding && binding.version !== skill.version;
    const missingDeps = skill.dependencies.filter(name => !packages.some(pkg => pkg.name === name && pkg.enabled && !pkg.missing));
    const unboundDeps = skill.dependencies.filter(name => !packages.some(pkg => pkg.name === name && findBinding(pkg.id)?.version === pkg.version));
    return { binding, oldVersion, missingDeps, unboundDeps };
  };
  const chips = [
    ...values.map(id => ({ key: id, name: rows.find(row => row.id === id && !row.packageSkill)?.name || id, remove: () => remove(id) })),
    ...(kind === "skill" ? bindings.map(binding => ({ key: "package:" + binding.skillId, name: packages.find(pkg => pkg.id === binding.skillId)?.name || binding.skillId, remove: () => removePackage(binding.skillId) })) : []),
  ];

  return <div className="ip-section-stack">
    {draft.config.engine === "codex" ? <p className="im-warning">{t("codex.resources")}</p> : null}
    <div className="ip-resource-tabs" role="group" aria-label={t("workbench.resourceTypes")}>
      {(["skill", "connector", "mcp"] as const).map(value => <button type="button" key={value} aria-pressed={kind === value} onClick={() => onKindChange(value)}><span>{tc("types." + value)}</span><b>{draft[FIELDS[value]].length + (value === "skill" ? bindings.length : 0)}</b></button>)}
      <button type="button" className="ip-resource-manage" disabled={disabled} onClick={() => void manage()}><Blocks size={13} />{tc("picker.manage")}</button>
    </div>
    <div className="ip-resource-controls">
      <label className="im-search"><Search size={14} /><input aria-label={t("workbench.resourceSearch")} value={query} onChange={event => setQuery(event.target.value)} placeholder={t("workbench.resourceSearch")} />{query ? <button type="button" aria-label={t("polish.clearSearch")} onClick={() => setQuery("")}><X size={12} /></button> : null}</label>
      <label className="im-check"><input type="checkbox" checked={selectedOnly} onChange={event => setSelectedOnly(event.target.checked)} />{t("workbench.selectedOnly")}</label>
      <button type="button" className="btn btn-ghost btn-small" disabled={loading || disabled} title={t("refresh")} aria-label={t("refresh")} onClick={() => setRefresh(value => value + 1)}><RefreshCw size={13} /></button>
    </div>
    {chips.length ? <div className="im-chips ip-selected-chips">{chips.map(chip => <span className="im-chip" key={chip.key}>{chip.name}<button type="button" disabled={disabled} aria-label={t("workbench.unbind") + " " + chip.name} onClick={chip.remove}><X size={12} /></button></span>)}</div> : null}
    {kind === "connector" ? <p className="im-hint">{t("workbench.connectorSlots")}</p> : null}
    {error ? <p className="im-alert" role="alert">{error}</p> : null}
    {loading ? <p className="im-hint" role="status">{t("loading")}</p> : null}
    {!loading && !filtered.length && !missing.length && !missingPackages.length ? <div className="ip-resource-empty"><p>{t("noMatches")}</p><button type="button" className="btn btn-secondary" onClick={() => { setQuery(""); setSelectedOnly(false); }}>{t("polish.resetFilters")}</button><button type="button" className="btn btn-ghost" disabled={disabled} onClick={() => void manage()}>{tc("picker.manage")}</button></div> : null}
    {groups.map(group => <section className="ip-resource-group" key={group}>
      {kind === "connector" ? <h3>{slotLabel(group)}</h3> : null}
      {filtered.filter(row => kind !== "connector" || getSlot(row) === group).map(row => {
        const skill = row.packageSkill;
        const selected = chosen(row);
        const blocked = unavailable(row);
        const single = kind === "connector" && !isMultiConnectorSlot(group);
        const occupiedUnavailable = single && !selected && connectorRows.some(item => getSlot(item) === group && values.includes(item.id) && unavailableIds.has(item.id));
        const selector = selected && kind === "connector" && !single ? connectorSelector(row.id) : "";
        const packageState = skill ? describePackage(skill) : null;
        const skillWorkflow = skill ? workflow(skill.name) : null;
        return <div className={skill ? "ip-package-resource" : undefined} key={row.key}>
          <label className={"ip-resource-option" + (selected ? " is-selected" : "")}>
            <input type={single ? "radio" : "checkbox"} name={single ? idPrefix + "-slot-" + group : undefined} checked={selected} disabled={disabled || occupiedUnavailable || (blocked && !selected)} onChange={event => {
              if (!skill) toggle(row.id, event.target.checked);
              else if (event.target.checked) bindPackage(skill);
              else removePackage(skill.id);
            }} />
            <span><strong>{row.name}</strong><small>{row.description}</small>{skill ? <small title={skill.version}>{tc("sources.package")} · {skill.version.slice(0, 12)}</small> : null}{!inScope(row) ? <em>{t("workbench.outsideWorkspace")}</em> : null}{occupiedUnavailable ? <em>{t("workbench.removeUnavailableFirst")}</em> : null}{row.check && !row.check.ok ? <small>{row.check.message}</small> : null}</span>
            <span className={"ip-resource-status" + (blocked || packageState?.oldVersion ? " is-warning" : "")}>{packageState?.oldVersion && !blocked ? t("workbench.packages.stale") : tc("statuses." + row.status)}</span>
          </label>
          {selector ? <div className="ip-connector-selector"><code>{selector}</code><button type="button" className="btn btn-ghost btn-small" disabled={blocked} aria-label={t("workbench.copyConnectorSelector", { name: row.name })} title={t(copied === row.id ? "copied" : "workbench.copyConnectorSelector", { name: row.name })} onClick={() => void copy(selector).then(() => setCopied(row.id)).catch(cause => setError(String(cause)))}>{copied === row.id ? <Check size={13} /> : <Copy size={13} />}</button></div> : null}
          {skill && packageState?.binding ? <div className="ip-package-binding">
            {packageState.oldVersion ? <div className="ip-package-review">
              <p className="im-warning">{t("workbench.packages.review")}</p>
              <button type="button" className="btn btn-ghost btn-small" disabled={disabled} onClick={() => void manage({ id: skill.id })}>{t("workbench.packages.openPackage")}</button>
              <button type="button" className="btn btn-secondary btn-small" disabled={disabled || blocked} onClick={() => bindPackage(skill)}>{t("workbench.packages.reviewButton")}</button>
            </div> : null}
            {packageState.missingDeps.length ? <p className="im-warning">{t("workbench.packages.depsMissing", { names: packageState.missingDeps.join(", ") })}</p> : packageState.unboundDeps.length ? <p className="im-warning">{t("workbench.packages.depsUnbound", { names: packageState.unboundDeps.join(", ") })}</p> : null}
            {skillWorkflow && !packageState.oldVersion && !blocked ? <>
              <p className={skillWorkflow.configured ? "im-hint" : "im-warning"}>
                {t("workbench.packages.workflows." + skillWorkflow.key + (skillWorkflow.configured ? ".usage" : ".missing"))}
              </p>
              {skillWorkflow.key === "test" && skillWorkflow.uploadsConfigured ? <p className="im-hint">{t("workbench.packages.workflows.test.uploadUsage")}</p> : null}
              {skillWorkflow.key === "test" && readOnly ? <p className="im-warning">{t("workbench.packages.workflows.test.readOnly")}</p> : null}
              {skillWorkflow.key === "production" && skillWorkflow.configured && (!skillWorkflow.sendEnabled || readOnly) ? <p className="im-hint">{t("workbench.packages.workflows.production.previewOnly")}</p> : null}
              <div className="ip-package-review">
                {skillWorkflow.matches.some(item => !unavailable(item) && !usableConnector(item.id)) ? <button type="button" className="btn btn-secondary btn-small" onClick={() => onKindChange("connector")}>{t("workbench.packages.chooseConnectors")}</button> : null}
                {skillWorkflow.configurable.map(item => <button key={item.id} type="button" className="btn btn-ghost btn-small" disabled={disabled} onClick={() => void manage({ kind: "connector", id: item.id })}><ExternalLink size={12} />{t("workbench.packages.configureConnector", { name: item.name })}</button>)}
                {!skillWorkflow.matches.length ? <button type="button" className="btn btn-secondary btn-small" disabled={disabled || loading || !!error} onClick={() => void manage({ kind: "connector", action: "connector", connectorKind: skillWorkflow.kind })}><ExternalLink size={12} />{tc("addActions.connector")}</button> : null}
              </div>
            </> : null}
            {!packageState.oldVersion && skill.entries.length ? <fieldset className="ip-package-entries"><legend>{t("workbench.packages.entries")}</legend>
              {readOnly ? <p className="im-hint">{t("workbench.packages.entriesReadOnly")}</p> : null}
              {skill.entries.map(entry => {
                const entryIds = packageState.binding?.entryIds || [];
                const approved = entryIds.includes(entry.id);
                const missingConnectors = entry.connectorIds.filter(id => !usableConnector(id));
                return <label className="im-check" key={entry.id}>
                  <input type="checkbox" checked={approved} disabled={disabled || (!approved && (readOnly || blocked || missingConnectors.length > 0))} onChange={event => bindPackage(skill, event.target.checked ? [...entryIds, entry.id] : entryIds.filter(id => id !== entry.id))} />
                  <span>{entry.label}{missingConnectors.length ? <small className="im-warning">{t("workbench.packages.connectorMissing", { names: missingConnectors.map(id => resources.find(item => item.kind === "connector" && item.id === id)?.name || id).join(", ") })}</small> : null}</span>
                </label>;
              })}
              <div className="ip-package-review">{[...new Set(skill.entries.flatMap(entry => entry.connectorIds))].map(id => {
                const dependency = connectorRows.find(item => item.id === id);
                return dependency ? <button key={id} type="button" className="btn btn-ghost btn-small" disabled={disabled} onClick={() => void manage({ kind: "connector", id })}><ExternalLink size={12} />{t("workbench.packages.configureConnector", { name: dependency.name })}</button> : null;
              })}</div>
            </fieldset> : null}
          </div> : null}
        </div>;
      })}
    </section>)}
    {!loading && !error ? <>
      {missing.map(id => <div className="ip-resource-option is-missing" key={id}><TriangleAlert size={16} /><span><strong>{id}</strong><small>{tc("picker.missing")}</small></span><button type="button" className="btn btn-ghost btn-small" disabled={disabled} onClick={() => remove(id)}>{tc("picker.unbind")}</button></div>)}
      {missingPackages.map(binding => <div className="ip-resource-option is-missing" key={"package:" + binding.skillId}><TriangleAlert size={16} /><span><strong>{binding.skillId}</strong><small>{t("workbench.packages.missing")}</small></span><button type="button" className="btn btn-ghost btn-small" disabled={disabled} onClick={() => removePackage(binding.skillId)}>{tc("picker.unbind")}</button></div>)}
    </> : null}
    {draft.config.engine === "dsh" && kind === "connector" && rows.some(row => values.includes(row.id) && row.connector?.kind === "wecom-business") ? <p className="im-warning">{t("profiles.dshBusinessHint")}</p> : null}
  </div>;
}
