import { openMainTab, pageAiHubSession } from "../core/store/invocations";
import { useCallback, useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { useGlobalStore, MAX_AI_HUB_SESSIONS } from "../core/store";
import type { AIModelConfig, AiHubSession, AiHubTurn } from "../core/types";
import { bootApp } from "../core/boot";
import { readStoredString, writeStoredString } from "../core/localState";
import { TIANJI_SETTINGS_ROUTE } from "../lib/navStructure";
import { applyDocumentTheme } from "../lib/theme";
import { PET_TRACK_EVENT } from "../lib/petSkins";
import { findVisionModel, resolveFallbackModel, resolveSceneModel } from "../lib/aiSceneModels";
import { DEVTOOLS_TOOL_KEY } from "./DevTools";
import {
  addAttachmentPaths,
  canAddAttachment,
  makeAttachment,
  type AttachmentIssue,
} from "../lib/askAttachments";
import AskPanel from "./aiHub/AskPanel";
import AiHubHeader, { type AiHubMode } from "./aiHub/AiHubHeader";
import AttachmentBar from "./aiHub/AttachmentBar";
import ContextSettings from "./aiHub/ContextSettings";
import ParamModal from "./aiHub/ParamModal";

import QuickSelect from "./aiHub/QuickSelect";
import SessionHistory from "./aiHub/SessionHistory";
import AiHubSidebarRail from "./aiHub/AiHubSidebarRail";
import ToolsPanel from "./aiHub/ToolsPanel";
import { useNextSuggestion } from "./aiHub/useNextSuggestion";
import { DEFAULT_CHIPS } from "./aiHub/config";
import { routeQuestion } from "./aiHub/route";
import { findProfile } from "../lib/aiHubProfiles";
import { openSuggestions, type InstalledApp, type OpenSuggestion } from "./aiHub/localActions";
import { GIT_SUBTAB_KEY } from "./GitManager";
import type { RouteOverride } from "./aiHub/route";
import { useAskContext } from "./aiHub/useAskContext";
import { useAskEvents } from "./aiHub/useAskEvents";
import { composerDraftKey, type DraftSlot } from "./aiHub/composerDrafts";
import { useComposerDrafts } from "./aiHub/useComposerDrafts";
import { useStarterScope } from "./aiHub/useStarterScope";
import { useAskSessions } from "./aiHub/useAskSessions";
import { useAgentTask, type InterruptedTask } from "./aiHub/useAgentTask";
import { useAskSnippets } from "./aiHub/useAskSnippets";
import { useHarnessComposer, type HarnessCommand, type HarnessSkillItem } from "./aiHub/useHarnessComposer";
import {
  HARNESS_MODES, effectiveTaskMode, modeRoute,
  type HarnessMode, type HarnessTrack,
} from "./aiHub/harness";
import { AGENT_PERMISSIONS, useAskStream, type AgentPermission } from "./aiHub/useAskStream";
import { useConfirm, useConfirmChoice } from "./ConfirmModal";
import { COMPUTER_TOOL_NAMES } from "./aiHub/AgentActivity";
import { DAILY_STYLES, type DailyStyle } from "./aiHub/dailyReport";
import { useRepoFocus } from "./aiHub/useRepoFocus";
import { useAnswerActions } from "./aiHub/useAnswerActions";
import {
  hideAiHub as hide, useModeHotkeys, useResizingBodyClass, useTimedFlag, useWindowBounds,
} from "./aiHub/useAiHubWindow";

type QaTurn = AiHubTurn;

const PINNED_KEY = "qa-pinned";
const PERMISSION_KEY = "qa-permission";
/** Set once the user stopped wanting to be asked before hiding a running round. */
/**
 * 一个仓库最多记住几个分支的「以后都允许」：来回切过的旧分支不该一直堆在设置里。
 * 只按写入顺序回收（对象键序），不额外存时间戳。
 */
const MAX_REMEMBERED_BRANCHES = 5;

/**
 * 分支层只留最近用过的 N 个分支，当前分支排在最后（＝最近一次）。
 * 键序没变时返回原对象，避免无谓的重渲染。
 */
function pruneRememberedBranches(
  perRepo: Record<string, string[]>,
  current: string,
): Record<string, string[]> {
  const names = Object.keys(perRepo);
  const kept = names.filter((name) => name !== current).slice(-(MAX_REMEMBERED_BRANCHES - 1));
  const order = [...kept, current];
  if (order.length === names.length && order.every((name, i) => names[i] === name)) return perRepo;
  const next: Record<string, string[]> = {};
  for (const name of kept) next[name] = perRepo[name];
  next[current] = perRepo[current];
  return next;
}

const CLOSE_ACK_KEY = "qa-close-ack";
/** Set once the user confirmed what 完全权限 means; later switches don't ask again.
    v2: the level now reaches the whole machine, so earlier acks must see the new warning. */
const FULL_ACK_KEY = "qa-full-ack-v2";
/** Set once the user agreed to screenshots going to the model provider. */
const COMPUTER_ACK_KEY = "qa-computer-ack";
/** Ctrl+. cycles these; 完全权限 is only reachable from the menu. */
const HOTKEY_CYCLE: AgentPermission[] = ["read", "workspace", "review"];
const DAILY_STYLE_KEY = "qa-daily-style";
const INSTALLED_TTL_MS = 10 * 60 * 1000;

function readDailyStyle(): DailyStyle {
  const stored = localStorage.getItem(DAILY_STYLE_KEY) as DailyStyle | null;
  return stored && DAILY_STYLES.includes(stored) ? stored : "chat";
}

/** Stored level; the pre-levels agent switch (`qa-agent=1`) becomes 编辑权限. */
function readPermission(): AgentPermission {
  const stored = localStorage.getItem(PERMISSION_KEY) as AgentPermission | null;
  if (stored && AGENT_PERMISSIONS.includes(stored)) return stored;
  return localStorage.getItem("qa-agent") === "1" ? "workspace" : "read";
}

function AiHubApp() {
  const { t, i18n } = useTranslation("aihub");
  const settings = useGlobalStore((s) => s.settings);
  const setSettings = useGlobalStore((s) => s.setSettings);
  const invokeGenerateText = useGlobalStore((s) => s.invokeGenerateText);
  const aiModels = useGlobalStore((s) => s.aiModels);
  const mcpServers = useGlobalStore((s) => s.mcpServers);
  const invokeLaunchApp = useGlobalStore((s) => s.invokeLaunchApp);
  const invokeScanDesktopApps = useGlobalStore((s) => s.invokeScanDesktopApps);
  // Start Menu / Desktop programs for "打开 …"; rescanned on show once the list is stale.
  const [installedApps, setInstalledApps] = useState<InstalledApp[]>([]);
  const installedScanAt = useRef(0);
  const refreshInstalledApps = useCallback(() => {
    if (installedScanAt.current && Date.now() - installedScanAt.current < INSTALLED_TTL_MS) return;
    installedScanAt.current = Date.now();
    invokeScanDesktopApps()
      .then((list) => setInstalledApps(list.map((app) => ({ name: app.display_name, path: app.exe_path }))))
      .catch(() => {
        installedScanAt.current = 0;
      });
  }, [invokeScanDesktopApps]);
  useEffect(() => refreshInstalledApps(), [refreshInstalledApps]);
  const invokePickSourceFile = useGlobalStore((s) => s.invokePickSourceFile);
  const invokeReadTextFile = useGlobalStore((s) => s.invokeReadTextFile);
  const invokeReadClipboardFiles = useGlobalStore((s) => s.invokeReadClipboardFiles);
  const invokeReadImageFile = useGlobalStore((s) => s.invokeReadImageFile);
  const invokeReadDocumentFile = useGlobalStore((s) => s.invokeReadDocumentFile);
  const invokeOcrImageFile = useGlobalStore((s) => s.invokeOcrImageFile);
  const invokeSetAiHubPinned = useGlobalStore((s) => s.invokeSetAiHubPinned);

  const [ready, setReady] = useState(false);
  const [pinned, setPinned] = useState(() => localStorage.getItem(PINNED_KEY) === "1");
  const [permission, setPermission] = useState<AgentPermission>(readPermission);
  /** 日报格式：无 UI 切换后沿用上次存档，默认群聊式；打「日报」或点空态芯片仍走专用管线。 */
  const [dailyStyle] = useState<DailyStyle>(readDailyStyle);
  useEffect(() => {
    localStorage.setItem(PINNED_KEY, pinned ? "1" : "0");
    void invokeSetAiHubPinned(pinned).catch(() => {});
  }, [pinned, invokeSetAiHubPinned]);
  const togglePinned = () => setPinned((v) => !v);
  const [mode, setMode] = useState<AiHubMode>("ask");
  /** 工具箱进过一次就挂着，切回 AI 助手只隐藏——输入框 / 查询结果别丢。 */
  const [toolsMounted, setToolsMounted] = useState(false);
  useEffect(() => {
    if (mode === "tools") setToolsMounted(true);
  }, [mode]);
  /** Drop events arrive from the window level, where `mode` is not in scope. */
  const modeRef = useRef<AiHubMode>("ask");
  modeRef.current = mode;
  const [modelId, setModelId] = useState<string>("");
  /** 钉住的任务模式：undefined / "code" = 自动（不收窄工具，路由交给自动判断）。
      平时不需要选；想限定场景用 `/mode` 钉住，输入框上方会出现可解除的 chip。 */
  const pinnedMode: HarnessMode | null =
    settings.aiHubTaskMode &&
    settings.aiHubTaskMode !== "code" &&
    HARNESS_MODES.includes(settings.aiHubTaskMode as HarnessMode)
      ? (settings.aiHubTaskMode as HarnessMode)
      : null;
  /** Code | Work 产品轨；与任务模式正交，Work 未钉住时默认按 doc 收窄。 */
  const track: HarnessTrack = settings.aiHubTrack === "work" ? "work" : "code";
  const runMode = effectiveTaskMode(pinnedMode, track);
  /** 项目 + 全局技能（只取名字与说明做补全；正文由后端按 `/skill:name` 注入）。 */
  const [harnessSkills, setHarnessSkills] = useState<HarnessSkillItem[]>([]);
  /** Files are being dragged over the window (ask tab only). */
  const [dropHint, setDropHint] = useState(false);
  // Work 轨默认弱化 git/dirty，除非用户显式改过 chips。
  const chips = settings.aiHubChips ?? (track === "work"
    ? { workspace: true, git: false, dirty: false }
    : DEFAULT_CHIPS);
  /** Which popover is open — only one at a time (mutual exclusion). */
  const [openPop, setOpenPop] = useState<null | "model" | "focus" | "permission">(null);
  const activeProfile = useMemo(
    () => findProfile(settings.aiHubProfileId, settings.aiHubProfiles),
    [settings.aiHubProfileId, settings.aiHubProfiles],
  );
  /** Composer pill override for the next send only; "auto" = routeQuestion decides. */
  const [routeOverride, setRouteOverride] = useState<RouteOverride>("auto");
  /** Write-capable levels always work on the project; read-only follows the auto route. */
  // 钉住优先；否则 Work 轨按 doc 走项目路由；未钉住的 Code 轨维持原判断。
  const effectiveOverride: RouteOverride = pinnedMode
    ? modeRoute(pinnedMode)
    : track === "work"
      ? "project"
      : permission === "read"
        ? routeOverride
        : "project";
  const [ctxOpen, setCtxOpen] = useState(false);
  /** Persisted-session id the current chat belongs to (null = fresh chat). */
  const sessionOpenGeneration = useRef(0);
  const [activeSessionId, setActiveSessionId] = useState<string | null>(null);
  const [historyOpen, setHistoryOpen] = useState(() => {
    const saved = readStoredString("qa-sidebar-open");
    return window.innerWidth >= 900 && saved !== "0";
  });
  const closeSidebarOnNarrow = () => {
    if (window.innerWidth < 900) setHistoryOpen(false);
  };
  /** Inline rename state: which session + draft title. */
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  /** Text currently selected inside the answer area (for quote follow-up). */
  const [selectedText, setSelectedText] = useState("");
  /** Brief floating notice: an action refused mid-answer, or a level change for the next message. */
  const [hintOn, flashHint] = useTimedFlag(2500);
  const [hintText, setHintText] = useState("");
  const showHint = (text: string) => {
    setHintText(text);
    flashHint();
  };
  const flashBusyHint = () => showHint(t("busyHint"));
  const confirm = useConfirm();
  const confirmChoice = useConfirmChoice();
  /** Esc dismissed the open-suggestion list; typing brings it back. */
  const [openDismissed, setOpenDismissed] = useState(false);
  const inputRef = useRef<HTMLTextAreaElement | null>(null);

  // `stream` is declared below; the error callback only runs later, from a click.
  const repo = useRepoFocus({
    single: permission !== "read",
    onError: (msg) => stream.setError(msg),
    onNotice: showHint,
  });

  const ctx = useAskContext(chips, repo.resolvedFocus, repo.agentRoot);
  const starterScope = useStarterScope(repo.agentRoot, repo.resolvedFocus);
  const drafts = useComposerDrafts(composerDraftKey(activeSessionId, repo.agentRoot), () => showHint(t("composer.draftSaveFailed")));
  const { text: input, attachments, attachmentNotice } = drafts.current;
  const setInput = drafts.setText;
  const [visionBlock, setVisionBlock] = useState<DraftSlot | null>(null);

  const models = aiModels as AIModelConfig[];
  const selectedModel = useMemo(() => {
    return resolveSceneModel("aiHub", models, settings.aiSceneModels, modelId || null) ?? undefined;
  }, [models, modelId, settings.aiSceneModels]);
  // 主模型整轮失败（连不上 / 4xx / 5xx / 空回答）时的备胎：同协议的另一个可用模型
  const fallbackModel = useMemo(
    () => resolveFallbackModel(selectedModel, models),
    [models, selectedModel]
  );

  // 审批记忆 / diff 确认按仓库覆盖：选了仓库就优先用该仓库的值，否则用全局。
  const agentRoot = repo.agentRoot?.trim() || "";
  // 审批记忆再细到分支：选了仓库就问一次当前分支（非 git 目录 / detached HEAD 当没有分支）
  const invokeGitCurrentBranch = useGlobalStore((s) => s.invokeGitCurrentBranch);
  const [branchByRepo, setBranchByRepo] = useState<Record<string, string>>({});
  /** 上一次真正问分支的时间：焦点来回切会连着触发，1.5 秒内只问一次。 */
  const branchRefreshAt = useRef(0);
  const refreshAgentBranch = useCallback(
    (force = false) => {
      if (!agentRoot) return;
      const now = Date.now();
      // 轮次结束那条要 force：下一问必须带上最新分支，不能被节流吞掉。
      if (!force && now - branchRefreshAt.current < 1500) return;
      branchRefreshAt.current = now;
      void invokeGitCurrentBranch(agentRoot)
        .then((branch) => {
          const name = branch && branch !== "HEAD" ? branch : "";
          setBranchByRepo((prev) => (prev[agentRoot] === name ? prev : { ...prev, [agentRoot]: name }));
        })
        // 非 git 目录 / detached HEAD：清掉这个仓库的分支名，别沿用切走前的那个。
        .catch(() => setBranchByRepo((prev) => (prev[agentRoot] === "" ? prev : { ...prev, [agentRoot]: "" })));
    },
    [agentRoot, invokeGitCurrentBranch],
  );
  useEffect(() => {
    refreshAgentBranch();
    // 切分支一般发生在这个窗口外面（Git 页 / 终端 / 代理自己 checkout）：
    // 窗口重新拿到焦点时重问一次，别让分支级记忆沿用上一个分支。
    const onFocus = () => refreshAgentBranch();
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [refreshAgentBranch]);
  const agentBranch = agentRoot ? branchByRepo[agentRoot] || "" : "";
  // 同一类可能同时出现在全局与分支层，去重后再下发（后端只做 contains，重复没有意义）。
  const agentAlwaysAllow = [
    ...new Set([
      ...(settings.agentAlwaysAllow || []),
      ...(agentRoot ? settings.agentAlwaysAllowByRepo?.[agentRoot] || [] : []),
      ...(agentRoot && agentBranch ? settings.agentAlwaysAllowByBranch?.[agentRoot]?.[agentBranch] || [] : []),
    ]),
  ];
  const diffConfirmFor = (repoPath: string) =>
    (repoPath ? settings.agentDiffConfirmByRepo?.[repoPath] : undefined) ?? settings.agentDiffConfirm === true;
  const agentDiffConfirm = diffConfirmFor(agentRoot);

  // stream <-> sessions reference each other's callbacks; bridge via ref.
  const persistRef = useRef<(id: string, revision: number, from: number, turns: QaTurn[]) => Promise<number>>(async () => {
    throw new Error("Session store unavailable");
  });
  const ensureSessionRef = useRef<(question: string) => Promise<string>>(async () => {
    throw new Error("Session store unavailable");
  });
  const { task: agentTask, interruptedTasks } = useAgentTask(activeSessionId);
  const stream = useAskStream({
    selectedModel,
    fallbackModel,
    captureDraft: drafts.capture,
    consumeDraft: drafts.consume,
    restoreDraft: drafts.restore,
    onUnsupportedImages: () => {
      setVisionBlock(drafts.currentSlot());
      stream.setError(t("attach.visionRequired"));
    },
    confirmComputer: permission === "full" && selectedModel?.vision ? confirmComputerAck : undefined,
    setSelectedText,
    getContext: ctx.getContext,
    collectDailyBrief: ctx.collectDailyBrief,
    routeOverride: effectiveOverride,
    dailyStyle,
    onSent: () => {
      // Pill override is one-shot.
      setRouteOverride("auto");
    },
    onInvalidateContext: ctx.invalidateContext,
    // 用户点了「以后都允许」：把这一类 action_kind 记进设置，下一次提问直接带上。
    // 记在最细的已知范围：有分支 → 仓库+分支；只有仓库 → 仓库；都没有 → 全局。
    onRememberKind: (kind, repoPath) => {
      if (!kind) return;
      const key = repoPath?.trim();
      const branch = key ? branchByRepo[key] || "" : "";
      if (key && branch) {
        const byBranch = settings.agentAlwaysAllowByBranch || {};
        const perRepo = byBranch[key] || {};
        const list = perRepo[branch] || [];
        if (list.includes(kind)) return;
        setSettings({
          agentAlwaysAllowByBranch: {
            ...byBranch,
            [key]: pruneRememberedBranches({ ...perRepo, [branch]: [...list, kind].slice(-20) }, branch),
          },
        });
      } else if (key) {
        const byRepo = settings.agentAlwaysAllowByRepo || {};
        const list = byRepo[key] || [];
        if (list.includes(kind)) return;
        setSettings({ agentAlwaysAllowByRepo: { ...byRepo, [key]: [...list, kind].slice(-20) } });
      } else {
        const list = settings.agentAlwaysAllow || [];
        if (list.includes(kind)) return;
        setSettings({ agentAlwaysAllow: [...list, kind].slice(-20) });
      }
    },
    persistTurns: (...args) => persistRef.current(...args),
    ensureSession: (question) => ensureSessionRef.current(question),
    onSessionCreated: (id, slot) => {
      drafts.promote(slot, id);
      setActiveSessionId(id);
    },
    checkpointEnabled: track === "code",
    profileSystemRole: activeProfile?.systemRole,
    profileTemperature: activeProfile?.temperature,
    agent: {
      permission,
      vision: Boolean(selectedModel?.vision),
      diffConfirm: diffConfirmFor,
      alwaysAllow: agentAlwaysAllow,
      webAllow: settings.agentWebAllow || [],
      webTier: settings.agentWebTier || "allowlist",
      webSearchProvider: settings.agentWebSearchProvider || "",
      webSearchKey: settings.agentWebSearchKey || "",
      subagents: settings.agentSubagents === true,
      subagentWrite: settings.agentSubagentWrite === true,
      parallelReads: settings.agentParallelReads !== false,
      retries: settings.agentRetries !== false,
      grepIgnore: settings.agentGrepIgnore !== false,
      planFirst: settings.agentPlanFirst === true,
      thinkingMode: settings.agentThinkingMode || "auto",
      contextTokens: settings.agentContextTokens,
      resultCap: settings.agentResultCap,
      anthropicStream: settings.agentAnthropicStream !== false,
      mcpEnabled: settings.agentMcpEnabled !== false,
      repoPath: repo.agentRoot,
      services: repo.agentServices,
      // 只送启用的、填全了的：后端每轮会去列一次工具，烂配置只会浪费一轮的等待
      mcp: mcpServers
        .filter((s) => s.enabled && s.name.trim() && s.command.trim())
        .map((s) => ({ name: s.name.trim(), command: s.command.trim(), args: s.args || "" })),
      mode: runMode,
    },
  });
  const invokeHarnessConfig = useGlobalStore((s) => s.invokeHarnessConfig);
  useEffect(() => {
    const root = repo.agentRoot;
    const refresh = () => { void invokeHarnessConfig(root || "")
      .then((config) => setHarnessSkills(config.skills))
      .catch(() => setHarnessSkills([])); };
    refresh();
    const reload = () => { void useGlobalStore.getState().loadMcpServers().catch(() => {}); refresh(); };
    let disposed=false;let unlisten:(()=>void)|undefined;
    void listen("capability-resources-changed",reload).then(off=>{if(disposed)off();else unlisten=off;},()=>{});
    window.addEventListener("focus",reload);
    return()=>{disposed=true;unlisten?.();window.removeEventListener("focus",reload);};
  }, [repo.agentRoot, invokeHarnessConfig]);
  // 代理自己 `git checkout` 完，这一轮就结束了而窗口焦点没变；跑完再问一次分支，
  // 免得下一问还带着旧分支的「以后都允许」。
  const agentWasBusy = useRef(false);
  useEffect(() => {
    if (agentWasBusy.current && !stream.busy) refreshAgentBranch(true);
    agentWasBusy.current = stream.busy;
  }, [stream.busy, refreshAgentBranch]);
  const sessions = useAskSessions({
    activeSessionId,
    setActiveSessionId,
    setError: stream.setError,
    onNotice: showHint,
    onRemoved: drafts.removeSessions,
    onRemovedActive: stream.resetChat,
    flushTranscript: stream.flushTranscript,
    scope: { root: repo.agentRoot, focus: repo.focusedRepos.length ? repo.focusedRepos : repo.agentRoot ? [repo.agentRoot] : [], track },
  });
  persistRef.current = sessions.persistTurns;
  ensureSessionRef.current = sessions.ensureSession;
  const resumeAgentTask = (task: InterruptedTask) => {
    if (!activeSessionId) return;
    void stream.send(t("task.resumeMessage"), undefined, {
      mode: "project", attachments: [], resume: { ...task, sessionId: activeSessionId },
    });
  };

  const answers = useAnswerActions({
    history: stream.history,
    setError: stream.setError,
    setInput,
    inputRef,
    selectedText,
    setSelectedText,
    exportSession: sessions.exportActiveSession,
  });

  const snippets = useAskSnippets({ setInput, inputRef });
  const setComposerInput = (updater: string | ((prev: string) => string)) => {
    setInput((prev) => {
      const next = typeof updater === "function" ? updater(prev) : updater;
      // Defer so slash sync sees the committed value after this setState.
      queueMicrotask(() => snippets.syncSlashFromInput(next));
      return next;
    });
  };
  /** 切任务模式：`/mode` 二级清单与钉住 chip 共用；null = 解除钉住回到自动。 */
  const changeTaskMode = useCallback(
    (next: HarnessMode | null) => {
      setSettings({ aiHubTaskMode: next ?? undefined });
      showHint(
        next ? t("mode.switched", { mode: t(`mode.${next}`) }) : t("mode.unpinned"),
      );
    },
    [setSettings, t],
  );
  /** 内置命令：只放真能执行的动作，别让面板里出现点了没反应的条目。 */
  const compactSession = async (focus: string) => {
    if (stream.busy) return;
    const result = await stream.compact(focus);
    if (result) showHint(t(result.compacted ? "context.compacted" : "context.nothing"));
  };
  const harnessCommands = useMemo<HarnessCommand[]>(
    () => [
      { id: "clear", label: t("palette.clear"), hint: t("palette.clearHint"), run: () => startNewChat() },
      { id: "compact", label: t("context.command"), hint: t("context.commandHint"), run: () => void compactSession("") },
      {
        id: "plan",
        label: t("palette.plan"),
        hint: t("palette.planHint"),
        run: () => setSettings({ agentPlanFirst: settings.agentPlanFirst !== true }),
      },
      {
        id: "mode",
        label: t("palette.mode"),
        hint: pinnedMode ? t(`mode.${pinnedMode}`) : t("mode.auto"),
        // 展开二级清单而不是盲切：自动 + 五种场景一次看全，当前选择带勾
        options: [
          {
            kind: "option" as const,
            id: "auto",
            label: t("mode.auto"),
            hint: t("mode.autoDesc"),
            checked: !pinnedMode,
            run: () => changeTaskMode(null),
          },
          ...HARNESS_MODES.filter((item) => item !== "code").map((item) => ({
            kind: "option" as const,
            id: item,
            label: t(`mode.${item}`),
            hint: t(`mode.${item}Desc`),
            checked: item === pinnedMode,
            run: () => changeTaskMode(item),
          })),
        ],
      },
    ],
    [t, stream, settings.agentPlanFirst, pinnedMode, setSettings, changeTaskMode],
  );
  const palette = useHarnessComposer({
    input,
    setInput: setComposerInput,
    root: repo.agentRoot,
    skills: harnessSkills,
    commands: harnessCommands,
    snippets: snippets.snippetChoices,
    slashOpen: snippets.snippetOpen && snippets.slashMode,
    slashQueryText: snippets.snippetQuery,
    onPickSnippet: snippets.pickSnippet,
    // `@` 选中的文件走附件（同一套限额与可删除 chip），不再另开一条上下文通道。
    onRef: (path) => void attachDroppedFiles([path]),
  });

  // LLM 预测不合格/失败时的确定性候选：从上一问的关键词直接给高置信建议
  const buildFallbackSuggestion = useCallback((): string | null => {
    const q =
      [...stream.history].reverse().find((x) => x.role === "user" && !x.digest)?.content || "";
    if (/未提交|有什么改动|哪些改动|哪些文件|改了什么|提交了什么|什么变更|git status/i.test(q)) {
      return t("suggestDirty");
    }
    return null;
  }, [stream.history, t]);

  const { suggestion: nextSuggestion, dismiss: dismissSuggestion } = useNextSuggestion({
    model: selectedModel,
    turns: stream.history,
    busy: stream.busy,
    enabled: settings.aiHubSuggest !== false,
    track,
    generate: invokeGenerateText,
    fallback: buildFallbackSuggestion,
  });

  useAskEvents({
    setSettings,
    getContext: ctx.getContext,
    invalidateContext: ctx.invalidateContext,
    setInput,
    inputRef,
    closePopovers: () => {
      snippets.setSnippetOpen(false);
      snippets.setParamTarget(null);
      setOpenPop(null);
      // Text arriving from snippets/browser must land in the visible ask view,
      // never into the hidden input while the tools panel is up.
      setMode("ask");
    },
    // Legacy prefill payloads may still carry a task string — ignore it.
    onPrefillTask: () => {
      setMode("ask");
    },
  });

  const deferredInput = useDeferredValue(input);
  const routePreview = useMemo(
    () =>
      routeQuestion({
        question: deferredInput,
        lastMode: stream.lastModeRef.current,
        override: effectiveOverride,
      }),
    // lastModeRef changes only on send, which also re-renders via `answer`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [deferredInput, effectiveOverride, stream.answer, stream.history.length],
  );
  const contextIncluded = routePreview.mode === "project";
  /** Summary toggle: override the auto decision for the next message, or go back to auto. */
  const toggleInclude = () => {
    if (permission !== "read") return;
    setRouteOverride((cur) => (cur !== "auto" ? "auto" : contextIncluded ? "chat" : "project"));
  };
  const includeTip = (() => {
    const name = repo.projectLabel || t("ctx.noRepo");
    if (permission !== "read") return t("ctx.includeLocked", { name });
    const state = contextIncluded ? t("ctx.includeOn", { name }) : t("ctx.includeOff");
    return `${state} · ${t(`route.reason.${routePreview.reason}`)}`;
  })();

  /** Level for the next message. Mid-answer is fine: the running round keeps its own. */
  const changePermission = async (next: AgentPermission) => {
    if (next === permission) return;
    if (next === "full" && localStorage.getItem(FULL_ACK_KEY) !== "1") {
      const ok = await confirm({
        title: t("permission.fullConfirmTitle"),
        message: t("permission.fullConfirmBody"),
        warning: t("permission.fullConfirmWarn"),
        confirmText: t("permission.fullConfirmOk"),
        icon: "warning",
      });
      if (!ok) return;
      localStorage.setItem(FULL_ACK_KEY, "1");
    }
    setPermission(next);
    localStorage.setItem(PERMISSION_KEY, next);
    if (stream.busy) showHint(t("permission.nextAs", { name: t(`permission.${next}`) }));
  };

  const setChip = (key: keyof typeof chips, value: boolean) => {
    setSettings({
      aiHubChips: { ...chips, [key]: value },
    });
  };

  useEffect(() => {
    let cancelled = false;
    bootApp().then(() => {
      if (cancelled) return;
      // Load repos + workspaces so dirty/workspace chips have data.
      void useGlobalStore.getState().loadRecentProjects();
      void useGlobalStore.getState().loadWorkspaces();
      setReady(true);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    applyDocumentTheme(settings.theme);
    if (settings.language && i18n.language !== settings.language) {
      void i18n.changeLanguage(settings.language);
    }
  }, [settings.theme, settings.language, i18n]);

  useEffect(() => {
    if (!modelId && selectedModel) setModelId(selectedModel.id);
  }, [modelId, selectedModel]);

  const attachmentMessage = ({ name, reason, detail }: AttachmentIssue) => {
    if (reason === "type") return t("attach.notText", { name });
    if (reason === "read") return t("attach.readFailed", { name, detail });
    const keys = { count: "tooMany", size: "tooLarge", empty: "empty", truncated: "truncated" } as const;
    return t("attach.fileNotice", { name, reason: t(`attach.${keys[reason]}`) });
  };
  const setAttachmentNotice = (slot: DraftSlot, attachmentNotice?: string) => {
    drafts.update(slot, (draft) => ({ ...draft, attachmentNotice }));
  };
  const readAttachmentPaths = async (paths: string[], slot: DraftSlot) => {
    const issues = await addAttachmentPaths(paths, () => slot.value.attachments, (file) => {
      drafts.update(slot, (draft) => ({ ...draft, attachments: [...draft.attachments, file] }));
    }, {
      image: invokeReadImageFile,
      text: invokeReadTextFile,
      document: invokeReadDocumentFile,
    });
    setAttachmentNotice(slot, issues.length ? issues.map(attachmentMessage).join("\n") : undefined);
  };
  const attachDroppedFiles = (paths: string[], slot = drafts.currentSlot()) =>
    drafts.loadAttachments(slot, () => readAttachmentPaths(paths, slot));

  /** OCR replaces the original chip only if it still exists and the text fits. */
  const ocrAttachment = async (id: string) => {
    const slot = drafts.currentSlot();
    const target = slot.value.attachments.find((file) => file.id === id);
    if (!target?.image || !target.path) {
      setAttachmentNotice(slot, t("attach.ocrNoPath"));
      return;
    }
    setAttachmentNotice(slot, t("attach.ocrRunning"));
    try {
      const text = await invokeOcrImageFile(target.path);
      const current = slot.value.attachments;
      if (!current.some((file) => file.id === id)) return;
      if (!text.trim()) {
        setAttachmentNotice(slot, t("attach.ocrEmpty"));
        return;
      }
      const replacement = makeAttachment(`${target.name}.txt`, text);
      const capacity = canAddAttachment(current.filter((file) => file.id !== id), replacement);
      if (!capacity.ok) {
        setAttachmentNotice(slot, attachmentMessage({ name: replacement.name, reason: capacity.reason }));
        return;
      }
      drafts.update(slot, (draft) => ({
        ...draft,
        attachments: draft.attachments.map((file) => file.id === id ? replacement : file),
        attachmentNotice: t(replacement.truncated ? "attach.truncated" : "attach.ocrDone"),
      }));
      if (drafts.currentSlot() === slot && !slot.value.attachments.some((file) => file.image)) {
        setVisionBlock(null);
        stream.setError((error) => error === t("attach.visionRequired") ? null : error);
      }
    } catch (error) {
      setAttachmentNotice(slot, attachmentMessage({ name: target.name, reason: "read", detail: String(error) }));
    }
  };

  const addAttachmentFromFile = () => {
    const slot = drafts.currentSlot();
    return drafts.loadAttachments(slot, async () => {
      try {
        const path = await invokePickSourceFile(t("attach.pickTitle"));
        if (path) await readAttachmentPaths([path], slot);
      } catch (error) {
        const message = String(error);
        if (!message.includes("已取消") && !message.toLowerCase().includes("cancel")) setAttachmentNotice(slot, message);
      }
    });
  };

  // Native clipboard file paths use the same attachment limits and draft ownership as drops.
  const readClipboardAttachments = async (slot: DraftSlot) => {
    try {
      const paths = await invokeReadClipboardFiles();
      if (paths.length) await readAttachmentPaths(paths, slot);
      else setAttachmentNotice(slot, t("attach.noFiles"));
    } catch (error) {
      setAttachmentNotice(slot, String(error));
    }
  };
  const pasteClipboardFiles = () => {
    const slot = drafts.currentSlot();
    return drafts.loadAttachments(slot, () => readClipboardAttachments(slot));
  };


  // Native drag-drop only reports paths through Tauri, so the listener lives at the window level.
  const attachDroppedRef = useRef<(paths: string[]) => void>(() => {});
  attachDroppedRef.current = attachDroppedFiles;
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void (async () => {
      try {
        const { getCurrentWebview } = await import("@tauri-apps/api/webview");
        const off = await getCurrentWebview().onDragDropEvent((event) => {
          const payload = event.payload;
          if (payload.type === "enter" || payload.type === "over") {
            if (modeRef.current === "ask") setDropHint(true);
          } else if (payload.type === "leave") {
            setDropHint(false);
          } else {
            setDropHint(false);
            if (modeRef.current === "ask") attachDroppedRef.current(payload.paths);
          }
        });
        if (cancelled) off();
        else unlisten = off;
      } catch {
        /* plain-browser dev: no webview, so drops are not reported */
      }
    })();
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  const startNewChat = () => {
    sessionOpenGeneration.current++;
    if (stream.isBusy()) return;
    stream.resetChat();
    snippets.setSnippetOpen(false);
    snippets.setParamTarget(null);
    setVisionBlock(null);
    setOpenPop(null);
    setRenamingId(null);
    setRouteOverride("auto");
    setActiveSessionId(null);
    closeSidebarOnNarrow();
    requestAnimationFrame(() => inputRef.current?.focus());
  };

  /**
   * Hide the window. A round still running — or worse, still waiting on the user —
   * has no taskbar button to come back to, so point at the tray / orb / Ctrl+Alt+K.
   */
  const closeWindow = async () => {
    const pendingApproval = Boolean(stream.agentApproval);
    if ((stream.busy || pendingApproval) && localStorage.getItem(CLOSE_ACK_KEY) !== "1") {
      const choice = await confirmChoice({
        title: t(pendingApproval ? "hideApprovalTitle" : "hideBusyTitle"),
        message: t(pendingApproval ? "hideApprovalBody" : "hideBusyBody"),
        warning: t("hideWarn"),
        confirmText: t("hideNow"),
        altConfirmText: t("hideAlways"),
        cancelText: t("hideStay"),
        icon: "warning",
      });
      if (choice === "cancel") return;
      if (choice === "alt") localStorage.setItem(CLOSE_ACK_KEY, "1");
    }
    void hide();
  };

  const openList = useMemo(
    () => openSuggestions(input, installedApps),
    [input, installedApps],
  );
  useEffect(() => setOpenDismissed(false), [input]);
  const visibleOpenList = openDismissed ? null : openList;

  const openTianjiSettings = async () => {
    try {
      await openMainTab(TIANJI_SETTINGS_ROUTE);
      await hide();
    } catch {
      showHint(t("openSettingsFailed"));
    }
  };

  const runOpen = (item: OpenSuggestion) => {
    if (stream.isBusy()) {
      flashBusyHint();
      return;
    }
    sessionOpenGeneration.current++;
    const draft = drafts.capture();
    closeSidebarOnNarrow();
    void (async () => {
      await stream.noteLocal(draft, t("actionDone", { name: item.action.label }), async () => {
        const action = item.action;
        if (action.kind === "tab") {
          if (action.gitSub) writeStoredString(GIT_SUBTAB_KEY, action.gitSub);
          if (action.toolId) writeStoredString(DEVTOOLS_TOOL_KEY, action.toolId);
          await openMainTab(action.tab);
        } else {
          await invokeLaunchApp(action.path, action.args || undefined);
        }
        await hide();
      });
    })();
  };

  /** All model runs use the same one-time screen-sharing confirmation. */
  async function confirmComputerAck(): Promise<boolean> {
    if (permission === "full" && selectedModel?.vision && localStorage.getItem(COMPUTER_ACK_KEY) !== "1") {
      const ok = await confirm({
        title: t("computer.confirmTitle"),
        message: t("computer.confirmBody"),
        warning: t("computer.confirmWarn"),
        confirmText: t("computer.confirmOk"),
        icon: "warning",
      });
      if (!ok) return false;
      localStorage.setItem(COMPUTER_ACK_KEY, "1");
    }
    return true;
  }

  const sendAsk = async () => {
    if (drafts.currentSlot().pendingAttachments) return;
    const compact = /^\/compact(?:\s+([\s\S]*))?$/.exec(input.trim());
    if (compact) {
      if (!stream.busy) {
        setInput("");
        await compactSession(compact[1] ?? "");
      }
      return;
    }
    sessionOpenGeneration.current++;
    closeSidebarOnNarrow();
    await stream.send();
  };
  const visionModel = visionBlock === drafts.currentSlot() && !selectedModel?.vision
    ? findVisionModel(models, selectedModel) : undefined;
  /** A screen tool is running this turn: keep the emergency stop visible. */
  const computerActive =
    stream.busy && stream.agentSteps.some((s) => COMPUTER_TOOL_NAMES.includes(s.tool));

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented || e.isComposing || e.keyCode === 229) return;
      e.preventDefault();
      if (mode === "tools") {
        void closeWindow();
        return;
      }
      // Layered escape: dismiss the topmost layer first, and only stop the round
      // once nothing is in the way (Esc used to kill a running turn while a popover
      // was open, because 停流 sat at the head of the chain).
      if (palette.drillTitle) {
        // `/mode` 的模式清单：Esc 先退回输入，别顺手停掉回合或关窗
        palette.closeDrill();
        return;
      }
      if (snippets.paramTarget) {
        snippets.setParamTarget(null);
        return;
      }
      if (snippets.snippetOpen) {
        snippets.setSnippetOpen(false);
        return;
      }
      if (mode === "ask" && visibleOpenList) {
        setOpenDismissed(true);
        return;
      }
      if (openPop) {
        setOpenPop(null);
        return;
      }
      if (historyOpen && window.innerWidth < 900) {
        setHistoryOpen(false);
        return;
      }
      if (ctxOpen) {
        setCtxOpen(false);
        return;
      }
      if (stream.busy) {
        void stream.stopStream();
        return;
      }
      if (input.trim()) {
        setInput("");
        return;
      }
      void closeWindow();
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (mode !== "ask" || e.defaultPrevented || e.isComposing || e.keyCode === 229) return;
      // Ctrl/Cmd+N: new chat
      if ((e.ctrlKey || e.metaKey) && e.key === "n") {
        e.preventDefault();
        if (stream.busy) flashBusyHint();
        else startNewChat();
      }
      // Ctrl/Cmd+. : next permission level (never lands on 完全权限)
      if ((e.ctrlKey || e.metaKey) && e.key === ".") {
        e.preventDefault();
        const at = HOTKEY_CYCLE.indexOf(permission);
        void changePermission(HOTKEY_CYCLE[(at + 1) % HOTKEY_CYCLE.length]);
      }
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [snippets.paramTarget, snippets.snippetOpen, visibleOpenList, mode, openPop, historyOpen, ctxOpen, input, stream.busy, stream.agentApproval, permission, palette.drillTitle, palette.closeDrill]);

  const togglePop = (id: NonNullable<typeof openPop>) => {
    setOpenPop((cur) => (cur === id ? null : id));
  };

  // Tabs stay mounted: dismiss transient menus while preserving sidebar and draft state.
  useEffect(() => {
    setOpenPop(null);
    snippets.setSnippetOpen(false);
    snippets.setParamTarget(null);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode]);

  useResizingBodyClass();
  const windowBounds = useWindowBounds();
  useModeHotkeys(setMode);

  // Re-showing the window: drop popovers/history and park focus in the composer.
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void listen("ai-hub-shown", () => {
      setOpenPop(null);
      if (window.innerWidth < 900) setHistoryOpen(false);
      refreshInstalledApps();
      if (modeRef.current === "ask") requestAnimationFrame(() => inputRef.current?.focus());
    }).then((fn) => {
      unlisten = fn;
    });
    return () => unlisten?.();
  }, [refreshInstalledApps]);

  // Clicking anywhere outside the toolbar closes the open popover. Clicks on
  // another trigger are handled by togglePop (mutual exclusion) instead.
  useEffect(() => {
    if (!openPop) return;
    const onDown = (e: MouseEvent) => {
      if (!(e.target as Element | null)?.closest?.(".qa-focus")) setOpenPop(null);
    };
    document.addEventListener("mousedown", onDown, true);
    return () => document.removeEventListener("mousedown", onDown, true);
  }, [openPop]);

  const fillClipboard = () => {
    const slot = drafts.currentSlot();
    return drafts.loadAttachments(slot, async () => {
      try {
        const clip = (await invoke<string>("read_clipboard")).trim();
        if (clip) {
          drafts.update(slot, (draft) => ({ ...draft, text: draft.text ? `${draft.text}\n${clip}` : clip }));
          return;
        }
      } catch {
        // Explorer file copies have no text. Fall through to the file list.
      }
      await readClipboardAttachments(slot);
    });
  };

  /** Restore a persisted session into the current chat. */
  const openSession = async (session: AiHubSession) => {
    if (stream.busy) { flashBusyHint(); return; }
    const generation = ++sessionOpenGeneration.current;
    try {
      // Reopening also lets the user recover after a revision conflict.
      await stream.flushTranscript(session.id).catch(() => {});
      const page = await pageAiHubSession(session.id);
      if (generation !== sessionOpenGeneration.current || stream.isBusy()) return;
      stream.loadSession(session.id, page);
      if (session.scope) {
        const focus = session.scope.focus.filter((entry) => !entry.startsWith("ws:") || repo.repoGroups.some((group) => group.token === entry));
        repo.selectFocus(focus.length ? focus : session.scope.root ? [session.scope.root] : []);
        setSettings({ aiHubTrack: session.scope.track === "work" ? "work" : "code", currentGitRepo: session.scope.root || undefined });
      } else {
        // Unknown legacy chats must not silently acquire the previously selected workspace.
        repo.selectFocus([]);
        setSettings({ currentGitRepo: undefined });
      }
      setRouteOverride("auto");
      snippets.setSnippetOpen(false);
      snippets.setParamTarget(null);
      setVisionBlock(null);
      setActiveSessionId(session.id);
      closeSidebarOnNarrow();
      requestAnimationFrame(() => inputRef.current?.focus());
    } catch (error) {
      if (generation === sessionOpenGeneration.current) stream.setError(String(error));
    }
  };

  const commitRename = async (id: string, title: string) => {
    if (!title.trim()) {
      setRenamingId(null);
      return;
    }
    if (await sessions.renameSession(id, title)) {
      setRenamingId(null);
    }
  };

  /** Deleting a conversation is the only irreversible thing this window does. */
  const removeSessionConfirmed = async (s: AiHubSession) => {
    if (stream.busy && s.id === activeSessionId) return;
    const ok = await confirm({
      title: t("deleteSession"),
      message: t("deleteSessionBody", {
        title: s.title || t("newChat"),
        n: Math.ceil(s.total / 2),
      }),
      warning: t("deleteSessionWarn"),
      confirmText: t("deleteConfirm"),
      icon: "danger",
    });
    if (ok) void sessions.removeSession(s.id);
  };

  /** 批量删除：一条确认框报总数与总轮数；正在出答案的那一条先跳过（它会被收尾逻辑写回去）。 */
  const removeSessionsConfirmed = async (list: AiHubSession[]) => {
    const skipped = list.filter((s) => stream.busy && s.id === activeSessionId);
    const targets = list.filter((s) => !(stream.busy && s.id === activeSessionId));
    if (targets.length === 0) return;
    const turns = targets.reduce((n, s) => n + Math.ceil(s.total / 2), 0);
    const ok = await confirm({
      title: t("deleteManyTitle"),
      message: t("deleteManyBody", { n: targets.length, turns }),
      warning: t("deleteSessionWarn"),
      confirmText: t("deleteManyConfirm", { n: targets.length }),
      icon: "danger",
    });
    if (!ok) return;
    await sessions.removeSessions(targets.map((s) => s.id));
    showHint(
      skipped.length
        ? t("deleteManySkipped", { n: targets.length })
        : t("deleteManyDone", { n: targets.length })
    );
  };

  const editQuestion = (index: number) => {
    const text = stream.history[index]?.content || "";
    if (!text) return;
    setComposerInput(text);
    requestAnimationFrame(() => {
      const el = inputRef.current;
      if (el) el.setSelectionRange(el.value.length, el.value.length);
      el?.focus();
    });
  };

  /** Rewind the transcript to before this question, then put it back in the composer. */
  const restartFrom = (index: number) => {
    if (stream.busy) return;
    const text = stream.history[index]?.content || "";
    stream.truncateTo(index);
    setComposerInput(text);
    requestAnimationFrame(() => inputRef.current?.focus());
  };

  const previewContext = async () => {
    if (ctxOpen) {
      setCtxOpen(false);
      return;
    }
    await ctx.getContext("project");
    setCtxOpen(true);
    setOpenPop(null);
  };

  if (!ready) {
    return <div className="ai-hub-root loading">{t("loading")}</div>;
  }

  return (
    <div className={`ai-hub-root${historyOpen && mode === "ask" ? " has-sidebar" : ""}`}>
      <AiHubHeader
        mode={mode}
        onMode={setMode}
        busy={stream.busy}
        agentApproval={stream.agentApproval}
        onDecideAgent={(decision) => void stream.decideAgent(decision)}
        onStop={() => void stream.stopStream()}
        pinned={pinned}
        onTogglePinned={togglePinned}
        maximized={windowBounds.maximized}
        onToggleMaximized={windowBounds.toggleMaximized}
        onClose={() => void closeWindow()}
      />
      {computerActive && (
        <div className="qa-computer-banner" role="status">
          {t("computer.banner")}
        </div>
      )}

      <div className="qa-body-layout">
      {mode === "ask" && !historyOpen && (
        <AiHubSidebarRail
          busy={stream.busy}
          onExpand={() => {
            setOpenPop(null);
            setHistoryOpen(true);
            writeStoredString("qa-sidebar-open", "1");
          }}
          onNewChat={startNewChat}
          onOpenSettings={() => void openTianjiSettings()}
        />
      )}
      {toolsMounted && (
        <div
          id="qa-tools-panel"
          role="tabpanel"
          aria-labelledby="qa-tools-tab"
          className={`ai-hub-pane${mode === "tools" ? " is-active" : ""}`}
          aria-hidden={mode !== "tools"}
        >
          <ToolsPanel />
        </div>
      )}
      <div
        id="qa-ask-panel"
        role="tabpanel"
        aria-labelledby="qa-ask-tab"
        className={`ai-hub-pane ai-hub-ask-pane${mode === "ask" ? " is-active" : ""}`}
        aria-hidden={mode !== "ask"}
      >
          <div className="qa-chat-main">
          {dropHint && (
            <div className="qa-drop-hint" role="status">
              {t("attach.dropHint")}
            </div>
          )}

          {ctx.ctxTruncated && ctxOpen && <div className="ai-hub-hint">{t("truncated")}</div>}
          {ctxOpen && (
            <pre className="ai-hub-ctx-preview">{ctx.ctxPreview || t("ctx.previewEmpty")}</pre>
          )}

          {/* `/` 只有一个面板：命令、技能、片段都在这里，旧的片段浮层已下线。 */}
          <AskPanel
            attachmentControl={
              <AttachmentBar
                attachments={attachments}
                notice={attachmentNotice}
                onDismissNotice={() => setAttachmentNotice(drafts.currentSlot())}
                onRemove={(id) => {
                  const slot = drafts.currentSlot();
                  drafts.update(slot, (draft) => ({
                    ...draft,
                    attachments: draft.attachments.filter((file) => file.id !== id),
                    attachmentNotice: undefined,
                  }));
                  if (visionBlock === slot && !slot.value.attachments.some((file) => file.image)) {
                    setVisionBlock(null);
                    stream.setError((error) => error === t("attach.visionRequired") ? null : error);
                  }
                }}
                onOcr={(id) => void ocrAttachment(id)}
              />
            }
            input={input}
            setInput={setComposerInput}
            inputRef={inputRef}
            busy={stream.busy}
            loadingAttachments={drafts.currentSlot().pendingAttachments > 0}
            phase={stream.phase}
            suggestion={nextSuggestion}
            onSuggestionPick={(text) => {
              setComposerInput(text);
              requestAnimationFrame(() => inputRef.current?.focus());
            }}
            onSuggestionDismiss={dismissSuggestion}
            modelName={stream.source?.modelName || selectedModel?.name || ""}
            error={stream.error}
            errorAction={visionModel && stream.error === t("attach.visionRequired") ? {
              label: t("attach.switchVision", { model: visionModel.name }),
              run: () => {
                setModelId(visionModel.id);
                setVisionBlock(null);
                stream.setError(null);
                requestAnimationFrame(() => inputRef.current?.focus());
              },
            } : undefined}
            failedMode={stream.failedMode}
            onRetry={(asChat) => stream.retry(asChat)}
            onDismissError={stream.dismissError}
            lastQuestion={stream.lastQuestionRef.current}
            starterScope={starterScope}
            onExample={(text) => {
              setComposerInput((previous) => previous ? `${previous.trimEnd()}\n${text}` : text);
              requestAnimationFrame(() => inputRef.current?.focus());
            }}
            answer={stream.answer}
            turns={stream.history}
            historyStart={stream.historyStart}
            legacySummary={stream.legacySummary}
            contextInfo={stream.contextInfo}
            loadingOlder={stream.loadingOlder}
            onLoadOlder={stream.loadOlder}
            pending={stream.pending}
            source={stream.source}
            canRegenerate={Boolean(stream.lastQuestionRef.current)}
            copied={answers.copied}
            snippetSaved={answers.snippetSaved}
            exportDone={answers.exportDone}
            selectedText={selectedText}
            setSelectedText={setSelectedText}
            projectLabel={repo.projectLabel}
            agentSteps={stream.agentSteps}
            agentPlan={stream.agentPlan}
            agentApproval={stream.agentApproval}
            stopping={stream.stopping}
            onDecideAgent={(decision) => void stream.decideAgent(decision)}
            onContinue={agentTask?.status === "interrupted"
              ? () => resumeAgentTask(agentTask)
              : () => void stream.send(t("agent.continuePrompt"))}
            agentTask={agentTask}
            interruptedTasks={interruptedTasks}
            onResumeTask={resumeAgentTask}
            // 工具栏的片段按钮改成「插入 /」：命令、技能、片段都在同一个面板里。
            onToggleSnippets={() => {
              setComposerInput((prev) => (prev.endsWith("/") ? prev : `${prev}${prev.trim() ? "\n" : ""}/`));
              requestAnimationFrame(() => inputRef.current?.focus());
            }}
            onPasteClipboard={() => void fillClipboard()}
            onPasteFiles={() => void pasteClipboardFiles()}
            onAttachFile={() => void addAttachmentFromFile()}
            onSend={() => void sendAsk()}
            palette={{
              items: palette.items,
              active: palette.active,
              onMove: palette.move,
              onHover: palette.setActive,
              onPick: palette.pick,
              onPickActive: palette.pickActive,
              drillTitle: palette.drillTitle,
              onCloseDrill: palette.closeDrill,
            }}
            track={track}
            pinnedMode={pinnedMode}
            onTrack={(next) => {
              setSettings({ aiHubTrack: next });
              // 桌宠窗闲聊话术按轨分流；事件失败不影响主窗切轨
              void emit(PET_TRACK_EVENT, { track: next }).catch(() => {});
            }}
            modeChip={
              pinnedMode ? (
                /* 钉住的任务模式：工作区旁显示，点一下解除回到轨默认 */
                <button
                  type="button"
                  className="qa-mode-pin-chip"
                  onClick={() => changeTaskMode(null)}
                  title={t("mode.unpin")}
                >
                  {t("mode.pill", { mode: t(`mode.${pinnedMode}`) })}
                  <span className="qa-mode-pin-x" aria-hidden>
                    ✕
                  </span>
                </button>
              ) : null
            }
            repoControl={
              <ContextSettings
                open={openPop === "focus"}
                onToggleOpen={() => togglePop("focus")}
                chips={chips}
                setChip={setChip}
                onPreview={() => void previewContext()}
                previewLoading={ctx.ctxLoading}
                included={contextIncluded}
                locked={permission !== "read"}
                includeTip={includeTip}
                onToggleInclude={toggleInclude}
              />
            }
            scopeLabel={repo.pickerLabel}
            sidebarOpen={historyOpen}
            onOpenSidebar={() => setHistoryOpen(true)}
            modelControl={
              <QuickSelect
                className="qa-model-pick"
                value={selectedModel?.id || ""}
                options={models.map((m) => ({
                  value: m.id,
                  label: `${m.name} (${m.model})`,
                  short: m.name,
                }))}
                onChange={setModelId}
                placeholder={t("noModel")}
                dropUp
                ghost
                open={openPop === "model"}
                onToggle={() => togglePop("model")}
              />
            }
            permission={permission}
            onPermission={(next) => void changePermission(next)}
            diffConfirm={agentDiffConfirm}
            onDiffConfirm={(on) => {
              if (agentRoot) {
                const byRepo = settings.agentDiffConfirmByRepo || {};
                setSettings({ agentDiffConfirmByRepo: { ...byRepo, [agentRoot]: on } });
              } else {
                setSettings({ agentDiffConfirm: on });
              }
            }}
            permissionMenuOpen={openPop === "permission"}
            onTogglePermissionMenu={() => togglePop("permission")}
            openList={visibleOpenList}
            onRunOpen={runOpen}
            onStop={() => void stream.stopStream()}
            onRegenerate={() => void stream.regenerate()}
            onCopyAnswer={(i) => void answers.copyAnswer(i)}
            onSaveSnippet={(i) => void answers.saveAnswerAsSnippet(i)}
            onExport={() => void answers.handleExport()}
            onQuote={answers.quoteSelection}
            onEditQuestion={editQuestion}
            onRestartFrom={restartFrom}
          />

          </div>
          {historyOpen && (
            <div
              className="qa-history-overlay"
              role="dialog"
              aria-label={t("historyView.sidebarTitle")}
              onMouseDown={(e) => {
                if (e.target === e.currentTarget) setHistoryOpen(false);
              }}
            >
              <div className="qa-history-panel">
                <SessionHistory
                  sessions={sessions.aiHubSessions}
                  activeSessionId={activeSessionId}
                  draftSessionIds={drafts.draftSessionIds}
                  busy={stream.busy}
                  renamingId={renamingId}
                  renameDraft={renameDraft}
                  setRenameDraft={setRenameDraft}
                  onStartRename={(s) => {
                    setRenamingId(s.id);
                    setRenameDraft(s.title || "");
                  }}
                  onCommitRename={(id, title) => void commitRename(id, title)}
                  onCancelRename={() => setRenamingId(null)}
                  onOpen={openSession}
                  onRemove={(s) => void removeSessionConfirmed(s)}
                  onRemoveMany={(list) => void removeSessionsConfirmed(list)}
                  onExportAll={() => void sessions.exportAllSessions()}
                  maxSessions={MAX_AI_HUB_SESSIONS}
                  onClose={() => { setHistoryOpen(false); writeStoredString("qa-sidebar-open", "0"); }}
                  onNewChat={startNewChat}
                  onOpenSettings={() => void openTianjiSettings()}
                  workspaces={repo.repoGroups}
                  currentRoot={repo.agentRoot}
                  onSelectWorkspace={(group) => {
                    if (stream.busy) { flashBusyHint(); return; }
                    startNewChat();
                    const target = typeof group === "string" ? group : group.token || group.path;
                    const focus = target ? [target] : [];
                    repo.selectFocus(focus);
                    if (!focus.length) setSettings({ currentGitRepo: undefined });
                    closeSidebarOnNarrow();
                  }}
                  onAddWorkspace={() => { startNewChat(); void repo.scanFolder(); }}
                  scanning={repo.scanning}
                />
              </div>
            </div>
          )}

          {snippets.paramTarget && (
            <ParamModal
              paramValues={snippets.paramValues}
              setParamValues={snippets.setParamValues}
              onClose={() => snippets.setParamTarget(null)}
              onConfirm={() => void snippets.confirmSnippetParams()}
            />
          )}
      </div>
      </div>
      {hintOn && (
        <div className="qa-busy-hint" role="status">
          {hintText}
        </div>
      )}
    </div>
  );
}

export default AiHubApp;
