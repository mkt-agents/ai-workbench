import { useTranslation } from "react-i18next";
import type { ImConnector } from "../../lib/im/types";
import { useConfirm } from "../ConfirmModal";
import Select from "../Select";
import CapabilityField from "./CapabilityField";
import CapabilitySecretField from "./CapabilitySecretField";

interface Props {
  draft: ImConnector;
  existing: boolean;
  disabled: boolean;
  onChange: (connector: ImConnector) => void;
  pendingSecret?: boolean;
  pendingSecondarySecret?: boolean;
  onPendingChange: (pending: boolean) => void;
  onPendingSecondarySecretChange: (pending: boolean) => void;
}

export function setConnectorEnabled(connector: ImConnector, enabled: boolean): ImConnector {
  const wasEnabled = connector.enabled !== false && connector.config.enabled !== false;
  const { enabled: _legacy, ...config } = connector.config;
  return {
    ...connector,
    enabled,
    config: { ...config, ...(connector.kind === "b1-production" && (!enabled || !wasEnabled) ? { sendEnabled: false } : {}) },
  };
}

export default function CapabilityConnectorEditor({ draft, existing, disabled, onChange, pendingSecret, pendingSecondarySecret, onPendingChange, onPendingSecondarySecretChange }: Props) {
  const { t } = useTranslation("capabilities");
  const confirm = useConfirm();
  const patch = (config: Partial<ImConnector["config"]>) => onChange({ ...draft, config: { ...draft.config, ...config } });
  const b1Test = draft.kind === "b1-test";
  const b1Production = draft.kind === "b1-production";
  const enabled = draft.enabled !== false && draft.config.enabled !== false;
  const sendingEnabled = enabled && draft.config.sendEnabled === true;
  const credentialPending = pendingSecret || (b1Production && pendingSecondarySecret);
  const credentialConfigured = !!(draft.config.header || (b1Production && draft.config.reportHeader));
  const evidenceMode = draft.config.evidenceMode || "auto";
  const b1EvidenceConfigured = evidenceMode === "local"
    ? Boolean(b1Test ? draft.config.preflightUrl && draft.config.taskUrl : draft.config.productionEvidenceUrl && draft.config.verificationUrl)
    : Boolean(draft.config.evidenceUrl || (evidenceMode === "auto" && (b1Test ? draft.config.preflightUrl && draft.config.taskUrl : draft.config.productionEvidenceUrl && draft.config.verificationUrl)));
  const b1ServiceConfigured = b1EvidenceConfigured && Boolean(draft.config.operators?.some(operator => operator.trim())) && (!b1Test || Boolean(draft.config.resourceHost?.trim()));
  const toggleSend = async (sendEnabled: boolean) => {
    if (!sendEnabled || await confirm({ title: t("b1.sendConfirmTitle"), message: t("b1.sendConfirmMessage"), confirmText: t("b1.sendEnable"), icon: "warning" })) {
      patch({ sendEnabled });
    }
  };
  return <div className="cap-detail-form">
    <CapabilityField label={t("detail.connector.name")}>{id => <input id={id} className="input-field" value={draft.name} disabled={disabled} onChange={event => onChange({ ...draft, name: event.target.value })} />}</CapabilityField>
    <CapabilityField label={t("detail.connector.kind")}>{id => <Select id={id} aria-label={t("detail.connector.kind")} value={draft.kind} disabled={disabled || existing} onValueChange={value => onChange({ ...draft, kind: value as ImConnector["kind"], config: value === "skywalking" ? { env: "test" } : value === "notification" ? { service: "wecom" } : {} })}>{["skywalking", "wecom-business", "notification", "b1-test", "b1-production"].map(kind => <option key={kind} value={kind}>{t("detail.connector.kinds." + kind)}</option>)}</Select>}</CapabilityField>
    {b1Test || b1Production ? <div className="cap-b1-quick-use cap-detail-field-wide">
      <p>{t(b1Production ? "b1.quickPreview" : "b1.quickTest")}</p>
      <code className="cap-detail-code">{t(b1Production ? "b1.previewCommand" : "b1.testCommand")}</code>
    </div> : null}
    <div className="cap-detail-field-wide cap-package-stack">
      <label className="cap-detail-toggle"><input type="checkbox" checked={enabled} disabled={disabled} onChange={event => onChange(setConnectorEnabled(draft, event.target.checked))} />{t("detail.connector.enabled")}</label>
      <p className="cap-detail-hint">{t(b1Production ? "b1.disableConnectorHint" : "detail.connector.enabledHint")}</p>
    </div>
    {draft.kind === "skywalking" ? <>
      <CapabilityField label={t("detail.connector.environment")}>{id => <Select id={id} aria-label={t("detail.connector.environment")} value={draft.config.env || "legacy"} disabled={disabled} onValueChange={value => patch({ env: value === "test" || value === "prod" ? value : undefined })}><option value="test">{t("detail.connector.test")}</option><option value="prod">{t("detail.connector.production")}</option><option value="legacy">{t("detail.connector.legacy")}</option></Select>}</CapabilityField>
      <CapabilityField label={t("detail.connector.timezone")} hint={t("detail.connector.timezoneHint")}>{id => <input id={id} className="input-field" type="number" min={-720} max={840} value={draft.config.timezoneOffsetMinutes ?? ""} disabled={disabled} onChange={event => patch({ timezoneOffsetMinutes: event.target.value === "" ? undefined : Number(event.target.value) })} />}</CapabilityField>
      <CapabilityField wide label={t("detail.connector.address")}>{id => <input id={id} className="input-field cap-detail-code" placeholder="https://oap.example.com/graphql" value={draft.config.addr || ""} disabled={disabled} onChange={event => patch({ addr: event.target.value })} />}</CapabilityField>
      <CapabilitySecretField label={t("detail.connector.header")} value={draft.config.header} disabled={disabled} onChange={header => patch({ header })} onPendingChange={onPendingChange} />
    </> : b1Test || b1Production ? <>
      <CapabilityField wide label={t(b1Production ? "b1.reportUrl" : "b1.testUrl")} hint={t(b1Production ? "b1.reportUrlHint" : "b1.testUrlHint")}>{id => (
        <input id={id} className="input-field cap-detail-code" required placeholder={b1Production ? "https://report.example.com/nlp/B1/steel/callback" : "http://127.0.0.1:8080"} value={draft.config.addr || ""} disabled={disabled} onChange={event => patch({ addr: event.target.value })} />
      )}</CapabilityField>
      <details className="cap-detail-field-wide cap-package-card cap-b1-options cap-b1-services" open={false}>
        <summary>
          {t("b1.advancedServices")}
          <span className="cap-b1-option-status" data-attention={!b1ServiceConfigured || undefined}>{t(b1ServiceConfigured ? "b1.advancedServicesConfigured" : "b1.advancedServicesNotConfigured")}</span>
        </summary>
        <p className="cap-detail-hint">{t("b1.advancedServicesHint")}</p>
        <div className="cap-detail-form">
          <CapabilityField wide label={t("b1.evidenceMode")}>{id => (
            <Select id={id} value={draft.config.evidenceMode || "auto"} disabled={disabled} onValueChange={value => patch({ evidenceMode: value as "auto" | "local" | "external" })}>
              <option value="auto">{t("b1.autoEvidence")}</option><option value="external">{t("b1.externalEvidence")}</option><option value="local">{t("b1.localEvidence")}</option>
            </Select>
          )}</CapabilityField>
          {b1Test ? <CapabilityField wide label={t("b1.recognizePath")} hint={t("b1.recognizePathHint")}>{id => (
            <input id={id} className="input-field cap-detail-code" placeholder="/api/steel/ai/recognize" value={draft.config.recognizePath || ""} disabled={disabled} onChange={event => patch({ recognizePath: event.target.value })} />
          )}</CapabilityField> : null}
          {evidenceMode === "local" ? (b1Test ? ["preflightUrl", "taskUrl"] as const : ["productionEvidenceUrl", "verificationUrl"] as const).map(field => (
            <CapabilityField key={field} wide label={t(`b1.${field}`)}>{id => <input id={id} className="input-field cap-detail-code" placeholder="https://example.com/api" value={draft.config[field] || ""} disabled={disabled} onChange={event => patch({ [field]: event.target.value })} />}</CapabilityField>
          )) : <CapabilityField wide label={t("b1.evidenceUrl")} hint={t(b1Production ? "b1.prodEvidenceHint" : "b1.testEvidenceHint")}>{id => (
            <input id={id} className="input-field cap-detail-code" placeholder="https://evidence.example.com/b1" value={draft.config.evidenceUrl || ""} disabled={disabled} onChange={event => patch({ evidenceUrl: event.target.value })} />
          )}</CapabilityField>}
          {b1Test ? <CapabilityField wide label={t("b1.resourceHost")} hint={t("b1.resourceHostHint")}>{id => (
            <input id={id} className="input-field cap-detail-code" placeholder="materials.example.com" value={draft.config.resourceHost || ""} disabled={disabled} onChange={event => patch({ resourceHost: event.target.value })} />
          )}</CapabilityField> : null}
          <CapabilityField wide label={t("b1.operators")} hint={t("b1.operatorsHint")}>{id => (
            <textarea id={id} className="input-field cap-detail-code cap-b1-operators" rows={2} value={draft.config.operators?.join("\n") || ""} disabled={disabled} onChange={event => patch({ operators: event.target.value.split(/\r?\n/) })} />
          )}</CapabilityField>
        </div>
      </details>
      <details className="cap-detail-field-wide cap-package-card cap-b1-options">
        <summary>
          {t("b1.credentials")}
          {credentialPending || credentialConfigured ? <span className="cap-b1-option-status" data-attention={credentialPending || undefined}>{t(credentialPending ? "b1.credentialPending" : "b1.credentialConfigured")}</span> : null}
        </summary>
        <div className="cap-detail-form">
          <CapabilitySecretField label={t("b1.evidenceHeader")} value={draft.config.header} disabled={disabled} onChange={header => patch({ header })} onPendingChange={onPendingChange} />
          {b1Production ? <CapabilitySecretField label={t("b1.reportHeader")} hint={t("b1.reportHeaderHint")} value={draft.config.reportHeader} disabled={disabled} onChange={reportHeader => patch({ reportHeader })} onPendingChange={onPendingSecondarySecretChange} /> : null}
        </div>
      </details>
      {b1Test ? <details className="cap-detail-field-wide cap-package-card cap-b1-options">
        <summary>
          {t("b1.upload.title")}
          {pendingSecondarySecret || draft.config.uploadAddr ? <span className="cap-b1-option-status" data-attention={pendingSecondarySecret || undefined}>{t(pendingSecondarySecret ? "b1.credentialPending" : "b1.upload.addressEntered")}</span> : null}
        </summary>
        <div className="cap-detail-form">
          <CapabilityField wide label={t("b1.upload.address")} hint={t("b1.upload.addressHint")}>{id => <input id={id} className="input-field cap-detail-code" value={draft.config.uploadAddr || ""} disabled={disabled} onChange={event => patch({ uploadAddr: event.target.value })} />}</CapabilityField>
          <CapabilitySecretField label={t("b1.upload.header")} value={draft.config.uploadHeader} disabled={disabled} onChange={uploadHeader => patch({ uploadHeader })} onPendingChange={onPendingSecondarySecretChange} />
          <CapabilityField wide label={t("b1.upload.tenant")} hint={t("b1.upload.tenantHint")}>{id => <input id={id} className="input-field cap-detail-code" value={draft.config.uploadTenant || ""} disabled={disabled} maxLength={64} onChange={event => patch({ uploadTenant: event.target.value })} />}</CapabilityField>
        </div>
        <p className="cap-detail-hint">{t("b1.upload.hint")}</p>
      </details> : null}
      {b1Production ? <details className="cap-detail-field-wide cap-package-card cap-b1-options">
        <summary>
          {t("b1.productionSettings")}
          <span className="cap-b1-option-status" data-attention={sendingEnabled || undefined}>{t(sendingEnabled ? "b1.sendingEnabled" : "b1.sendingOff")}</span>
        </summary>
        <div className="cap-package-stack">
          <label className="cap-detail-toggle"><input type="checkbox" checked={sendingEnabled} disabled={disabled || !enabled} onChange={event => void toggleSend(event.target.checked)} />{t("b1.sendEnable")}</label>
          <p className="cap-production-note">{t("b1.productionHint")}</p>
        </div>
      </details> : null}
    </> : draft.kind === "wecom-business" ? <>
      <CapabilityField wide label={t("detail.connector.corpId")}>{id => <input id={id} className="input-field cap-detail-code" value={draft.config.corpId || ""} disabled={disabled} onChange={event => patch({ corpId: event.target.value })} />}</CapabilityField>
      <CapabilitySecretField label={t("detail.connector.corpSecret")} value={draft.config.corpSecret} disabled={disabled} onChange={corpSecret => patch({ corpSecret })} onPendingChange={onPendingChange} />
    </> : <>
      <CapabilityField wide label={t("detail.connector.service")}>{id => <Select id={id} aria-label={t("detail.connector.service")} value={draft.config.service || "wecom"} disabled={disabled} onValueChange={value => patch({ service: value as "wecom" | "feishu" | "dingtalk" })}>{["wecom", "feishu", "dingtalk"].map(service => <option key={service} value={service}>{t(`detail.connector.services.${service}`)}</option>)}</Select>}</CapabilityField>
      <CapabilitySecretField label={t("detail.connector.webhook")} value={draft.config.url} disabled={disabled} onChange={url => patch({ url })} onPendingChange={onPendingChange} />
    </>}
    {draft.kind === "skywalking" && draft.config.env === "prod" ? <p className="cap-production-note cap-detail-field-wide">{t("detail.connector.productionHint")}</p> : null}
  </div>;
}
