import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { CheckCircle2, Info, RefreshCw, ShieldCheck, TriangleAlert } from "lucide-react";
import { useGlobalStore } from "../../core/store";
import type { ImAnswerConfig } from "../../lib/im/types";
import { dshEffortOptions, dshEffortValid, dshModelAvailable, dshModelName } from "../../lib/im/engineModels";
import { resolveSceneModel } from "../../lib/aiSceneModels";
import { thinkingSupported } from "../../lib/modelThinking";
import { IM_ENGINES, effectivePermission, engineLabel, validJobs } from "../../lib/im/profileEditor";
import GroupedSelect from "../GroupedSelect";
import Select from "../Select";
import ImField from "./ImField";
import ImCodexSettings from "./ImCodexSettings";
import { useDshModelOptions } from "./useDshModelOptions";

export default function ImEngineSettings({ profileId, config, jobs, onJobsChange, disabled, onChange, refreshVersion = 0 }: { profileId: string; config: ImAnswerConfig; jobs: string; onJobsChange: (value: string) => void; disabled: boolean; onChange: (patch: Partial<ImAnswerConfig>) => void; refreshVersion?: number }) {
  const { t } = useTranslation("imBot");
  const aiModels = useGlobalStore(state => state.aiModels);
  const bindings = useGlobalStore(state => state.settings.aiSceneModels);
  const [jobsTouched, setJobsTouched] = useState(false);
  const dsh = config.engine === "dsh";
  const codex = config.engine === "codex";
  const permission = effectivePermission(config);
  const options = useDshModelOptions(dsh, profileId, config.repoPath || "", config.dshModel || "");
  const reload = options.reload;
  useEffect(() => { if (refreshVersion) reload(true); }, [refreshVersion, reload]);
  const selected = resolveSceneModel("aiHub", aiModels, bindings, config.tianjiModel);
  const thinking = thinkingSupported(selected?.provider, selected?.model);
  const effortOptions = dshEffortOptions(options.model, options.capabilities);
  const effortValid = dshEffortValid(options.model, config.dshEffort || "", options.capabilities);
  const missingModel = !!options.catalog && !dshModelAvailable(options.catalog, config.dshModel || "");
  const missingTianji = !!config.tianjiModel && !aiModels.some(model => model.id === config.tianjiModel);
  const stage = options.catalogBusy ? "loading" : options.catalogError ? "failed" : missingModel ? "missing" : options.catalog ? "listed" : "pending";
  return <div className="im-engine-settings">
    <div className="im-field"><span className="im-field-label">{t("profiles.engine")}</span>
      <div className="ip-engine-choices" role="group" aria-label={t("profiles.engine")}>
        {IM_ENGINES.map(engine => <button key={engine} type="button" disabled={disabled} aria-pressed={(config.engine || "tianji") === engine} onClick={() => onChange({ engine })}>
          <strong>{engine === "dsh" ? "DeepSeek Harness" : engineLabel(engine, t("tianji"))}</strong><span>{t(`workbench.engineShort.${engine}`)}</span>
        </button>)}
      </div>
      <p className="im-engine-note">{t(codex ? "codex.source" : dsh ? "engine.dshSource" : "engine.tianjiSource")}</p>
    </div>
    {codex ? <ImCodexSettings config={config} disabled={disabled} onChange={onChange} /> : <div className="im-form-grid">
      <ImField label={t("profiles.model")}>
        {dsh ? <GroupedSelect ariaLabel={t("profiles.model")} value={config.dshModel || ""} disabled={disabled} groups={(options.catalog?.groups || []).map(group => ({ key: group.group, label: group.name, options: group.options.map(option => ({ value: option.value, label: option.name || dshModelName(option.value, options.catalog), hint: option.description })) }))} fallbackLabel={t("engine.dshAutomatic")} staleLabel={config.dshModel ? dshModelName(config.dshModel, options.catalog) : undefined} searchPlaceholder={t("search")} emptyLabel={t(options.catalogBusy ? "engine.loading" : "profiles.loadModelsHint")} onChange={dshModel => onChange({ dshModel })} />
          : <Select aria-label={t("profiles.model")} value={config.tianjiModel || ""} disabled={disabled} onValueChange={tianjiModel => onChange({ tianjiModel })}><option value="">{t("profiles.sceneDefault")}{selected && !config.tianjiModel ? ` · ${selected.name || selected.model}` : ""}</option>{missingTianji ? <option value={config.tianjiModel}>{t("engine.tianjiMissing")}</option> : null}{aiModels.map(model => <option key={model.id} value={model.id}>{model.name || model.model} · {model.model}</option>)}</Select>}
        {dsh ? <><div className="im-engine-model-actions"><span className={`im-engine-status is-${stage}`}>{options.catalogBusy ? <RefreshCw size={12} className="spin" /> : stage === "listed" ? <CheckCircle2 size={12} /> : <Info size={12} />}{t(`engine.catalog.${stage}`)}{options.catalog ? ` · ${t("engine.modelCount", { count: options.catalog.groups.reduce((count, group) => count + group.options.length, 0) })}` : ""}</span><button type="button" className="im-text-button" disabled={disabled || options.catalogBusy || !options.rootReady} onClick={() => options.reload(true)}>{t("engine.refreshModels")}</button></div>{!options.rootReady ? <p className="im-engine-note">{t("workbench.workspaceFirst")}</p> : null}{missingModel ? <p className="im-engine-warning"><TriangleAlert size={13} />{t("engine.missingModel")}</p> : null}{options.catalogError ? <p className="im-engine-error" role="alert">{options.catalogError}</p> : null}</> : <p className="im-engine-note">{missingTianji ? t("engine.tianjiMissingHint") : selected ? t("engine.tianjiSelected", { name: selected.name || selected.model }) : t("engine.noTianjiModels")}</p>}
      </ImField>
      <ImField label={t("profiles.thinking")}>
        {dsh ? <Select aria-label={t("profiles.thinking")} disabled={disabled || !effortOptions.length || options.capabilityBusy} value={effortValid && !options.capabilityBusy ? config.dshEffort || "" : ""} onValueChange={dshEffort => onChange({ dshEffort })}><option value="">{t("profiles.modelDefault")}</option>{effortOptions.map(option => <option key={option.value} value={option.value}>{option.name || option.value}</option>)}</Select>
          : <Select aria-label={t("profiles.thinking")} value={thinking ? config.tianjiThinking || "" : ""} disabled={disabled || !thinking} onValueChange={tianjiThinking => onChange({ tianjiThinking })}><option value="">{t("profiles.modelDefault")}</option>{["low", "medium", "high"].map(value => <option key={value} value={value}>{t(`thinking.${value}`)}</option>)}</Select>}
        <p className="im-engine-note">{t(dsh ? options.capabilityBusy ? "engine.effortLoading" : options.capabilityError ? "engine.effortUnverified" : options.capabilities?.status === "supported" ? "engine.effortSupported" : options.capabilities?.status === "unsupported" ? "engine.effortUnsupported" : "engine.effortUnverified" : thinking ? "engine.tianjiThinkingSupported" : "engine.tianjiThinkingUnsupported")}</p>
        {dsh && config.dshEffort && (!effortValid || !options.capabilities || options.capabilities.model !== options.model || options.capabilities.status === "unknown") ? <p className="im-engine-warning"><TriangleAlert size={13} />{t(effortValid ? "engine.effortSavedUnverified" : "engine.effortSavedUnsupported", { value: config.dshEffort })}<button type="button" className="im-text-button" disabled={disabled} onClick={() => onChange({ dshEffort: "" })}>{t("engine.useDefault")}</button></p> : null}
        {options.capabilityError && dsh ? <p className="im-engine-error" role="alert">{options.capabilityError}</p> : null}
      </ImField>
    </div>}
    <div className="ip-permission">
      <ImField label={t("profiles.permission")}>
        <Select aria-label={t("profiles.permission")} value={permission} disabled={disabled} onValueChange={permission => onChange({ permission })}>
          {["read", "workspace", "review", "full"].map(value => <option key={value} value={value}>{t(`permissions.${value}`)}</option>)}
        </Select>
        <span className={permission === "full" || dsh && permission === "review" ? "ip-permission-note is-warning" : "ip-permission-note"}>
          <ShieldCheck size={14} />{t(codex ? `engine.permission.codex.${permission}` : `engine.permission.${dsh ? "dsh" : "tianji"}.${permission}`)}
        </span>
      </ImField>
      <ImField label={t("profiles.maxJobs")} hint={t("profiles.maxJobsHint")}><input name="maxJobs" aria-label={t("profiles.maxJobs")} aria-invalid={jobsTouched && !validJobs(jobs)} type="number" min={1} max={32} step={1} className="input-field" value={jobs} disabled={disabled} onBlur={() => setJobsTouched(true)} onChange={event => onJobsChange(event.target.value)} />{jobsTouched && !validJobs(jobs) ? <span className="im-danger">{t("workbench.jobsInvalid")}</span> : null}</ImField>
    </div>
  </div>;
}
