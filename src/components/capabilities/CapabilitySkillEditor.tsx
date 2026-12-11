import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import type { ImSkill } from "../../lib/im/types";
import CapabilityField from "./CapabilityField";

export default function CapabilitySkillEditor({ draft, existing, disabled, onChange }: { draft: ImSkill; existing: boolean; disabled: boolean; onChange: (skill: ImSkill) => void }) {
  const { t } = useTranslation("capabilities");
  const readonly = draft.source === "builtin";
  const [toolsText, setToolsText] = useState(() => (draft.allowedTools || []).join(", "));
  const toolList = JSON.stringify(draft.allowedTools || []);
  useEffect(() => {
    const current = JSON.stringify(toolsText.split(/[,\s]+/).filter(Boolean));
    if (current !== toolList) setToolsText((draft.allowedTools || []).join(", "));
  }, [toolList]);
  return <div className="cap-detail-form">
    <CapabilityField label={t("detail.skill.name")} hint={t("detail.skill.nameHint")}>{id => <input id={id} className="input-field cap-detail-code" value={draft.name} disabled={disabled || existing || readonly} onChange={event => onChange({ ...draft, name: event.target.value })} />}</CapabilityField>
    <CapabilityField label={t("detail.skill.description")}>{id => <input id={id} className="input-field" value={draft.description} readOnly={readonly} disabled={disabled} onChange={event => onChange({ ...draft, description: event.target.value })} />}</CapabilityField>
    <CapabilityField wide label={t("detail.skill.tools")} hint={t("detail.skill.toolsHint")}>{id => <input id={id} className="input-field cap-detail-code" value={toolsText} readOnly={readonly} disabled={disabled} onChange={event => { setToolsText(event.target.value); onChange({ ...draft, allowedTools: event.target.value.split(/[,\s]+/).filter(Boolean) }); }} />}</CapabilityField>
    {draft.path ? <CapabilityField wide label={t("detail.skill.path")}>{id => <input id={id} className="input-field cap-detail-code" value={draft.path} readOnly />}</CapabilityField> : null}
    <CapabilityField wide label={t("detail.skill.body")} hint={t(readonly ? "detail.skill.builtinHint" : draft.source === "project" || draft.source === "global" ? "detail.skill.fileHint" : "detail.skill.bodyHint")}>{id => <textarea id={id} className="input-field cap-detail-code cap-detail-skill-body" rows={18} value={draft.body} readOnly={readonly} disabled={disabled} onChange={event => onChange({ ...draft, body: event.target.value })} />}</CapabilityField>
    <label className="cap-detail-toggle"><input type="checkbox" checked={draft.enabled} disabled={disabled} onChange={event => onChange({ ...draft, enabled: event.target.checked })} /><span>{t("detail.enabled")}</span></label>
  </div>;
}
