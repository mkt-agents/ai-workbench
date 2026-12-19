import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, ChevronRight, Columns2, Copy, Cpu, FileDiff, FolderOpen, Loader2, RefreshCw, Rows2, Square, X } from "lucide-react";
import { invocations } from "../../core/store/invocations";
import { useInvokeErrorTranslator } from "../../hooks/useInvokeError";
import {
  formatReverseDocDate, formatReverseDocDuration, isAwaitingReverseDocReview, reverseDoc, reverseDocDisplayStatus, reverseDocResultKey, reverseDocRunDurationMs, reverseDocRunKindKey,
  formatReverseDocDshModel, reverseDocCoverageIssue, type ReverseDocDetails, type ReverseDocProgress, type ReverseDocRun, type ReverseDocRunAction,
} from "../../lib/reverseDoc";
import { useDiffView, type DiffMode } from "../git/useDiffView";
import ReverseDocResearch, { ResearchPreview, SessionStatus } from "./ReverseDocResearch";

type DiffState = { text: string; error: string } | null;
const ignoreApply = () => { /* The document review is read-only. */ };

/** Prefer root-cause text over the long batch file list (supports old and new detail shapes). */
function splitBatchFailureDetail(detail: string): { headline: string; reason: string; meta: string; files: string } | null {
  const text = detail.replace(/\r\n/g, "\n").trim();
  if (!text.includes("批生成失败") || !text.includes("本批文件：")) return null;
  const filesAt = text.indexOf("本批文件：");
  const afterFilesLabel = text.slice(filesAt + "本批文件：".length);
  // New: reason sits before meta/files. Old: reason sits after the file list behind a blank line.
  const legacySplit = afterFilesLabel.split(/\n\n+/);
  const files = (legacySplit[0] || "").trim();
  const legacyReason = legacySplit.slice(1).join("\n\n").trim();
  const beforeFiles = text.slice(0, filesAt).trimEnd();
  const metaMatch = beforeFiles.match(/\n来源仓库：[\s\S]*$/);
  const meta = metaMatch ? metaMatch[0].trim() : "";
  const headBlock = metaMatch && metaMatch.index != null
    ? beforeFiles.slice(0, metaMatch.index).trim()
    : beforeFiles;
  const headLines = headBlock.split("\n");
  const headline = headLines[0] || headBlock;
  const inlineReason = headLines.slice(1).join("\n").trim();
  return {
    headline,
    reason: inlineReason || legacyReason,
    meta,
    files,
  };
}

function formatEta(ms: number, t: (key: string, opts?: Record<string, unknown>) => string): string {
  const totalMinutes = Math.max(1, Math.round(ms / 60_000));
  if (totalMinutes < 60) return t("progress.etaMinutes", { count: totalMinutes });
  const hours = Math.floor(totalMinutes / 60);
  const minutes = totalMinutes % 60;
  if (minutes === 0) return t("progress.etaHours", { count: hours });
  return t("progress.etaHoursMinutes", { hours, minutes });
}

function sourceLeaf(path: string): string {
  const normalized = path.replace(/\\/g, "/").replace(/\/+$/, "");
  const leaf = normalized.slice(normalized.lastIndexOf("/") + 1);
  return leaf || path;
}

function ReadOnlyDiff({ text }: { text: string }) {
  const { t } = useTranslation("reverseDoc");
  const [mode, setMode] = useState<DiffMode>("unified");
  const diff = useDiffView({
    text, view: mode, wrap: true, fold: true, words: false,
    canStage: false, staged: false, busy: false, onApply: ignoreApply,
  });
  if (!text.trim()) return <p className="rd-diff-placeholder">{t("review.emptyDiff")}</p>;
  if (diff.parsed.binary) return <p className="rd-diff-placeholder">{t("review.binaryDiff")}</p>;
  if (!diff.parsed.hunks.length) return <pre className="rd-diff-placeholder">{text}</pre>;
  return (
    <>
      <div className="rd-diff-tools">
        <span className="rd-diff-count"><span className="rd-add" title={t("review.added")}>+{diff.parsed.adds}</span><span className="rd-rem" title={t("review.removed")}>−{diff.parsed.dels}</span></span>
        <div className="rd-actions" role="group" aria-label={t("review.layout")}>
          <button type="button" className="btn btn-secondary btn-small rd-diff-mode" aria-pressed={mode === "unified"} onClick={() => setMode("unified")}><Rows2 size={13} />{t("review.unified")}</button>
          <button type="button" className="btn btn-secondary btn-small rd-diff-mode" aria-pressed={mode === "split"} onClick={() => setMode("split")}><Columns2 size={13} />{t("review.split")}</button>
        </div>
      </div>
      {mode === "split" && <div className="rd-diff-column-head"><span>{t("review.before")}</span><span>{t("review.after")}</span></div>}
      <div className="rd-diff-scroll dv" tabIndex={0} aria-label={t("review.diff")}>
        {diff.body}
      </div>
    </>
  );
}

function FileDiffPanel({ projectId, runId, path }: { projectId: string; runId: string; path: string }) {
  const { t } = useTranslation("reverseDoc");
  const describeError = useInvokeErrorTranslator();
  const [diff, setDiff] = useState<DiffState>(null);
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let current = true;
    setDiff(null);
    void reverseDoc.diff(projectId, runId, path).then(
      (text) => { if (current) setDiff({ text, error: "" }); },
      (error) => { if (current) setDiff({ text: "", error: describeError(error) || t("error.diff") }); },
    );
    return () => { current = false; };
  }, [attempt, describeError, path, projectId, runId, t]);
  return (
    <div className="rd-diff-panel">
      <div className="rd-diff-path"><FileDiff size={14} /><code title={path}>{path}</code></div>
      {diff === null ? (
        <p className="rd-diff-placeholder" role="status"><Loader2 size={15} className="spin" />{t("review.loadingDiff")}</p>
      ) : diff.error ? (
        <div className="rd-diff-placeholder rd-error" role="alert">
          <span>{diff.error}</span>
          <button type="button" className="btn btn-secondary btn-small" onClick={() => setAttempt((value) => value + 1)}>{t("action.refresh")}</button>
        </div>
      ) : <ReadOnlyDiff text={diff.text} />}
    </div>
  );
}

const reviewTabs = ["overview", "research", "files", "coverage", "quality", "logs"] as const;
export type ReverseDocReviewTab = typeof reviewTabs[number];

function blockingTab(run: ReverseDocRun): "coverage" | "quality" | undefined {
  if (run.status !== "failed" || (run.nextAction !== "repair" && run.nextAction !== "verify")) return;
  if (run.errorKind === "coverage") return "coverage";
  if (run.errorKind === "quality" || run.nextAction === "repair" ||
      (run.qualityReview && run.qualityReview.verdict !== "approved")) return "quality";
}

function TechnicalDetails({ detail }: { detail: string }) {
  const { t } = useTranslation("reverseDoc");
  const [result, setResult] = useState("");
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(detail);
      setResult(t("desk.copied"));
    } catch {
      setResult(t("desk.copyFailed"));
    }
  };
  return (
    <details className="rd-technical">
      <summary>{t("desk.technical")}</summary>
      <pre className="rd-log">{detail}</pre>
      <div className="rd-actions">
        <button type="button" className="btn btn-secondary btn-small" onClick={() => void copy()}><Copy size={13} />{t("desk.copy")}</button>
        {result && <span role="status">{result}</span>}
      </div>
    </details>
  );
}

function RunProgress({ run, progress, now, onResearch }: {
  run: ReverseDocRun;
  progress: ReverseDocProgress | null;
  now: number;
  onResearch?: (trigger: HTMLButtonElement) => void;
}) {
  const { t } = useTranslation("reverseDoc");
  const phase = progress?.phase || run.phase;
  const label = t(`desk.phases.${phase}`, { defaultValue: t(`progress.phase.${phase}`, { defaultValue: t("run.running") }) });
  // A scene may explore indefinitely. Only count work reported by the engine or the legacy batch pipeline.
  const legacy = !progress && !run.engineDriven && phase === "generate";
  const total = progress?.total ?? (legacy ? run.totalFiles || run.totalBatches : 0);
  const done = progress?.done ?? (legacy ? run.totalFiles ? run.completedFiles || 0 : run.completedBatches : 0);
  const known = total > 0 && done >= 0 && done <= total;
  const count = known && (progress ? t("desk.units", { done, total })
    : t(run.totalFiles ? "progress.files" : "review.batch", { done, total }));
  const duration = reverseDocRunDurationMs(run, now);
  const preview = onResearch && !!(run.researchPlan || run.researchTasks?.length || run.findingCount);
  const activity = progress?.recent?.length ? <ol className="rd-activity" aria-label={t("desk.recent")}>
    {progress.recent.map(({ time, detail }, index) => <li key={index}>
      <time>{time}</time><span title={detail}>{detail}</span>
    </li>)}
  </ol> : run.detail && <p className="rd-run-detail">{run.detail}</p>;
  const eta = legacy && duration && run.completedBatches > 0 && run.totalBatches > run.completedBatches
    ? formatEta(duration / run.completedBatches * (run.totalBatches - run.completedBatches), t) : null;
  return (
    <div className="rd-run-progress">
      <div className="rd-run-progress-heading" role="status">
        <span className="rd-run-progress-phase"><Loader2 size={13} className="spin" />{label}</span>
        {count && <span className="rd-run-progress-count">{count}</span>}
      </div>
      <div className="rd-run-progress-track" role="progressbar" aria-label={label} data-indeterminate={!known}
        aria-valuenow={known ? done : undefined} aria-valuemax={known ? total : undefined}>
        <span className="rd-run-progress-fill" style={{ width: known ? `${done / total * 100}%` : "35%" }} />
      </div>
      {eta && <p className="rd-run-progress-eta">{t("progress.eta", { eta })}</p>}
      <SessionStatus run={run} onOpen={preview ? undefined : onResearch} />
      {preview ? <div className="rd-research-live">
        <div>
          {run.researchPlan && <div className="rd-research-focus">
            <b>{t("research.plan")}</b><span title={run.researchPlan}>{run.researchPlan}</span>
          </div>}
          {activity}
        </div>
        <ResearchPreview run={run} onOpen={onResearch} />
      </div> : activity}
    </div>
  );
}

function ReviewFiles({ projectId, run, initialFile }: { projectId: string; run: ReverseDocRun; initialFile: string }) {
  const { t } = useTranslation("reverseDoc");
  const [query, setQuery] = useState("");
  const [selectedFile, setSelectedFile] = useState(initialFile);
  const filter = query.trim().toLowerCase();
  const files = filter ? run.files.filter(path => path.toLowerCase().includes(filter)) : run.files;
  const file = files.includes(selectedFile) ? selectedFile : files[0];
  if (!run.files.length) return <p className="rd-muted">{t(run.status === "running" ? "desk.pendingFiles" : "review.noFiles")}</p>;
  if (run.status === "discarded" && !run.directWrite) return <p className="rd-muted">{t("desk.removedDraft")}</p>;
  return (
    <div className="rd-review-grid">
      <div className="rd-review-files">
        <input type="search" className="input-field" value={query} aria-label={t("desk.search")} placeholder={t("desk.search")} onChange={event => setQuery(event.target.value)} />
        <ul>
          {files.map(path => <li key={path}>
            <button type="button" aria-pressed={path === file} className="rd-file" title={path} onClick={() => setSelectedFile(path)}>
              <FileDiff size={14} /><code>{path}</code>
            </button>
          </li>)}
        </ul>
      </div>
      {!file || run.status === "running"
        ? <p className="rd-diff-placeholder">{t(file ? "desk.pendingFiles" : "desk.noMatch")}</p>
        : <FileDiffPanel key={file} projectId={projectId} runId={run.id} path={file} />}
    </div>
  );
}

function Coverage({ run, details }: { run: ReverseDocRun; details: ReverseDocDetails | null }) {
  const { t } = useTranslation("reverseDoc");
  const sources = details?.sources;
  const heads = sources ? [] : Object.entries(run.sourceHeads || {});
  return (
    <>
      {details && !details.coverage.length && <p className="rd-muted">{t("desk.noCoverage")}</p>}
      {!!details?.coverage.length && <ul className="rd-coverage">
        {details.coverage.map(({ path, sha, status, evidence }) => <li key={path}>
          <div className="rd-section-heading">
            <code>{path}</code>
            <span className="rd-review-meta"><code title={sha}>{sha.slice(0, 8)}</code>
              <b data-coverage={status}>{t(`desk.source.${status}`, { defaultValue: status })}</b>
            </span>
          </div>
          {evidence && <p className="rd-run-detail">{evidence}</p>}
        </li>)}
      </ul>}
      {!!sources?.length && <details className="rd-evidence" open>
        <summary>{t("review.sourceHeads", { count: sources.length })}</summary>
        <ul className="rd-coverage">
          {sources.map(({ path, branch, sha, base }) => <li key={path}>
            <code>{path}</code>
            <div className="rd-review-meta">
              {branch && <span>{t("field.sourceBranch")} <code>{branch}</code></span>}
              {base && <span>{t("review.baseRevision")} <code title={base}>{base.slice(0, 12)}</code></span>}
              <span>{t("review.sourceRevision")} <code title={sha}>{sha.slice(0, 12)}</code></span>
            </div>
          </li>)}
        </ul>
      </details>}
      {!!heads.length && <details className="rd-evidence" open={!details?.coverage.length}>
        <summary>{t("review.sourceHeads", { count: heads.length })}</summary>
        <ul className="rd-source-heads">
          {heads.map(([source, sha]) => <li key={source} title={source}>
            <code className="rd-source-leaf">{sourceLeaf(source)}</code>
            <code className="rd-source-sha" title={sha}>{sha.slice(0, 8)}</code>
          </li>)}
        </ul>
      </details>}
    </>
  );
}

export default function ReverseDocRunReview({ projectId, run, busy, ending, discardError, actionsBlocked, compact, onAction, onDetails, initialTab,
  progress, onChangeModel, onOpenRepo, onRefreshModels, refreshingCatalog, catalogMessage, qualityDisabled }: {
  projectId: string;
  run: ReverseDocRun;
  busy: boolean;
  ending: boolean;
  discardError: string;
  qualityDisabled: boolean;
  actionsBlocked: boolean;
  compact: boolean;
  progress: ReverseDocProgress | null;
  onAction: (action: ReverseDocRunAction, trigger?: HTMLButtonElement) => void;
  initialTab?: ReverseDocReviewTab;
  onDetails?: (trigger: HTMLButtonElement, section?: ReverseDocReviewTab) => void;
  onChangeModel: (trigger: HTMLButtonElement) => void;
  onOpenRepo: () => void;
  onRefreshModels?: () => void;
  refreshingCatalog: boolean;
  catalogMessage: string;
}) {
  const { t, i18n } = useTranslation("reverseDoc");
  const describeError = useInvokeErrorTranslator();
  const language = i18n.resolvedLanguage || i18n.language;
  const [tab, setTab] = useState<ReverseDocReviewTab>(initialTab ?? blockingTab(run) ?? "overview");
  const [selectedFile, setSelectedFile] = useState("");
  const filesTab = useRef<HTMLButtonElement>(null);
  const [details, setDetails] = useState<ReverseDocDetails | null>(null);
  const [readError, setReadError] = useState("");
  const [attempt, setAttempt] = useState(0);
  const [resolvedDirectory, setResolvedDirectory] = useState<string | null>(null);
  const [directoryError, setDirectoryError] = useState("");
  const [openingDirectory, setOpeningDirectory] = useState(false);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const canRetry = run.status === "failed" || run.status === "cancelled";
  const direct = run.directWrite === true;
  const isDraft = run.status === "draft" && !direct;
  const running = run.status === "running";
  const completed = run.status === "completed";
  const discarded = run.status === "discarded";
  const notifyFailed = completed && run.notifyStatus === "fail";
  const pushFailed = completed && (run.pushStatus === "fail" || run.pushStatus === "failed");
  const pending = completed && run.notifyStatus === "pending";
  const retry = run.nextAction ?? (notifyFailed || canRetry ? "retry" : undefined);
  const skipOnResume = qualityDisabled && retry === "verify";
  const blocker = blockingTab(run);
  const awaitingReview = isAwaitingReverseDocReview(run);
  const displayStatus = reverseDocDisplayStatus(run, qualityDisabled);
  const disabled = busy || actionsBlocked || pending;
  const modelFailure = run.status === "failed" && (run.errorKind === "model" || (!run.errorKind &&
    /所选模型不在|应用模型失败|模型不可用|模型没有可用的密钥|unknown model option|model unavailable/i.test(run.detail)));
  const revision = run.status === "failed" && !modelFailure && (run.phase === "quality" || run.errorKind === "quality" || run.errorKind === "coverage");
  const label = completed ? t("review.resultTitle") : running ? t("review.runningTitle") : isDraft ? t("review.draftTitle")
    : skipOnResume ? t("quality.awaitingDelivery") : awaitingReview ? t("quality.awaitingTitle") : modelFailure ? t("desk.modelError") : revision ? t("desk.revision") : t("desk.task");
  const failureParts = canRetry && !modelFailure && splitBatchFailureDetail(run.detail || "");
  const coverageIssue = compact && canRetry ? reverseDocCoverageIssue(run) : undefined;
  const durationMs = running || run.finishedAt ? reverseDocRunDurationMs(run, nowMs) : null;
  const savedDraft = !direct && (isDraft || canRetry) && run.files.length > 0;
  const directory = run.outputDirectory || resolvedDirectory;
  const showDirectory = savedDraft || (direct && (!running || run.files.length > 0));
  const model = [run.actualEngine && t(`engine.${run.actualEngine}`, { defaultValue: run.actualEngine }),
    run.actualModel && formatReverseDocDshModel(run.actualModel), run.actualEffort].filter(Boolean).join(" · ");
  const summary = details?.summary || run.summary;
  const timestamp = compact && run.finishedAt ? run.finishedAt : run.startedAt;
  const phase = progress?.phase || run.phase;
  // The project list refreshes regularly. Re-read task bodies only at saved checkpoints.
  const researchStamp = tab === "research" && running
    ? [run.researchRevision, run.findingCount, ...run.researchTasks?.map(task => task.id + task.status) ?? []].join("|") : "";
  useEffect(() => {
    if (compact) return;
    let current = true;
    setReadError("");
    void reverseDoc.details(projectId, run.id).then(
      value => { if (current) setDetails(value); },
      error => { if (current) setReadError(describeError(error) || t("error.load")); },
    );
    return () => { current = false; };
  }, [attempt, compact, describeError, phase, projectId, run.id, run.status, run.notifyStatus, researchStamp, t]);
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => setNowMs(Date.now()), 1_000);
    return () => window.clearInterval(timer);
  }, [running]);
  useEffect(() => {
    let current = true;
    setResolvedDirectory(null);
    setDirectoryError("");
    if (showDirectory && !run.outputDirectory) {
      void reverseDoc.outputDirectory(projectId, run.id).then((directory) => {
        if (current) setResolvedDirectory(directory);
      }, (error) => {
        if (current) setDirectoryError(describeError(error));
      });
    }
    return () => { current = false; };
  }, [projectId, run.id, run.outputDirectory, showDirectory, describeError]);

  const openDirectory = async () => {
    if (!directory || openingDirectory) return;
    setOpeningDirectory(true);
    setDirectoryError("");
    try {
      await invocations.invokeOpenRuntimeFolder(directory);
    } catch (error) {
      setDirectoryError(describeError(error));
    } finally {
      setOpeningDirectory(false);
    }
  };

  const openFolder = directory && <button type="button" className="btn btn-secondary btn-small" disabled={openingDirectory} title={directory} onClick={() => void openDirectory()}>
    {openingDirectory ? <Loader2 size={13} className="spin" /> : <FolderOpen size={13} />}{t(savedDraft ? "review.openDraftDirectory" : "review.openOutputDirectory")}
  </button>;
  const detailsButton = onDetails && <button type="button" className="btn btn-ghost btn-small" aria-haspopup="dialog" onClick={(event) => onDetails(event.currentTarget)}>
    {t("action.details")}<ChevronRight size={14} />
  </button>;
  const seeded = run.outcome === "seeded" || (!run.outcome && run.startedWithoutCursors && !run.files.length);
  const description = seeded ? t("history.seedHint") : summary || run.detail;
  const protectedDocuments = run.protectedDocumentCount ?? 0;
  const localOnly = run.pushStatus === "local-only";
  const protectionNotice = protectedDocuments > 0 && t(
    localOnly ? "review.localOnly" : running && run.autoPush ? "review.protectedLocalOnly" : "review.protectedDocuments",
    { count: protectedDocuments },
  );
  const openDiff = (path: string) => {
    setSelectedFile(path);
    setTab("files");
    filesTab.current?.focus();
  };
  const delivery = completed && (run.pushStatus || run.notifyStatus) && <div className="rd-review-meta">
    {run.pushStatus && <span className={pushFailed ? "rd-error" : undefined}>{t("review.push", {
      status: t(`delivery.${run.pushStatus === "not-run" ? "not-pushed" : run.pushStatus}`, { defaultValue: run.pushStatus }),
    })}</span>}
    {run.notifyStatus && <span className={notifyFailed ? "rd-error" : undefined}>{t("review.notify", { status: t(`delivery.${run.notifyStatus}`, { defaultValue: run.notifyStatus }) })}</span>}
  </div>;
  if (compact && completed && !pending && !retry && !pushFailed) {
    return (
      <section className="card rd-result" aria-label={label}>
        <span className="rd-result-check"><Check size={17} /></span>
        <div className="rd-result-copy">
          <div className="rd-review-meta">
            <h3>{t("history.completedTask", { task: t(reverseDocRunKindKey(run)) })}</h3>
            <span>{t(reverseDocResultKey(run), { count: run.files.length })}</span>
            {run.qualityReview?.verdict === "skipped" && <span>{t("review.qualityVerdict.skipped")}</span>}
            {!!run.findingCount && <span>{t("research.findings", { count: run.findingCount })}</span>}
            <time dateTime={timestamp}>{formatReverseDocDate(timestamp, language)}</time>
            {durationMs !== null && <span>{t("review.duration", { duration: formatReverseDocDuration(durationMs) })}</span>}
          </div>
          {description && <p title={description}>{description}</p>}
          {protectionNotice && <p className="rd-muted" title={protectionNotice}>{protectionNotice}</p>}
          {delivery}
          {directoryError && <div className="rd-error" role="alert">{directoryError}</div>}
        </div>
        <div className="rd-actions">{openFolder}{detailsButton}</div>
      </section>
    );
  }
  return (
    <section className={compact ? "card rd-review rd-review-summary" : "rd-review"} aria-label={label} data-status={displayStatus}>
      <div className="rd-section-heading">
        {compact && <div className="rd-review-heading">
          <h3><FileDiff size={16} />{label}</h3>
          <span className="rd-status" data-status={displayStatus}>{t(`status.${displayStatus}`)}</span>
        </div>}
        <div className="rd-actions">
          {modelFailure && <button type="button" className="btn btn-primary" aria-haspopup="dialog" disabled={disabled || refreshingCatalog} onClick={(event) => onChangeModel(event.currentTarget)}>
            <Cpu size={14} />{t("desk.resume")}
          </button>}
          {modelFailure && onRefreshModels && <button type="button" className="btn btn-secondary btn-small" disabled={disabled || refreshingCatalog} onClick={onRefreshModels}>
            <RefreshCw size={13} className={refreshingCatalog ? "spin" : ""} />{t("settings.refreshModels")}
          </button>}
          {retry && <button type="button" className={modelFailure || notifyFailed ? "btn btn-secondary btn-small" : "btn btn-primary"}
            disabled={disabled || refreshingCatalog} onClick={() => onAction("retry")}>
            <RefreshCw size={14} />{t(skipOnResume ? "nextAction.deliver" : `nextAction.${retry}`, { defaultValue: t("action.retry") })}
          </button>}
          {compact && blocker && onDetails && <button type="button" className="btn btn-secondary btn-small" aria-haspopup="dialog"
            onClick={event => onDetails(event.currentTarget, blocker)}>{t(`review.blocker.${blocker}`)}</button>}
          {running && phase !== "publish" && run.phase !== "publish" && <button type="button" className="btn btn-secondary" disabled={disabled} onClick={() => onAction("cancel")}><Square size={13} />{t("action.cancel")}</button>}
          {isDraft && <button type="button" className="btn btn-primary" aria-haspopup="dialog" disabled={disabled}
            onClick={(event) => onAction("finish", event.currentTarget)}><Check size={15} />{t("action.finish")}</button>}
          {compact && (completed || run.files.length > 0) && openFolder}
          {detailsButton}
          {(isDraft || canRetry) && <button type="button" className="btn btn-ghost btn-small" aria-haspopup="dialog" aria-busy={ending}
            disabled={disabled} onClick={(event) => onAction("discard", event.currentTarget)}>
            {ending ? <Loader2 size={13} className="spin" /> : <X size={13} />}{t(ending ? "action.discarding" : "action.discard")}
          </button>}
        </div>
      </div>
      {ending && <p className="rd-muted" role="status">{t("review.discarding")}</p>}
      {discardError && !discarded && <p className="rd-alert" role="alert">{t("error.discard", { reason: discardError })}</p>}
      {(skipOnResume || awaitingReview || run.qualityReview?.verdict === "skipped") && <p className="rd-muted" role="status">
        {t(skipOnResume ? "quality.resumeWithoutReview" : awaitingReview ? "quality.resumeReview" : "review.qualityVerdict.skipped")}
      </p>}
      {!compact && discarded && <p className="rd-muted" role="status">{t(direct ? "review.discardedDocuments" : "notice.discarded")}</p>}
      <div className="rd-review-meta">
        <b>{t(reverseDocRunKindKey(run))}</b>
        <time dateTime={timestamp}>{formatReverseDocDate(timestamp, language)}</time>
        {durationMs !== null && <span>{t(running ? "review.elapsed" : "review.duration", { duration: formatReverseDocDuration(durationMs) })}</span>}
        {!!run.startDate && !!run.endDate && <span>{t("review.dateRange", { start: run.startDate, end: run.endDate })}</span>}
        {model && <span>{model}</span>}
        {(run.policyId || run.customPolicy != null) && <span>{t("policy.label")}{" "}
          {run.customPolicy != null && t(run.customPolicy ? "policy.custom" : "policy.builtIn")}{" "}
          {run.policyId && <code>{run.policyId}</code>}
        </span>}
        {!!run.commitSha && <span>{t("review.commit")} <code title={run.commitSha}>{run.commitSha.slice(0, 8)}</code></span>}
        {run.skippedFiles > 0 && !run.engineDriven && <span>{t(run.baselineMode === "atlas" ? "review.atlasSkipped" : "review.skipped", { count: run.skippedFiles })}</span>}
        {(completed || !!run.files.length) && <span>{t(reverseDocResultKey(run), { count: run.files.length })}</span>}
        {!!run.requiredSources && <span>{t("desk.verified", { done: run.verifiedSources ?? 0, total: run.requiredSources })}</span>}
        {!!run.findingCount && <span>{t("research.findings", { count: run.findingCount })}</span>}
        {!!run.repairCount && <span>{t("desk.repairs", { count: run.repairCount })}</span>}
      </div>
      {delivery}
      {protectionNotice && <p className="rd-muted" role="status">{protectionNotice}</p>}
      {pushFailed && <div className="rd-actions">
        <span className="rd-muted">{t(run.commitSha ? "review.pushFailed" : "review.publishFailed")}</span>
        <button type="button" className="btn btn-secondary btn-small" onClick={onOpenRepo}>{t("review.openCodeRepo")}</button>
      </div>}
      {running && <RunProgress run={run} progress={progress} now={nowMs}
        onResearch={onDetails && (trigger => onDetails(trigger, "research"))} />}
      {!running && <SessionStatus run={run} onOpen={onDetails && (trigger => onDetails(trigger, "research"))} />}
      {pending && <p className="rd-muted" role="status"><Loader2 size={13} className="spin" /> {t("run.delivering")}</p>}
      {directoryError && <p className="rd-error" role="alert">{directoryError}</p>}
      {!compact && <>
        <div className="rd-review-tabs" role="group" aria-label={t("review.runTitle")}>
          {reviewTabs.map(key => <button type="button" key={key} ref={key === "files" ? filesTab : undefined} aria-pressed={tab === key} onClick={() => setTab(key)}>
            {t(`desk.tabs.${key}`)}{key === "files" && ` (${run.files.length})`}
          </button>)}
        </div>
        {readError && <div className="rd-alert" role="alert">
          <span>{readError}</span>
          <button type="button" className="btn btn-secondary btn-small" onClick={() => setAttempt(value => value + 1)}>{t("action.refresh")}</button>
        </div>}
        {!details && !readError && <p className="rd-muted" role="status">{t("loading")}</p>}
      </>}
      {tab === "overview" && <>
        {!awaitingReview && (modelFailure ? <div className="rd-run-detail-block">
          <p className="rd-muted">{t("desk.modelHint")}</p>
          {catalogMessage && <p className="rd-muted" role="status">{catalogMessage}</p>}
        </div> : coverageIssue ? <div className="rd-run-detail-block" role="alert">
          <p className="rd-muted">{t("desk.coverageKept")}</p>
          <p className="rd-run-detail">{coverageIssue}</p>
        </div> : failureParts ? <div className="rd-run-detail-block">
          <p className="rd-run-detail">{failureParts.headline}</p>
          {failureParts.reason && <p className="rd-run-detail">{failureParts.reason}</p>}
        </div> : !running && !discarded && (description || run.detail) && <p className="rd-run-detail">{canRetry ? run.detail || summary : description}</p>)}
        {canRetry && run.detail && <TechnicalDetails key={run.detail} detail={run.detail} />}
        {!compact && <>
          {run.dailyLog && <p className="rd-run-detail">{t("review.dailyLog")}{" "}
            {run.files.includes(run.dailyLog) && !running ? <button type="button" className="rd-model-action" onClick={() => openDiff(run.dailyLog!)}>
              <FileDiff size={13} /><code>{run.dailyLog}</code>
            </button> : <code>{run.dailyLog}</code>}
          </p>}
          {showDirectory && directory && <div className="rd-output-location">
            <div className="rd-output-location-copy">
              <b><FolderOpen size={14} />{t(savedDraft ? "review.savedDraft" : run.files.length ? "review.savedDocuments" : "review.outputFolder")}</b>
              {revision && !awaitingReview && direct && run.files.length > 0 && <p>{t("review.qualityKept")}</p>}
              <code title={directory}>{directory}</code>
            </div>
            {openFolder}
          </div>}
          {isDraft && <p className="rd-muted">{t("review.draftHint")}</p>}
          {details && Object.entries(details.deliveries).map(([service, status]) => <div key={service} className="rd-review-meta">
            <b>{t(`webhook.${service}`, { defaultValue: service })}</b>
            <span>{t(`delivery.${status}`, { defaultValue: status })}</span>
          </div>)}
        </>}
      </>}
      {tab === blocker && run.detail && <p className="rd-run-detail" role="alert">{run.detail}</p>}
      {tab === "research" && details && <ReverseDocResearch run={run} details={details} onOpenDiff={openDiff} />}
      {tab === "files" && <ReviewFiles key={selectedFile} run={run} projectId={projectId} initialFile={selectedFile} />}
      {tab === "coverage" && <Coverage run={run} details={details} />}
      {tab === "quality" && run.qualityReview && <section aria-label={t("review.qualityEvidence")}>
        <div className="rd-review-meta">
          <b>{t(`review.qualityVerdict.${run.qualityReview.verdict}`)}</b>
          {run.qualityReview.verdict !== "skipped" && <span>{t("review.qualityEvidenceCount", { count: run.qualityReview.checkedEvidence })}</span>}
        </div>
        {!!run.qualityReview.issues.length && <ul>{run.qualityReview.issues.map((issue, index) => <li key={index}>{issue}</li>)}</ul>}
        {!!run.qualityReview.evidence?.length && <details>
          <summary>{t("review.qualityEvidence")}</summary>
          <ul>{run.qualityReview.evidence.map(reference => <li key={reference}><code>{reference}</code></li>)}</ul>
        </details>}
      </section>}
      {tab === "quality" && !run.qualityReview && !(tab === blocker && run.detail && (!run.quality || run.quality === run.detail)) &&
        <p className="rd-run-detail">{run.quality || t("desk.noQuality")}</p>}
      {tab === "logs" && details && (details.logs.length ? <pre className="rd-log">{details.logs.join("\n")}</pre> : <p className="rd-muted">{t("desk.noLogs")}</p>)}
    </section>
  );
}
