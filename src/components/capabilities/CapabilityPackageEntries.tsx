import { Plus, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { ImConnector } from "../../lib/im/types";
import type { SkillParameterKind, SkillScriptEntry } from "../../lib/capabilities/types";
import Select from "../Select";
import CapabilityField from "./CapabilityField";

const PARAMETER_KINDS: SkillParameterKind[] = ["text", "integer", "boolean", "inputFile", "outputFile"];

export default function CapabilityPackageEntries({ entries, files, connectors, disabled, onChange }: {
  entries: SkillScriptEntry[]; files: string[]; connectors: ImConnector[]; disabled: boolean; onChange: (entries: SkillScriptEntry[]) => void;
}) {
  const { t } = useTranslation("capabilities");
  const scripts = files.filter(path => path.startsWith("scripts/") && path.endsWith(".py"));
  const update = (id: string, patch: Partial<SkillScriptEntry>) => onChange(entries.map(entry => entry.id === id ? { ...entry, ...patch } : entry));
  const add = () => onChange([...entries, {
    id: "entry-" + crypto.randomUUID(), label: "", scriptPath: scripts[0] || "", pythonPath: "", fixedArgs: [], parameters: [], connectorIds: [],
  }]);

  return <section className="cap-package-stack" aria-label={t("package.entries")}>
    <div className="cap-package-actions cap-package-heading">
      <h3>{t("package.entries")}</h3>
      <button type="button" className="btn btn-secondary btn-small" disabled={disabled || !scripts.length} onClick={add}><Plus size={14} />{t("package.addEntry")}</button>
    </div>
    <p className="cap-detail-hint">{t("package.entriesHint")}</p>
    {!scripts.length && <p className="cap-detail-hint">{t("package.noScripts")}</p>}
    {entries.map(entry => <fieldset className="cap-package-card" key={entry.id} disabled={disabled}>
      <legend>{entry.label || t("package.newEntry")}</legend>
      <div className="cap-detail-form">
        <CapabilityField label={t("package.entryLabel")}>{id => <input id={id} className="input-field" value={entry.label} onChange={event => update(entry.id, { label: event.target.value })} />}</CapabilityField>
        <CapabilityField label={t("package.scriptPath")}>{id => <Select id={id} value={entry.scriptPath} disabled={disabled} onValueChange={scriptPath => update(entry.id, { scriptPath })}>{scripts.map(script => <option key={script} value={script}>{script}</option>)}</Select>}</CapabilityField>
        <CapabilityField wide label={t("package.pythonPath")} hint={t("package.pythonPathHint")}>{id => <input id={id} className="input-field cap-detail-code" value={entry.pythonPath} onChange={event => update(entry.id, { pythonPath: event.target.value })} />}</CapabilityField>
        <CapabilityField wide label={t("package.fixedArgs")} hint={t("package.fixedArgsHint")}>{id => <textarea id={id} className="input-field cap-detail-code" rows={3} value={entry.fixedArgs.join("\n")} onChange={event => update(entry.id, { fixedArgs: event.target.value.split("\n") })} />}</CapabilityField>
      </div>
      <div className="cap-package-actions cap-package-heading">
        <h4>{t("package.parameters")}</h4>
        <button type="button" className="btn btn-secondary btn-small" onClick={() => update(entry.id, { parameters: [...entry.parameters, { name: "", kind: "text", required: true }] })}><Plus size={14} />{t("package.addParameter")}</button>
      </div>
      {entry.parameters.map((param, index) => {
        const changeParam = (patch: Partial<typeof param>) => update(entry.id, { parameters: entry.parameters.map((existing, i) => i === index ? { ...existing, ...patch } : existing) });
        return <div className="cap-package-param" key={index}>
          <input className="input-field cap-detail-code" aria-label={t("package.parameterName", { number: index + 1 })} placeholder={t("package.parameterPlaceholder")} value={param.name} onChange={event => changeParam({ name: event.target.value })} />
          <Select value={param.kind} disabled={disabled} aria-label={t("package.parameterType", { number: index + 1 })} onValueChange={kind => changeParam({ kind: kind as SkillParameterKind })}>{PARAMETER_KINDS.map(kind => <option key={kind} value={kind}>{t("package.parameterKinds." + kind)}</option>)}</Select>
          <label className="cap-detail-toggle"><input type="checkbox" checked={param.required} onChange={event => changeParam({ required: event.target.checked })} />{t("package.required")}</label>
          <button type="button" className="btn btn-ghost btn-small cap-detail-danger" aria-label={t("package.removeParameter", { number: index + 1 })} onClick={() => update(entry.id, { parameters: entry.parameters.filter((_, i) => i !== index) })}><Trash2 size={14} /></button>
        </div>;
      })}
      <div className="cap-package-stack" role="group" aria-label={t("package.requiredConnectors")}>
        <h4>{t("package.requiredConnectors")}</h4>
        {Array.from(new Set([...connectors.map(connector => connector.id), ...entry.connectorIds])).map(id => {
          const connector = connectors.find(item => item.id === id);
          return <label key={id} className="cap-detail-toggle"><input type="checkbox" checked={entry.connectorIds.includes(id)} onChange={event => update(entry.id, { connectorIds: event.target.checked ? [...entry.connectorIds, id] : entry.connectorIds.filter(item => item !== id) })} />{connector?.name || t("package.connectorRemoved", { id })}</label>;
        })}
        {!connectors.length && !entry.connectorIds.length && <p className="cap-detail-hint">{t("package.noConnectors")}</p>}
      </div>
      <button type="button" className="btn btn-ghost btn-small cap-detail-danger" onClick={() => onChange(entries.filter(item => item.id !== entry.id))}><Trash2 size={14} />{t("package.removeEntry")}</button>
    </fieldset>)}
  </section>;
}
