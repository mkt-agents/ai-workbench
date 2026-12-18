import Select from "../Select";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { Bell, Blocks, CheckCircle2, Clock3, Cpu, FileText, FolderOpen, GitBranch, Loader2, Plus, RefreshCw, RotateCcw, Save, ShieldCheck, Trash2, TriangleAlert } from "lucide-react";
import { useGlobalStore } from "../../core/store";
import { isPathUnder, normalizePath, projectNameFromPath } from "../../core/pathUtils";
import { invocations } from "../../core/store/invocations";
import type { DshModelCatalog, GitScannedRepo } from "../../core/types";
import { useInvokeErrorTranslator } from "../../hooks/useInvokeError";
import { resolveSceneModel } from "../../lib/aiSceneModels";
import { dshModelAvailable, dshModelName, selectedDshModel } from "../../lib/im/engineModels";
import {
  REVERSE_DOC_SCAN_DEPTH, REVERSE_DOC_SCENES, formatReverseDocDate, formatReverseDocDshModel, reverseDoc, reverseDocEngineWorkspace, reverseDocPathKey, reverseDocSceneKey, scanReverseDocParent, WEBHOOK_SERVICES,
  type ReverseDocConfig, type ReverseDocProject, type ReverseDocPromptDefaults, type ReverseDocScene, type ReverseDocSource, type WebhookService,
} from "../../lib/reverseDoc";
import { DOCGEN_PROMPT_CHAR_CAP, normalizeDocgenPrompt, protectSecret } from "../../lib/wecomChannel";
import ModalTitleRow from "../ModalTitleRow";
import GroupedSelect, { type GroupedSelectGroup } from "../GroupedSelect";
import ReverseDocRepoPicker from "./ReverseDocRepoPicker";
import ReverseDocWebhookField from "./ReverseDocWebhookField";
import CapabilityResourcePicker from "../capabilities/CapabilityResourcePicker";
import "../../styles/reverse-doc-settings.css";
import { useConfirm } from "../ConfirmModal";

type WebhookEdits = Partial<Record<WebhookService, string>>;
const SHARED_PROMPTS = ["systemPrompt", "qualityPrompt", "noticePrompt"] as const;
const PROMPT_TABS = [...REVERSE_DOC_SCENES, ...SHARED_PROMPTS] as const;
type PromptTab = (typeof PROMPT_TABS)[number];
const PROMPT_GROUPS = ["scene", ...SHARED_PROMPTS] as const;
type PromptEdits = Partial<Record<PromptTab, string>>;

function isSharedPrompt(key: PromptTab): key is (typeof SHARED_PROMPTS)[number] {
  return (SHARED_PROMPTS as readonly PromptTab[]).includes(key);
}

function promptDefault(key: PromptTab, defaults?: ReverseDocPromptDefaults): string | undefined {
  return isSharedPrompt(key) ? defaults?.[key] : defaults?.scenePrompts?.[key];
}

function savedPrompt(key: PromptTab, config: ReverseDocConfig): string | undefined {
  return isSharedPrompt(key) ? config[key] : config.scenePrompts?.[key];
}

// Exact snapshot of the previous built-in DEFAULT_SYSTEM_PROMPT. Even a one-character edit is custom.
const previousSystemPrompt = [
  "你负责维护一个业务项目的工程文档。工作区是单一项目下的多个微服务仓库，文档按业务域组织，不要按仓库名建一级目录。",
  "用你自己的工具探索源码与 git 历史（可读整个工作区），在 `{doc_dir}/` 中新增或局部更新 Markdown。保持现有组织和书写风格。说明职责、入口、已验证的调用链、配置、数据流、边界和错误处理。未经源码确认的跨服务调用应注明待核实。",
  "文档的重要事实附 `源码路径@完整SHA:L起始-L结束`（单行可用 `源码路径@完整SHA:L行号`）。使用可读的业务语言描述实际落盘的变化。",
].join("\n");

// Compare exactly what will be saved, before secret encryption adds random ciphertext.
function settingsPayload(config: ReverseDocConfig, defaults: ReverseDocPromptDefaults | undefined,
  scheduleTime: string, promptEdits: PromptEdits = {}, webhookEdits: WebhookEdits = {}): ReverseDocConfig {
  const prompt = (key: PromptTab) => {
    const value = normalizeDocgenPrompt(promptEdits[key] ?? savedPrompt(key, config));
    return value === normalizeDocgenPrompt(promptDefault(key, defaults)) ? "" : value;
  };
  const scenePrompts: NonNullable<ReverseDocConfig["scenePrompts"]> = {};
  for (const key of REVERSE_DOC_SCENES) {
    const value = prompt(key);
    if (value) scenePrompts[key] = value;
  }
  const { mcpServerIds, parallelAnalysis, autoRepair, ...rest } = config;
  return {
    ...rest,
    name: config.name.trim(),
    docDir: config.docDir.trim(),
    cron: config.cron.trim(),
    scheduleTime: config.scheduleTime || scheduleTime,
    sources: config.sources.map((source) => ({ ...source, branch: source.branch.trim() })),
    dshModel: config.dshModel.trim(),
    dshEffort: config.dshEffort.trim(),
    docSkill: config.docSkill || "reverse-doc",
    mcpEnabled: config.mcpEnabled !== false,
    gitTools: config.gitTools !== false,
    autoPush: Boolean(config.autoPush),
    mcpServerIds: mcpServerIds ?? [],
    parallelAnalysis: parallelAnalysis !== false,
    autoRepair: autoRepair !== false,
    systemPrompt: prompt("systemPrompt"),
    qualityPrompt: prompt("qualityPrompt"),
    noticePrompt: prompt("noticePrompt"),
    scenePrompts,
    webhooks: Object.fromEntries(WEBHOOK_SERVICES.map((service) =>
      [service, webhookEdits[service]?.trim() ?? config.webhooks[service] ?? ""])) as ReverseDocConfig["webhooks"],
  };
}

const SECTIONS = [
  { id: "repositories", icon: GitBranch },
  { id: "engine", icon: Cpu },
  { id: "agent", icon: Blocks },
  { id: "prompts", icon: FileText },
  { id: "schedule", icon: Clock3 },
  { id: "delivery", icon: Bell },
] as const;
export type ReverseDocSettingsSection = (typeof SECTIONS)[number]["id"];

function Field({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return <label className="rd-field"><span>{label}</span>{children}{hint && <small>{hint}</small>}</label>;
}

function Toggle({ label, hint, checked, disabled, onChange }: {
  label: string;
  hint?: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (next: boolean) => void;
}) {
  return (
    <label className="rd-toggle-row">
      <span>{label}{hint && <small>{hint}</small>}</span>
      <span className="toggle">
        <input type="checkbox" checked={checked} disabled={disabled} onChange={(event) => onChange(event.target.checked)} />
        <span className="toggle-slider" />
      </span>
    </label>
  );
}

function BranchField({ path, disabled, label, accessibleLabel, value, onChange, placeholder }: {
  path: string;
  label: string;
  accessibleLabel?: string;
  disabled: boolean;
  value: string;
  onChange: (branch: string) => void;
  placeholder?: string;
}) {
  const listId = useId();
  const [branches, setBranches] = useState<string[]>([]);
  useEffect(() => {
    let current = true;
    setBranches([]);
    if (path && !disabled) {
      void invocations.invokeGitListBranches(path).then((next) => {
        if (current) setBranches([...new Set([...next.local, ...next.remote])]);
      }, () => { /* Branch can still be entered manually. */ });
    }
    return () => { current = false; };
  }, [path, disabled]);
  return (
    <Field label={label}>
      <input className="input-field rd-code" disabled={disabled} aria-label={accessibleLabel} value={value} list={listId} placeholder={placeholder} onChange={(event) => onChange(event.target.value)} />
      <datalist id={listId}>{branches.map((branch) => <option key={branch} value={branch} />)}</datalist>
    </Field>
  );
}

function SchedulePreview({ time, cron }: { time: string; cron: string }) {
  const { t, i18n } = useTranslation("reverseDoc");
  const describeError = useInvokeErrorTranslator();
  const [times, setTimes] = useState<string[]>();
  const [error, setError] = useState("");
  useEffect(() => {
    let active = true;
    setTimes(undefined);
    setError("");
    const timer = setTimeout(() => {
      void reverseDoc.schedulePreview(time, cron).then((next) => {
        if (active) setTimes(next);
      }, (raw) => {
        if (active) setError(describeError(raw) || t("settings.invalidSchedule"));
      });
    }, 280);
    return () => { active = false; clearTimeout(timer); };
  }, [time, cron, describeError, t]);
  return <div className="rd-next-times" role="status">
    <h3>{t("settings.preview")}</h3>
    {error ? <p className="rd-engine-catalog-error">{error}</p>
      : !times ? <Loader2 size={15} className="spin" />
      : times.length ? <ol>{times.slice(0, 3).map(value => <li key={value}><Clock3 size={14} /><time dateTime={value}>{formatReverseDocDate(value, i18n.language)}</time></li>)}</ol>
      : <p className="rd-muted">{t("settings.noUpcoming")}</p>}
  </div>;
}

function CheckTools({ ids }: { ids: string[] }) {
  const { t } = useTranslation("reverseDoc");
  const describeError = useInvokeErrorTranslator();
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [result, setResult] = useState<Record<string, string[]>>();
  const check = async () => {
    setLoading(true);
    setError("");
    setResult(undefined);
    try { setResult(await reverseDoc.tools(ids)); }
    catch (raw) { setError(describeError(raw) || t("error.action")); }
    finally { setLoading(false); }
  };
  return <div className="rd-tools-check">
    <button type="button" className="btn btn-secondary btn-small" disabled={loading || !ids.length} onClick={() => void check()}>
      {loading ? <Loader2 size={13} className="spin" /> : <ShieldCheck size={13} />}{t("settings.checkTools")}
    </button>
    <span className="rd-muted">{t(!ids.length ? "settings.noneSelected" : "settings.toolsHint")}</span>
    {error && <p className="rd-engine-catalog-error" role="alert">{error}</p>}
    {result && <div role="status">{Object.keys(result).length ? Object.entries(result).map(([name, tools]) =>
      <p key={name}><b>{name}</b> · {tools.join(", ") || t("settings.noTools")}</p>) : t("settings.noTools")}</div>}
  </div>;
}

export default function ReverseDocSettings({ initial: loadedInitial, configFingerprint, initialSection, busy: externalBusy,
  cursors = {}, blockedReason, baselineReady, initialScene, resume, onClose, onSaving, onSaved }: {
  initial: ReverseDocConfig;
  cursors?: Record<string, string>;
  blockedReason?: string;
  baselineReady?: boolean;
  resume?: boolean;
  configFingerprint: string;
  initialSection: ReverseDocSettingsSection;
  initialScene?: ReverseDocScene;
  busy: boolean;
  onClose: () => void;
  onSaving: (busy: boolean) => void;
  onSaved: (result: ReverseDocProject) => void;
}) {
  const { t } = useTranslation("reverseDoc");
  const confirm = useConfirm();
  const describeError = useInvokeErrorTranslator();
  const models = useGlobalStore((state) => state.aiModels);
  const bindings = useGlobalStore((state) => state.settings.aiSceneModels);
  const pickDirectory = useGlobalStore((state) => state.invokePickDirectory);
  // Polling may replace the parent config while this editor holds an unsaved draft.
  const [{ initial, expectedFingerprint }] = useState(() => ({
    initial: loadedInitial, expectedFingerprint: configFingerprint,
  }));
  const [section, setSection] = useState(initialSection);
  const [draft, setDraft] = useState(initial);
  const [filter, setFilter] = useState("");
  const [batchBranch, setBatchBranch] = useState("");
  const [cronMode, setCronMode] = useState(Boolean(initial.cron.trim()));
  const [previousCron, setPreviousCron] = useState(initial.cron);
  const [webhookEdits, setWebhookEdits] = useState<WebhookEdits>({});
  const [picking, setPicking] = useState(false);
  const [confirmingClose, setConfirmingClose] = useState(false);
  const closePending = useRef(false);
  const savePending = useRef(false);
  const [saving, setSaving] = useState(false);
  const [saveSlow, setSaveSlow] = useState(false);
  const saveTimer = useRef<ReturnType<typeof setTimeout>>();
  const busy = externalBusy || saving;
  const [repoPicker, setRepoPicker] = useState<{ root: string; repos: GitScannedRepo[] } | null>(null);
  const [error, setError] = useState("");
  const [dshCatalog, setDshCatalog] = useState<DshModelCatalog>();
  const [dshLoading, setDshLoading] = useState(false);
  const [dshError, setDshError] = useState("");
  const [refreshCatalog, setRefreshCatalog] = useState(0);
  const [manualDshModel, setManualDshModel] = useState(false);
  const [promptGroup, setPromptGroup] = useState<(typeof PROMPT_GROUPS)[number]>("scene");
  const [scene, setScene] = useState<ReverseDocScene>(initialScene ?? (baselineReady ? "incremental" : "baseline-atlas"));
  const [promptDefaults, setPromptDefaults] = useState<ReverseDocPromptDefaults>();
  const [promptEdits, setPromptEdits] = useState<PromptEdits>({});
  const [promptError, setPromptError] = useState("");
  const [promptAttempt, setPromptAttempt] = useState(0);
  const scrollRef = useRef<HTMLDivElement>(null);
  const activeTabRef = useRef<HTMLButtonElement>(null);
  const modelLabelId = useId();
  const promptId = useId();
  const notificationId = useId();
  const autoModel = resolveSceneModel("aiHub", models, bindings);
  const dsh = draft.engine === "dsh";
  const missingDshModel = !!dsh && !!dshCatalog && !!draft.dshModel.trim()
    && !dshModelAvailable(dshCatalog, draft.dshModel);
  const reposSection = section === "repositories";
  const matches = (source: ReverseDocSource) => source.path.toLowerCase().includes(filter.trim().toLowerCase());
  const filtered = draft.sources.filter(matches);
  const savedBranches = new Map(initial.sources.map(source => [source.path, source.branch.trim()]));
  const directoryChanged = initial.docDir.trim() !== draft.docDir.trim();
  const currentModel = draft.modelId ? models.find(model => model.id === draft.modelId) : autoModel;
  const automaticDsh = dshCatalog && selectedDshModel(dshCatalog, "");
  const missingModel = dsh ? missingDshModel : !currentModel;

  useEffect(() => () => { clearTimeout(saveTimer.current); }, []);

  useEffect(() => {
    activeTabRef.current?.scrollIntoView({ block: "nearest", inline: "nearest" });
    activeTabRef.current?.focus({ preventScroll: true });
  }, []);

  useEffect(() => {
    if (scrollRef.current) scrollRef.current.scrollTop = 0;
  }, [section]);

  useEffect(() => {
    let active = true;
    setPromptError("");
    void reverseDoc.promptDefaults().then((defaults) => {
      if (active) setPromptDefaults(defaults);
    }, (raw) => {
      if (active) setPromptError(describeError(raw) || t("settings.promptLoadFailed"));
    });
    return () => { active = false; };
  }, [promptAttempt, describeError, t]);

  useEffect(() => {
    if (section !== "engine" || !dsh || dshCatalog) return;
    let active = true;
    setDshLoading(true);
    setDshError("");
    void reverseDoc.dshModels(reverseDocEngineWorkspace(draft), refreshCatalog > 0).then((catalog) => {
      if (active) setDshCatalog(catalog);
    }, (raw) => {
      if (active) setDshError(describeError(raw) || t("settings.dshCatalogFailed"));
    }).finally(() => {
      if (active) setDshLoading(false);
    });
    return () => { active = false; };
  }, [section, dsh, dshCatalog, draft.workspacePath, draft.repoPath, refreshCatalog, describeError, t]);

  const tianjiGroups = new Map<string, GroupedSelectGroup>();
  for (const model of models) {
    if (!model.id) continue;
    const provider = model.provider || "other";
    let group = tianjiGroups.get(provider);
    if (!group) {
      group = { key: provider, label: provider, options: [] };
      tianjiGroups.set(provider, group);
    }
    group.options.push({ value: model.id, label: model.name || model.model, hint: model.name !== model.model ? model.model : undefined });
  }

  function patch<K extends keyof ReverseDocConfig>(key: K, value: ReverseDocConfig[K]) {
    setDraft((current) => ({ ...current, [key]: value }));
  }

  function promptValue(key: PromptTab) {
    const saved = savedPrompt(key, draft);
    return promptEdits[key] ?? (saved?.trim() ? saved : promptDefault(key, promptDefaults) ?? "");
  }

  const payload = settingsPayload(draft, promptDefaults, initial.scheduleTime, promptEdits, webhookEdits);
  // The payload restores an empty time and caps prompts. Keep invalid edits visible until corrected.
  const emptySchedule = cronMode ? !payload.cron : !draft.scheduleTime;
  const missingTime = draft.scheduleEnabled && emptySchedule;
  const scheduleBlock = !draft.scheduleEnabled ? t("settings.paused")
    : blockedReason ? t("settings.unfinished")
    : baselineReady === false || directoryChanged ? t("settings.baselineRequired")
    : missingModel ? t("settings.chooseModel") : "";
  const oversizedPrompt = PROMPT_TABS.find((key) => {
    const value = promptValue(key);
    return value.length > DOCGEN_PROMPT_CHAR_CAP && Array.from(value).length > DOCGEN_PROMPT_CHAR_CAP;
  });
  const dirty = missingTime || !!oversizedPrompt ||
    JSON.stringify(payload) !== JSON.stringify(settingsPayload(initial, promptDefaults, initial.scheduleTime));
  const close = async () => {
    if (busy || savePending.current || picking || closePending.current) return;
    closePending.current = true;
    setConfirmingClose(true);
    try {
      if (!dirty || await confirm({ title: t("settings.discardTitle"), message: t("settings.discardMessage"), confirmText: t("settings.discard"), icon: "warning" })) onClose();
    } finally {
      closePending.current = false;
      setConfirmingClose(false);
    }
  };
  const allowManage = async () => {
    if (busy || savePending.current || picking || closePending.current) return false;
    if (!dirty) return true;
    closePending.current = true;
    setConfirmingClose(true);
    try {
      return await confirm({ title: t("settings.manageDraftTitle"), message: t("settings.manageDraftMessage"), confirmText: t("settings.manageDiscard"), icon: "warning" });
    } finally {
      closePending.current = false;
      setConfirmingClose(false);
    }
  };
  const capabilityReturn = `reverse-docs?project=${encodeURIComponent(initial.id)}&settings=agent`;

  const appendSource = async (path: string) => {
    const { sources, repoPath } = await reverseDoc.inspect(path);
    const key = reverseDocPathKey(repoPath);
    if (draft.sources.some((source) => reverseDocPathKey(source.path) === key)) {
      throw t("settings.duplicateSource");
    }
    const source: ReverseDocSource = { path: repoPath, branch: sources[0]?.branch || "" };
    setDraft((current) => current.sources.some((item) => reverseDocPathKey(item.path) === key)
      ? current : { ...current, sources: [...current.sources, source] });
  };

  const addSource = async () => {
    setError("");
    setPicking(true);
    try {
      const path = await pickDirectory();
      if (!path) return;
      const repos = await scanReverseDocParent(path);
      if (repos === null) {
        await appendSource(path);
      } else if (repos.length) {
        setRepoPicker({ root: path, repos });
      } else {
        setError(t("scan.empty", { path, depth: REVERSE_DOC_SCAN_DEPTH }));
      }
    } catch (raw) {
      setError(describeError(raw) || t("error.action"));
    } finally {
      setPicking(false);
    }
  };

  const save = async () => {
    if (busy || savePending.current || picking || closePending.current || (!dirty && !resume)) return;
    const { name, docDir } = payload;
    if (!name || !docDir || !draft.sources.length) {
      setSection("repositories");
      setError(t("settings.required"));
      return;
    }
    if (missingTime) {
      setSection("schedule");
      setError(t("settings.scheduleRequired"));
      return;
    }
    if (resume && missingModel) {
      setSection("engine");
      setError(t("settings.chooseModel"));
      return;
    }
    if (oversizedPrompt) {
      setSection("prompts");
      if (isSharedPrompt(oversizedPrompt)) {
        setPromptGroup(oversizedPrompt);
      } else {
        setPromptGroup("scene");
        setScene(oversizedPrompt);
      }
      setError(t("settings.promptTooLong", { count: DOCGEN_PROMPT_CHAR_CAP }));
      return;
    }
    savePending.current = true;
    setSaving(true);
    setSaveSlow(false);
    saveTimer.current = setTimeout(() => setSaveSlow(true), 800);
    onSaving(true);
    setError("");
    try {
      const webhooks = { ...payload.webhooks };
      await Promise.all(WEBHOOK_SERVICES.map(async (service) => {
        const replacement = payload.webhooks[service];
        if (replacement !== initial.webhooks[service]) webhooks[service] = replacement ? await protectSecret(replacement) : "";
      }));
      onSaved(await reverseDoc.save({ ...payload, webhooks }, expectedFingerprint));
    } catch (raw) {
      setError(describeError(raw) || t("error.action"));
    } finally {
      clearTimeout(saveTimer.current);
      saveTimer.current = undefined;
      savePending.current = false;
      setSaving(false);
      setSaveSlow(false);
      onSaving(false);
    }
  };

  return <>{createPortal(
    <div className="modal-overlay rd-settings-overlay" onClick={() => void close()}>
      <div className="modal modal-lg rd-modal rd-settings-modal" role="dialog" aria-modal="true" aria-busy={saving} aria-label={t("action.settings")} onClick={(event) => event.stopPropagation()}>
        <ModalTitleRow title={t("action.settings")} badge={<span className="rd-modal-workspace" title={initial.workspacePath || initial.repoPath}>{initial.name}</span>} onClose={() => void close()} disabled={busy || picking || confirmingClose} />
        <div className="rd-settings-layout">
        <div className="rd-settings-nav" role="group" aria-label={t("settings.sections")}>
          {SECTIONS.map(({ id, icon: Icon }) => (
            <button className="rd-settings-tab" key={id} ref={section === id ? activeTabRef : undefined} type="button" aria-pressed={section === id} disabled={busy || picking} onClick={() => { setSection(id); setError(""); }}>
              <Icon size={15} />{t(`settings.section.${id}`)}
            </button>
          ))}
        </div>
        <div className="rd-settings-scroll" ref={scrollRef}>
        <fieldset className="rd-settings-body" disabled={busy || picking}>
          {reposSection && (
            <>
              <div className="rd-workspace-fields">
                <Field label={t("field.projectName")}><input className="input-field" value={draft.name} onChange={(event) => patch("name", event.target.value)} /></Field>
                {draft.workspacePath && <Field label={t("field.workspacePath")}><input readOnly className="input-field rd-code" value={draft.workspacePath} title={draft.workspacePath} /></Field>}
              </div>
              {blockedReason && <p className="rd-settings-note"><TriangleAlert size={14} />{blockedReason}</p>}
              <div className="rd-documentation-fields">
                <Field label={t("field.targetRepo")}><input readOnly className="input-field rd-code" value={draft.repoPath} title={draft.repoPath} /></Field>
                <Field label={t("field.docDir")}><input disabled={!!blockedReason} className="input-field rd-code" value={draft.docDir} placeholder="doc" onChange={(event) => patch("docDir", event.target.value)} /></Field>
              </div>
              <div className="rd-output-path">
                <FolderOpen size={15} /><span>{t("settings.outputPath")}</span>
                <code>{normalizePath(draft.repoPath)}/{normalizePath(draft.docDir)}</code>
              </div>
              {directoryChanged && <p className="rd-settings-note"><TriangleAlert size={14} />{t("settings.resetWarning")}</p>}
              <div className="rd-section-heading rd-settings-source-head">
                <h3>{t("settings.sources")} <span className="rd-source-count">{draft.sources.length}</span></h3>
                <button type="button" className="btn btn-secondary btn-small" disabled={!!blockedReason} onClick={() => void addSource()}>
                  {picking ? <Loader2 className="spin" size={14} /> : <Plus size={14} />}{t("action.addSource")}
                </button>
              </div>
              <div className="rd-source-tools">
                <input type="search" className="input-field" aria-label={t("settings.filter")} placeholder={t("settings.filter")} value={filter} onChange={event => setFilter(event.target.value)} />
                {!blockedReason && draft.sources.length > 1 && <>
                  <input className="input-field rd-code" aria-label={t("settings.batch")} placeholder={t("settings.batch")} value={batchBranch} onChange={event => setBatchBranch(event.target.value)} />
                  <button type="button" className="btn btn-secondary btn-small" disabled={!filtered.length || !batchBranch.trim()}
                    onClick={() => patch("sources", draft.sources.map(source => matches(source) ? { ...source, branch: batchBranch.trim() } : source))}>
                    {t("settings.applyBatch", { count: filtered.length })}
                  </button>
                </>}
              </div>
              <div className="rd-sources">
                <div className="rd-source-columns">
                  <small>{t("settings.sourcesHint")}</small>
                  <span>{t("settings.cursor")}</span>
                  <span aria-hidden="true">{t("field.sourceBranch")}</span>
                </div>
                {!filtered.length && <p className="rd-muted">{t("settings.noSources")}</p>}
                {filtered.map((source) => {
                  const cursor = cursors[source.path];
                  const resets = directoryChanged || savedBranches.get(source.path) !== source.branch.trim();
                  const name = projectNameFromPath(source.path);
                  const displayPath = draft.workspacePath && isPathUnder(source.path, draft.workspacePath)
                    ? normalizePath(source.path).slice(normalizePath(draft.workspacePath).length + 1)
                    : source.path;
                  return (
                    <div className="rd-source" key={source.path}>
                      <div className="rd-source-identity" title={source.path}>
                        <FolderOpen size={15} aria-hidden />
                        <div><b>{name}</b>{displayPath !== name && <code>{displayPath}</code>}</div>
                      </div>
                      <span className="rd-source-cursor" title={cursor}>
                        {cursor ? resets ? t("settings.resetCursor") : <code>{cursor.slice(0, 8)}</code> : t("settings.noCursor")}
                      </span>
                      <BranchField disabled={!!blockedReason} path={source.path} label={t("field.sourceBranch")} accessibleLabel={`${t("field.sourceBranch")} · ${name}`} value={source.branch} placeholder={t("defaults.autoBranch")} onChange={(branch) => patch("sources", draft.sources.map(item => item === source ? { ...item, branch } : item))} />
                      <button type="button" className="btn btn-ghost btn-small" aria-label={t("action.removeSource", { path: source.path })} title={t("action.removeSource", { path: source.path })} disabled={!!blockedReason || draft.sources.length < 2} onClick={() => patch("sources", draft.sources.filter(item => item !== source))}>
                        <Trash2 size={14} />
                      </button>
                    </div>
                  );
                })}
              </div>
            </>
          )}
          {section === "engine" && (
            <div className="rd-engine-panel">
              <section className="rd-engine-group" aria-labelledby={`${promptId}-conn`}>
                <h3 id={`${promptId}-conn`} className="rd-engine-group-title">{t("settings.group.connection")}</h3>
                <div className="rd-engine-connection">
                  <div className="rd-engine-options">
                    <Field label={t("field.engine")}>
                      <Select className="input-field" aria-label={t("field.engine")} value={draft.engine} onValueChange={value => patch("engine", value === "dsh" ? "dsh" : "tianji")}>
                        <option value="tianji">{t("engine.tianji")}</option><option value="dsh">{t("engine.dsh")}</option>
                      </Select>
                    </Field>
                    {dsh && <Field label={t("field.effort")}>
                      {dshCatalog?.effort?.options.length ? <Select className="input-field" aria-label={t("field.effort")} value={draft.dshEffort} onValueChange={value => patch("dshEffort", value)}>
                        <option value="">{t("settings.engineDefault")}</option>
                        {draft.dshEffort && !dshCatalog.effort.options.some((option) => option.value === draft.dshEffort) && <option value={draft.dshEffort}>{draft.dshEffort}</option>}
                        {dshCatalog.effort.options.map((option) => <option key={option.value} value={option.value}>{option.name}</option>)}
                      </Select> : <input className="input-field rd-code" aria-label={t("field.effort")} title={t("settings.dshEffortHint")} value={draft.dshEffort} placeholder={t("settings.engineDefault")} onChange={(event) => patch("dshEffort", event.target.value)} />}
                    </Field>}
                  </div>
                  <div className="rd-engine-model">
                    <div className="rd-engine-model-heading">
                      <span id={modelLabelId}>{t("field.model")}</span>
                      {dsh && <div className="rd-model-actions">
                        <button type="button" className="rd-model-action" aria-label={t("settings.refreshModels")} title={t("settings.refreshModels")} disabled={dshLoading} onClick={() => { setDshCatalog(undefined); setRefreshCatalog((value) => value + 1); }}>
                          <RefreshCw size={13} className={dshLoading ? "spin" : undefined} />{t("settings.refreshModels")}
                        </button>
                        <button type="button" className="rd-model-action" aria-expanded={manualDshModel} onClick={() => setManualDshModel((value) => !value)}>{t("settings.manualModel")}</button>
                      </div>}
                    </div>
                    <GroupedSelect
                      key={draft.engine}
                      labelId={modelLabelId}
                      value={dsh ? draft.dshModel : draft.modelId}
                      groups={dsh ? (dshCatalog?.groups ?? []).map((group) => ({ key: group.group, label: group.name,
                        options: group.options.map((option) => ({ value: option.value, label: option.name, hint: option.description })) })) : [...tianjiGroups.values()]}
                      fallbackLabel={dsh && automaticDsh && dshCatalog ? t("settings.autoModelNamed", { name: dshModelName(automaticDsh, dshCatalog) }) : !dsh && autoModel ? t("settings.autoModelNamed", { name: autoModel.name || autoModel.model }) : t("defaults.autoModel")}
                      staleLabel={dsh ? formatReverseDocDshModel(draft.dshModel) : t("settings.modelUnavailable", { id: draft.modelId })}
                      searchPlaceholder={t("settings.modelSearch")}
                      emptyLabel={dsh && dshLoading ? t("settings.dshCatalogLoading") : t("settings.noMatchingModels")}
                      disabled={busy || picking}
                      onChange={(value) => patch(dsh ? "dshModel" : "modelId", value)}
                    />
                    {!dsh && !currentModel && <p className="rd-engine-catalog-error" role="status"><TriangleAlert size={14} />{t(!models.length ? "settings.noModels" : "settings.chooseModel")}</p>}
                    {dsh && dshError && <p className="rd-engine-hint">{t("settings.dshModelUnverified")}</p>}
                    {!missingModel && (!dsh || automaticDsh) && <p className="rd-model-valid" role="status"><CheckCircle2 size={14} />{t("settings.catalogMatch")}</p>}
                    {dsh && <>
                      {dshLoading && <p className="rd-engine-hint" role="status"><Loader2 size={12} className="spin" />{t("settings.dshCatalogLoading")}</p>}
                      {dshError && <p className="rd-engine-catalog-error" role="status"><TriangleAlert size={13} /><span>{dshError}</span></p>}
                      {missingDshModel && <p className="rd-engine-catalog-error" role="status"><TriangleAlert size={13} /><span>{t("settings.dshMissingModel")}</span></p>}
                      {dshCatalog && !dshCatalog.groups.some((group) => group.options.length) && <p className="rd-engine-hint">{t("settings.dshCatalogEmpty")}</p>}
                      {manualDshModel && <input className="input-field rd-code" aria-label={t("settings.manualModel")} placeholder={t("settings.engineDefault")} value={draft.dshModel} onChange={(event) => patch("dshModel", event.target.value)} />}
                    </>}
                  </div>
                </div>
              </section>

              <div className="rd-settings-summary">
                <h3>{t("settings.group.capabilities")}</h3>
                <p>{t(dsh ? "settings.dshCapabilities" : "settings.tianjiCapabilities")}</p>
                <button type="button" className="rd-model-action" onClick={() => setSection("agent")}><Blocks size={14} />{t("settings.section.agent")}</button>
              </div>
            </div>
          )}
          {section === "agent" && (
            <div className="rd-engine-panel">
              <section className="rd-engine-group" aria-labelledby={`${promptId}-caps`}>
                <h3 id={`${promptId}-caps`} className="rd-engine-group-title">{t("settings.group.capabilities")}</h3>
                <div className="rd-field rd-skill-field">
                  <CapabilityResourcePicker kind="skill" label={t("field.docSkill")} single value={draft.docSkill ? [draft.docSkill] : ["reverse-doc"]} onChange={ids => patch("docSkill", ids[0] || "reverse-doc")} workspacePath={draft.workspacePath || draft.repoPath} returnTo={capabilityReturn} disabled={busy || picking} onManage={allowManage} />
                </div>
                <div className="rd-engine-toggles">
                  <Toggle label={t("field.gitTools")} hint={t("settings.gitToolsHint")} checked={draft.gitTools !== false} onChange={(value) => patch("gitTools", value)} />
                  <Toggle label={t("settings.parallel")} hint={t("settings.parallelHint")} checked={draft.parallelAnalysis !== false} onChange={value => patch("parallelAnalysis", value)} />
                </div>
              </section>
              <section className="rd-engine-group">
                <Toggle label={t("field.mcpEnabled")} hint={t("settings.mcpHint")} checked={draft.mcpEnabled !== false} onChange={value => patch("mcpEnabled", value)} />
                {draft.mcpEnabled !== false && <>
                  <CapabilityResourcePicker kind="mcp" label={t("settings.projectMcp")} value={draft.mcpServerIds ?? []}
                    onChange={ids => patch("mcpServerIds", ids)} workspacePath={draft.workspacePath || draft.repoPath}
                    returnTo={capabilityReturn} disabled={busy || picking} onManage={allowManage} />
                  <CheckTools key={JSON.stringify(draft.mcpServerIds)} ids={draft.mcpServerIds ?? []} />
                </>}
              </section>
            </div>
          )}
          {section === "prompts" && (
            <div className="rd-engine-panel">

              <section className="rd-engine-group" aria-labelledby={`${promptId}-prompts`}>
                <h3 id={`${promptId}-prompts`} className="rd-engine-group-title">{t("settings.group.prompts")}</h3>
                <div className="rd-engine-toggles">
                  <Toggle label={t("field.qualityCheck")} hint={t("settings.qualityHint")} checked={draft.qualityCheck} onChange={(value) => patch("qualityCheck", value)} />
                  <Toggle label={t("settings.autoRepair")} hint={t("settings.repairHint")} checked={draft.autoRepair !== false} onChange={value => patch("autoRepair", value)} />
                </div>
                <div className="rd-prompt-editor">
                  <div className="rd-prompt-tabs" role="tablist" aria-label={t("settings.promptTabs")} onKeyDown={(event) => {
                    if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
                    event.preventDefault();
                    const index = PROMPT_GROUPS.indexOf(promptGroup);
                    const next = event.key === "Home" ? PROMPT_GROUPS[0] : event.key === "End" ? PROMPT_GROUPS[PROMPT_GROUPS.length - 1]
                      : PROMPT_GROUPS[(index + (event.key === "ArrowRight" ? 1 : -1) + PROMPT_GROUPS.length) % PROMPT_GROUPS.length];
                    setPromptGroup(next);
                    document.getElementById(`${promptId}-${next}-tab`)?.focus();
                  }}>
                    {PROMPT_GROUPS.map((key) => <button key={key} type="button" id={`${promptId}-${key}-tab`} role="tab"
                      tabIndex={promptGroup === key ? 0 : -1} aria-selected={promptGroup === key} aria-controls={`${promptId}-${key}`} onClick={() => setPromptGroup(key)}>
                      {t(key === "scene" ? "policy.label" : key === "systemPrompt" ? "settings.commonPrompt" : `field.${key}`)}
                    </button>)}
                  </div>
                  {promptError && <div className="rd-engine-catalog-error" role="alert">
                    <TriangleAlert size={14} /><span>{promptError}</span>
                    <button type="button" className="rd-model-action" onClick={() => setPromptAttempt((value) => value + 1)}>{t("settings.promptRetry")}</button>
                  </div>}
                  {PROMPT_GROUPS.map((group) => {
                    const key = group === "scene" ? scene : group;
                    if (group !== promptGroup) return <div key={group} id={`${promptId}-${group}`} role="tabpanel" aria-labelledby={`${promptId}-${group}-tab`} hidden />;
                    const value = promptValue(key);
                    const defaultValue = promptDefault(key, promptDefaults);
                    const builtIn = !value.trim() || value.trim() === defaultValue?.trim();
                    const upgrade = key === "systemPrompt" && !builtIn && initial.systemPrompt === previousSystemPrompt
                      && value === previousSystemPrompt && defaultValue;
                    const hint = key === "systemPrompt" ? "settings.promptHint" : key === "qualityPrompt"
                      ? draft.qualityCheck ? "settings.qualityPromptHint" : "settings.qualityPromptDisabled"
                      : key === "noticePrompt" ? "settings.noticePromptHint" : "settings.scenePromptHint";
                    const length = Array.from(value).length;
                    return <div key={group} id={`${promptId}-${group}`} role="tabpanel" aria-labelledby={`${promptId}-${group}-tab`}>
                      {group === "scene" && <Field label={t("settings.sceneSelect")}>
                        <Select className="input-field" aria-label={t("settings.sceneSelect")} value={scene}
                          onValueChange={(value) => setScene(value as ReverseDocScene)}>
                          {REVERSE_DOC_SCENES.map((option) => <option key={option} value={option}>{t(reverseDocSceneKey(option))}</option>)}
                        </Select>
                      </Field>}
                      {upgrade ? <details className="rd-prompt-update">
                        <summary>{t("settings.promptPreview")}</summary>
                        <div className="rd-prompt-comparison">
                          <div><b>− {t("settings.promptPrevious")}</b><p>{value}</p></div>
                          <div><b>+ {t("settings.promptNew")}</b><p>{upgrade}</p></div>
                        </div>
                        <div className="rd-prompt-toolbar">
                          <span>{t("settings.promptUpdateHint")}</span>
                          <button type="button" className="btn btn-secondary btn-small" onClick={() => setPromptEdits(current => ({ ...current, systemPrompt: upgrade }))}>
                            {t("settings.promptApply")}
                          </button>
                        </div>
                      </details> : <div className="rd-prompt-toolbar">
                        <span>{defaultValue !== undefined ? t(builtIn ? "settings.promptBuiltIn" : "settings.promptCustom")
                          : promptDefaults ? t("settings.scenePromptsUnavailable") : !promptError && t("settings.promptLoading")}</span>
                        <button type="button" className="rd-model-action" disabled={defaultValue === undefined || value === defaultValue}
                          onClick={() => setPromptEdits((current) => ({ ...current, [key]: defaultValue }))}>
                          <RotateCcw size={13} />{t("settings.promptRestore")}
                        </button>
                      </div>}
                      <textarea className="input-field" aria-label={t(isSharedPrompt(key) ? `field.${key}` : reverseDocSceneKey(key))}
                        aria-describedby={`${promptId}-${key}-hint`}
                        rows={15} disabled={defaultValue === undefined} value={value} placeholder={t("settings.defaultPrompt")}
                        onChange={(event) => setPromptEdits((current) => ({ ...current, [key]: event.target.value }))} />
                      <div className="rd-prompt-footer">
                        <p className="rd-engine-hint" id={`${promptId}-${key}-hint`}>{t(hint)}</p>
                        <span className={length > DOCGEN_PROMPT_CHAR_CAP ? "rd-prompt-limit" : undefined}>{length.toLocaleString()} / {DOCGEN_PROMPT_CHAR_CAP.toLocaleString()}</span>
                      </div>
                    </div>;
                  })}
                </div>
              </section>
            </div>
          )}
          {section === "schedule" && (
            <>
              <Toggle label={t("field.scheduleEnabled")} hint={t("settings.scheduleHint")} checked={draft.scheduleEnabled} onChange={(value) => patch("scheduleEnabled", value)} />
              <section className="rd-engine-group">
                <div className="rd-prompt-tabs" role="group" aria-label={t("settings.frequency")}>
                  <button type="button" aria-pressed={!cronMode} onClick={() => {
                    if (!cronMode) return;
                    setPreviousCron(draft.cron);
                    patch("cron", "");
                    setCronMode(false);
                  }}>{t("settings.daily")}</button>
                  <button type="button" aria-pressed={cronMode} onClick={() => {
                    if (cronMode) return;
                    patch("cron", previousCron);
                    setCronMode(true);
                  }}>{t("settings.customCron")}</button>
                </div>
                {cronMode ? <Field label={t("field.cron")} hint={t("settings.cronHint")}><input className="input-field rd-code" value={draft.cron} placeholder="0 18 * * 1-5" onChange={event => patch("cron", event.target.value)} /></Field>
                  : <Field label={t("field.scheduleTime")}><input className="input-field rd-code" type="time" value={draft.scheduleTime} onChange={event => patch("scheduleTime", event.target.value)} /></Field>}
                {emptySchedule ? <p className="rd-settings-note">{t("settings.scheduleRequired")}</p>
                  : <SchedulePreview time={payload.scheduleTime} cron={payload.cron} />}
              </section>
              {scheduleBlock && <div className="rd-settings-note" role="status"><Clock3 size={14} />{scheduleBlock}</div>}
            </>
          )}
          {section === "delivery" && (
            <>
              <Toggle
                label={t("field.autoPush")}
                hint={t("settings.autoPushHint")}
                checked={Boolean(draft.autoPush)}
                onChange={(value) => patch("autoPush", value)}
              />
              <section className="rd-notifications" aria-labelledby={notificationId}>
                <div className="rd-notifications-heading">
                  <h3 id={notificationId}>{t("settings.notifications")}</h3>
                  <p className="rd-muted">{t("settings.webhookHint")}</p>
                  <p className="rd-muted">{t("settings.webhookTestHint")}</p>
                </div>
                {WEBHOOK_SERVICES.map((service) => (
                  <ReverseDocWebhookField
                    key={service}
                    projectId={initial.id}
                    service={service}
                    inputId={`${notificationId}-${service}`}
                    saved={Boolean(initial.webhooks[service])}
                    pending={webhookEdits[service]}
                    onChange={(value) => setWebhookEdits((current) => ({ ...current, [service]: value }))}
                  />
                ))}
              </section>
            </>
          )}
        </fieldset>
        </div>
        </div>
        {error && <p className="rd-error" role="alert">{error}</p>}
        <div className="modal-actions">
          <span className="rd-settings-save-hint" role="status">{t(saveSlow ? "settings.savingHint" : dirty ? "settings.unsaved" : "settings.saveHint")}</span>
          <button type="button" className="btn btn-secondary" onClick={() => void close()} disabled={busy || picking || confirmingClose}>{t("action.close")}</button>
          <button type="button" className="btn btn-primary" disabled={busy || picking || confirmingClose || (!dirty && !resume)} aria-busy={saving} onClick={() => void save()}>
            {busy ? <Loader2 size={14} className="spin" /> : <Save size={14} />}{t(saving ? "settings.saving" : resume ? "settings.saveResume" : "action.save")}
          </button>
        </div>
      </div>
    </div>,
    document.body,
  )}{repoPicker && <ReverseDocRepoPicker
    root={repoPicker.root} repos={repoPicker.repos} existingPaths={draft.sources.map((source) => source.path)}
    mode="sources" onAdd={appendSource} onClose={() => setRepoPicker(null)}
  />}</>;
}
