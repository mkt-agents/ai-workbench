import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { RefreshCw } from "lucide-react";
import { imApi } from "../../lib/im/api";
import type { CodexProbeResult, ImAnswerConfig } from "../../lib/im/types";
import Select from "../Select";
import ImField from "./ImField";

type Probe = { state: "loading" } | { state: "failed"; detail: string } | { state: "loaded"; result: CodexProbeResult };

function probeErrorHint(detail: string) {
  if (detail.includes("CODEX_AUTH")) return "codex.loginHint";
  if (detail.includes("CODEX_ISOLATION")) return "codex.isolationHint";
  if (detail.includes("CODEX_MODEL")) return "codex.catalogHint";
  if (detail.includes("CODEX_TIMEOUT")) return "codex.timeoutHint";
  if (detail.includes("CODEX_PROTOCOL")) return "codex.protocolIncompatible";
  return "codex.installHint";
}

export default function ImCodexSettings({ config, disabled, onChange }: {
  config: ImAnswerConfig;
  disabled: boolean;
  onChange: (patch: Partial<ImAnswerConfig>) => void;
}) {
  const { t } = useTranslation("imBot");
  const [probe, setProbe] = useState<Probe>({ state: "loading" });
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let active = true;
    const timer = window.setTimeout(() => {
      void imApi.codexProbe().then(result => {
        if (active) setProbe({ state: "loaded", result });
      }, error => {
        if (active) setProbe({ state: "failed", detail: String(error) });
      });
    }, 0);
    return () => { active = false; window.clearTimeout(timer); };
  }, [attempt]);
  const retry = () => { setProbe({ state: "loading" }); setAttempt(value => value + 1); };
  const result = probe.state === "loaded" ? probe.result : undefined;
  const models = result?.models ?? [];
  const model = config.codexModel || "";
  const effort = config.codexEffort || "";
  const selected = models.find(item => item.id === model);
  const efforts = selected?.efforts ?? [];
  const resolved = model ? selected : models.find(item => item.id === result?.defaultModel);
  const staleModel = !!model && !selected;
  const staleEffort = !!effort && !efforts.includes(effort);
  return <>
    <div className="ip-codex-probe" aria-live="polite" aria-busy={probe.state === "loading"}>
      <div className="im-engine-model-actions">
        <strong>{result ? `Codex CLI ${result.version}` : t(probe.state === "loading" ? "codex.checking" : "codex.checkFailed")}</strong>
        <button className="btn btn-secondary btn-small" type="button" disabled={disabled || probe.state === "loading"} onClick={retry}>
          <RefreshCw size={13} className={probe.state === "loading" ? "spin" : ""} />{t("codex.recheck")}
        </button>
      </div>
      {probe.state === "failed" && <><p className="im-engine-error">{probe.detail}</p><p className="im-engine-note">{t(probeErrorHint(probe.detail))}</p></>}
      {result && <>
        <p className={result.authenticated ? "im-engine-note" : "im-engine-warning"}>{t(result.authenticated ? "codex.signedIn" : "codex.loginHint")}</p>
        <p className={result.isolatedTools ? "im-engine-note" : "im-engine-warning"}>{t(result.isolatedTools ? "codex.isolated" : "codex.isolationHint")}</p>
        <p className={result.protocolCompatible && result.dynamicTools ? "im-engine-note" : "im-engine-warning"}>
          {t(result.protocolCompatible && result.dynamicTools ? "codex.protocolCompatible" : "codex.protocolIncompatible")}
        </p>
        <p className="im-engine-note">{t(result.nativeApprovals ? "codex.nativeApprovals" : "codex.nativeApprovalsUnavailable")}</p>
        <p className="im-engine-note">{t(result.userInputRequests ? "codex.userInput" : "codex.userInputUnavailable")}</p>
        {result.authenticated && !models.length && <p className="im-engine-warning">{t("codex.emptyModels")}</p>}
      </>}
    </div>
    <div className="im-form-grid">
      <ImField label={t("profiles.model")}>
        <Select aria-label={t("profiles.model")} value={model} disabled={disabled || !model && !models.length} onValueChange={codexModel => onChange({ codexModel })}>
          <option value="">{t("codex.defaultModel")}</option>
          {staleModel && <option value={model} disabled>{model}</option>}
          {models.map(item => <option key={item.id} value={item.id}>{item.name || item.id}</option>)}
        </Select>
        {staleModel && <span className="im-engine-warning">{t(models.length ? "codex.missingModel" : "codex.unverified", { value: model })}</span>}
        {result?.authenticated && !staleModel && <span className={resolved?.imageInput === false ? "im-engine-warning" : "im-engine-note"}>
          {t(resolved?.imageInput === true ? "codex.visionSupported" : resolved?.imageInput === false ? "codex.visionUnsupported" : "codex.visionUnknown")}
        </span>}
      </ImField>
      <ImField label={t("profiles.thinking")}>
        <Select aria-label={t("profiles.thinking")} value={effort} disabled={disabled || !effort && !efforts.length} onValueChange={codexEffort => onChange({ codexEffort })}>
          <option value="">{t("profiles.modelDefault")}</option>
          {staleEffort && <option value={effort} disabled>{effort}</option>}
          {efforts.map(value => <option key={value} value={value}>{value}</option>)}
        </Select>
        {staleEffort ? <span className="im-engine-warning">{t(selected ? "engine.effortSavedUnsupported" : "codex.unverified", { value: effort })}</span>
          : <span className="im-engine-note">{t(model ? "codex.effortHint" : "codex.chooseModel")}</span>}
      </ImField>
    </div>
  </>;
}
