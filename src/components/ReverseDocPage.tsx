import Select from "./Select";
import { useCallback, useEffect, useRef, useState, type MouseEventHandler, type ReactNode } from "react";
import { listen } from "@tauri-apps/api/event";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import {
  BookOpen, CalendarDays, Check, ChevronDown, ChevronRight, Clock3, Cpu, RefreshCw, History, X,
  FolderGit2, FolderOpen, Layers, Loader2, MoreHorizontal, Play, Plus, RotateCcw, Settings2, Trash2, TriangleAlert,
} from "lucide-react";
import { useGlobalStore } from "../core/store";
import { normalizePath, projectNameFromPath } from "../core/pathUtils";
import type { DshModelCatalog, GitScannedRepo } from "../core/types";
import { useTauriEvent } from "../hooks/useTauriEvent";
import { useInvokeErrorTranslator } from "../hooks/useInvokeError";
import { resolveSceneModel } from "../lib/aiSceneModels";
import { dshModelAvailable } from "../lib/im/engineModels";
import {
  REVERSE_DOC_SCAN_DEPTH, REVERSE_DOC_UPDATED, formatReverseDocDate, formatReverseDocDshModel, formatReverseDocDuration, isAwaitingReverseDocReview, isUnfinishedRun, reverseDocDisplayStatus,
  mergeRunProgress, reverseDoc, reverseDocEngineWorkspace, reverseDocPathKey, reverseDocResultKey, reverseDocRunDurationMs, reverseDocRunKindKey, reverseDocSceneKey, scanReverseDocParent,
  type ReverseDocConfig, type ReverseDocProgress, type ReverseDocProject, type ReverseDocRun, type ReverseDocRunAction, type ReverseDocRunRequest, type ReverseDocScene,
} from "../lib/reverseDoc";
import { useConfirm } from "./ConfirmModal";
import ModalTitleRow from "./ModalTitleRow";
import DropdownMenu from "./DropdownMenu";
import ReverseDocRunReview, { type ReverseDocReviewTab } from "./reverseDoc/ReverseDocRunReview";
import ReverseDocSettings, { type ReverseDocSettingsSection } from "./reverseDoc/ReverseDocSettings";
import ReverseDocRepoPicker from "./reverseDoc/ReverseDocRepoPicker";
import { localDateKey, shiftDateKey } from "./workTodo/utils";

type View = "workbench" | "review" | "settings" | "backfill";

function ScenePolicyLinks({ config, scenes, disabled, onOpen }: {
  config: ReverseDocConfig;
  scenes: ReverseDocScene[];
  disabled: boolean;
  onOpen: (scene: ReverseDocScene, trigger: HTMLButtonElement) => void;
}) {
  const { t } = useTranslation("reverseDoc");
  return <div className="rd-actions" role="group" aria-label={t("policy.label")}>
    {scenes.map((scene) => <button key={scene} type="button" className="rd-model-action" aria-haspopup="dialog"
      disabled={disabled} onClick={(event) => onOpen(scene, event.currentTarget)}>
      {t("policy.action", { scene: t(reverseDocSceneKey(scene)), policy: t(config.scenePrompts?.[scene]?.trim() ? "policy.custom" : "policy.builtIn") })}
    </button>)}
  </div>;
}

const BACKFILL_QUICK_DAYS = [1, 3, 7, 14, 30] as const;
const HISTORY_FILTERS = ["all", "completed", "failed", "unfinished"] as const;
type HistoryFilter = (typeof HISTORY_FILTERS)[number];

function matchesHistory(run: ReverseDocRun, filter: HistoryFilter) {
  if (filter === "all") return true;
  if (filter === "failed" && isAwaitingReverseDocReview(run)) return false;
  return filter === "unfinished" ? isUnfinishedRun(run) : run.status === filter;
}

function RunStatus({ run, qualityDisabled }: { run: ReverseDocRun; qualityDisabled: boolean }) {
  const { t } = useTranslation("reverseDoc");
  const status = reverseDocDisplayStatus(run, qualityDisabled);
  return <span className="rd-status" data-status={status}>{t(`status.${status}`)}</span>;
}

function WorkspaceOverviewItem({ icon, label, value, title, disabled, onOpen }: {
  icon: ReactNode;
  label: string;
  value: ReactNode;
  title?: string;
  disabled?: boolean;
  onOpen: MouseEventHandler<HTMLButtonElement>;
}) {
  return (
    <button type="button" className="rd-overview-item" title={title} aria-haspopup="dialog" disabled={disabled} onClick={onOpen}>
      {icon}
      <span className="rd-overview-label">{label}</span>
      <b className="rd-overview-value">{value}</b>
      <ChevronRight size={14} className="rd-overview-chevron" aria-hidden="true" />
    </button>
  );
}

function RunDetails({ run, qualityDisabled, busy, error, onClose, children }: {
  run: ReverseDocRun;
  qualityDisabled: boolean;
  busy: boolean;
  error: string;
  onClose: () => void;
  children: ReactNode;
}) {
  const { t } = useTranslation("reverseDoc");
  const dialogRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!busy && dialog && !dialog.contains(document.activeElement)) {
      dialog.focus({ preventScroll: true });
    }
  }, [busy, run.status]);

  return createPortal(
    <div className="modal-overlay rd-review-overlay" onClick={() => { if (!busy) onClose(); }}>
      <div className="modal rd-modal rd-review-dialog" ref={dialogRef} tabIndex={-1} role="dialog" aria-modal="true"
        aria-label={t("review.runTitle")} onClick={(event) => event.stopPropagation()} onKeyDown={(event) => {
          if (event.key !== "Tab") return;
          const dialog = event.currentTarget;
          const controls = Array.from(dialog.querySelectorAll<HTMLElement>("button, input, summary, [tabindex='0']"))
            .filter((element) => !element.matches(":disabled") && element.getClientRects().length > 0);
          const first = controls[0];
          const last = controls[controls.length - 1];
          if (!first) {
            event.preventDefault();
          } else if (event.shiftKey && (document.activeElement === first || document.activeElement === dialog)) {
            event.preventDefault();
            last.focus();
          } else if (!event.shiftKey && document.activeElement === last) {
            event.preventDefault();
            first.focus();
          }
        }}>
        <ModalTitleRow title={t("review.runTitle")} badge={<RunStatus run={run} qualityDisabled={qualityDisabled} />} onClose={onClose} disabled={busy} />
        <div className="rd-review-dialog-body">
          {error && <p className="rd-error" role="alert">{error}</p>}
          {children}
        </div>
      </div>
    </div>, document.body,
  );
}

function BackfillDialog({ busy, error, context, onClose, onStart }: {
  busy: boolean;
  error: string;
  context: ReactNode;
  onClose: () => void;
  onStart: (request: ReverseDocRunRequest) => Promise<void>;
}) {
  const { t } = useTranslation("reverseDoc");
  const [startDate, setStartDate] = useState("");
  const [endDate, setEndDate] = useState("");
  const reversed = !!startDate && !!endDate && endDate < startDate;
  const today = localDateKey();
  return createPortal(
    <div className="modal-overlay" onClick={() => { if (!busy) onClose(); }}>
      <div className="modal modal-md rd-modal rd-backfill-modal" role="dialog" aria-modal="true" aria-label={t("action.backfill")} onClick={(event) => event.stopPropagation()}>
        <ModalTitleRow title={t("action.backfill")} onClose={onClose} disabled={busy} />
        <div className="rd-modal-scroll rd-backfill">
          <p className="rd-muted">{t("backfill.hint")}</p>
          {context}
          <div className="rd-date-shortcuts" role="group" aria-label={t("backfill.quickDates")}>
            <span>{t("backfill.recent")}</span>
            {BACKFILL_QUICK_DAYS.map((days) => (
              <button key={days} type="button" className="btn btn-secondary btn-small" disabled={busy}
                aria-pressed={endDate === today && startDate === shiftDateKey(today, 1 - days)}
                title={t("backfill.quickHint", { count: days })}
                onClick={() => {
                  const end = localDateKey();
                  setStartDate(shiftDateKey(end, 1 - days));
                  setEndDate(end);
                }}>
                {t("backfill.days", { count: days })}
              </button>
            ))}
          </div>
          <div className="rd-field-grid rd-date-range">
            <label className="rd-field">
              <span>{t("backfill.start")}</span>
              <input type="date" className="input-field" autoFocus value={startDate} disabled={busy} onChange={(event) => setStartDate(event.target.value)} />
            </label>
            <label className="rd-field">
              <span>{t("backfill.end")}</span>
              <input type="date" className="input-field" value={endDate} min={startDate || undefined} disabled={busy} onChange={(event) => setEndDate(event.target.value)} />
            </label>
          </div>
          {reversed && <p className="rd-error" role="alert">{t("backfill.invalid")}</p>}
          {error && <p className="rd-error" role="alert">{error}</p>}
        </div>
        <div className="modal-actions">
          <button type="button" className="btn btn-secondary" onClick={onClose} disabled={busy}>{t("action.close")}</button>
          <button type="button" className="btn btn-primary" disabled={busy || !startDate || !endDate || reversed} onClick={() => void onStart({ kind: "backfill", startDate, endDate })}>
            {busy ? <Loader2 size={14} className="spin" /> : <Play size={14} />}{t("action.startBackfill")}
          </button>
        </div>
      </div>
    </div>,
    document.body,
  );
}

export default function ReverseDocPage() {
  const { t, i18n } = useTranslation("reverseDoc");
  const language = i18n.resolvedLanguage || i18n.language;
  const confirm = useConfirm();
  const describeError = useInvokeErrorTranslator();
  const currentGitRepo = useGlobalStore((state) => state.settings.currentGitRepo);
  const selectedId = useGlobalStore((state) => state.settings.reverseDocProjectId);
  const setSettings = useGlobalStore((state) => state.setSettings);
  const setCurrentGitRepo = useGlobalStore((state) => state.setCurrentGitRepo);
  const pickDirectory = useGlobalStore((state) => state.invokePickDirectory);
  const aiModels = useGlobalStore((state) => state.aiModels);
  const sceneBindings = useGlobalStore((state) => state.settings.aiSceneModels);
  const [projects, setProjects] = useState<ReverseDocProject[] | null>(null);
  const [view, setView] = useState<View>(() => new URLSearchParams(window.location.hash.split("?")[1]).has("settings") ? "settings" : "workbench");
  const [settingsSection, setSettingsSection] = useState<ReverseDocSettingsSection>(() => {
    const section = new URLSearchParams(window.location.hash.split("?")[1]).get("settings");
    return section === "agent" || section === "engine" || section === "prompts" ? section : "repositories";
  });
  const [settingsScene, setSettingsScene] = useState<ReverseDocScene>();
  const [resumeId, setResumeId] = useState("");
  const [saving, setSaving] = useState(false);
  const [progressByProject, setProgress] = useState<Record<string, ReverseDocProgress>>({});
  useTauriEvent<ReverseDocProgress>("reverse-doc-progress", ({ payload }) => {
    const time = new Date().toTimeString().slice(0, 8);
    setProgress(previous => ({
      ...previous,
      [payload.projectId]: mergeRunProgress(previous[payload.projectId], payload, time),
    }));
  });
  const clearProgress = (id: string) => setProgress(previous => {
    const next = { ...previous };
    delete next[id];
    return next;
  });
  const [reviewId, setReviewId] = useState("");
  const [reviewSection, setReviewSection] = useState<ReverseDocReviewTab>();
  const [historyFilter, setHistoryFilter] = useState<HistoryFilter>("all");
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [endingRunId, setEndingRunId] = useState("");
  const [discardError, setDiscardError] = useState<{ runId: string; message: string } | null>(null);
  const [loadError, setLoadError] = useState("");
  const [actionError, setActionError] = useState("");
  const [notice, setNotice] = useState("");
  useEffect(() => {
    if (!notice) return;
    const timer = window.setTimeout(() => setNotice(""), 3500);
    return () => window.clearTimeout(timer);
  }, [notice]);
  const [repoPicker, setRepoPicker] = useState<{ root: string; repos: GitScannedRepo[] } | null>(null);
  const [dshCatalog, setDshCatalog] = useState<DshModelCatalog | null>(null);
  const [catalogMessage, setCatalogMessage] = useState("");
  const [refreshingCatalog, setRefreshingCatalog] = useState(false);
  const catalogRequest = useRef(0);
  const activeFetch = useRef(0);
  const mounted = useRef(false);
  const actionPending = useRef(false);
  const confirmPending = useRef(false);
  const panelTrigger = useRef<HTMLButtonElement | null>(null);
  const historyHeading = useRef<HTMLHeadingElement>(null);
  const linkedProject = useRef(new URLSearchParams(window.location.hash.split("?")[1]).get("project"));
  useEffect(() => {
    if (!projects || !linkedProject.current) return;
    const id = linkedProject.current;
    linkedProject.current = null;
    if (projects.some(project => project.config.id === id) && id !== selectedId) setSettings({ reverseDocProjectId: id });
  }, [projects, selectedId, setSettings]);

  const refresh = useCallback(async () => {
    const request = ++activeFetch.current;
    try {
      const next = await reverseDoc.projects();
      if (!mounted.current || request !== activeFetch.current) return;
      setProjects(next);
      setLoadError("");
    } catch (error) {
      if (mounted.current && request === activeFetch.current) {
        setLoadError(describeError(error) || t("error.load"));
      }
    }
  }, [describeError, t]);

  useEffect(() => {
    mounted.current = true;
    let stopped = false;
    let unlisten: (() => void) | undefined;
    let queued: number | undefined;
    const enqueueRefresh = () => {
      if (queued !== undefined) return;
      queued = window.setTimeout(() => {
        queued = undefined;
        void refresh();
      }, 150);
    };
    void listen<string>(REVERSE_DOC_UPDATED, enqueueRefresh).then((off) => {
      if (stopped) off();
      else unlisten = off;
    }, () => { /* Polling remains available if event registration fails. */ });
    void refresh();
    const timer = window.setInterval(enqueueRefresh, 5000);
    return () => {
      mounted.current = false;
      stopped = true;
      unlisten?.();
      window.clearInterval(timer);
      window.clearTimeout(queued);
    };
  }, [refresh]);

  const project = projects?.find(({ config }) => config.id === (linkedProject.current || selectedId)) ?? projects?.[0];
  const activeRun = project?.runs.find(isUnfinishedRun);
  const latestCompleted = project?.runs.find((run) => run.notifyStatus === "pending")
    || project?.runs.find((run) => run.status === "completed");
  const reviewingRun = project?.runs.find((run) => run.id === reviewId);
  const filteredRuns = (project?.runs ?? []).filter(run => matchesHistory(run, historyFilter));
  const deliveryPending = latestCompleted?.notifyStatus === "pending";
  const workspaceBusy = busy || saving || confirming || !!endingRunId;
  const blocked = workspaceBusy || deliveryPending;
  const tasksBusy = blocked || !!activeRun;
  const qualityDisabled = project?.config.qualityCheck === false;
  const cannotRemove = blocked || activeRun?.status === "running";

  const selectWorkspace = (id: string | undefined) => {
    setSettings({ reverseDocProjectId: id });
    setReviewId("");
    setResumeId("");
    setHistoryFilter("all");
    setView("workbench");
    setActionError("");
    setDiscardError(null);
    setNotice("");
  };

  const perform = async (task: () => Promise<void>, success?: string) => {
    if (actionPending.current) return;
    actionPending.current = true;
    setBusy(true);
    setActionError("");
    setNotice("");
    try {
      await task();
      if (success) setNotice(success);
    } catch (error) {
      setActionError(describeError(error) || t("error.action"));
    } finally {
      await refresh();
      actionPending.current = false;
      setBusy(false);
    }
  };

  const showWorkspace = (saved: ReverseDocProject) => {
    ++activeFetch.current;
    setProjects((current) => current?.some((item) => item.config.id === saved.config.id)
      ? current.map((item) => item.config.id === saved.config.id ? saved : item)
      : [...(current ?? []), saved]);
    selectWorkspace(saved.config.id);
  };

  const chooseProject = (suggestedPath?: string) => perform(async () => {
    const path = suggestedPath || await pickDirectory();
    if (!path) return;
    const known = projects?.find(({ config }) => reverseDocPathKey(config.workspacePath || config.repoPath) === reverseDocPathKey(path));
    if (known) {
      selectWorkspace(known.config.id);
      return;
    }
    const repos = await scanReverseDocParent(path);
    if (repos === null) {
      showWorkspace(await reverseDoc.add(path));
    } else if (repos.length) {
      setRepoPicker({ root: path, repos });
    } else {
      setActionError(t("scan.empty", { path, depth: REVERSE_DOC_SCAN_DEPTH }));
    }
  });

  const removeWorkspace = async () => {
    if (!project || cannotRemove || actionPending.current || confirmPending.current) return;
    const { id, name, repoPath, workspacePath } = project.config;
    confirmPending.current = true;
    setConfirming(true);
    try {
      const accepted = await confirm({
        title: t("confirm.remove.title"),
        message: t("confirm.remove.body", { name, repoPath: workspacePath || repoPath }),
        confirmText: t("action.removeWorkspace"),
        icon: "warning",
        size: "md",
      });
      if (!accepted) return;
      await perform(async () => {
        await reverseDoc.remove(id);
        ++activeFetch.current;
        const remaining = projects?.filter((item) => item.config.id !== id) ?? [];
        setProjects((current) => current?.filter((item) => item.config.id !== id) ?? []);
        selectWorkspace(remaining[0]?.config.id);
      }, t("notice.removed"));
    } finally {
      confirmPending.current = false;
      setConfirming(false);
    }
  };

  const resetCursors = async () => {
    if (!project || blocked || actionPending.current || confirmPending.current) return;
    if (!Object.keys(project.cursors).length) return;
    confirmPending.current = true;
    setConfirming(true);
    try {
      const accepted = await confirm({
        title: t("confirm.resetCursors.title"),
        message: t("desk.resetHint"),
        confirmText: t("action.resetCursors"),
        icon: "warning",
        size: "md",
      });
      if (!accepted) return;
      await perform(async () => {
        const updated = await reverseDoc.resetCursors(project.config.id);
        setProjects((current) => current?.map((item) => (item.config.id === updated.config.id ? updated : item)) ?? [updated]);
      }, t("notice.cursorsReset"));
    } finally {
      confirmPending.current = false;
      setConfirming(false);
    }
  };

  const start = async (request: ReverseDocRunRequest) => {
    if (!project || tasksBusy) return;
    await perform(async () => {
      await reverseDoc.start(project.config.id, request);
      setView("workbench");
    });
  };

  const discardRun = async (projectId: string, run: ReverseDocRun) => {
    actionPending.current = true;
    setEndingRunId(run.id);
    setDiscardError(null);
    setActionError("");
    setNotice("");
    try {
      const saved = await reverseDoc.discard(projectId, run.id);
      if (!mounted.current) return;
      const closed: ReverseDocRun = saved ?? {
        ...run, status: "discarded", phase: "discarded", detail: "",
        finishedAt: run.finishedAt || new Date().toISOString(),
        files: run.directWrite ? run.files : [], nextAction: undefined,
      };
      ++activeFetch.current;
      setProjects(current => current?.map(item => item.config.id === projectId
        ? { ...item, runs: item.runs.map(row => row.id === run.id ? closed : row) }
        : item) ?? null);
      setHistoryFilter("all");
      setNotice(t("notice.discarded"));
      requestAnimationFrame(() => {
        if (document.activeElement === document.body) historyHeading.current?.focus({ preventScroll: true });
      });
    } catch (error) {
      if (mounted.current) setDiscardError({ runId: run.id, message: describeError(error) || t("error.action") });
    } finally {
      actionPending.current = false;
      if (mounted.current) {
        setEndingRunId("");
        void refresh();
      }
    }
  };

  const changeRun = async (action: ReverseDocRunAction, run: ReverseDocRun, trigger?: HTMLButtonElement) => {
    if (!project || actionPending.current || confirmPending.current) return;
    const { id, repoPath, docDir } = project.config;
    if (action === "finish" || action === "discard") {
      confirmPending.current = true;
      setConfirming(true);
      try {
        const accepted = await confirm({
          title: t(`confirm.${action}.title`),
          message: action === "finish"
            ? t("confirm.finish.body", { repoPath, docDir })
            : t(run.directWrite ? "confirm.discard.body" : "confirm.discard.legacyBody"),
          confirmText: t(`action.${action}`),
          icon: "warning",
          size: "md",
        });
        if (!accepted) {
          if (trigger) requestAnimationFrame(() => trigger.focus({ preventScroll: true }));
          return;
        }
      } finally {
        confirmPending.current = false;
        setConfirming(false);
      }
    }
    if (!mounted.current) return;
    if (action === "discard") {
      await discardRun(id, run);
      return;
    }
    setDiscardError(null);
    await perform(async () => {
      if (action === "retry") clearProgress(id);
      await reverseDoc[action](id, run.id);
    });
  };

  const openRun = (run: ReverseDocRun, trigger: HTMLButtonElement, section?: ReverseDocReviewTab) => {
    panelTrigger.current = trigger;
    setReviewId(run.id);
    setReviewSection(section);
    setView("review");
    setActionError("");
    setNotice("");
  };

  const openSettings = (section: ReverseDocSettingsSection, trigger: HTMLButtonElement, retryId = "", scene?: ReverseDocScene) => {
    setNotice("");
    setResumeId(retryId);
    setReviewId("");
    panelTrigger.current = trigger;
    setSettingsSection(section);
    setSettingsScene(scene);
    setActionError("");
    setView("settings");
  };

  const closePanel = () => {
    setView("workbench");
    setActionError("");
    setReviewId("");
    setResumeId("");
    if (view === "review" || view === "settings" || view === "backfill") {
      const trigger = panelTrigger.current;
      panelTrigger.current = null;
      requestAnimationFrame(() => (trigger?.isConnected ? trigger : historyHeading.current)?.focus({ preventScroll: true }));
    }
  };

  const shownError = actionError || loadError;
  const showErrorInDialog = (view === "backfill" || (view === "review" && reviewingRun)) && !!actionError && !loadError;
  const config = project?.config;
  const progress = config && progressByProject[config.id];
  const cursorCount = Object.keys(project?.cursors ?? {}).length;
  const enginePath = config?.engine === "dsh" ? reverseDocEngineWorkspace(config).trim() : "";
  const loadCatalog = useCallback(async (force: boolean) => {
    const request = ++catalogRequest.current;
    setCatalogMessage("");
    setRefreshingCatalog(force);
    if (!force) setDshCatalog(null);
    if (!enginePath) return;
    try {
      const catalog = await reverseDoc.dshModels(enginePath, force);
      if (request !== catalogRequest.current) return;
      setDshCatalog(catalog);
      if (force) setCatalogMessage(t(!catalog.groups.some(group => group.options.length)
        ? "settings.dshCatalogEmpty" : dshModelAvailable(catalog, config?.dshModel || "")
          ? "desk.refreshed" : "settings.dshMissingModel"));
    } catch {
      if (request === catalogRequest.current) {
        setDshCatalog(null);
        setCatalogMessage(t("settings.dshCatalogFailed"));
      }
    } finally {
      if (request === catalogRequest.current) setRefreshingCatalog(false);
    }
  }, [enginePath, config?.dshModel, t]);
  useEffect(() => {
    void loadCatalog(false);
    return () => { ++catalogRequest.current; };
  }, [loadCatalog, config?.id]);
  const tianjiModel = config?.modelId
    ? aiModels.find((model) => model.id === config.modelId)
    : resolveSceneModel("aiHub", aiModels, sceneBindings);
  const dshLabel = config ? formatReverseDocDshModel(config.dshModel) : "";
  const modelName = config?.engine === "dsh"
    ? (!config.dshModel.trim()
      ? t("settings.engineDefault")
      : dshCatalog && !dshModelAvailable(dshCatalog, config.dshModel)
        ? t("settings.modelUnavailable", { id: dshLabel || config.dshModel })
        : dshLabel || t("settings.dshModelUnverified"))
    : tianjiModel?.name || tianjiModel?.model || (config?.modelId
      ? t("settings.modelUnavailable", { id: config.modelId }) : t("defaults.autoModel"));

  const firstRun = !project?.baselineReady;
  const seed = !firstRun && cursorCount === 0;
  const workspacePath = config?.workspacePath || config?.repoPath;
  const modelMissing = config?.engine === "dsh"
    ? !!dshCatalog && (!dshCatalog.groups.some(group => group.options.length) || !dshModelAvailable(dshCatalog, config.dshModel))
    : !tianjiModel;
  const openPolicy = (scene: ReverseDocScene, trigger: HTMLButtonElement) => openSettings("prompts", trigger, "", scene);
  const review = (run: ReverseDocRun, compact = false) => config && (
    <ReverseDocRunReview key={run.id} projectId={config.id} run={run} compact={compact} busy={workspaceBusy}
      ending={endingRunId === run.id} discardError={discardError?.runId === run.id ? discardError.message : ""}
      qualityDisabled={qualityDisabled}
      progress={run.status === "running" && progress?.runId === run.id ? progress : null}
      actionsBlocked={deliveryPending || (!!activeRun && run.id !== activeRun.id)}
      initialTab={compact ? "overview" : reviewSection}
      onDetails={compact ? (trigger, section) => openRun(run, trigger, section) : undefined}
      onOpenRepo={() => {
        setCurrentGitRepo(config.repoPath);
        window.location.hash = "git";
      }}
      onChangeModel={(trigger) => openSettings("engine", trigger, run.id)}
      onRefreshModels={enginePath ? () => void loadCatalog(true) : undefined}
      refreshingCatalog={refreshingCatalog} catalogMessage={catalogMessage}
      onAction={(action, trigger) => void changeRun(action, run, trigger)} />
  );

  return (
    <div className="page-scrollable rd-page">
      {shownError && !showErrorInDialog && (
        <div className="rd-alert card" role="alert">
          <TriangleAlert size={15} /><span>{shownError}</span>
          {loadError && <button type="button" className="btn btn-secondary btn-small" onClick={() => void refresh()}>{t("action.refresh")}</button>}
        </div>
      )}
      {notice && createPortal(<div className="rd-notice" role="status">
        <Check size={16} />{notice}
        <button type="button" className="btn btn-icon btn-ghost" aria-label={t("action.close")} onClick={() => setNotice("")}><X size={14} /></button>
      </div>, document.body)}
      {repoPicker && <ReverseDocRepoPicker
        root={repoPicker.root} repos={repoPicker.repos}
        mode="workspace" onCreate={async (paths, target) => {
          const saved = await reverseDoc.addGroup(repoPicker.root, paths, target);
          showWorkspace(saved);
          await refresh();
        }} onClose={() => setRepoPicker(null)}
      />}
      {projects === null ? (
        !loadError && <div className="rd-empty card" role="status"><Loader2 className="spin" size={22} />{t("loading")}</div>
      ) : !project ? (
        <section className="card rd-onboarding" aria-labelledby="rd-onboarding-title">
          <div className="rd-onboarding-copy">
            <span className="rd-mark"><BookOpen size={22} /></span>
            <h2 id="rd-onboarding-title">{t("onboarding.title")}</h2>
            <p>{t("onboarding.description")}</p>
            <div className="rd-actions">
              <button type="button" className="btn btn-primary" disabled={blocked} onClick={() => void chooseProject()}>
                {busy ? <Loader2 size={15} className="spin" /> : <FolderOpen size={15} />}{t("action.chooseFolder")}
              </button>
              {currentGitRepo && (
                <button type="button" className="btn btn-secondary" disabled={blocked} onClick={() => void chooseProject(currentGitRepo)}>
                  <FolderGit2 size={15} />{t("action.useCurrentRepo")}
                </button>
              )}
            </div>
            {currentGitRepo && <code className="rd-path rd-muted" title={currentGitRepo}>{currentGitRepo}</code>}
          </div>
          <dl className="rd-defaults">
            <div><dt>{t("field.sourceBranch")}</dt><dd>{t("defaults.autoBranch")}</dd></div>
            <div><dt>{t("field.docDir")}</dt><dd>{t("defaults.docDir")}</dd></div>
            <div><dt>{t("field.model")}</dt><dd>{t("defaults.autoModel")}</dd></div>
          </dl>
        </section>
      ) : config && (
        <>
          <section className="card rd-project" aria-label={t("project.label")}>
            <div className="rd-workspace-toolbar">
              <div className="rd-workspace-selection">
                <span className="rd-mark"><FolderGit2 size={21} /></span>
                <div className="rd-workspace-info">
                  <div className="rd-workspace-picker">
                    <Select className="input-field rd-project-select" aria-label={t("project.switch")} value={config.id} disabled={workspaceBusy} onValueChange={value => selectWorkspace(value)}>
                      {projects.map(({ config: item }) => <option key={item.id} value={item.id}>
                        {projects.some(({ config: other }) => other.id !== item.id && other.name === item.name)
                          ? `${item.name} · ${item.workspacePath || item.repoPath}` : item.name}
                      </option>)}
                    </Select>
                    <span className="rd-status" data-status={project.baselineReady ? "ready" : "uninitialized"}>
                      {t(project.baselineReady ? "metric.baselineReady" : "status.uninitialized")}
                    </span>
                  </div>
                  <div className="rd-workspace-meta">
                    <code className="rd-path" title={workspacePath}>{workspacePath}</code>
                    <span>{t("project.repoCount", { count: config.sources.length })}</span>
                    {project.baselineReady && <span>{t("metric.checkpoints", { done: cursorCount, total: config.sources.length })}</span>}
                  </div>
                </div>
              </div>
              <div className="rd-actions rd-project-controls">
                <button type="button" className="btn btn-ghost btn-small rd-workspace-add" disabled={workspaceBusy} onClick={() => void chooseProject()}><Plus size={14} />{t("action.addWorkspace")}</button>
                <button type="button" className="btn btn-secondary btn-small rd-project-settings" aria-haspopup="dialog" disabled={workspaceBusy} onClick={(event) => openSettings("repositories", event.currentTarget)}><Settings2 size={14} />{t("action.settings")}</button>
                <DropdownMenu label={t("action.workspaceActions")} triggerClassName="btn btn-ghost btn-icon rd-workspace-more" disabled={workspaceBusy} portal items={[
                  { label: t("action.resetCursors"), icon: <RotateCcw size={14} />, disabled: !project.baselineReady || cursorCount === 0 || tasksBusy, onClick: () => void resetCursors() },
                  { label: t("action.removeWorkspace"), icon: <Trash2 size={14} />, danger: true, disabled: cannotRemove, onClick: () => void removeWorkspace() },
                ]}><MoreHorizontal size={17} /></DropdownMenu>
              </div>
            </div>
            <div className="rd-overview">
              <WorkspaceOverviewItem icon={<FolderOpen size={17} />} label={t("field.docDir")}
                value={<span className="rd-directory"><span>{projectNameFromPath(config.repoPath)}</span><span>/{normalizePath(config.docDir)}/</span></span>}
                title={`${normalizePath(config.repoPath)}/${normalizePath(config.docDir)}/`}
                disabled={workspaceBusy} onOpen={(event) => openSettings("repositories", event.currentTarget)} />
              <WorkspaceOverviewItem icon={<Cpu size={17} />} label={`${t("field.model")} · ${t(`engine.${config.engine}`)}`} value={modelName} title={modelName}
                disabled={workspaceBusy} onOpen={(event) => openSettings("engine", event.currentTarget)} />
              <WorkspaceOverviewItem icon={<Clock3 size={17} />} label={t("metric.next")}
                value={!config.scheduleEnabled ? t("metric.off") : project.nextRunAt ? formatReverseDocDate(project.nextRunAt, language) : t("metric.waiting")}
                title={!config.scheduleEnabled ? t("metric.configureSchedule") : project.baselineReady ? t("metric.scheduledWrite") : t("metric.scheduleNeedsBaseline")}
                disabled={workspaceBusy} onOpen={(event) => openSettings("schedule", event.currentTarget)} />
            </div>
            {!activeRun && !deliveryPending && (
              <section className="rd-run-section" aria-labelledby="rd-run-title">
                <div className="rd-section-heading">
                  <div className="rd-task-copy">
                    <h3 id="rd-run-title">{t(firstRun ? "run.baselineGroup" : "run.updateGroup")}</h3>
                    <p>{t(firstRun ? "run.baselineHint" : seed ? "desk.lookbackHint" : "run.incrementalHint")}</p>
                  </div>
                  <div className="rd-actions">
                    <button type="button" className="btn btn-primary" disabled={tasksBusy}
                      onClick={() => void start(firstRun ? { kind: "baseline", baselineMode: "atlas" } : { kind: "incremental" })}>
                      {firstRun ? <BookOpen size={15} /> : <Play size={14} />}
                      {t(firstRun ? "action.baseline" : "action.incremental")}
                    </button>
                    {!firstRun && <button type="button" className="btn btn-secondary" disabled={tasksBusy} aria-haspopup="dialog"
                      onClick={(event) => {
                        panelTrigger.current = event.currentTarget;
                        setNotice("");
                        setActionError("");
                        setView("backfill");
                      }}>
                      <CalendarDays size={14} />{t("action.backfill")}
                    </button>}
                    {firstRun ? (
                      <button type="button" className="btn btn-secondary" disabled={tasksBusy} title={t("run.baselineExhaustiveHint")}
                        onClick={() => void start({ kind: "baseline", baselineMode: "exhaustive" })}>
                        <Layers size={15} />{t("action.baselineExhaustive")}
                      </button>
                    ) : (
                      <DropdownMenu label={t("desk.rebuild")} triggerClassName="btn btn-ghost" disabled={tasksBusy} portal items={[
                        { label: t("action.baseline"), icon: <BookOpen size={14} />, onClick: () => void start({ kind: "baseline", baselineMode: "atlas" }) },
                        { label: t("action.baselineExhaustive"), icon: <Layers size={14} />, onClick: () => void start({ kind: "baseline", baselineMode: "exhaustive" }) },
                      ]}>{t("desk.rebuild")}<ChevronDown size={13} /></DropdownMenu>
                    )}
                  </div>
                </div>
                {qualityDisabled && <p className="rd-muted">{t("quality.disabled")}</p>}
                <p className="rd-muted">{t("scope.committedOnly")}</p>
                <div className="rd-review-meta">
                  <span>{t(firstRun ? "scope.baseline" : seed ? "scope.lookback" : "scope.incremental", { count: config.sources.length })}</span>
                  {!seed && <span>{t("scope.target")} <code title={`${config.repoPath}/${config.docDir}`}>{projectNameFromPath(config.repoPath)}/{normalizePath(config.docDir)}/</code></span>}
                </div>
                <ScenePolicyLinks config={config} scenes={firstRun ? ["baseline-atlas", "baseline"] : ["incremental", "backfill", "baseline-atlas", "baseline"]}
                  disabled={tasksBusy} onOpen={openPolicy} />
                {(modelMissing || catalogMessage) && <div className="rd-actions rd-model-check" role="status">
                  <span>{catalogMessage || t("desk.modelCheck")}</span>
                  <button type="button" className="btn btn-secondary btn-small" onClick={(event) => openSettings("engine", event.currentTarget)}>
                    <Cpu size={13} />{t("desk.selectModel")}
                  </button>
                </div>}
              </section>
            )}
          </section>
          {activeRun && review(activeRun, true)}
          {latestCompleted && (!activeRun || deliveryPending || latestCompleted.notifyStatus === "fail") && review(latestCompleted, true)}
          {view === "review" && reviewingRun && (
            <RunDetails key={"details:" + reviewingRun.id} run={reviewingRun} qualityDisabled={qualityDisabled} busy={workspaceBusy} error={actionError} onClose={closePanel}>
              {review(reviewingRun)}
            </RunDetails>
          )}

          <section className="card rd-history" aria-labelledby="rd-history-title">
            <div className="rd-section-heading">
              <h3 id="rd-history-title" ref={historyHeading} tabIndex={-1}><History size={16} />{t("history.title")}</h3>
              {project.runs.length > 0 && <div className="rd-history-filters" role="group" aria-label={t("history.filterLabel")}>
                {HISTORY_FILTERS.map((filter) => <button key={filter} type="button" className="rd-history-filter"
                  aria-pressed={historyFilter === filter} onClick={() => setHistoryFilter(filter)}>
                  {t(`history.filters.${filter}`)} <span>{project.runs.filter(run => matchesHistory(run, filter)).length}</span>
                </button>)}
              </div>}
            </div>
            {filteredRuns.length ? (
              <div className="rd-history-table">
                <div className="rd-history-columns" aria-hidden="true">
                  <span>{t("history.task")}</span><span>{t("history.status")}</span>
                  <span>{t("history.time")}</span><span>{t("history.duration")}</span>
                  <span className="rd-history-count">{t("history.changes")}</span>
                </div>
                <ul key={`${config.id}:${historyFilter}`} className="rd-history-list">
                  {filteredRuns.map((run) => {
                    const durationMs = run.finishedAt ? reverseDocRunDurationMs(run) : null;
                    const duration = durationMs != null ? formatReverseDocDuration(durationMs) : "";
                    const kind = t(reverseDocRunKindKey(run));
                    const KindIcon = run.kind === "backfill" ? CalendarDays : run.kind === "incremental" ? RefreshCw : Layers;
                    const timestamp = run.finishedAt || run.startedAt;
                    return (
                      <li key={run.id}>
                        <button type="button" className="rd-history-row" aria-haspopup="dialog" onClick={(event) => openRun(run, event.currentTarget)}>
                          <span className="rd-history-kind"><KindIcon size={14} /><b>{kind}</b></span>
                          <RunStatus run={run} qualityDisabled={qualityDisabled} />
                          <time dateTime={timestamp}>{formatReverseDocDate(timestamp, language)}</time>
                          <span className="rd-history-duration">{duration || "—"}</span>
                          <span className="rd-history-count">{run.files.length > 0 || run.status === "completed"
                            ? t(reverseDocResultKey(run), { count: run.files.length }) : "—"}</span>
                          <ChevronRight size={15} className="rd-history-chevron" aria-hidden="true" />
                        </button>
                      </li>
                    );
                  })}
                </ul>
              </div>
            ) : <div className="rd-history-empty"><History size={22} /><p>{t(project.runs.length ? "history.filterEmpty" : "history.empty")}</p></div>}
          </section>
          {view === "settings" && (
            <ReverseDocSettings
              key={config.id}
              initial={config}
              configFingerprint={project.configFingerprint}
              initialSection={settingsSection}
              initialScene={settingsScene}
              resume={!!resumeId}
              cursors={project.cursors}
              baselineReady={project.baselineReady}
              blockedReason={activeRun ? t("desk.lockedSources") : undefined}
              busy={busy}
              onClose={closePanel}
              onSaving={setSaving}
              onSaved={(saved) => {
                ++activeFetch.current;
                setProjects((current) => current?.map((item) => item.config.id === saved.config.id ? saved : item) ?? [saved]);
                closePanel();
                if (resumeId) {
                  clearProgress(saved.config.id);
                  void perform(() => reverseDoc.retry(saved.config.id, resumeId));
                } else {
                  setNotice(t("notice.saved"));
                }
              }}
            />
          )}
          {view === "backfill" && <BackfillDialog busy={blocked} onClose={closePanel} onStart={start} error={showErrorInDialog ? actionError : ""} context={
            <div className="rd-review-meta">
              <span>{t("scope.backfill", { count: config.sources.length })}</span>
              <span>{t("scope.target")} <code title={`${config.repoPath}/${config.docDir}`}>{projectNameFromPath(config.repoPath)}/{normalizePath(config.docDir)}/</code></span>
              <span>{t(`engine.${config.engine}`)} · {modelName}</span>
              <span>{t("policy.action", { scene: t(reverseDocSceneKey("backfill")), policy: t(config.scenePrompts?.backfill?.trim() ? "policy.custom" : "policy.builtIn") })}</span>
            </div>
          } />}
        </>
      )}
    </div>
  );
}
