import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Blocks, Loader2, TriangleAlert } from "lucide-react";
import GroupedSelect, { type GroupedSelectGroup } from "../GroupedSelect";
import { useCapabilityStore } from "../../lib/capabilities/store";
import { openCapabilityCenter } from "../../lib/capabilities/navigation";
import type { CapabilityKind, CapabilityResourceSummary } from "../../lib/capabilities/types";

export default function CapabilityResourcePicker({ kind, value, onChange, workspacePath, resources: supplied, single = false, label, returnTo, disabled = false, onManage }: {
  kind: CapabilityKind; value: string[]; onChange: (value: string[]) => void; workspacePath?: string;
  resources?: CapabilityResourceSummary[]; single?: boolean; label?: string; returnTo?: string; disabled?: boolean; onManage?: () => Promise<boolean>;
}) {
  const { t } = useTranslation("capabilities");
  const resources = useCapabilityStore(state => state.resources);
  const snapshotWorkspacePath = useCapabilityStore(state => state.snapshotWorkspacePath);
  const load = useCapabilityStore(state => state.load);
  const [error, setError] = useState("");
  const [requestPending, setLoading] = useState(!supplied);
  const [attempt, setAttempt] = useState(0);
  const [managing, setManaging] = useState(false);
  useEffect(() => {
    setError("");
    setLoading(!supplied);
    if (supplied) return;
    let active = true;
    void load(workspacePath).catch(cause => {
      if (active) setError(String(cause));
    }).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [load, workspacePath, supplied, attempt]);
  const manage = async () => {
    if (disabled || managing) return;
    setManaging(true);
    try { if (!onManage || await onManage()) openCapabilityCenter({ kind, id: value.length === 1 ? value[0] : undefined, workspacePath, returnTo }); }
    catch (cause) { setError(String(cause)); }
    finally { setManaging(false); }
  };
  const normalize = (path: string) => path.replace(/\\/g,"/").replace(/\/$/,"").toLowerCase();
  const scoped = snapshotWorkspacePath === workspacePath;
  const loading = requestPending || (!supplied && !error && !scoped);
  const options = (supplied ?? (scoped ? resources : [])).filter(item => item.kind === kind && (item.kind !== "skill" || item.source !== "project" || workspacePath && item.workspacePath && normalize(workspacePath) === normalize(item.workspacePath)));
  const missing = value.filter(id => !options.some(option => option.id === id));
  const unavailable = (option: CapabilityResourceSummary) => option.status === "disabled" || option.status === "missing";
  const summary = (option: CapabilityResourceSummary) => `${t(`sources.${option.source}`, { defaultValue: option.source })} · ${t(`statuses.${option.status}`)}${option.description ? ` · ${option.description}` : ""}`;
  const groups = new Map<string, GroupedSelectGroup>();
  if (single) for (const option of options) {
    let group = groups.get(option.source);
    if (!group) {
      group = { key: option.source, label: t(`sources.${option.source}`, { defaultValue: option.source }), options: [] };
      groups.set(option.source, group);
    }
    group.options.push({ value: option.id, label: option.name, hint: option.description || undefined,
      badge: unavailable(option) ? t(`statuses.${option.status}`) : undefined, disabled: unavailable(option) });
  }
  const selected = options.find(option => option.id === value[0]);
  const heading = label || t(`types.${kind}`);
  return <div className="cap-picker">
    <div className="cap-picker-head"><strong>{heading}</strong><button type="button" className="btn btn-ghost btn-small" disabled={disabled || managing} onClick={() => void manage()}><Blocks size={13} />{t("picker.manage")}</button></div>
    {loading && <p className="cap-picker-loading" role="status"><Loader2 size={13} className="spin" />{t("loading")}</p>}
    {error ? <div className="cap-picker-error im-danger" role="alert"><span>{error}</span><button type="button" className="btn btn-ghost btn-small" disabled={disabled || loading} onClick={() => setAttempt(current => current + 1)}>{t("retry")}</button></div> : null}
    {!loading && !error && !options.length ? <p className="setting-hint">{t("picker.empty")}</p> : null}
    {single ? <>
      <GroupedSelect value={value[0] || ""} groups={[...groups.values()]} ariaLabel={heading}
        staleLabel={value[0] ? t("picker.unavailable", { name: value[0] }) : undefined}
        searchPlaceholder={t("search")} emptyLabel={t("empty.filteredTitle")} disabled={disabled || loading || !!error || !options.length}
        onChange={id => { if (options.some(option => option.id === id && !unavailable(option))) onChange([id]); }} />
      {!loading && !error && selected && unavailable(selected) && <p className="cap-picker-warning" role="status"><TriangleAlert size={13} />{t("picker.unavailableReason", { name: selected.name, reason: t(`statuses.${selected.status}`) })}</p>}
    </> : options.map(option => <label className="im-choice" key={option.key}><input type="checkbox" disabled={disabled || loading || unavailable(option) && !value.includes(option.id)} checked={value.includes(option.id)} onChange={event => onChange(event.target.checked ? [...new Set([...value, option.id])] : value.filter(id => id !== option.id))} /><span><strong>{option.name}</strong><small>{summary(option)}</small></span></label>)}
    {!loading && !error && missing.map(id => <div className="im-choice" key={id}><TriangleAlert size={14} /><span><strong>{id}</strong><small>{t("picker.missing")}</small></span>{!single && <button type="button" className="btn btn-ghost btn-small" disabled={disabled} onClick={() => onChange(value.filter(item => item !== id))}>{t("picker.unbind")}</button>}</div>)}
  </div>;
}
