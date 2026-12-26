import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { BookOpen, Cable, ExternalLink, RefreshCw, RotateCcw, Save, Trash2, Upload } from "lucide-react";
import { capabilityApi } from "../../lib/capabilities/api";
import { matchesPackageConnector, packageConnectorRequirement } from "../../lib/capabilities/packageConnectors";
import type { CapabilityLocation } from "../../lib/capabilities/navigation";
import type { CapabilityMutationResult, CapabilityResourceSummary, CapabilitySnapshot, ManagedSkill, UpdateSkillPackage } from "../../lib/capabilities/types";
import { useConfirm } from "../ConfirmModal";
import CapabilityPackageEntries from "./CapabilityPackageEntries";

interface Props {
  resource: CapabilityResourceSummary;
  skill: ManagedSkill;
  snapshot: CapabilitySnapshot;
  disabled: boolean;
  onDirtyChange: (value: boolean) => void;
  onUpdate: (request: UpdateSkillPackage) => Promise<CapabilityMutationResult>;
  onReplace: () => void;
  onCheck: () => Promise<void>;
  onNavigate: (route: string) => void;
  onOpenConnector: (location: Pick<CapabilityLocation, "id" | "action" | "connectorKind">) => void;
  onRemoved: () => void;
}

export default function CapabilityPackageDetail({ resource, skill, snapshot, disabled, onDirtyChange, onUpdate, onReplace, onCheck, onNavigate, onOpenConnector, onRemoved }: Props) {
  const { t } = useTranslation("capabilities");
  const confirm = useConfirm();
  const [entries, setEntries] = useState(skill.entries);
  const [enabled, setEnabled] = useState(skill.enabled);
  const [file, setFile] = useState("");
  const [content, setContent] = useState<string | null>(null);
  const [fileError, setFileError] = useState("");
  const [saveError, setSaveError] = useState("");
  const dirty = enabled !== skill.enabled || JSON.stringify(entries) !== JSON.stringify(skill.entries);
  const revision = useRef(snapshot.workspace.revision);
  if (!dirty) revision.current = snapshot.workspace.revision;
  const notifyDirty = useRef(onDirtyChange);
  notifyDirty.current = onDirtyChange;
  useEffect(() => { notifyDirty.current(dirty); }, [dirty]);
  useEffect(() => () => notifyDirty.current(false), []);
  useEffect(() => {
    let active = true;
    setContent(null);
    setFileError("");
    if (file) void capabilityApi.readSkillPackageFile(skill.id, skill.version, file).then(
      value => { if (active) setContent(value); },
      error => { if (active) setFileError(String(error)); },
    );
    return () => { active = false; };
  }, [file, skill.id, skill.version, skill.enabled]);

  const stale = revision.current !== snapshot.workspace.revision;
  const normalizedEntries = entries.map(entry => ({
    ...entry, label: entry.label.trim(), pythonPath: entry.pythonPath.trim(), fixedArgs: entry.fixedArgs.filter(arg => arg.length > 0),
    parameters: entry.parameters.map(parameter => ({ ...parameter, name: parameter.name.trim() })),
  }));
  const entriesChanged = JSON.stringify(normalizedEntries) !== JSON.stringify(skill.entries);
  const valid = !entriesChanged || normalizedEntries.every(entry => entry.label && entry.pythonPath && skill.files.includes(entry.scriptPath)
    && entry.parameters.every(parameter => /^[a-zA-Z][a-zA-Z0-9_-]{0,63}$/.test(parameter.name))
    && new Set(entry.parameters.map(parameter => parameter.name)).size === entry.parameters.length);
  const req = { id: skill.id, version: skill.version, expectedRevision: revision.current };
  const usedBy = resource.usage.map(usage => usage.name).join(t("package.separator"));
  const save = async () => {
    if (!dirty || stale || !valid || disabled) return;
    if (resource.usage.length && !await confirm({
      title: t("impact.saveTitle"), message: t("impact.saveMessage", { name: skill.name }) + "\n\n" + usedBy,
      warning: t(entriesChanged ? "package.entryVersionHint" : "package.enabledHint"), confirmText: t("save"), icon: "warning",
    })) return;
    setSaveError("");
    if (!entriesChanged && enabled === skill.enabled) { setEntries(skill.entries); return; }
    try {
      await onUpdate({ ...req, enabled, entries: entriesChanged ? normalizedEntries : undefined });
      setEntries(normalizedEntries);
      notifyDirty.current(false);
    } catch (error) { setSaveError(String(error)); }
  };
  const remove = async () => {
    if (!await confirm({
      title: t("impact.deleteTitle"), message: t("impact.deleteMessage", { name: skill.name }) + (usedBy ? "\n\n" + usedBy : ""),
      warning: t(usedBy ? "impact.detachHint" : "impact.deleteHint"), confirmText: t(usedBy ? "impact.detachDelete" : "delete"), icon: "danger",
    })) return;
    setSaveError("");
    try { await onUpdate({ ...req, remove: true, detach: resource.usage.length > 0 }); onRemoved(); }
    catch (error) { setSaveError(String(error)); }
  };
  const canRead = (path: string) => path === "SKILL.md" || (/^(?:references|agents)\//.test(path) && /\.(?:md|markdown|txt|rst|json|yaml|yml|csv)$/i.test(path));
  const requirement = packageConnectorRequirement(skill.name);
  const matchingConnectors = requirement ? snapshot.workspace.connectors.filter(connector => matchesPackageConnector(requirement.kind, connector)) : [];
  return <section className="cap-detail" aria-label={t("detail.title")}>
    <header className="cap-detail-header">
      <div className="cap-detail-icon is-skill" aria-hidden="true"><BookOpen size={21} /></div>
      <div className="cap-detail-heading">
        <div className="cap-detail-title-row"><h2>{skill.name}</h2><span className={"cap-status is-" + resource.status}>{t("status." + resource.status)}</span></div>
        <p>{t("sources.package")} · <code title={skill.version}>{skill.version.slice(0, 12)}</code></p>
      </div>
      <div className="cap-detail-actions cap-detail-top-actions">
        <button type="button" className="btn btn-secondary btn-small" disabled={disabled} onClick={onReplace}><Upload size={14} />{t("package.replace")}</button>
        <button type="button" className="btn btn-ghost btn-small cap-detail-danger" disabled={disabled || dirty} onClick={() => void remove()}><Trash2 size={14} />{t("delete")}</button>
      </div>
    </header>
    <div className="cap-detail-body cap-package-body">
      {saveError ? <div className="cap-detail-alert" role="alert">{saveError}</div> : null}
      <p className="cap-detail-hint">{skill.description}</p>
      <label className="cap-detail-toggle"><input type="checkbox" checked={enabled} disabled={disabled} onChange={event => setEnabled(event.target.checked)} />{t("package.enabled")}</label>
      {skill.dependencies.length > 0 && <p className="cap-detail-hint">{t("package.dependencies", { names: skill.dependencies.join(t("package.separator")) })}</p>}
      {requirement ? <section className="cap-package-card" aria-label={t("package.workflowConnectorTypes")}>
        <p className="cap-detail-hint">{t("package.workflowConnectorType", { kind: t("detail.connector.kinds." + requirement.kind) })}</p>
        {requirement.kind === "skywalking" ? <p className="cap-detail-hint">{t("package.skywalkingEnvironmentRequired")}</p> : null}
        {matchingConnectors.length ? <ul className="cap-package-files">{matchingConnectors.map(connector => <li key={connector.id}><button type="button" className="btn btn-ghost btn-small" disabled={disabled} onClick={() => onOpenConnector({ id: connector.id })}><Cable size={13} />{connector.name}</button></li>)}</ul>
          : <button type="button" className="btn btn-secondary btn-small" disabled={disabled} onClick={() => onOpenConnector({ action: "connector", connectorKind: requirement.kind })}><Cable size={13} />{t("addActions.connector")}</button>}
      </section> : null}
      <details className="cap-package-card">
        <summary>{t("package.files", { count: skill.files.length })}</summary>
        <ul className="cap-package-files">{skill.files.map(path => <li key={path}>{canRead(path) && !skill.missing ?
          <button type="button" className="btn btn-ghost btn-small" aria-pressed={file === path} disabled={disabled} onClick={() => setFile(file === path ? "" : path)}><code>{path}</code></button>
          : <code>{path}</code>}</li>)}</ul>
        {file ? <section aria-label={file}>{fileError ? <p className="cap-detail-alert" role="alert">{fileError}</p>
          : content === null ? <p className="cap-detail-hint" role="status">{t("loading")}</p> : <pre className="cap-package-content" tabIndex={0}>{content}</pre>}</section> : null}
      </details>
      <CapabilityPackageEntries entries={entries} files={skill.files} connectors={snapshot.workspace.connectors} disabled={disabled || !!skill.missing} onChange={setEntries} />
      <section className="cap-detail-check" aria-label={t("detail.check.title")}>
        <div className="cap-check-heading"><div><strong>{t("detail.check.title")}</strong><p>{resource.check?.message || t("detail.check.notChecked")}</p></div>
          <button type="button" className="btn btn-secondary btn-small" disabled={disabled || dirty} onClick={() => void onCheck()}><RefreshCw size={13} />{t("detail.check.validate")}</button></div>
        <p className="cap-detail-hint">{t("package.checkHint")}</p>
      </section>
      <details className="cap-package-card"><summary>{t("detail.tabs.usages")} ({resource.usage.length})</summary>
        {resource.usage.length ? <ul className="cap-detail-usages">{resource.usage.map(usage => <li className="cap-detail-usage" key={usage.kind + ":" + usage.id}>
          <div><strong>{usage.name}</strong><span>{t("detail.usageKinds." + usage.kind)}</span></div>
          <button type="button" className="btn btn-ghost btn-small" disabled={disabled} onClick={() => onNavigate(usage.route)}><ExternalLink size={13} />{t("detail.openUsage")}</button>
        </li>)}</ul> : <p className="cap-detail-hint">{t("detail.noUsages")}</p>}
      </details>
    </div>
    <footer className="cap-detail-footer">
      <span className="cap-detail-hint" role="status">{t(stale ? "staleDraft" : !valid ? "package.invalidEntry" : entriesChanged ? "package.entryVersionHint" : dirty ? "detail.saveHint" : "detail.saved")}</span>
      <div className="cap-detail-actions">
        {dirty ? <button type="button" className="btn btn-ghost btn-small" disabled={disabled} onClick={() => { setEntries(skill.entries); setEnabled(skill.enabled); setSaveError(""); }}><RotateCcw size={13} />{t("polish.resetDraft")}</button> : null}
        <button type="button" className="btn btn-primary" disabled={disabled || !dirty || stale || !valid} onClick={() => void save()}><Save size={13} />{t("save")}</button>
      </div>
    </footer>
  </section>;
}
