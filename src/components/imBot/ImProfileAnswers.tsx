import { useTranslation } from "react-i18next";
import { FolderOpen } from "lucide-react";
import type { ImAnswerConfig } from "../../lib/im/types";
import Select from "../Select";
import ImField from "./ImField";

export default function ImProfileAnswers({ config, disabled, patch, chooseDirectory }: { config: ImAnswerConfig; disabled: boolean; patch: (config: Partial<ImAnswerConfig>) => void; chooseDirectory: () => void }) {
  const { t } = useTranslation("imBot");
  return <div className="ip-section-stack">
    <div className="im-form-grid"><ImField label={t("profiles.answerMode")}><Select aria-label={t("profiles.answerMode")} disabled={disabled} value={config.answerMode || "auto"} onValueChange={answerMode => patch({ answerMode })}>{["auto", "doc", "doc_code", "code", "linked"].map(value => <option key={value} value={value}>{t(`answerModes.${value}`)}</option>)}</Select></ImField><ImField label={t("profiles.docDir")} hint={t("profiles.docDirHint")}><div className="im-input-action"><input aria-label={t("profiles.docDir")} className="input-field im-mono" disabled={disabled} value={config.docDir || ""} placeholder="doc" onChange={event => patch({ docDir: event.target.value })} /><button type="button" className="btn btn-secondary" disabled={disabled} aria-label={t("browse")} onClick={chooseDirectory}><FolderOpen size={14} /></button></div></ImField></div>
    <ImField label={t("profiles.selfIntro")}><textarea aria-label={t("profiles.selfIntro")} className="input-field" rows={3} value={config.selfIntro || ""} disabled={disabled} onChange={event => patch({ selfIntro: event.target.value })} /></ImField>
    {(["enhanceDm", "enhanceGroup"] as const).map(key => {
      const enabledKey = key === "enhanceDm" ? "enhanceDmEnabled" : "enhanceGroupEnabled";
      const enabled = Boolean(config[enabledKey]);
      return <section className={`ip-prompt-section${enabled ? "" : " is-disabled"}`} key={key}><div className="ip-prompt-heading"><div><h3>{t(`profiles.${key}`)}</h3><p>{t(key === "enhanceGroup" ? "workbench.groupHint" : "workbench.dmHint")}</p></div><span>{t(enabled ? "enabled" : "disabled")}</span><label className="toggle"><input type="checkbox" aria-label={t(`profiles.${key}`)} checked={enabled} disabled={disabled} onChange={event => patch({ [enabledKey]: event.target.checked })} /><span className="toggle-slider" /></label></div><textarea aria-label={t(`profiles.${key}`)} className="input-field im-prompt" rows={6} value={config[key] || ""} disabled={disabled || !enabled} onChange={event => patch({ [key]: Array.from(event.target.value).slice(0, 2000).join("") })} placeholder={t("profiles.promptPlaceholder")} /><div className="ip-prompt-count">{!enabled ? <span>{t("workbench.promptRetained")}</span> : <span />}<span>{t("profiles.promptCount", { count: Array.from(config[key] || "").length, max: 2000 })}</span></div></section>;
    })}
  </div>;
}
