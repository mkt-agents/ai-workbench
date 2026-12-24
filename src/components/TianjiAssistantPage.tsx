import Select from "./Select";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ArrowUpRight, Blocks, Check, CheckCircle2, FolderOpen, Globe, Keyboard, Loader2, MessageSquare, Search, ShieldCheck, SlidersHorizontal, Trash2, Workflow, X, XCircle, type LucideIcon } from "lucide-react";
import { useGlobalStore } from "../core/store";
import type { AppSettings } from "../core/types";
import type { HarnessConfigView } from "../core/store/invocations";
import { HARNESS_MODES, type HarnessMode } from "./aiHub/harness";
import ProfileModal from "./aiHub/ProfileModal";
import { mergeProfiles } from "../lib/aiHubProfiles";
import { registerAiHubShortcut, DEFAULT_SHORTCUT, normalizeShortcut } from "../lib/aiHubShortcut";
import { openCapabilityCenter } from "../lib/capabilities/navigation";
import { useConfirm } from "./ConfirmModal";
import NetExtensionPanel, { matchingNetGroups } from "./NetExtensionPanel";
import TianjiSettingRow from "./tianjiSettings/TianjiSettingRow";
import TianjiSettingsSection from "./tianjiSettings/TianjiSettingsSection";
import TianjiSettingsToggle from "./tianjiSettings/TianjiSettingsToggle";

/** 一条「以后都允许」：记在哪一层 + 规则本身。 */
type RememberedAllow = {
  scope: "global" | "repo" | "branch";
  /** 仓库根路径；`global` 时为空。 */
  repo: string;
  /** 分支名；只有 `branch` 层才有。 */
  branch: string;
  kind: string;
};

/** 三层摊平成一张表，列表展示与逐条删除共用。 */
function rememberedAllowEntries(s: AppSettings): RememberedAllow[] {
  const out: RememberedAllow[] = (s.agentAlwaysAllow || []).map((kind) => ({
    scope: "global",
    repo: "",
    branch: "",
    kind,
  }));
  for (const [repo, list] of Object.entries(s.agentAlwaysAllowByRepo || {})) {
    for (const kind of list || []) out.push({ scope: "repo", repo, branch: "", kind });
  }
  for (const [repo, perRepo] of Object.entries(s.agentAlwaysAllowByBranch || {})) {
    for (const [branch, list] of Object.entries(perRepo || {})) {
      for (const kind of list || []) out.push({ scope: "branch", repo, branch, kind });
    }
  }
  return out;
}

/** 列表里只露最后一段目录名，完整路径放 title。 */
function shortRepoName(repo: string): string {
  const parts = repo.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] || repo;
}

/** 摘掉一条；空掉的仓库 / 分支整个删掉，别在设置里留空对象。 */
function withoutRemembered(s: AppSettings, entry: RememberedAllow): Partial<AppSettings> {
  if (entry.scope === "global") {
    return { agentAlwaysAllow: (s.agentAlwaysAllow || []).filter((k) => k !== entry.kind) };
  }
  if (entry.scope === "repo") {
    const byRepo = { ...(s.agentAlwaysAllowByRepo || {}) };
    const list = (byRepo[entry.repo] || []).filter((k) => k !== entry.kind);
    if (list.length) byRepo[entry.repo] = list;
    else delete byRepo[entry.repo];
    return { agentAlwaysAllowByRepo: byRepo };
  }
  const byBranch = { ...(s.agentAlwaysAllowByBranch || {}) };
  const perRepo = { ...(byBranch[entry.repo] || {}) };
  const list = (perRepo[entry.branch] || []).filter((k) => k !== entry.kind);
  if (list.length) perRepo[entry.branch] = list;
  else delete perRepo[entry.branch];
  if (Object.keys(perRepo).length) byBranch[entry.repo] = perRepo;
  else delete byBranch[entry.repo];
  return { agentAlwaysAllowByBranch: byBranch };
}

type SettingsGroup = "interaction" | "permissions" | "capability" | "budget" | "net";
const GROUPS: { id: SettingsGroup; icon: LucideIcon }[] = [
  { id: "interaction", icon: MessageSquare }, { id: "permissions", icon: ShieldCheck },
  { id: "capability", icon: Workflow }, { id: "budget", icon: SlidersHorizontal }, { id: "net", icon: Globe },
];

/** Desktop assistant preferences. Resource editing stays in Capability Center. */
export default function TianjiAssistantPage({ active }: { active: boolean }) {
  const { t } = useTranslation("settings");
  const { t: tHub } = useTranslation("aihub");
  const confirm = useConfirm();
  const settings = useGlobalStore((s) => s.settings);
  const setSettings = useGlobalStore((s) => s.setSettings);
  const invokeHarnessConfig = useGlobalStore((s) => s.invokeHarnessConfig);
  const [hubGroup, setHubGroup] = useState<SettingsGroup>("interaction");
  const [query, setQuery] = useState("");
  const searchRef = useRef<HTMLInputElement>(null);
  const [message, setMessage] = useState<{ type: "success" | "error"; text: string } | null>(null);
  const messageTimer = useRef<ReturnType<typeof setTimeout>>();
  const [profileOpen, setProfileOpen] = useState(false);
  const profiles = useMemo(() => mergeProfiles(settings.aiHubProfiles), [settings.aiHubProfiles]);
  const pinnedTaskMode = settings.aiHubTaskMode && settings.aiHubTaskMode !== "code" &&
    HARNESS_MODES.includes(settings.aiHubTaskMode as HarnessMode) ? settings.aiHubTaskMode : "";
  const remembered = rememberedAllowEntries(settings);
  const [shortcutDraft, setShortcutDraft] = useState(settings.aiHubShortcut || DEFAULT_SHORTCUT);
  const shortcutDirty = useRef(false);
  const [shortcutBusy, setShortcutBusy] = useState(false);
  const [shortcutMessage, setShortcutMessage] = useState<{ type: "success" | "error"; text: string } | null>(null);
  const [harnessConfig, setHarnessConfig] = useState<HarnessConfigView | null>(null);
  const [harnessState, setHarnessState] = useState<"idle" | "loading" | "ready" | "error">("idle");
  const [harnessRetry, setHarnessRetry] = useState(0);
  const harnessRoot = settings.currentGitRepo?.trim() || "";

  const showMsg = useCallback((type: "success" | "error", text: string) => {
    clearTimeout(messageTimer.current);
    setMessage({ type, text });
    messageTimer.current = setTimeout(() => setMessage(null), 5000);
  }, []);
  useEffect(() => () => clearTimeout(messageTimer.current), []);
  useEffect(() => {
    if (!shortcutDirty.current) setShortcutDraft(settings.aiHubShortcut || DEFAULT_SHORTCUT);
  }, [settings.aiHubShortcut]);
  useEffect(() => {
    if (!active) return;
    if (!harnessRoot) { setHarnessConfig(null); setHarnessState("idle"); return; }
    let alive = true;
    setHarnessConfig(null);
    setHarnessState("loading");
    void invokeHarnessConfig(harnessRoot).then((config) => {
      if (alive) { setHarnessConfig(config); setHarnessState("ready"); }
    }).catch(() => { if (alive) setHarnessState("error"); });
    return () => { alive = false; };
  }, [active, harnessRoot, invokeHarnessConfig, harnessRetry]);

  const handleApplyShortcut = async () => {
    if (shortcutBusy) return;
    const next = normalizeShortcut(shortcutDraft);
    setShortcutBusy(true);
    setShortcutMessage(null);
    try {
      const result = await registerAiHubShortcut(next);
      if (!result.ok) throw new Error(result.error || "unknown");
      setSettings({ aiHubShortcut: next });
      shortcutDirty.current = false;
      setShortcutDraft(next);
      setShortcutMessage({ type: "success", text: t("aiHub.shortcutOk", { shortcut: next }) });
    } catch (error) {
      setShortcutMessage({ type: "error", text: t("aiHub.shortcutFail", { error: String(error) }) });
    } finally { setShortcutBusy(false); }
  };
  const clearRemembered = async () => {
    if (!await confirm({ title: t("aiHub.rememberedClear"), message: t("tianjiLayout.clearConfirm", { count: remembered.length }), confirmText: t("aiHub.rememberedClear"), icon: "warning" })) return;
    setSettings({ agentAlwaysAllow: [], agentAlwaysAllowByRepo: {}, agentAlwaysAllowByBranch: {} });
    showMsg("success", t("tianjiLayout.cleared"));
  };
  const toggleRow = (key: string, checked: boolean, patch: (checked: boolean) => Partial<AppSettings>, disabled = false) => (
    <TianjiSettingRow key={key} label={t(`aiHub.${key}`)} hint={t(`tianjiLayout.hints.${key}`)} detail={t(`aiHub.${key}Hint`)}>
      {(ids) => <TianjiSettingsToggle {...ids} checked={checked} disabled={disabled} onChange={(value) => setSettings(patch(value))} />}
    </TianjiSettingRow>
  );
  const sections: { id: string; group: SettingsGroup; icon: LucideIcon; keys: string[]; content: ReactNode }[] = [
    { id: "answer", group: "interaction", icon: MessageSquare, keys: ["taskMode", "profile", "planFirst", "suggest"], content: <>
      <TianjiSettingRow label={t("aiHub.taskMode")} hint={t("tianjiLayout.hints.taskMode")} detail={t("aiHub.taskModeHint")}>
        {({ labelId, hintId }) => <Select className="input-field" aria-labelledby={labelId} aria-describedby={hintId} value={pinnedTaskMode} onValueChange={(value) => setSettings({ aiHubTaskMode: value || undefined })}>
          <option value="">{t("aiHub.taskModeAuto")}</option>
          {HARNESS_MODES.filter((option) => option !== "code").map((option) => <option key={option} value={option}>{t(`aiHub.modeNames.${option}`)}</option>)}
        </Select>}
      </TianjiSettingRow>
      <TianjiSettingRow label={t("aiHub.profile")} hint={t("tianjiLayout.hints.profile")} detail={t("aiHub.profileHint")}>
        {({ labelId, hintId }) => <><button type="button" className="tianji-text-button" onClick={() => setProfileOpen(true)}>{t("aiHub.profileManage")}<ArrowUpRight size={12} /></button><Select className="input-field" aria-labelledby={labelId} aria-describedby={hintId} value={settings.aiHubProfileId ?? ""} onValueChange={(value) => setSettings({ aiHubProfileId: value || undefined })}>
          <option value="">{t("aiHub.profileNone")}</option>
          {profiles.map((profile) => <option key={profile.id} value={profile.id}>{tHub(profile.nameKey || "", { defaultValue: profile.name })}</option>)}
        </Select></>}
      </TianjiSettingRow>
      <TianjiSettingRow label={t("aiHub.thinkingMode")} hint={t("tianjiLayout.hints.thinkingMode")} detail={t("aiHub.thinkingModeHint")}>
        {({ labelId, hintId }) => <Select className="input-field" aria-labelledby={labelId} aria-describedby={hintId} value={settings.agentThinkingMode || "auto"} onValueChange={(value) => setSettings({ agentThinkingMode: value as "auto" | "off" | "low" | "medium" | "high" })}>
          <option value="auto">{t("aiHub.thinkingAuto")}</option>
          <option value="off">{t("aiHub.thinkingOff")}</option>
          <option value="low">{t("aiHub.thinkingLow")}</option>
          <option value="medium">{t("aiHub.thinkingMedium")}</option>
          <option value="high">{t("aiHub.thinkingHigh")}</option>
        </Select>}
      </TianjiSettingRow>
      {toggleRow("planFirst", settings.agentPlanFirst === true, (value) => ({ agentPlanFirst: value }))}
      {toggleRow("suggest", settings.aiHubSuggest !== false, (value) => ({ aiHubSuggest: value }))}
    </> },
    { id: "window", group: "interaction", icon: Keyboard, keys: ["shortcut"], content:
      <TianjiSettingRow label={t("aiHub.shortcut")} hint={t("tianjiLayout.hints.shortcut")} wide>
        {({ labelId, hintId }) => <div className="tianji-shortcut-field"><div className="tianji-shortcut-controls">
          <input className="input-field" aria-labelledby={labelId} aria-describedby={hintId} value={shortcutDraft} disabled={shortcutBusy} spellCheck={false}
            onChange={(event) => { shortcutDirty.current = true; setShortcutDraft(event.target.value); setShortcutMessage(null); }}
            onKeyDown={(event) => { if (event.nativeEvent.isComposing || event.keyCode === 229) return; if (event.key === "Enter") { event.preventDefault(); void handleApplyShortcut(); } }} />
          <button type="button" className="btn btn-secondary" disabled={shortcutBusy || normalizeShortcut(shortcutDraft) === normalizeShortcut(settings.aiHubShortcut)} onClick={() => void handleApplyShortcut()}>
            {shortcutBusy && <Loader2 size={13} className="spin" />}{t(shortcutBusy ? "tianjiLayout.applying" : "tianjiLayout.apply")}
          </button></div>
          <p className={`tianji-field-feedback${shortcutMessage ? ` is-${shortcutMessage.type}` : ""}`} role="status">{shortcutMessage?.text || t("tianjiLayout.shortcutCurrent", { shortcut: settings.aiHubShortcut || DEFAULT_SHORTCUT })}</p>
        </div>}
      </TianjiSettingRow>
    },
    { id: "approval", group: "permissions", icon: ShieldCheck, keys: ["diffConfirm", "remembered"], content: <>
      {toggleRow("diffConfirm", settings.agentDiffConfirm === true, (value) => ({ agentDiffConfirm: value }))}
      <div className="setting-item tianji-remembered">
        <div className="tianji-remembered-heading"><div><h4>{t("aiHub.remembered")}<span className="tianji-count">{remembered.length}</span></h4><p>{t("tianjiLayout.rememberedHint")}</p></div>
          {remembered.length > 0 && <button type="button" className="tianji-text-button is-danger" onClick={() => void clearRemembered()}><Trash2 size={13}/>{t("aiHub.rememberedClear")}</button>}
        </div>
        {remembered.length === 0 ? <p className="tianji-empty-approvals"><ShieldCheck size={20}/>{t("aiHub.rememberedEmpty")}</p> :
          <details className="tianji-approval-list"><summary>{t("aiHub.rememberedListTitle", { n: remembered.length })}</summary>
            {remembered.map((entry) => <div className="tianji-approval-entry" key={`${entry.scope}|${entry.repo}|${entry.branch}|${entry.kind}`}>
              <div title={entry.repo || undefined}><span>{entry.scope === "global" ? t("aiHub.rememberedScopeGlobal") : entry.scope === "repo" ? t("aiHub.rememberedScopeRepo", { repo: shortRepoName(entry.repo) }) : t("aiHub.rememberedScopeBranch", { repo: shortRepoName(entry.repo), branch: entry.branch })}</span><code>{entry.kind}</code></div>
              <button className="tianji-text-button" type="button" aria-label={`${t("aiHub.rememberedRemove")} ${entry.kind}`} onClick={() => setSettings(withoutRemembered(useGlobalStore.getState().settings, entry))}>{t("aiHub.rememberedRemove")}</button>
            </div>)}
          </details>}
        <details className="tianji-setting-help"><summary>{t("tianjiLayout.scopeDetails")}</summary><p>{t("aiHub.rememberedScope")}</p></details>
      </div>
    </> },
    { id: "read", group: "capability", icon: Search, keys: ["parallelReads", "grepIgnore"], content: <>
      {toggleRow("parallelReads", settings.agentParallelReads !== false, (value) => ({ agentParallelReads: value }))}
      {toggleRow("grepIgnore", settings.agentGrepIgnore !== false, (value) => ({ agentGrepIgnore: value }))}
    </> },
    { id: "run", group: "capability", icon: Workflow, keys: ["retries", "subagents", "subagentWrite"], content: <>
      {toggleRow("retries", settings.agentRetries !== false, (value) => ({ agentRetries: value }))}
      {toggleRow("subagents", settings.agentSubagents === true, (value) => ({ agentSubagents: value }))}
      {toggleRow("subagentWrite", settings.agentSubagentWrite === true, (value) => ({ agentSubagentWrite: value }), settings.agentSubagents !== true)}
    </> },
    { id: "project", group: "capability", icon: FolderOpen, keys: ["harnessConfig"], content:
      <div className="tianji-project-config">
        <p>{harnessState === "loading" ? t("tianjiLayout.loading") : harnessState === "error" ? t("tianjiLayout.configError") : harnessConfig ? t("aiHub.harnessCounts", { skills: harnessConfig.skills.length, hooks: harnessConfig.hooks.length }) : t("aiHub.harnessHint")}</p>
        {harnessState === "error" && <button type="button" className="btn btn-secondary btn-small" onClick={() => setHarnessRetry((value) => value + 1)}>{t("tianjiLayout.retry")}</button>}
        {harnessConfig && <dl><dt>{t("tianjiLayout.projectSource")}</dt><dd>{harnessConfig.projectDir || "—"}</dd><dt>{t("tianjiLayout.globalSource")}</dt><dd>{harnessConfig.globalDir || "—"}</dd></dl>}
        <button type="button" className="tianji-text-button" onClick={() => openCapabilityCenter({ kind: "skill", returnTo: "settings/tianji" })}><Blocks size={14}/>{t("tianjiLayout.manageSkills")}<ArrowUpRight size={12}/></button>
      </div>
    },
    { id: "context", group: "budget", icon: SlidersHorizontal, keys: ["contextTokens", "resultCap"], content: <>
      <TianjiSettingRow label={t("aiHub.contextTokens")} hint={t("tianjiLayout.hints.contextTokens")} detail={t("aiHub.contextTokensHint")}>
        {({ labelId, hintId }) => <Select className="input-field" aria-labelledby={labelId} aria-describedby={hintId} value={String(settings.agentContextTokens ?? 0)} onValueChange={(value) => setSettings({ agentContextTokens: Number(value) })}>
          <option value="0">{t("aiHub.contextTokensAuto")}</option><option value="24000">24k</option><option value="48000">48k</option><option value="96000">96k</option>
        </Select>}
      </TianjiSettingRow>
      <TianjiSettingRow label={t("aiHub.resultCap")} hint={t("tianjiLayout.hints.resultCap")} detail={t("aiHub.resultCapHint")}>
        {({ labelId, hintId }) => <Select className="input-field" aria-labelledby={labelId} aria-describedby={hintId} value={String(settings.agentResultCap ?? 12000)} onValueChange={(value) => setSettings({ agentResultCap: Number(value) })}>
          <option value="6000">6k</option><option value="12000">12k</option><option value="24000">24k</option>
        </Select>}
      </TianjiSettingRow>
    </> },
    { id: "compat", group: "budget", icon: SlidersHorizontal, keys: ["anthropicStream", "freshContext"], content: <>
      {toggleRow("anthropicStream", settings.agentAnthropicStream !== false, (value) => ({ agentAnthropicStream: value }))}
      {toggleRow("freshContext", settings.agentFreshContext !== false, (value) => ({ agentFreshContext: value }))}
    </> },
  ];
  const terms = query.toLocaleLowerCase().trim().split(/\s+/).filter(Boolean);
  const matches = (section: typeof sections[number]) => {
    const text = [t(`tianjiLayout.sections.${section.id}.title`), t(`tianjiLayout.sections.${section.id}.description`), ...section.keys.flatMap((key) => [t(`aiHub.${key}`), t(`aiHub.${key}Hint`), t(`tianjiLayout.hints.${key}`, { defaultValue: "" })])].join(" ").toLocaleLowerCase();
    return terms.every((term) => text.includes(term));
  };
  const visibleSections = sections.filter((section) => terms.length ? matches(section) : section.group === hubGroup);
  const showNet = terms.length ? matchingNetGroups(query, t).length > 0 : hubGroup === "net";
  const searchCount = visibleSections.length + (showNet ? matchingNetGroups(query, t).length : 0);
  return <div className="tianji-settings">
    <header className="tianji-settings-header">
      <div><h2>{t("tabs.hub")}</h2><p>{t("tianjiLayout.subtitle")}</p></div>
      <span className="tianji-save-note"><CheckCircle2 size={13}/>{t("tianjiLayout.autoSave")}</span>
    </header>
    <div className="tianji-settings-toolbar">
      <div className="tianji-settings-tabs" role="tablist" aria-label={t("tabs.hub")}>
        {GROUPS.map(({ id, icon: Icon }, index) => <button key={id} type="button" role="tab" id={`tianji-tab-${id}`} aria-controls="tianji-settings-content" aria-selected={hubGroup === id && !terms.length} tabIndex={hubGroup === id ? 0 : -1} className={hubGroup === id && !terms.length ? "is-active" : ""}
          onClick={() => { setHubGroup(id); setQuery(""); }} onKeyDown={(event) => {
            const next = event.key === "ArrowRight" ? (index + 1) % GROUPS.length : event.key === "ArrowLeft" ? (index + GROUPS.length - 1) % GROUPS.length : event.key === "Home" ? 0 : event.key === "End" ? GROUPS.length - 1 : -1;
            if (next < 0) return; event.preventDefault(); setHubGroup(GROUPS[next].id); setQuery(""); document.getElementById(`tianji-tab-${GROUPS[next].id}`)?.focus();
          }}><Icon size={14}/><span>{t(`tianjiLayout.groups.${id}`)}</span></button>)}
      </div>
      <div className="tianji-settings-search"><Search size={14}/><input ref={searchRef} type="search" aria-label={t("tianjiLayout.search")} placeholder={t("tianjiLayout.searchPlaceholder")} value={query} onChange={(event) => setQuery(event.target.value)} onKeyDown={(event) => { if (event.key === "Escape") { event.stopPropagation(); setQuery(""); } }}/>{query && <button type="button" aria-label={t("tianjiLayout.clearSearch")} onClick={() => { setQuery(""); searchRef.current?.focus(); }}><X size={13}/></button>}</div>
    </div>
    {terms.length > 0 && <p className="tianji-search-result" role="status">{t("tianjiLayout.searchResults", { count: searchCount })}</p>}
    <div id="tianji-settings-content" role={terms.length ? "region" : "tabpanel"} aria-label={terms.length ? t("tianjiLayout.search") : t(`tianjiLayout.groups.${hubGroup}`)} className="tianji-settings-content">
      <div className={`tianji-settings-grid${terms.length ? " is-searching" : ""}`}>
        {sections.map((section) => <div key={section.id} className={`tianji-section-slot is-${section.id}`} hidden={!visibleSections.includes(section)}>
          <TianjiSettingsSection title={t(`tianjiLayout.sections.${section.id}.title`)} description={t(`tianjiLayout.sections.${section.id}.description`)} icon={section.icon}>{section.content}</TianjiSettingsSection>
        </div>)}
      </div>
      <div hidden={!showNet}><NetExtensionPanel active={active && showNet} searchQuery={query} /></div>
      {terms.length > 0 && searchCount === 0 && <div className="tianji-search-empty"><Search size={24}/><h3>{t("tianjiLayout.noResults")}</h3><p>{t("tianjiLayout.noResultsHint")}</p><button className="btn btn-secondary" onClick={() => { setQuery(""); searchRef.current?.focus(); }}>{t("tianjiLayout.clearSearch")}</button></div>}
    </div>
    {message && <div className={`toast toast-${message.type}`} role="status"><span className="toast-icon">{message.type === "success" ? <Check size={16}/> : <XCircle size={16}/>}</span><span className="toast-text">{message.text}</span></div>}
    {profileOpen && <ProfileModal custom={settings.aiHubProfiles || []} onChange={(next) => setSettings({ aiHubProfiles: next })} onClose={() => setProfileOpen(false)} />}
  </div>;
}
