import { useTranslation } from "react-i18next";
import type { McpServer } from "../../core/types";
import CapabilityField from "./CapabilityField";

export default function CapabilityMcpEditor({ draft, disabled, onChange }: { draft: McpServer; disabled: boolean; onChange: (server: McpServer) => void }) {
  const { t } = useTranslation("capabilities");
  return <div className="cap-detail-form">
    <CapabilityField label={t("detail.mcp.name")} hint={t("detail.mcp.nameHint")}>{id => <input id={id} className="input-field cap-detail-code" value={draft.name} disabled={disabled} onChange={event => onChange({ ...draft, name: event.target.value })} />}</CapabilityField>
    <CapabilityField label={t("detail.mcp.transport")}>{id => <input id={id} className="input-field" value="stdio" readOnly />}</CapabilityField>
    <CapabilityField wide label={t("detail.mcp.command")}>{id => <input id={id} className="input-field cap-detail-code" value={draft.command} disabled={disabled} onChange={event => onChange({ ...draft, command: event.target.value })} />}</CapabilityField>
    <CapabilityField wide label={t("detail.mcp.args")} hint={t("detail.mcp.argsHint")}>{id => <textarea id={id} className="input-field cap-detail-code" rows={4} value={draft.args} disabled={disabled} onChange={event => onChange({ ...draft, args: event.target.value })} />}</CapabilityField>
    <label className="cap-detail-toggle"><input type="checkbox" checked={draft.enabled} disabled={disabled} onChange={event => onChange({ ...draft, enabled: event.target.checked })} /><span>{t("detail.enabled")}</span></label>
    <p className="cap-detail-hint cap-detail-field-wide">{t("detail.mcp.checkHint")}</p>
  </div>;
}
