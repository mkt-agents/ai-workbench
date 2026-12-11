import { useTranslation } from "react-i18next";
import type { ImConnector } from "../../lib/im/types";
import Select from "../Select";
import CapabilityField from "./CapabilityField";
import CapabilitySecretField from "./CapabilitySecretField";

export default function CapabilityConnectorEditor({ draft, existing, disabled, onChange, onPendingChange }: { draft: ImConnector; existing: boolean; disabled: boolean; onChange: (connector: ImConnector) => void; onPendingChange: (pending: boolean) => void }) {
  const { t } = useTranslation("capabilities");
  const patch = (config: Partial<ImConnector["config"]>) => onChange({ ...draft, config: { ...draft.config, ...config } });
  return <div className="cap-detail-form">
    <CapabilityField label={t("detail.connector.name")}>{id => <input id={id} className="input-field" value={draft.name} disabled={disabled} onChange={event => onChange({ ...draft, name: event.target.value })} />}</CapabilityField>
    <CapabilityField label={t("detail.connector.kind")}>{id => <Select id={id} aria-label={t("detail.connector.kind")} value={draft.kind} disabled={disabled || existing} onValueChange={value => onChange({ ...draft, kind: value as ImConnector["kind"], config: value === "skywalking" ? { env: "test" } : value === "notification" ? { service: "wecom" } : {} })}>{["skywalking", "wecom-business", "notification"].map(kind => <option key={kind} value={kind}>{t(`detail.connector.kinds.${kind}`)}</option>)}</Select>}</CapabilityField>
    {draft.kind === "skywalking" ? <>
      <CapabilityField label={t("detail.connector.environment")}>{id => <Select id={id} aria-label={t("detail.connector.environment")} value={draft.config.env || "test"} disabled={disabled} onValueChange={value => patch({ env: value as "test" | "prod" })}><option value="test">{t("detail.connector.test")}</option><option value="prod">{t("detail.connector.production")}</option></Select>}</CapabilityField>
      <CapabilityField label={t("detail.connector.timezone")} hint={t("detail.connector.timezoneHint")}>{id => <input id={id} className="input-field" type="number" min={-720} max={840} value={draft.config.timezoneOffsetMinutes ?? ""} disabled={disabled} onChange={event => patch({ timezoneOffsetMinutes: event.target.value === "" ? undefined : Number(event.target.value) })} />}</CapabilityField>
      <CapabilityField wide label={t("detail.connector.address")}>{id => <input id={id} className="input-field cap-detail-code" placeholder="https://oap.example.com/graphql" value={draft.config.addr || ""} disabled={disabled} onChange={event => patch({ addr: event.target.value })} />}</CapabilityField>
      <CapabilitySecretField label={t("detail.connector.header")} value={draft.config.header} disabled={disabled} onChange={header => patch({ header })} onPendingChange={onPendingChange} />
    </> : draft.kind === "wecom-business" ? <>
      <CapabilityField wide label={t("detail.connector.corpId")}>{id => <input id={id} className="input-field cap-detail-code" value={draft.config.corpId || ""} disabled={disabled} onChange={event => patch({ corpId: event.target.value })} />}</CapabilityField>
      <CapabilitySecretField label={t("detail.connector.corpSecret")} value={draft.config.corpSecret} disabled={disabled} onChange={corpSecret => patch({ corpSecret })} onPendingChange={onPendingChange} />
    </> : <>
      <CapabilityField wide label={t("detail.connector.service")}>{id => <Select id={id} aria-label={t("detail.connector.service")} value={draft.config.service || "wecom"} disabled={disabled} onValueChange={value => patch({ service: value as "wecom" | "feishu" | "dingtalk" })}>{["wecom", "feishu", "dingtalk"].map(service => <option key={service} value={service}>{t(`detail.connector.services.${service}`)}</option>)}</Select>}</CapabilityField>
      <CapabilitySecretField label={t("detail.connector.webhook")} value={draft.config.url} disabled={disabled} onChange={url => patch({ url })} onPendingChange={onPendingChange} />
    </>}
    <p className="cap-detail-hint cap-detail-field-wide">{t("detail.connector.checkHint")}</p>
    {draft.kind === "skywalking" && draft.config.env === "prod" ? <p className="cap-detail-alert cap-detail-field-wide">{t("detail.connector.productionHint")}</p> : null}
  </div>;
}
