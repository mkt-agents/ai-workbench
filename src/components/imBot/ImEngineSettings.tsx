import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { CheckCircle2, Cpu, Info, RefreshCw, ShieldCheck, TriangleAlert } from "lucide-react";
import { useGlobalStore } from "../../core/store";
import type { ImAnswerConfig } from "../../lib/im/types";
import { imApi } from "../../lib/im/api";
import { dshEffortOptions, dshEffortValid, dshModelAvailable, dshModelName } from "../../lib/im/engineModels";
import { resolveSceneModel } from "../../lib/aiSceneModels";
import { thinkingSupported } from "../../lib/modelThinking";
import { useConfirm } from "../ConfirmModal";
import GroupedSelect from "../GroupedSelect";
import Select from "../Select";
import ImField from "./ImField";
import { useDshModelOptions } from "./useDshModelOptions";

export default function ImEngineSettings({ profileId, config, disabled, onChange, onBusyChange }: { profileId: string; config: ImAnswerConfig; disabled: boolean; onChange: (patch: Partial<ImAnswerConfig>) => void; onBusyChange?: (busy: boolean) => void }) {
  const { t } = useTranslation("imBot");
  const confirm = useConfirm();
  const aiModels = useGlobalStore(state => state.aiModels);
  const bindings = useGlobalStore(state => state.settings.aiSceneModels);
  const dsh = config.engine === "dsh";
  const options = useDshModelOptions(dsh, profileId, config.repoPath || "", config.dshModel || "");
  const [syncBusy, setSyncBusy] = useState(false);
  const [syncNotice, setSyncNotice] = useState("");
  const [syncError, setSyncError] = useState("");
  useEffect(()=>{onBusyChange?.(syncBusy);return()=>onBusyChange?.(false);},[syncBusy,onBusyChange]);
  const selected = resolveSceneModel("aiHub", aiModels, bindings, config.tianjiModel);
  const thinking = thinkingSupported(selected?.provider, selected?.model);
  const effortOptions = dshEffortOptions(options.model, options.capabilities);
  const effortValid = dshEffortValid(options.model, config.dshEffort || "", options.capabilities);
  const missingModel = !!options.catalog && !dshModelAvailable(options.catalog, config.dshModel || "");
  const missingTianji = !!config.tianjiModel && !aiModels.some(model => model.id === config.tianjiModel);
  const sync = async () => {
    if (!await confirm({ title: t("engine.syncTitle"), message: t("engine.syncConfirm"), icon: "warning" })) return;
    setSyncBusy(true); setSyncError(""); setSyncNotice("");
    try { const result = await imApi.dshSync(); setSyncNotice(result.warning || t("profiles.synced")); options.reload(true); }
    catch (error) { setSyncError(String(error)); } finally { setSyncBusy(false); }
  };
  const stage = options.catalogBusy ? "loading" : options.catalogError ? "failed" : missingModel ? "missing" : options.catalog ? "listed" : "pending";
  return <div className="im-engine-settings">
    <div className="im-form-grid">
      <ImField label={t("profiles.engine")}><Select aria-label={t("profiles.engine")} value={config.engine || "tianji"} disabled={disabled || syncBusy} onValueChange={engine => onChange({ engine })}><option value="tianji">{t("tianji")}</option><option value="dsh">DeepSeek Harness (DSH)</option></Select></ImField>
      <ImField label={t("profiles.permission")}><Select aria-label={t("profiles.permission")} value={config.permission || "read"} disabled={disabled} onValueChange={permission => onChange({ permission })}>{["read", "workspace", "review", "full"].map(value => <option key={value} value={value}>{t(`permissions.${value}`)}</option>)}</Select></ImField>
    </div>
    <div className="im-engine-intro"><Cpu size={17} /><div><strong>{dsh ? "DeepSeek Harness" : t("tianji")}</strong><p>{t(dsh ? "engine.dshSource" : "engine.tianjiSource")}</p></div></div>
    <div className={`im-engine-permission${dsh && config.permission === "review" ? " is-warning" : ""}`}><ShieldCheck size={17} /><div><strong>{t("engine.permissionTitle")}</strong><p>{t(`engine.permission.${dsh ? "dsh" : "tianji"}.${config.permission || "read"}`)}</p></div></div>
    <div className="im-form-grid">
      <ImField wide label={t("profiles.model")}>
        {dsh ? <GroupedSelect ariaLabel={t("profiles.model")} value={config.dshModel || ""} disabled={disabled || syncBusy} groups={(options.catalog?.groups || []).map(group => ({ key: group.group, label: group.name, options: group.options.map(option => ({ value: option.value, label: option.name || dshModelName(option.value, options.catalog), hint: option.description })) }))} fallbackLabel={t("engine.dshAutomatic")} staleLabel={config.dshModel ? dshModelName(config.dshModel, options.catalog) : undefined} searchPlaceholder={t("search")} emptyLabel={t(options.catalogBusy ? "engine.loading" : "profiles.loadModelsHint")} onChange={dshModel => onChange({ dshModel })} />
          : <Select aria-label={t("profiles.model")} value={config.tianjiModel || ""} disabled={disabled} onValueChange={tianjiModel => onChange({ tianjiModel })}><option value="">{t("profiles.sceneDefault")}{selected && !config.tianjiModel ? ` · ${selected.name || selected.model}` : ""}</option>{missingTianji ? <option value={config.tianjiModel}>{t("engine.tianjiMissing")}</option> : null}{aiModels.map(model => <option key={model.id} value={model.id}>{model.name || model.model} · {model.model}</option>)}</Select>}
        {dsh ? <><div className="im-engine-model-actions"><span className={`im-engine-status is-${stage}`}>{options.catalogBusy ? <RefreshCw size={12} className="spin" /> : stage === "listed" ? <CheckCircle2 size={12} /> : <Info size={12} />}{t(`engine.catalog.${stage}`)}{options.catalog ? <span> · {t("engine.modelCount", { count: options.catalog.groups.reduce((count, group) => count + group.options.length, 0) })}</span> : null}</span><div><button type="button" className="btn btn-secondary btn-small" disabled={disabled || options.catalogBusy || syncBusy || !options.rootReady} onClick={() => options.reload(true)}><RefreshCw size={12} />{t("engine.refreshModels")}</button><button type="button" className="btn btn-ghost btn-small" disabled={disabled || syncBusy || options.catalogBusy} onClick={() => void sync()}>{syncBusy ? t("engine.syncing") : t("profiles.syncDsh")}</button></div></div>{!options.rootReady ? <p className="im-engine-note">{t("engine.workspaceRequired")}</p> : null}{missingModel ? <p className="im-engine-warning"><TriangleAlert size={13} />{t("engine.missingModel")}</p> : null}{options.catalogError || syncError ? <p className="im-engine-error" role="alert">{options.catalogError || syncError}</p> : null}{syncNotice ? <p className="im-engine-note" role="status">{syncNotice}</p> : null}</> : <p className="im-engine-note">{missingTianji ? t("engine.tianjiMissingHint") : selected ? t("engine.tianjiSelected", { name: selected.name || selected.model }) : t("engine.noTianjiModels")}</p>}
      </ImField>
      <ImField label={t("profiles.thinking")}>
        {dsh ? <Select aria-label={t("profiles.thinking")} disabled={disabled || !effortOptions.length || options.capabilityBusy} value={effortValid && !options.capabilityBusy ? config.dshEffort || "" : ""} onValueChange={dshEffort => onChange({ dshEffort })}><option value="">{t("profiles.modelDefault")}</option>{effortOptions.map(option => <option key={option.value} value={option.value}>{option.name || option.value}</option>)}</Select>
          : <Select aria-label={t("profiles.thinking")} value={thinking ? config.tianjiThinking || "" : ""} disabled={disabled || !thinking} onValueChange={tianjiThinking => onChange({ tianjiThinking })}><option value="">{t("profiles.modelDefault")}</option>{["low", "medium", "high"].map(value => <option key={value} value={value}>{t(`thinking.${value}`)}</option>)}</Select>}
        <p className="im-engine-note">{t(dsh ? options.capabilityBusy ? "engine.effortLoading" : options.capabilityError ? "engine.effortUnverified" : options.capabilities?.status === "supported" ? "engine.effortSupported" : options.capabilities?.status === "unsupported" ? "engine.effortUnsupported" : "engine.effortUnverified" : thinking ? "engine.tianjiThinkingSupported" : "engine.tianjiThinkingUnsupported")}</p>
        {dsh && config.dshEffort && (!effortValid || !options.capabilities || options.capabilities.model !== options.model || options.capabilities.status === "unknown") ? <p className="im-engine-warning"><TriangleAlert size={13} />{t(effortValid ? "engine.effortSavedUnverified" : "engine.effortSavedUnsupported", { value: config.dshEffort })}<button type="button" className="im-text-button" disabled={disabled} onClick={() => onChange({ dshEffort: "" })}>{t("engine.useDefault")}</button></p> : null}
        {options.capabilityError && dsh ? <p className="im-engine-error" role="alert">{options.capabilityError}</p> : null}
      </ImField>
      <ImField label={t("profiles.maxJobs")} hint={t("profiles.maxJobsHint")}><input type="number" min={1} max={32} className="input-field" value={config.maxJobs ?? 2} disabled={disabled} onChange={event => onChange({ maxJobs: Math.min(32, Math.max(1, Number(event.target.value) || 1)) })} /></ImField>
      <ImField wide label={t("profiles.answerMode")}><Select aria-label={t("profiles.answerMode")} disabled={disabled} value={config.answerMode || "auto"} onValueChange={answerMode => onChange({ answerMode })}>{["auto", "doc", "doc_code", "code", "linked"].map(value => <option key={value} value={value}>{t(`answerModes.${value}`)}</option>)}</Select></ImField>
    </div>
    <p className="im-engine-footnote">{t("engine.verificationBoundary")}</p>
  </div>;
}
