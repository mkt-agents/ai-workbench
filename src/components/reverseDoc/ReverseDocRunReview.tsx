import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { ArrowLeft, Check, Columns2, FileDiff, FolderOpen, Loader2, RefreshCw, Rows2, Square, X } from "lucide-react";
import { invocations } from "../../core/store/invocations";
import { useInvokeErrorTranslator } from "../../hooks/useInvokeError";
import { formatReverseDocDate, reverseDoc, type ReverseDocRun, type ReverseDocRunAction } from "../../lib/reverseDoc";
import { useDiffView, type DiffMode } from "../git/useDiffView";

type DiffState = { text: string; error: string } | null;
const ignoreApply = () => { /* The document review is read-only. */ };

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

export default function ReverseDocRunReview({ projectId, run, busy, actionsBlocked = false, compact = false, onAction, onClose }: {
  projectId: string;
  run: ReverseDocRun;
  busy: boolean;
  actionsBlocked?: boolean;
  compact?: boolean;
  onAction: (action: ReverseDocRunAction) => void;
  onClose?: () => void;
}) {
  const { t, i18n } = useTranslation("reverseDoc");
  const describeError = useInvokeErrorTranslator();
  const language = i18n.resolvedLanguage || i18n.language;
  const [selectedFile, setSelectedFile] = useState("");
  const [resolvedDirectory, setResolvedDirectory] = useState<string | null>(null);
  const [directoryError, setDirectoryError] = useState("");
  const [openingDirectory, setOpeningDirectory] = useState(false);
  const canRetry = run.status === "failed" || run.status === "cancelled";
  const direct = run.directWrite === true;
  const isDraft = run.status === "draft" && !direct;
  const canDismiss = run.status === "draft" || canRetry;
  const running = run.status === "running";
  const canReadDiff = !compact && (isDraft || canRetry || run.status === "completed" || (direct && run.status === "discarded"));
  const file = canReadDiff && (run.files.includes(selectedFile) ? selectedFile : run.files[0]);
  const totalBatches = Math.max(0, Math.trunc(run.totalBatches || 0));
  const completedBatches = Math.max(0, Math.min(totalBatches, Math.trunc(run.completedBatches || 0)));
  const totalFiles = Math.max(0, Math.trunc(run.totalFiles || 0));
  const completedFiles = Math.max(0, Math.min(totalFiles, Math.trunc(run.completedFiles || 0)));
  const progressPercent = totalFiles > 0 ? completedFiles / totalFiles * 100 : totalBatches > 0 ? completedBatches / totalBatches * 100
    : isDraft || run.status === "completed" ? 100 : 0;
  const displayedPercent = progressPercent > 0 && progressPercent < 10 ? progressPercent.toFixed(1) : Math.floor(progressPercent);
  const indeterminate = running && totalBatches === 0;
  const phaseLabel = t(`progress.phase.${run.phase}`, { defaultValue: t("progress.phase.queued") });
  const progressLabel = canRetry ? t("progress.stoppedAt", { phase: phaseLabel }) : phaseLabel;
  const batchLabel = totalBatches > 0
    ? t("progress.batches", { done: completedBatches, total: totalBatches, percent: displayedPercent })
    : t(indeterminate ? "progress.counting" : isDraft || run.status === "completed" ? "progress.finished" : "progress.noBatches");
  const showDelivery = run.status === "completed" && !!run.notifyStatus && run.notifyStatus !== "not-run";
  const deliveryPending = run.status === "completed" && run.notifyStatus === "pending";
  const runActionsDisabled = busy || actionsBlocked || deliveryPending;
  const label = compact ? t("review.resultTitle") : isDraft ? t("review.draftTitle") : running ? t("review.runningTitle") : t("review.runTitle");
  const sourceHeads = Object.entries(run.sourceHeads ?? {});
  const qualityFailed = run.status === "failed" && run.phase === "quality";
  const savedDraft = !direct && (isDraft || canRetry) && run.files.length > 0;
  const directory = run.outputDirectory || resolvedDirectory;
  const showDirectory = savedDraft || (direct && (!running || run.files.length > 0));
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

  return (
    <section className="card rd-review" id="rd-run-review" tabIndex={-1} aria-label={label} data-status={run.status}>
      <div className="rd-section-heading">
        <div className="rd-review-heading">
          {onClose && <button type="button" className="btn btn-ghost btn-small" onClick={onClose} disabled={busy}><ArrowLeft size={14} />{t("action.back")}</button>}
          <h3><FileDiff size={17} />{label}</h3>
          <span className="rd-status" data-status={run.status}>{t(`status.${run.status}`)}</span>
        </div>
        <div className="rd-actions">
          {running && run.phase !== "publish" && <button type="button" className="btn btn-secondary" disabled={runActionsDisabled} onClick={() => onAction("cancel")}><Square size={13} />{t("action.cancel")}</button>}
          {canDismiss && <button type="button" className="btn btn-secondary" disabled={runActionsDisabled} onClick={() => onAction("discard")}><X size={14} />{t("action.discard")}</button>}
          {canRetry && <button type="button" className="btn btn-primary" disabled={runActionsDisabled} onClick={() => onAction("retry")}><RefreshCw size={14} />{t("action.retry")}</button>}
          {isDraft && <button type="button" className="btn btn-primary" disabled={runActionsDisabled} onClick={() => onAction("finish")}><Check size={15} />{t("action.finish")}</button>}
        </div>
      </div>
      <div className="rd-review-meta">
        <b>{t(`kind.${run.kind}`)}</b>
        <time dateTime={run.startedAt}>{formatReverseDocDate(run.startedAt, language)}</time>
        {!!run.startDate && !!run.endDate && <span>{t("review.dateRange", { start: run.startDate, end: run.endDate })}</span>}
        {!direct && !!run.commitSha && <span>{t("review.commit")} <code title={run.commitSha}>{run.commitSha.slice(0, 8)}</code></span>}
        {run.skippedFiles > 0 && <span>{t("review.skipped", { count: run.skippedFiles })}</span>}
      </div>
      {!compact && run.status !== "discarded" && (
        <div className="rd-run-progress" data-status={run.status}>
          <div className="rd-run-progress-heading" role="status">
            <span className="rd-run-progress-phase">{running && <Loader2 size={13} className="spin" />}{progressLabel}</span>
            <span className="rd-run-progress-count">{batchLabel}</span>
          </div>
          {totalFiles > 0 && <p className="rd-run-progress-files">{t("progress.files", { done: completedFiles, total: totalFiles })}</p>}
          <div className="rd-run-progress-track" role="progressbar" aria-label={t("progress.label")}
            aria-valuemin={0} aria-valuemax={100} aria-valuenow={indeterminate ? undefined : progressPercent}
            aria-valuetext={`${progressLabel} · ${batchLabel}`} data-indeterminate={indeterminate}>
            <span className="rd-run-progress-fill" style={{ width: indeterminate ? "35%" : `${progressPercent}%` }} />
          </div>
        </div>
      )}
      {run.detail && <p className="rd-run-detail" data-status={run.status}>{run.detail}</p>}
      {showDirectory && <div className="rd-output-location">
        <div className="rd-output-location-copy">
          <b><FolderOpen size={14} />{t(savedDraft ? "review.savedDraft" : run.files.length ? "review.savedDocuments" : "review.outputFolder")}</b>
          {qualityFailed && direct && run.files.length > 0 && <p>{t("review.qualityKept")}</p>}
          {directory && <code title={directory}>{directory}</code>}
          {directoryError && <p className="rd-error" role="alert">{directoryError}</p>}
        </div>
        <button type="button" className="btn btn-secondary btn-small" disabled={!directory || openingDirectory} onClick={() => void openDirectory()}>
          {openingDirectory ? <Loader2 size={13} className="spin" /> : <FolderOpen size={13} />}{t(savedDraft ? "review.openDraftDirectory" : "review.openOutputDirectory")}
        </button>
      </div>}
      {isDraft && <p className="rd-muted">{t("review.draftHint")}</p>}
      {canRetry && <p className="rd-muted">{t("review.retryHint")}</p>}
      {!compact && (run.quality || sourceHeads.length > 0) && (
        <details key={qualityFailed ? "quality-failed" : "evidence"} className="rd-evidence" open={qualityFailed || undefined}>
          <summary>{t("review.evidence")}</summary>
          {run.quality && <p className="rd-run-detail">{run.quality}</p>}
          {sourceHeads.length > 0 && (
            <ul>
              {sourceHeads.map(([source, sha]) => <li key={source}><code>{source}</code> <code title={sha}>{sha.slice(0, 8)}</code></li>)}
            </ul>
          )}
        </details>
      )}
      {showDelivery && (
        <div className="rd-review-meta">
          {!!run.notifyStatus && <span>{t("review.notify", { status: t(`delivery.${run.notifyStatus}`, { defaultValue: run.notifyStatus }) })}</span>}
        </div>
      )}
      {file ? (
        <div className="rd-review-grid">
          <div className="rd-review-files">
            <h4>{t("review.fileCount", { count: run.files.length })}</h4>
            <ul>
              {run.files.map((path) => (
                <li key={path}>
                  <button type="button" aria-pressed={path === file} className="rd-file" title={path} onClick={() => setSelectedFile(path)}>
                    <FileDiff size={14} /><code>{path}</code>
                  </button>
                </li>
              ))}
            </ul>
          </div>
          <FileDiffPanel key={`${run.id}:${file}`} projectId={projectId} runId={run.id} path={file} />
        </div>
      ) : canReadDiff && <p className="rd-muted">{t("review.noFiles")}</p>}
    </section>
  );
}
