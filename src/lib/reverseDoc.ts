import { tauriInvoke } from "../core/store/helpers";
import { invocations } from "../core/store/invocations";
import type { DshModelCatalog, GitScannedRepo } from "../core/types";

export const REVERSE_DOC_UPDATED = "reverse-doc-updated";
export const REVERSE_DOC_SCAN_DEPTH = 3;

/** Same root the backend DSH job uses (`workspacePath`, else the doc repo). */
export function reverseDocEngineWorkspace(config: { workspacePath?: string; repoPath: string }): string {
  return config.workspacePath?.trim() || config.repoPath;
}

export async function scanReverseDocParent(path: string): Promise<GitScannedRepo[] | null> {
  if (await invocations.invokeGitIsRepo(path)) return null;
  const repos = await invocations.invokeGitScanRepos(path, REVERSE_DOC_SCAN_DEPTH);
  return [...new Map(repos.map((repo) => [reverseDocPathKey(repo.path), repo])).values()];
}

export const WEBHOOK_SERVICES = ["wecom", "feishu", "dingtalk"] as const;
export type WebhookService = (typeof WEBHOOK_SERVICES)[number];

export interface ReverseDocSource {
  path: string;
  branch: string;
}

export const REVERSE_DOC_SCENES = ["baseline-atlas", "baseline", "incremental", "backfill"] as const;
export type ReverseDocScene = (typeof REVERSE_DOC_SCENES)[number];

export interface ReverseDocPromptDefaults {
  systemPrompt: string;
  qualityPrompt: string;
  noticePrompt: string;
  scenePrompts?: Record<ReverseDocScene, string>;
}

export function reverseDocSceneKey(scene: ReverseDocScene): string {
  return scene === "baseline-atlas" ? "kind.baselineAtlas" : scene === "baseline" ? "kind.baselineExhaustive" : `kind.${scene}`;
}

export interface ReverseDocConfig {
  id: string;
  name: string;
  workspacePath?: string;
  repoPath: string;
  docDir: string;
  sources: ReverseDocSource[];
  engine: "tianji" | "dsh";
  modelId: string;
  dshModel: string;
  dshEffort: string;
  systemPrompt: string;
  qualityPrompt: string;
  noticePrompt?: string;
  scenePrompts?: Partial<Record<ReverseDocScene, string>>;
  qualityCheck: boolean;
  /** Harness skill name (default reverse-doc). */
  docSkill?: string;
  /** Attach enabled MCP servers. */
  mcpEnabled?: boolean;
  mcpServerIds?: string[];
  parallelAnalysis?: boolean;
  autoRepair?: boolean;
  /** Allow git tools during documentation runs. */
  gitTools?: boolean;
  scheduleEnabled: boolean;
  scheduleTime: string;
  cron: string;
  /** After write: commit docDir and push origin. Default off. */
  autoPush?: boolean;
  webhooks: Record<WebhookService, string>;
}

export type ReverseDocRunKind = "baseline" | "incremental" | "backfill";
export type ReverseDocBaselineMode = "atlas" | "exhaustive";
export type ReverseDocRunRequest =
  | { kind: "baseline"; baselineMode?: ReverseDocBaselineMode }
  | { kind: "incremental" }
  | { kind: "backfill"; startDate: string; endDate: string };
export type ReverseDocRunStatus = "running" | "draft" | "completed" | "failed" | "cancelled" | "discarded";
export type ReverseDocRunAction = "cancel" | "retry" | "finish" | "discard";
export type ReverseDocRunOutcome = "no-commits" | "seeded" | "unchanged" | "updated";
export type ReverseDocNextAction = "generate" | "repair" | "verify" | "deliver" | "notify" | "retry";

export function reverseDocResultKey(run: Pick<ReverseDocRun, "outcome" | "files" | "startedWithoutCursors">): string {
  if (run.outcome) return run.outcome === "updated" && run.files.length ? "outcome.updatedFiles" : `outcome.${run.outcome}`;
  return run.files.length ? "review.fileCount" : run.startedWithoutCursors ? "history.seededCursors" : "history.noChanges";
}

export interface ReverseDocResearchTask {
  id: string;
  goal: string;
  services: string[];
  status: "queued" | "running" | "completed" | "failed" | "interrupted";
}

export interface ReverseDocFinding {
  topic: string;
  conclusion: string;
  services: string[];
  impact: "business" | "maintenance" | "pending" | "note";
  evidence: string[];
  documents: string[];
  locations?: { path: string; startLine: number; endLine: number }[];
  disposition?: "updated" | "covered";
  section?: string;
  reason?: string;
  verifiedDocuments?: string[];
}

export interface ReverseDocSessionTurn {
  phase: "generate" | "repair" | "quality";
  action: "new" | "reuse" | "resume" | "checkpoint";
  at: string;
  reason: string;
  evidenceCount: number;
  files: number;
  finished: boolean;
}

export interface ReverseDocRun {
  id: string;
  kind: ReverseDocRunKind;
  status: ReverseDocRunStatus;
  phase: string;
  detail: string;
  startedAt: string;
  finishedAt?: string | null;
  files: string[];
  baseSha?: string | null;
  commitSha?: string | null;
  pushStatus?: string;
  autoPush?: boolean;
  protectedDocumentCount?: number;
  notifyStatus: string;
  completedBatches: number;
  totalBatches: number;
  completedFiles?: number;
  totalFiles?: number;
  skippedFiles: number;
  startDate?: string | null;
  endDate?: string | null;
  sourceHeads?: Record<string, string>;
  quality?: string;
  qualityReview?: {
    verdict: "approved" | "blocked" | "unverified" | "skipped";
    issues: string[];
    checkedEvidence: number;
    evidence?: string[];
  };
  directWrite?: boolean;
  outputDirectory?: string | null;
  /** atlas | exhaustive | empty */
  baselineMode?: string;
  /** Scene/engine-driven run (no host evidence packing). */
  engineDriven?: boolean;
  /** Incremental started with empty checkpoints; the host scanned the last 7 local days. */
  startedWithoutCursors?: boolean;
  actualEngine?: string;
  actualModel?: string;
  actualEffort?: string;
  errorKind?: string;
  outcome?: ReverseDocRunOutcome;
  nextAction?: ReverseDocNextAction;
  dailyLog?: string;
  policyId?: string;
  customPolicy?: boolean;
  summary?: string;
  repairCount?: number;
  verifiedSources?: number;
  requiredSources?: number;
  researchPlan?: string;
  researchTasks?: ReverseDocResearchTask[];
  researchLimit?: number;
  findingCount?: number;
  pendingCount?: number;
  knowledgeHits?: number;
  sessionTurns?: ReverseDocSessionTurn[];
  researchRevision?: number;
}

export function isAwaitingReverseDocReview(run: ReverseDocRun): boolean {
  return run.status === "failed" && run.nextAction === "verify" && run.qualityReview?.verdict === "unverified";
}

export function reverseDocDisplayStatus(run: ReverseDocRun, qualityDisabled: boolean) {
  if (isAwaitingReverseDocReview(run)) return qualityDisabled ? "delivery-pending" : "review-pending";
  return run.status;
}

export interface ReverseDocProgress {
  projectId: string;
  runId: string;
  phase: string;
  detail: string;
  done: number;
  total: number;
  recent?: { time: string; detail: string }[];
}

export function mergeRunProgress(previous: ReverseDocProgress | undefined, event: ReverseDocProgress, time: string): ReverseDocProgress {
  const sameRun = previous?.runId === event.runId && previous.projectId === event.projectId;
  const keepCount = sameRun && previous.phase === event.phase && previous.total > 0 && !event.total;
  const recent = sameRun ? previous.recent ?? [] : [];
  return {
    ...event,
    done: keepCount ? previous.done : event.done,
    total: keepCount ? previous.total : event.total,
    recent: event.detail && event.detail !== recent[0]?.detail
      ? [{ time, detail: event.detail }, ...recent.slice(0, 2)] : recent,
  };
}

export interface ReverseDocDetails {
  summary: string;
  logs: string[];
  coverage: { path: string; sha: string; status: string; evidence: string }[];
  deliveries: Record<string, string>;
  results?: Record<string, string>;
  findings?: ReverseDocFinding[];
  sources?: { path: string; branch: string; sha: string; base?: string | null }[];
  legacyAnalysis?: Record<string, string>;
}

export interface ReverseDocProject {
  config: ReverseDocConfig;
  configFingerprint: string;
  baselineReady: boolean;
  cursors: Record<string, string>;
  nextRunAt?: string | null;
  runs: ReverseDocRun[];
}

export const reverseDoc = {
  details: (projectId: string, runId: string) => tauriInvoke<ReverseDocDetails>("reverse_doc_details", { projectId, runId }),
  preflight: (projectId: string) => tauriInvoke<string>("reverse_doc_preflight", { projectId }),
  schedulePreview: (scheduleTime: string, cron: string) => tauriInvoke<string[]>("reverse_doc_schedule_preview", { scheduleTime, cron }),
  promptDefaults: () => tauriInvoke<ReverseDocPromptDefaults>("reverse_doc_prompt_defaults"),
  testWebhook: (projectId: string, service: WebhookService, url: string | undefined, requestId: string) =>
    tauriInvoke<void>("reverse_doc_test_webhook", { projectId, service, url: url ?? null, requestId }),
  inspect: (path: string) => tauriInvoke<ReverseDocConfig>("reverse_doc_inspect", { path }),
  projects: () => tauriInvoke<ReverseDocProject[]>("reverse_doc_projects"),
  dshModels: (path: string, refresh: boolean) => tauriInvoke<DshModelCatalog>("reverse_doc_dsh_models", { path, refresh }),
  add: (path: string) => tauriInvoke<ReverseDocProject>("reverse_doc_add", { path }),
  addGroup: (path: string, sourcePaths: string[], targetRepo: string) =>
    tauriInvoke<ReverseDocProject>("reverse_doc_add_group", { path, sourcePaths, targetRepo }),
  remove: (projectId: string) => tauriInvoke<void>("reverse_doc_remove", { projectId }),
  resetCursors: (projectId: string) =>
    tauriInvoke<ReverseDocProject>("reverse_doc_reset_cursors", { projectId }),
  save: (config: ReverseDocConfig, expectedFingerprint: string) =>
    tauriInvoke<ReverseDocProject>("reverse_doc_save", { config, expectedFingerprint }),
  start: (projectId: string, request: ReverseDocRunRequest) =>
    tauriInvoke<string>("reverse_doc_start", { projectId, request }),
  retry: (projectId: string, runId: string) => tauriInvoke<void>("reverse_doc_retry", { projectId, runId }),
  cancel: (projectId: string, runId: string) => tauriInvoke<void>("reverse_doc_cancel", { projectId, runId }),
  finish: (projectId: string, runId: string) => tauriInvoke<void>("reverse_doc_publish", { projectId, runId }),
  discard: (projectId: string, runId: string) => tauriInvoke<ReverseDocRun | null>("reverse_doc_discard", { projectId, runId }),
  diff: (projectId: string, runId: string, path: string) =>
    tauriInvoke<string>("reverse_doc_diff", { projectId, runId, path }),
  outputDirectory: (projectId: string, runId: string) =>
    tauriInvoke<string | null>("reverse_doc_draft_directory", { projectId, runId }),
};

export function isUnfinishedRun(run: ReverseDocRun): boolean {
  return run.status !== "completed" && run.status !== "discarded";
}

export function reverseDocCoverageIssue(run: Pick<ReverseDocRun, "detail" | "errorKind">): string | undefined {
  if (run.errorKind !== "coverage") return;
  const lines = run.detail.split(/\r?\n/).map(line => line.trim()).filter(Boolean);
  const introduction = lines.findIndex(line => line.startsWith("覆盖核验发现以下问题"));
  return introduction >= 0 ? lines[introduction + 1] : undefined;
}

export function reverseDocRunKindKey(run: Pick<ReverseDocRun, "kind" | "baselineMode">): string {
  if (run.kind !== "baseline") return `kind.${run.kind}`;
  if (run.baselineMode === "exhaustive") return "kind.baselineExhaustive";
  return run.baselineMode === "atlas" ? "kind.baselineAtlas" : "kind.baseline";
}

export function reverseDocPathKey(path: string): string {
  return path.trim().replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
}

export function formatReverseDocDshModel(value: string): string {
  if (value.startsWith("[")) {
    try {
      const parsed: unknown = JSON.parse(value);
      if (Array.isArray(parsed) && parsed.length === 2 && parsed.every((part) => typeof part === "string" && part.trim())) {
        const [provider, model] = parsed;
        return `${model} · ${provider}`;
      }
    } catch {
      // Keep manual and legacy model identifiers readable as entered.
    }
  }
  return value;
}

export function formatReverseDocDate(value: string, language: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime())
    ? value
    : date.toLocaleString(language, { dateStyle: "medium", timeStyle: "short" });
}

/** Format a millisecond span as 12s / 3m 05s / 1h 02m. */
export function formatReverseDocDuration(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return "";
  const totalSeconds = Math.floor(ms / 1000);
  if (totalSeconds < 60) return `${totalSeconds}s`;
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;
  if (hours <= 0) return `${minutes}m ${String(seconds).padStart(2, "0")}s`;
  return `${hours}h ${String(minutes).padStart(2, "0")}m`;
}

export function reverseDocRunDurationMs(run: Pick<ReverseDocRun, "startedAt" | "finishedAt">, nowMs = Date.now()): number | null {
  const started = Date.parse(run.startedAt);
  if (!Number.isFinite(started)) return null;
  const ended = run.finishedAt ? Date.parse(run.finishedAt) : nowMs;
  if (!Number.isFinite(ended) || ended < started) return null;
  return ended - started;
}
