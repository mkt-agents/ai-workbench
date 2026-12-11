import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Blocks, TriangleAlert } from "lucide-react";
import { useCapabilityStore } from "../../lib/capabilities/store";
import { openCapabilityCenter } from "../../lib/capabilities/navigation";
import type { CapabilityKind, CapabilityResourceSummary } from "../../lib/capabilities/types";

export default function CapabilityResourcePicker({ kind, value, onChange, workspacePath, resources: supplied, single = false, returnTo, disabled = false, onManage }: {
  kind: CapabilityKind; value: string[]; onChange: (value: string[]) => void; workspacePath?: string;
  resources?: CapabilityResourceSummary[]; single?: boolean; returnTo?: string; disabled?: boolean; onManage?: () => Promise<boolean>;
}) {
  const { t } = useTranslation("capabilities");
  const resources = useCapabilityStore(state => state.resources);
  const load = useCapabilityStore(state => state.load);
  const [error, setError] = useState("");
  const [managing, setManaging] = useState(false);
  useEffect(() => { if (!supplied) void load(workspacePath).catch(cause => setError(String(cause))); }, [load, workspacePath, supplied]);
  const manage = async () => {
    if (disabled || managing) return;
    setManaging(true);
    try { if (!onManage || await onManage()) openCapabilityCenter({ kind, returnTo }); }
    catch (cause) { setError(String(cause)); }
    finally { setManaging(false); }
  };
  const normalize = (path: string) => path.replace(/\\/g,"/").replace(/\/$/,"").toLowerCase();
  const options = (supplied || resources).filter(item => item.kind === kind && (item.kind !== "skill" || item.source !== "project" || workspacePath && item.workspacePath && normalize(workspacePath) === normalize(item.workspacePath)));
  const missing = value.filter(id => !options.some(option => option.id === id));
  return <div className="cap-picker">
    <div className="cap-picker-head"><strong>{t(`types.${kind}`)}</strong><button type="button" className="btn btn-ghost btn-small" disabled={disabled || managing} onClick={() => void manage()}><Blocks size={13} />{t("picker.manage")}</button></div>
    {error ? <p className="im-danger">{error}</p> : null}
    {!options.length ? <p className="setting-hint">{t("picker.empty")}</p> : null}
    {options.map(option => <label className="im-choice" key={option.key}><input type="checkbox" disabled={disabled} checked={value.includes(option.id)} onChange={event => onChange(event.target.checked ? single ? [option.id] : [...new Set([...value, option.id])] : value.filter(id => id !== option.id))} /><span><strong>{option.name}</strong><small>{t(`sources.${option.source}`, { defaultValue: option.source })} · {t(`statuses.${option.status}`)}{option.description ? ` · ${option.description}` : ""}</small></span></label>)}
    {missing.map(id => <div className="im-choice" key={id}><TriangleAlert size={14} /><span><strong>{id}</strong><small>{t("picker.missing")}</small></span><button type="button" className="btn btn-ghost btn-small" disabled={disabled} onClick={() => onChange(value.filter(item => item !== id))}>{t("picker.unbind")}</button></div>)}
  </div>;
}
