import Select from "./Select";
import { useCallback, useEffect, useRef, useState, type MouseEventHandler, type ReactNode } from "react";
import { listen } from "@tauri-apps/api/event";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import {
  BookOpen, CalendarDays, Check, ChevronRight, Clock3, Cpu, FileText, History,
  FolderGit2, FolderOpen, Layers, Loader2, MoreHorizontal, Play, Plus, RotateCcw, Settings2, Trash2, TriangleAlert,
} from "lucide-react";
import { useGlobalStore } from "../core/store";
import { projectNameFromPath } from "../core/pathUtils";
import type { GitScannedRepo } from "../core/types";
import { useInvokeErrorTranslator } from "../hooks/useInvokeError";
import { resolveSceneModel } from "../lib/aiSceneModels";
import {
  REVERSE_DOC_SCAN_DEPTH, REVERSE_DOC_UPDATED, formatReverseDocDate, formatReverseDocDshModel, formatReverseDocDuration, isUnfinishedRun,
  reverseDoc, reverseDocPathKey, reverseDocRunDurationMs, reverseDocRunKindKey, scanReverseDocParent,
  type ReverseDocProject, type ReverseDocRun, type ReverseDocRunAction, type ReverseDocRunRequest,
} from "../lib/reverseDoc";
import { useConfirm } from "./ConfirmModal";
import ModalTitleRow from "./ModalTitleRow";
import DropdownMenu from "./DropdownMenu";
import ReverseDocRunReview from "./reverseDoc/ReverseDocRunReview";
import ReverseDocSettings, { type ReverseDocSettingsSection } from "./reverseDoc/ReverseDocSettings";
import ReverseDocRepoPicker from "./reverseDoc/ReverseDocRepoPicker";
import { localDateKey, shiftDateKey } from "./workTodo/utils";

type View = "workbench" | "review" | "settings" | "backfill";
const BACKFILL_QUICK_DAYS = [1, 3, 7, 14, 30] as const;
const HISTORY_FILTERS = ["all", "completed", "failed", "unfinished"] as const;
type HistoryFilter = (typeof HISTORY_FILTERS)[number];

function RunStatus({ run }: { run: ReverseDocRun }) {
  const { t } = useTranslation("reverseDoc");
  return <span className="rd-status" data-status={run.status}>{t(`status.${run.status}`)}</span>;
}

function WorkspaceOverviewItem({ icon, label, value, detail, title, disabled, onOpen }: {
  icon: ReactNode;
  label: string;
  value: ReactNode;
  detail?: string;
  title?: string;
  disabled?: boolean;
  onOpen?: MouseEventHandler<HTMLButtonElement>;
}) {
  const content = <>
    <span className="rd-overview-label">{icon}{label}</span>
    <span className="rd-overview-value">{value}</span>
    {detail && <span className="rd-overview-detail">{detail}</span>}
  </>;
  return onOpen ? (
    <button type="button" className="rd-overview-item" title={title} aria-haspopup="dialog" disabled={disabled} onClick={onOpen}>
      {content}<ChevronRight size={14} className="rd-overview-chevron" aria-hidden="true" />
    </button>
  ) : <div className="rd-overview-item">{content}</div>;
}

function RunDetails({ run, projectId, busy, actionsBlocked, error, onClose, onAction }: {
  run: ReverseDocRun;
  projectId: string;
  busy: boolean;
  actionsBlocked: boolean;
  error: string;
  onClose: () => void;
  onAction: (action: ReverseDocRunAction) => void;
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
          const controls = Array.from(dialog.querySelectorAll<HTMLElement>("button, summary, [tabindex='0']"))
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
        <ModalTitleRow title={t("review.runTitle")} badge={<RunStatus run={run} />} onClose={onClose} disabled={busy} />
        <div className="rd-review-dialog-body">
          {error && <p className="rd-error" role="alert">{error}</p>}
          <ReverseDocRunReview projectId={projectId} run={run} busy={busy} actionsBlocked={actionsBlocked} onAction={onAction} />
        </div>
      </div>
    </div>, document.body,
  );
}

function BackfillDialog({ busy, error, onClose, onStart }: {
  busy: boolean;
  error: string;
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
  const pickDirectory = useGlobalStore((state) => state.invokePickDirectory);
  const aiModels = useGlobalStore((state) => state.aiModels);
  const sceneBindings = useGlobalStore((state) => state.settings.aiSceneModels);
  const [projects, setProjects] = useState<ReverseDocProject[] | null>(null);
  const [view, setView] = useState<View>(() => new URLSearchParams(window.location.hash.split("?")[1]).has("settings") ? "settings" : "workbench");
  const [settingsSection, setSettingsSection] = useState<ReverseDocSettingsSection>(() => new URLSearchParams(window.location.hash.split("?")[1]).get("settings") === "engine" ? "engine" : "repositories");
  const [reviewId, setReviewId] = useState("");
  const [historyFilter, setHistoryFilter] = useState<HistoryFilter>("all");
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [loadError, setLoadError] = useState("");
  const [actionError, setActionError] = useState("");
  const [notice, setNotice] = useState("");
  const [repoPicker, setRepoPicker] = useState<{ root: string; repos: GitScannedRepo[] } | null>(null);
  const activeFetch = useRef(0);
  const mounted = useRef(false);
  const actionPending = useRef(false);
  const confirmPending = useRef(false);
  const panelTrigger = useRef<HTMLButtonElement | null>(null);
  const historyHeading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    const id = new URLSearchParams(window.location.hash.split("?")[1]).get("project");
    if (id && projects?.some(project => project.config.id === id) && id !== selectedId) setSettings({ reverseDocProjectId: id });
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

  const project = projects?.find(({ config }) => config.id === selectedId) ?? projects?.[0];
  const activeRun = project?.runs.find(isUnfinishedRun);
  // The active run has its own progress card; the overview shows a different run.
  const lastRun = project?.runs.find((run) => run.id !== activeRun?.id);
  const latestCompleted = project?.runs.find((run) => run.status === "completed");
  const reviewingRun = project?.runs.find((run) => run.id === reviewId);
  const filteredRuns = (project?.runs ?? []).filter((run) => historyFilter === "all"
    || (historyFilter === "unfinished" ? isUnfinishedRun(run) : run.status === historyFilter));
  const deliveryPending = latestCompleted?.notifyStatus === "pending";
  const workspaceBusy = busy || confirming;
  const blocked = workspaceBusy || deliveryPending;
  const tasksBusy = blocked || !!activeRun;
  const cannotRemove = blocked || activeRun?.status === "running";

  const selectWorkspace = (id: string | undefined) => {
    setSettings({ reverseDocProjectId: id });
    setReviewId("");
    setHistoryFilter("all");
    setView("workbench");
    setActionError("");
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
        message: t("confirm.resetCursors.body"),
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

  const changeRun = async (action: ReverseDocRunAction, run: ReverseDocRun) => {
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
        if (!accepted) return;
      } finally {
        confirmPending.current = false;
        setConfirming(false);
      }
    }
    await perform(async () => {
      await reverseDoc[action](id, run.id);
      if (action === "discard" && view === "review") closePanel();
    }, action === "discard" ? t("notice.discarded") : undefined);
  };

  const openRun = (run: ReverseDocRun, trigger: HTMLButtonElement) => {
    panelTrigger.current = trigger;
    setReviewId(run.id);
    setView("review");
    setActionError("");
    setNotice("");
  };

  const openSettings = (section: ReverseDocSettingsSection, trigger: HTMLButtonElement) => {
    panelTrigger.current = trigger;
    setSettingsSection(section);
    setActionError("");
    setView("settings");
  };

  const closePanel = () => {
    setView("workbench");
    setActionError("");
    if (view === "review") setReviewId("");
    if (view === "review" || view === "settings") {
      const trigger = panelTrigger.current;
      panelTrigger.current = null;
      requestAnimationFrame(() => (trigger?.isConnected ? trigger : historyHeading.current)?.focus({ preventScroll: true }));
    }
  };

  const shownError = actionError || loadError;
  const showErrorInDialog = (view === "backfill" || (view === "review" && reviewingRun)) && !!actionError && !loadError;
  const config = project?.config;
  const cursorCount = Object.keys(project?.cursors ?? {}).length;
  const tianjiModel = config?.modelId
    ? aiModels.find((model) => model.id === config.modelId)
    : resolveSceneModel("aiHub", aiModels, sceneBindings);
  const modelName = config?.engine === "dsh"
    ? formatReverseDocDshModel(config.dshModel) || t("settings.engineDefault")
    : tianjiModel?.name || tianjiModel?.model || (config?.modelId
      ? t("settings.modelUnavailable", { id: config.modelId }) : t("defaults.autoModel"));

  return (
    <div className="page-scrollable rd-page">
      {shownError && !showErrorInDialog && (
        <div className="rd-alert card" role="alert">
          <TriangleAlert size={15} /><span>{shownError}</span>
          {loadError && <button type="button" className="btn btn-secondary btn-small" onClick={() => void refresh()}>{t("action.refresh")}</button>}
        </div>
      )}
      {notice && <div className="rd-notice" role="status"><Check size={15} />{notice}</div>}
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
              <label className="rd-workspace-picker">
                <span>{t("project.switch")}</span>
                <Select className="input-field rd-project-select" aria-label={t("project.switch")} value={config.id} disabled={workspaceBusy} onValueChange={value => selectWorkspace(value)}>
                  {projects.map(({ config: item }) => <option key={item.id} value={item.id}>
                    {projects.some(({ config: other }) => other.id !== item.id && other.name === item.name)
                      ? `${item.name} · ${item.workspacePath || item.repoPath}` : item.name}
                  </option>)}
                </Select>
                <span className="rd-workspace-count">{t("project.workspaceCount", { count: projects.length })}</span>
              </label>
                <button type="button" className="btn btn-ghost btn-small rd-workspace-add" disabled={workspaceBusy} onClick={() => void chooseProject()}><Plus size={14} />{t("action.addWorkspace")}</button>
              </div>
              <div className="rd-actions rd-project-controls">
                <button type="button" className="btn btn-secondary btn-small rd-project-settings" aria-haspopup="dialog" disabled={workspaceBusy} onClick={(event) => openSettings("repositories", event.currentTarget)}><Settings2 size={14} />{t("action.settings")}</button>
                <DropdownMenu label={t("action.workspaceActions")} triggerClassName="btn btn-ghost btn-icon rd-workspace-more" disabled={workspaceBusy} portal items={[
                  { label: t("action.removeWorkspace"), icon: <Trash2 size={14} />, danger: true, disabled: cannotRemove, onClick: () => void removeWorkspace() },
                ]}><MoreHorizontal size={17} /></DropdownMenu>
              </div>
            </div>
            <div className="rd-project-top">
              <span className="rd-mark"><FolderGit2 size={22} /></span>
              <div className="rd-project-identity">
                <h2>{config.name}</h2>
                <code className="rd-path" title={config.workspacePath || config.repoPath}>{config.workspacePath || config.repoPath}</code>
              </div>
              <div className="rd-baseline-summary">
                <div className="rd-baseline-status">
                  <span className="rd-status" data-status={project.baselineReady ? "ready" : "uninitialized"}>
                    {t(project.baselineReady ? "metric.baselineReady" : "status.uninitialized")}
                  </span>
                  <button type="button" className="btn btn-ghost btn-small rd-reset-cursors" aria-haspopup="dialog"
                    disabled={!project.baselineReady || cursorCount === 0 || blocked || !!activeRun} onClick={() => void resetCursors()}>
                    <RotateCcw size={13} />{t("action.resetCursors")}
                  </button>
                </div>
                <p className="rd-baseline-detail">
                  <span>{t("project.repoCount", { count: config.sources.length })}</span>
                  {project.baselineReady && <span>{cursorCount ? t("metric.cursorCount", { count: cursorCount }) : t("metric.noCheckpoints")}</span>}
                </p>
              </div>
            </div>
            <div className="rd-overview">
              <WorkspaceOverviewItem icon={<FolderOpen size={14} />} label={t("field.targetRepo")}
                value={<b>{projectNameFromPath(config.repoPath)}</b>} detail={`${config.docDir.replace(/\/+$/, "")}/`}
                title={config.repoPath} disabled={workspaceBusy} onOpen={(event) => openSettings("repositories", event.currentTarget)} />
              <WorkspaceOverviewItem icon={<Cpu size={14} />} label={t("field.model")} value={<b>{modelName}</b>}
                detail={t(`engine.${config.engine}`)} title={modelName} disabled={workspaceBusy} onOpen={(event) => openSettings("engine", event.currentTarget)} />
              <WorkspaceOverviewItem icon={<FileText size={14} />} label={t(activeRun ? "metric.previous" : "metric.latest")}
                value={lastRun ? <><b>{t(reverseDocRunKindKey(lastRun))}</b><RunStatus run={lastRun} /></> : <b>{t(activeRun ? "metric.noPreviousRuns" : "metric.noRuns")}</b>}
                detail={lastRun && formatReverseDocDate(lastRun.finishedAt || lastRun.startedAt, language)}
                onOpen={lastRun && ((event) => openRun(lastRun, event.currentTarget))} />
              <WorkspaceOverviewItem icon={<Clock3 size={14} />} label={t("metric.next")}
                value={<b>{!config.scheduleEnabled ? t("metric.off") : project.nextRunAt ? formatReverseDocDate(project.nextRunAt, language) : t("metric.waiting")}</b>}
                detail={!config.scheduleEnabled ? t("metric.configureSchedule")
                  : project.baselineReady ? t("metric.scheduledWrite") : t("metric.scheduleNeedsBaseline")}
                disabled={workspaceBusy} onOpen={(event) => openSettings("schedule", event.currentTarget)} />
            </div>
          </section>

          {activeRun && (
            <ReverseDocRunReview
              key={`summary:${activeRun.id}`}
              projectId={config.id}
              run={activeRun}
              busy={blocked}
              compact
              onDetails={(trigger) => openRun(activeRun, trigger)}
              onAction={(action) => void changeRun(action, activeRun)}
            />
          )}
          {view === "review" && reviewingRun && (
            <RunDetails
              key={`details:${reviewingRun.id}`}
              projectId={config.id}
              run={reviewingRun}
              busy={workspaceBusy}
              actionsBlocked={deliveryPending || (!!activeRun && reviewingRun.id !== activeRun.id)}
              error={actionError}
              onAction={(action) => void changeRun(action, reviewingRun)}
              onClose={closePanel}
            />
          )}

          <section className="card rd-run-section" aria-labelledby="rd-run-title">
            <div className="rd-section-heading">
              <h3 id="rd-run-title">{t("run.title")}</h3>
              {activeRun ? (activeRun.status !== "running" && <p>{t("run.blocked")}</p>)
                : deliveryPending ? <p>{t("run.delivering")}</p> : null}
            </div>
            <div className="rd-task-groups">
              <section className="rd-task-group" aria-labelledby="rd-baseline-tasks">
                <h4 id="rd-baseline-tasks">{t("run.baselineGroup")}</h4>
                <button type="button" className="rd-task" data-featured={!project.baselineReady} aria-label={t("action.baseline")} disabled={tasksBusy} onClick={() => void start({ kind: "baseline", baselineMode: "atlas" })}>
                  <span className="rd-task-icon"><BookOpen size={17} /></span>
                  <span className="rd-task-copy"><b>{t("action.baseline")}</b><span className="rd-task-description">{t("run.baselineHint")}</span></span>
                  <ChevronRight size={15} className="rd-task-chevron" />
                </button>
                <button type="button" className="rd-task" aria-label={t("action.baselineExhaustive")} disabled={tasksBusy} onClick={() => void start({ kind: "baseline", baselineMode: "exhaustive" })}>
                  <span className="rd-task-icon"><Layers size={17} /></span>
                  <span className="rd-task-copy"><b>{t("action.baselineExhaustive")}</b><span className="rd-task-description">{t("run.baselineExhaustiveHint")}</span></span>
                  <ChevronRight size={15} className="rd-task-chevron" />
                </button>
              </section>
              <section className="rd-task-group" aria-labelledby="rd-update-tasks">
                <h4 id="rd-update-tasks">{t("run.updateGroup")}</h4>
                <button type="button" className="rd-task" data-featured={project.baselineReady} aria-label={t("action.incremental")} title={project.baselineReady ? undefined : t("metric.baselineNeeded")} disabled={tasksBusy || !project.baselineReady} onClick={() => void start({ kind: "incremental" })}>
                  <span className="rd-task-icon"><Play size={17} /></span>
                  <span className="rd-task-copy"><b>{t("action.incremental")}</b><span className="rd-task-description">{t("run.incrementalHint")}</span></span>
                  <ChevronRight size={15} className="rd-task-chevron" />
                </button>
                <button type="button" className="rd-task" aria-haspopup="dialog" aria-label={t("action.backfill")} title={project.baselineReady ? undefined : t("metric.baselineNeeded")} disabled={tasksBusy || !project.baselineReady} onClick={() => { setActionError(""); setView("backfill"); }}>
                  <span className="rd-task-icon"><CalendarDays size={17} /></span>
                  <span className="rd-task-copy"><b>{t("action.backfill")}</b><span className="rd-task-description">{t("run.backfillHint")}</span></span>
                  <ChevronRight size={15} className="rd-task-chevron" />
                </button>
              </section>
            </div>
          </section>

          <section className="card rd-history" aria-labelledby="rd-history-title">
            <div className="rd-section-heading">
              <h3 id="rd-history-title" ref={historyHeading} tabIndex={-1}><History size={16} />{t("history.title")}</h3>
              {project.runs.length > 0 && <div className="rd-history-filters" role="group" aria-label={t("history.filterLabel")}>
                {HISTORY_FILTERS.map((filter) => <button key={filter} type="button" className="rd-history-filter"
                  aria-pressed={historyFilter === filter} onClick={() => setHistoryFilter(filter)}>
                  {t(`history.filters.${filter}`)}
                </button>)}
              </div>}
            </div>
            {filteredRuns.length ? (
              <ul key={`${config.id}:${historyFilter}`} className="rd-history-list">
                {filteredRuns.map((run) => {
                  const durationMs = run.finishedAt ? reverseDocRunDurationMs(run) : null;
                  const duration = durationMs != null ? formatReverseDocDuration(durationMs) : "";
                  const kind = t(reverseDocRunKindKey(run));
                  const timestamp = run.finishedAt || run.startedAt;
                  return (
                    <li key={run.id}>
                      <button type="button" className="rd-history-row" aria-haspopup="dialog" onClick={(event) => openRun(run, event.currentTarget)}>
                        <span className="rd-history-kind"><FileText size={15} /><b>{kind}</b></span>
                        <RunStatus run={run} />
                        <time dateTime={timestamp}>{formatReverseDocDate(timestamp, language)}</time>
                        <span className="rd-history-duration">{duration && t("review.duration", { duration })}</span>
                        <span className="rd-history-count">{run.status === "completed" && run.files.length === 0
                          ? t("history.noChanges") : t("review.fileCount", { count: run.files.length })}</span>
                        <ChevronRight size={15} className="rd-history-chevron" aria-hidden="true" />
                      </button>
                    </li>
                  );
                })}
              </ul>
            ) : <div className="rd-history-empty"><History size={22} /><p>{t(project.runs.length ? "history.filterEmpty" : "history.empty")}</p></div>}
          </section>
          {view === "settings" && (
            <ReverseDocSettings
              key={config.id}
              initial={config}
              configFingerprint={project.configFingerprint}
              initialSection={settingsSection}
              busy={busy}
              onClose={closePanel}
              onSaving={setBusy}
              onSaved={(saved) => {
                ++activeFetch.current;
                setProjects((current) => current?.map((item) => item.config.id === saved.config.id ? saved : item) ?? [saved]);
                closePanel();
                setNotice(t("notice.saved"));
              }}
            />
          )}
          {view === "backfill" && <BackfillDialog busy={blocked} onClose={closePanel} onStart={start} error={showErrorInDialog ? actionError : ""} />}
        </>
      )}
    </div>
  );
}
