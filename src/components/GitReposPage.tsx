import { useCallback, useDeferredValue, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import {
  Check, ClipboardList, CloudDownload, FolderPlus, Loader2,
  MoreHorizontal, RefreshCw, Search, Trash2, X, XCircle,
} from "lucide-react";
import { useGlobalStore } from "../core/store";
import { GIT_CONCURRENCY, mapPoolCounted } from "../core/asyncPool";
import { isPushable } from "../core/gitPushScope";
import { pushOneWithRecovery, type PushRecoveryDeps } from "../core/batchPush";
import { parseInvokeError } from "../hooks/useInvokeError";
import {
  dropRepos,
  getRepoSnapshot,
  holdRepos,
  invalidateRepos,
  refreshRepos,
  releaseRepos,
  reposLoaded,
  subscribeRepos,
} from "../core/gitCache";
import { readStoredString, writeStoredString } from "../core/localState";
import { pathKey, projectNameFromPath } from "../core/pathUtils";
import { buildRepoBrowser, partitionRepoSelection, REPO_SCOPE_KEY } from "../core/repoBrowser";
import { resolveRepoAccount } from "../core/gitIdentity";
import { findPreset, REPO_FILTERS, type RepoFilter } from "../core/repoStatus";
import { useConfirm } from "./ConfirmModal";
import DropdownMenu from "./DropdownMenu";
import BatchIdentityModal from "./BatchIdentityModal";
import BatchBranchModal, {
  type BranchLanding,
  type BranchModalMode,
  type BranchOptions,
} from "./BatchBranchModal";
import { usePushPreview } from "./PushPreviewModal";
import RepoCheckbox from "./git/RepoCheckbox";
import RepoWorkspaceNav from "./git/RepoWorkspaceNav";
import RepoRow from "./git/RepoRow";
import RepoBatchBar from "./git/RepoBatchBar";
import BatchReport, { type BatchRow } from "./git/BatchReport";
import RepoBindingModal from "./RepoBindingModal";
import ScanReposModal from "./ScanReposModal";
import type { ReportTarget } from "./testReportTypes";
import type { GitAccount, GitWorkspace, RecentProject, RepoBatchItem } from "../core/types";

type Props = {
  active?: boolean;
  onOpenCommit?: (path: string) => void;
  onOpenReport?: (target: ReportTarget) => void;
};

const REFRESH_TTL_MS = 30_000;
const REPO_FILTER_KEY = "workbench-git-repo-filter";

function readStoredFilter(): RepoFilter {
  try {
    const v = localStorage.getItem(REPO_FILTER_KEY);
    if (v === "identity") return "attention";
    return REPO_FILTERS.includes(v as RepoFilter) ? (v as RepoFilter) : "all";
  } catch {
    return "all";
  }
}

/** What a finished batch run was, so 只重试失败项 can re-run exactly that. */
/** 建分支的完整方案：从哪个基点起、要不要先取远端、落在远端还是本地。 */
type BranchPlan = {
  mode: BranchModalMode;
  name: string;
  switchExisting: boolean;
  base: string | null;
  fetchBase: boolean;
  landing: BranchLanding;
};

type BatchAction =
  | { kind: "refresh" }
  | { kind: "fetch" }
  | { kind: "pull" }
  | { kind: "push" }
  | { kind: "bind"; accountId: string }
  | { kind: "branch"; plan: BranchPlan };

/** One repo's input to a run: `skip` pre-marks it (with the reason) without touching git. */
type BatchItem = { path: string; skip?: string };

/** A run's per-repo work; returning `{ skip }` means the repo was handled but the step was not. */
/** `skip` = 没碰 git 的原因；`note` = 成功了但值得写明（例如基点落在哪个提交）。 */
type BatchFn = (path: string) => Promise<void | { skip: string } | { note: string }>;

/** The result list: what was run, one row per repo, and how to re-run the failures. */
type BatchReportData = { title: string; rows: BatchRow[]; action: BatchAction };

/** Git 正处于合并 / 变基中途，或还有未解决冲突——后端写操作会被 ensure_repo_clear 拒绝。 */
const repoInGitOperation = (s: RepoBatchItem | undefined): boolean =>
  !!s?.isGit && (!!s.operation || (s.conflictCount ?? 0) > 0);

function GitReposPage({ active = true, onOpenCommit, onOpenReport }: Props) {
  const { t } = useTranslation("git");
  const { t: tc } = useTranslation("common");
  const confirm = useConfirm();
  const { askPushPreview, pushPreviewDialog } = usePushPreview();

  const recentProjects = useGlobalStore((s) => s.recentProjects);
  const gitWorkspaces = useGlobalStore((s) => s.gitWorkspaces);
  const accounts = useGlobalStore((s) => s.git.accounts);
  const repoConfigs = useGlobalStore((s) => s.git.repoConfigs);
  const currentGitRepo = useGlobalStore((s) => s.settings.currentGitRepo);
  const loadRecentProjects = useGlobalStore((s) => s.loadRecentProjects);
  const loadWorkspaces = useGlobalStore((s) => s.loadWorkspaces);
  const addRecentProject = useGlobalStore((s) => s.addRecentProject);
  const addWorkspace = useGlobalStore((s) => s.addWorkspace);
  const removeWorkspace = useGlobalStore((s) => s.removeWorkspace);
  const removeRecentProject = useGlobalStore((s) => s.removeRecentProject);
  const loadRepoConfigs = useGlobalStore((s) => s.loadRepoConfigs);
  const loadHostConfigs = useGlobalStore((s) => s.loadHostConfigs);
  const loadAccounts = useGlobalStore((s) => s.loadAccounts);
  const upsertRepoConfigs = useGlobalStore((s) => s.upsertRepoConfigs);
  const deleteRepoConfig = useGlobalStore((s) => s.deleteRepoConfig);
  const setCurrentGitRepo = useGlobalStore((s) => s.setCurrentGitRepo);
  const invokePickDirectory = useGlobalStore((s) => s.invokePickDirectory);
  const invokeGitIsRepo = useGlobalStore((s) => s.invokeGitIsRepo);
  const invokeGitScanRepos = useGlobalStore((s) => s.invokeGitScanRepos);
  const invokeGitPush = useGlobalStore((s) => s.invokeGitPush);
  const invokeGitPull = useGlobalStore((s) => s.invokeGitPull);
  const invokeGitFetch = useGlobalStore((s) => s.invokeGitFetch);
  const invokeGitCreateBranch = useGlobalStore((s) => s.invokeGitCreateBranch);
  const invokeGitSwitchBranch = useGlobalStore((s) => s.invokeGitSwitchBranch);
  const invokeGitListBranches = useGlobalStore((s) => s.invokeGitListBranches);
  const invokeGitFetchBranch = useGlobalStore((s) => s.invokeGitFetchBranch);
  const invokeGitPublishBranch = useGlobalStore((s) => s.invokeGitPublishBranch);
  const invokeSetRepoGitConfig = useGlobalStore((s) => s.invokeSetRepoGitConfig);
  const invokeOpenRuntimeFolder = useGlobalStore((s) => s.invokeOpenRuntimeFolder);

  // Shared with the commit page: one read per repo, cache-first rendering.
  const summaries = useSyncExternalStore(subscribeRepos, getRepoSnapshot);
  const [repoQuery, setRepoQuery] = useState("");
  const deferredQuery = useDeferredValue(repoQuery);
  const [scope, setScope] = useState(() => readStoredString(REPO_SCOPE_KEY, "all"));
  const [loadError, setLoadError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [syncingPath, setSyncingPath] = useState<string | null>(null);
  const [applyingPath, setApplyingPath] = useState<string | null>(null);
  const [message, setMessage] = useState<{ type: "success" | "error"; text: string } | null>(null);
  const [bindingPath, setBindingPath] = useState<string | null>(null);
  const [scanState, setScanState] = useState<{
    rootPath: string;
    repos: { path: string; name: string }[];
  } | null>(null);
  const [selected, setSelected] = useState<Set<string>>(() => new Set());
  const [scanningPath, setScanningPath] = useState<string | null>(null);
  const [showBatchBind, setShowBatchBind] = useState(false);
  const [batchBusy, setBatchBusy] = useState(false);
  const batchLock = useRef(false);
  /** Cancel is cooperative: queued repos never reach git, running ones finish. */
  const batchCancel = useRef(false);
  const [batchCanceling, setBatchCanceling] = useState(false);
  const [batchProgress, setBatchProgress] = useState<{
    done: number;
    total: number;
    indeterminate?: boolean;
  } | null>(null);
  /** 上一次批量的逐仓库结果，留到用户关掉（toast 只活 8 秒）。 */
  const [batchReport, setBatchReport] = useState<BatchReportData | null>(null);
  const [branchModal, setBranchModal] = useState<BranchModalMode | null>(null);
  const [filter, setFilter] = useState<RepoFilter>(readStoredFilter);
  const [lastRefreshAt, setLastRefreshAt] = useState(0);
  const [now, setNow] = useState(() => Date.now());

  const lastRefreshAtRef = useRef(0);
  const hasLoadedRef = useRef(false);

  const showMsg = useCallback((type: "success" | "error", text: string) => {
    setMessage({ type, text });
    setTimeout(() => setMessage(null), type === "error" ? 8000 : 3000);
  }, []);

  const refreshPaths = useCallback(
    async (paths: { path: string; name?: string }[], options?: { force?: boolean }) => {
      const list = paths.map((p) => p.path);
      if (options?.force) invalidateRepos(list);
      // Errors arrive per item from the batch command; nothing to catch here
      // beyond a transport failure, which must not blank the whole list.
      await refreshRepos(list).catch(() => {});
    },
    []
  );

  /**
   * For repos without a path-level binding, check if their cached origin remote
   * matches a host config and auto-apply that account's identity.
   * Silent by design, but reported once so the write is not invisible.
   *
   * Reads the URL straight from the batch summary — this used to spawn one
   * `git remote get-url` per repo on every refresh.
   */
  const attemptedHostApplies = useRef<Set<string>>(new Set());

  const autoApplyHostIdentities = useCallback(async (): Promise<number> => {
    const { git } = useGlobalStore.getState();
    if (git.hostConfigs.length === 0) return 0;
    const snapshot = getRepoSnapshot();
    const changed: string[] = [];

    for (const [path, item] of Object.entries(snapshot)) {
      // Skip if a path-level binding already exists
      if (!item.isGit || !item.originUrl) continue;
      if (git.repoConfigs.some((c) => pathKey(c.path) === pathKey(path))) continue;
      const account = resolveRepoAccount({
        repoPath: path,
        remoteUrl: item.originUrl,
        repoConfigs: git.repoConfigs,
        hostConfigs: git.hostConfigs,
        accounts: git.accounts,
      });
      if (!account) continue;
      // Remember the attempt: a failed write must not be retried every refresh.
      const key = `${path}|${account.id}`;
      if (attemptedHostApplies.current.has(key)) continue;
      attemptedHostApplies.current.add(key);
      try {
        await invokeSetRepoGitConfig(path, account.name, account.email);
        invalidateRepos([path]);
        changed.push(path);
      } catch {
        attemptedHostApplies.current.delete(key);
      }
    }
    return changed.length;
  }, [invokeSetRepoGitConfig]);

  const refresh = useCallback(
    async (opts?: { force?: boolean }) => {
      const force = opts?.force ?? false;
      const now = Date.now();
      if (!force && hasLoadedRef.current && now - lastRefreshAtRef.current < REFRESH_TTL_MS) {
        return;
      }
      // Cache-first: the very first load has nothing to show, and an explicit
      // refresh still spins so the click is acknowledged.
      if (!reposLoaded() || force) setLoading(true);
      setLoadError(null);
      try {
        await Promise.all([loadRecentProjects(), loadRepoConfigs(), loadHostConfigs(), loadWorkspaces(), loadAccounts()]);
        const projects = useGlobalStore.getState().recentProjects;
        if (force) invalidateRepos(projects.map((p) => p.path));
        await refreshRepos(projects.map((p) => p.path));
        lastRefreshAtRef.current = Date.now();
        setLastRefreshAt(lastRefreshAtRef.current);
        hasLoadedRef.current = true;

        const applied = await autoApplyHostIdentities();
        if (applied > 0) {
          showMsg("success", t("repos.autoApplied", { count: applied }));
          // Only the rewritten repos are still marked stale here.
          await refreshPaths(projects);
        }
      } catch (e) {
        setLoadError(parseInvokeError(String(e)).message || String(e));
      } finally {
        setLoading(false);
      }
    },
    [loadAccounts, loadRecentProjects, loadRepoConfigs, loadHostConfigs, loadWorkspaces, refreshPaths, autoApplyHostIdentities, showMsg, t]
  );

  useEffect(() => {
    if (active) void refresh();
  }, [active, refresh]);

  useEffect(() => {
    try {
      localStorage.setItem(REPO_FILTER_KEY, filter);
    } catch {
      /* storage unavailable: the filter just won't persist */
    }
  }, [filter]);

  // Keeps the "refreshed N min ago" label moving while the page is visible.
  useEffect(() => {
    if (!active) return;
    setNow(Date.now());
    const id = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(id);
  }, [active, lastRefreshAt]);

  const browser = useMemo(() => buildRepoBrowser({
    projects: recentProjects, workspaces: gitWorkspaces, summaries, presets: repoConfigs,
    scope, query: deferredQuery, filter, currentPath: currentGitRepo,
  }), [recentProjects, gitWorkspaces, summaries, repoConfigs, scope, deferredQuery, filter, currentGitRepo]);
  const { groups, workspaceGroups, scopeKey, counts: filterCounts, visiblePaths } = browser;
  const scopeGroup = workspaceGroups.find((g) => g.key === scopeKey);
  const scopeName = scopeGroup?.name ?? t("browser.allRepos");
  const narrowed = repoQuery.trim() !== "" || filter !== "all";
  const { paths: batchPaths, hiddenCount: hiddenSelected } = useMemo(
    () => partitionRepoSelection(selected, visiblePaths), [selected, visiblePaths]
  );
  useEffect(() => { writeStoredString(REPO_SCOPE_KEY, scopeKey); }, [scopeKey]);
  useEffect(() => {
    const paths = new Set(recentProjects.map((p) => p.path));
    setSelected((prev) => [...prev].every((path) => paths.has(path)) ? prev : new Set([...prev].filter((path) => paths.has(path))));
  }, [recentProjects]);

  const clearNarrowing = () => {
    setRepoQuery("");
    setFilter("all");
  };

  const refreshedLabel = (() => {
    if (!lastRefreshAt) return null;
    const mins = Math.floor((now - lastRefreshAt) / 60_000);
    return mins < 1 ? t("repos.refreshedJustNow") : t("repos.refreshedAgo", { count: mins });
  })();

  const toggleSelected = (path: string) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  };

  const toggleGroupSelection = (projects: RecentProject[]) => {
    setSelected((prev) => {
      const next = new Set(prev);
      const allSelected = projects.every((p) => next.has(p.path));
      for (const p of projects) {
        if (allSelected) next.delete(p.path);
        else next.add(p.path);
      }
      return next;
    });
  };

  const clearSelected = () => setSelected(new Set());

  const handleScopeChange = (nextScope: string) => {
    if (batchLock.current || nextScope === scopeKey) return;
    // Workspace navigation starts a new selection; search/status filters keep it.
    clearSelected();
    setScope(nextScope);
  };

  /** 跨组筛选时逐个点组头太费；一键选中当前筛选出来的全部仓库。 */
  const allVisibleSelected = visiblePaths.size > 0 && [...visiblePaths].every((path) => selected.has(path));

  const toggleVisibleSelection = () => {
    const add = !allVisibleSelected;
    setSelected((prev) => {
      const next = new Set(prev);
      for (const path of visiblePaths) {
        if (add) next.add(path);
        else next.delete(path);
      }
      return next;
    });
  };

  /** 选区名单：点一行把它移出选区；被筛选挡在列表外的仓库也标出来，免得计数看不出所以然。 */
  const roster = useMemo(
    () =>
      [...selected]
        .map((path) => ({
          path,
          label: recentProjects.find((p) => p.path === path)?.name || projectNameFromPath(path),
          branch: summaries[path]?.branch ?? "",
          hidden: !visiblePaths.has(path),
        }))
        .sort((a, b) => a.label.localeCompare(b.label) || a.path.localeCompare(b.path)),
    [selected, recentProjects, summaries, visiblePaths]
  );

  const repoLabel = (path: string) =>
    recentProjects.find((p) => p.path === path)?.name || projectNameFromPath(path);

  /** Structured invoke errors read as a Chinese sentence, not `[GIT_CONFLICT] …`. */
  const errorText = (e: unknown) => {
    const raw = String(e instanceof Error ? e.message : e ?? "").trim();
    return parseInvokeError(raw).message || raw;
  };

  /** 两页共用一条推送编排：被拒 → 询问 → 合并远程 → 再推（见 core/batchPush.ts）。 */
  const pushDeps: PushRecoveryDeps = {
    push: invokeGitPush,
    mergePull: (path) => invokeGitPull(path, true),
    confirm,
    t,
    label: repoLabel,
  };

  /**
   * Same step over several repos, one row per repo kept for the result list:
   * the 8-second toast could only show three errors of a 19-repo run, and a
   * pre-marked `skip` never reaches git at all.
   */
  const runBatch = async (
    items: BatchItem[],
    title: string,
    action: BatchAction,
    fn: BatchFn,
    options?: { concurrency?: number }
  ): Promise<BatchRow[] | null> => {
    if (batchLock.current || items.length === 0) return null;
    batchLock.current = true;
    batchCancel.current = false;
    setBatchCanceling(false);
    const rowOf = new Map<string, BatchRow>(
      items.map((i) => [
        i.path,
        { path: i.path, label: repoLabel(i.path), status: i.skip ? "skip" : "ok", detail: i.skip },
      ])
    );
    const run = items.filter((i) => !i.skip).map((i) => i.path);
    setBatchBusy(true);
    setBatchProgress({ done: 0, total: run.length });
    if (run.length > 0) {
      // Hold the cache so a background refresh cannot race the writes below.
      holdRepos(run);
      try {
        await mapPoolCounted(run, options?.concurrency ?? GIT_CONCURRENCY, async (path) => {
          // Cancel means "never start this one": git is not touched at all, so a
          // half-run batch leaves no mystery writes behind.
          if (batchCancel.current) {
            rowOf.set(path, {
              path,
              label: repoLabel(path),
              status: "cancel",
              detail: t("batch.cancelNotRun"),
            });
            return;
          }
          try {
            const out = await fn(path);
            rowOf.set(
              path,
              out && "skip" in out
                ? { path, label: repoLabel(path), status: "skip", detail: out.skip }
                : out && "note" in out
                  ? { path, label: repoLabel(path), status: "ok", detail: out.note }
                  : { path, label: repoLabel(path), status: "ok" }
            );
          } catch (e) {
            rowOf.set(path, { path, label: repoLabel(path), status: "fail", detail: errorText(e) });
            throw e;
          }
        }, { onProgress: (done, total) => setBatchProgress({ done, total }) });
      } finally {
        releaseRepos(run);
        batchLock.current = false;
        setBatchBusy(false);
        setBatchProgress(null);
      }
      // The writes landed after these paths were last read, so force a re-read —
      // only for the repos git actually touched.
      const touched = run.filter((path) => rowOf.get(path)?.status !== "cancel");
      await refreshPaths(
        touched.map((path) => {
          const p = recentProjects.find((x) => x.path === path);
          return { path, name: p?.name };
        }),
        { force: true }
      );
    } else {
      batchLock.current = false;
      setBatchBusy(false);
      setBatchProgress(null);
    }
    const rows = items.map((i) => rowOf.get(i.path) ?? { path: i.path, label: repoLabel(i.path), status: "ok" as const });
    setBatchCanceling(false);
    setBatchReport({ title, rows, action });
    return rows;
  };

  /** 取消 = 不再把剩下的仓库交给 git；已经在跑的那几个仍然跑完，结果照样进清单。 */
  const requestBatchCancel = () => {
    batchCancel.current = true;
    setBatchCanceling(true);
  };

  /** 只跳过快照确认「不是仓库」的路径；快照缺失不代表不是仓库（可能还没读到），交给后端判。 */
  const bindSkip = (path: string): string | undefined => {
    const s = summaries[path];
    return s && !s.isGit ? t("batch.skipNotGit") : undefined;
  };

  const doBatchBind = async (account: GitAccount, paths: string[]) => {
    const rows = await runBatch(
      withSkip(paths, bindSkip),
      t("batch.bind"),
      { kind: "bind", accountId: account.id },
      async (path) => {
        void (await invokeSetRepoGitConfig(path, account.name, account.email));
      }
    );
    const bound = (rows ?? []).filter((r) => r.status === "ok").map((r) => r.path);
    if (bound.length === 0) return;
    try {
      await upsertRepoConfigs(
        bound.map((path) => ({
          path,
          name: projectNameFromPath(path),
          userName: account.name,
          email: account.email,
          accountId: account.id,
        }))
      );
    } catch (e) {
      showMsg("error", errorText(e));
    }
  };

  const handleBatchBind = async (account: GitAccount) => {
    const paths = [...batchPaths];
    setShowBatchBind(false);
    await doBatchBind(account, paths);
  };

  const withSkip = (paths: string[], skipOf: (path: string) => string | undefined): BatchItem[] =>
    paths.map((path) => {
      const skip = skipOf(path);
      return skip ? { path, skip } : { path };
    });

  const fetchSkip = (path: string): string | undefined => {
    const s = summaries[path];
    if (!s?.isGit) return t("batch.skipNotGit");
    if (!s.originUrl) return t("batch.skipNoRemoteFetch");
    if (repoInGitOperation(s)) return t("batch.skipGitOperation");
    return undefined;
  };

  const doBatchFetch = (paths: string[]) => {
    const items = withSkip(paths, fetchSkip);
    if (items.every((i) => i.skip)) {
      showMsg("error", t("batch.noneToFetch"));
      return;
    }
    void runBatch(items, t("batch.fetch"), { kind: "fetch" }, async (path) => {
      void (await invokeGitFetch(path));
    });
  };

  const handleBatchFetch = () => doBatchFetch([...batchPaths]);
  const handleFetchScope = () => {
    const paths = [...visiblePaths];
    setSelected(new Set(paths));
    doBatchFetch(paths);
  };

  const pullSkip = (path: string): string | undefined => {
    const s = summaries[path];
    if (!s?.isGit) return t("batch.skipNotGit");
    if (!s.hasUpstream) return t("batch.skipNoUpstream");
    if (repoInGitOperation(s)) return t("batch.skipGitOperation");
    // 本地与上游分叉（有本地提交还落后）：拉取固定 --ff-only，必然被拒，预跳过。
    if (s.ahead > 0 && s.behind > 0) return t("batch.skipDiverged");
    if (s.behind === 0) return t("batch.skipUpToDate");
    return undefined;
  };

  const doBatchPull = (paths: string[]) => {
    const items = withSkip(paths, pullSkip);
    if (items.every((i) => i.skip)) {
      showMsg("error", t("batch.noneToPull"));
      return;
    }
    void runBatch(items, t("batch.pull"), { kind: "pull" }, async (path) => {
      void (await invokeGitPull(path));
    });
  };

  const handleBatchPull = () => doBatchPull([...batchPaths]);

  const pushSkip = (path: string): string | undefined => {
    const s = summaries[path];
    if (!s?.isGit) return t("batch.skipNotGit");
    if (repoInGitOperation(s)) return t("batch.skipGitOperation");
    if (!s.hasCommits) return t("batch.skipNoCommits");
    if (!s.originUrl) return t("batch.skipNoRemote");
    if (!isPushable(s)) return t("batch.skipNothingAhead");
    return undefined;
  };

  const doBatchPush = async (paths: string[]) => {
    const targets = paths
      .filter((path) => !pushSkip(path))
      .map((path) => ({ path, label: repoLabel(path), summary: summaries[path]! }));
    if (targets.length === 0) {
      showMsg("error", t("batch.noneToPush"));
      return;
    }
    // 先看要推走什么：首次发布会在 origin 上建分支，这里撤不回来。
    if (!(await askPushPreview(targets))) return;
    // 串行推送：多个仓库同时要凭证弹窗会互相覆盖（与提交页同一条约定）；
    // 被拒走与提交页相同的恢复：询问 → 合并远程 → 再推。
    void runBatch(
      withSkip(paths, pushSkip),
      t("batch.push"),
      { kind: "push" },
      async (path) => {
        await pushOneWithRecovery(pushDeps, path);
      },
      { concurrency: 1 }
    );
  };

  const handleBatchPush = () => void doBatchPush([...batchPaths]);

  /**
   * Ensure `<name>` exists — on origin only, or locally and checked out. The base
   * is resolved per repo by git (remote-tracking ref before the local branch), so
   * a repo that cannot see the base fails with a plain sentence instead of
   * silently forking off whatever tip it happened to hold.
   */
  const doBatchBranch = async (paths: string[], plan: BranchPlan) => {
    const { mode, name, switchExisting, base, fetchBase, landing } = plan;
    const remoteOnly = mode === "create" && landing === "remote";
    const branchSkip = (path: string): string | undefined => {
      const s = summaries[path];
      if (!s?.isGit) return t("batch.skipNotGit");
      // 切换会被后端 ensure_repo_clear 拒绝的仓库预跳过；建分支不动工作区（或 checkout -b
      // 允许带着改动），不在此列。
      if (mode === "switch" && repoInGitOperation(s)) return t("batch.skipGitOperation");
      // 没指定基点就是从各仓 HEAD 起，HEAD 没提交就没得起；指定基点时 unborn HEAD 不影响。
      if (mode === "create" && !base && !s.hasCommits) return t("batch.skipNoCommits");
      if (remoteOnly && !s.originUrl) return t("batch.skipNoRemotePublish");
      return undefined;
    };
    const runnable = paths.filter((path) => !branchSkip(path));
    if (runnable.length === 0) {
      showMsg("error", t("batch.noneToBranch"));
      return;
    }
    const label = (path: string) => summaries[path]?.name || repoLabel(path);
    const lines = runnable.map((path) => `• ${label(path)} — ${summaries[path]?.branch ?? ""}`);
    const baseNote = base ? t("batch.baseNote", { name: base }) : t("batch.baseHeadNote");
    const noRemote = paths.filter(
      (path) => summaries[path]?.isGit && !summaries[path]?.originUrl
    ).length;
    const warnings: string[] = [];
    if (mode === "create") {
      if (base && fetchBase) warnings.push(t("batch.fetchBaseWarning", { name: base }));
      if (remoteOnly) {
        if (noRemote > 0) warnings.push(t("batch.noRemotePublishWarning", { count: noRemote }));
        const heads = [
          ...new Set(runnable.map((path) => summaries[path]?.branch ?? "").filter(Boolean)),
        ];
        if (!base && heads.length > 1) {
          warnings.push(t("batch.divergentBaseWarning", { names: heads.slice(0, 4).join("、") }));
        }
      } else {
        const unborn = base
          ? []
          : paths.filter((path) => summaries[path]?.isGit && !summaries[path]?.hasCommits);
        if (unborn.length > 0) {
          warnings.push(t("batch.branchNoCommitsWarning", { names: unborn.map(label).join(", ") }));
        }
        if (noRemote > 0) warnings.push(t("batch.branchNoRemoteWarning", { count: noRemote }));
        if (switchExisting) warnings.push(t("batch.branchSwitchExistingNote", { name }));
      }
    }
    if (mode === "switch") {
      const dirty = runnable.filter((path) => (summaries[path]?.dirtyCount ?? 0) > 0).length;
      if (dirty > 0) warnings.push(t("batch.branchDirtyWarning", { count: dirty }));
    }
    const ok = await confirm({
      title: remoteOnly
        ? t("batch.branchPublishTitle")
        : mode === "switch"
          ? t("batch.branchSwitchTitle")
          : t("batch.branchCreateTitle"),
      message: `${
        mode === "switch"
          ? t("batch.branchSwitchConfirmMessage", { count: runnable.length, name })
          : remoteOnly
            ? t("batch.branchPublishConfirmMessage", { count: runnable.length, name, base: baseNote })
            : t("batch.branchCreateConfirmMessage", { count: runnable.length, name, base: baseNote })
      }\n${lines.join("\n")}`,
      warning: warnings.length > 0 ? warnings.join("\n") : undefined,
      confirmText: remoteOnly
        ? t("batch.publishBranch")
        : mode === "create"
          ? t("batch.createBranch")
          : t("batch.switchBranch"),
      icon: warnings.length > 0 ? "warning" : "info",
    });
    if (!ok) return;
    void runBatch(
      withSkip(paths, branchSkip),
      remoteOnly
        ? t("batch.publishBranch")
        : mode === "create"
          ? t("batch.createBranch")
          : t("batch.switchBranch"),
      { kind: "branch", plan },
      async (path) => {
        if (mode === "switch") {
          // Decide per repo from that repo's own refs: the modal only offers the
          // union, so a branch can be missing in some of the selected repos.
          const list = await invokeGitListBranches(path);
          if (list.current === name) return { skip: t("batch.skipOnBranch", { name }) };
          if (!list.local.includes(name) && !list.remote.includes(name)) {
            throw new Error(t("batch.branchMissing", { name }));
          }
          await invokeGitSwitchBranch(path, name);
          return;
        }
        // 「先从远端取基点」只在指定了基点时有意义 —— HEAD 本来就在工作区里。
        if (base && fetchBase) await invokeGitFetchBranch(path, base);
        if (remoteOnly) return { note: await invokeGitPublishBranch(path, name, base) };
        const list = await invokeGitListBranches(path);
        if (list.local.includes(name)) {
          if (!switchExisting) throw new Error(t("batch.branchExistsLocal", { name }));
          await invokeGitSwitchBranch(path, name);
        } else if (list.remote.includes(name)) {
          // The remote already has this name. Checkout that tip instead of
          // forking a new branch from the chosen base and pushing over it.
          await invokeGitSwitchBranch(path, name);
        } else {
          await invokeGitCreateBranch(path, name, base);
        }
        if (!summaries[path]?.originUrl) return { skip: t("batch.skipNoRemote") };
        void (await invokeGitPush(path));
      }
    );
  };
  const handleBranchConfirm = (name: string, options: BranchOptions) => {
    const mode = branchModal;
    setBranchModal(null);
    if (!mode) return;
    void doBatchBranch([...batchPaths], { mode, name, ...options });
  };

  /** 只重试失败项：按原动作在同一批仓库上重跑一次（该确认的还是会确认）。 */
  const retryBatch = (paths: string[], action: BatchAction) => {
    switch (action.kind) {
      case "refresh":
        void doBatchRefresh(paths);
        break;
      case "fetch":
        doBatchFetch(paths);
        break;
      case "pull":
        doBatchPull(paths);
        break;
      case "push":
        void doBatchPush(paths);
        break;
      case "bind": {
        const account = accounts.find((a) => a.id === action.accountId);
        if (!account) {
          showMsg("error", t("batch.noAccounts"));
          return;
        }
        void doBatchBind(account, paths);
        break;
      }
      case "branch":
        void doBatchBranch(paths, action.plan);
        break;
    }
  };

  const doBatchRefresh = async (paths: string[]) => {
    if (batchLock.current || paths.length === 0) return;
    batchLock.current = true;
    batchCancel.current = false;
    setBatchCanceling(false);
    setBatchBusy(true);
    // 每次一小批走整批 summarize 命令：进度能按仓库推进、批次之间可取消，
    // 单次命令的批量效率不变（其余批量操作取消语义一致：未开始的绝不碰）。
    const CHUNK = 8;
    const rowOf = new Map<string, BatchRow>();
    let lastError: unknown = null;
    setBatchProgress({ done: 0, total: paths.length });
    try {
      for (let i = 0; i < paths.length; i += CHUNK) {
        if (batchCancel.current) {
          for (const path of paths.slice(i)) {
            rowOf.set(path, { path, label: repoLabel(path), status: "cancel", detail: t("batch.cancelNotRun") });
          }
          break;
        }
        const chunk = paths.slice(i, i + CHUNK);
        invalidateRepos(chunk);
        await refreshRepos(chunk);
        const snap = getRepoSnapshot();
        for (const path of chunk) {
          const err = snap[path]?.error;
          rowOf.set(path, { path, label: repoLabel(path), status: err ? "fail" : "ok", detail: err ? errorText(err) : undefined });
        }
        setBatchProgress({ done: Math.min(i + CHUNK, paths.length), total: paths.length });
      }
    } catch (e) {
      lastError = e;
      showMsg("error", errorText(e));
    } finally {
      batchLock.current = false;
      setBatchBusy(false);
      setBatchProgress(null);
    }
    const rows = paths.map((path): BatchRow => {
      const row = rowOf.get(path);
      if (row) return row;
      return lastError
        ? { path, label: repoLabel(path), status: "fail", detail: errorText(lastError) }
        : { path, label: repoLabel(path), status: "cancel", detail: t("batch.cancelNotRun") };
    });
    setBatchCanceling(false);
    setBatchReport({ title: t("batch.refresh"), rows, action: { kind: "refresh" } });
  };

  const handleBatchRefresh = () => void doBatchRefresh([...batchPaths]);

  /** Remove the selected repos from the workbench list (never touches the disk). */
  const handleBatchRemove = async () => {
    const paths = [...batchPaths];
    if (batchLock.current || paths.length === 0) return;
    batchLock.current = true;
    setBatchBusy(true);
    const removed: string[] = [];
    try {
      const ok = await confirm({
        title: t("batch.removeTitle"),
        message: t("batch.removeMessage", { count: paths.length }),
        warning: t("batch.removeWarning"),
        confirmText: t("batch.removeConfirm"),
        icon: "danger",
      });
      if (!ok) return;
      for (const path of paths) {
        const p = recentProjects.find((x) => x.path === path);
        if (p) await removeRecentProject(p.id);
        if (currentGitRepo && pathKey(currentGitRepo) === pathKey(path)) setCurrentGitRepo(undefined);
        removed.push(path);
      }
      // 只清掉真的移除的勾选：被筛选挡住、没被移除的仓库保持原选中状态。
      setSelected((prev) => {
        const next = new Set(prev);
        for (const path of paths) next.delete(path);
        return next;
      });
      showMsg("success", t("batch.removed", { count: removed.length }));
    } catch (e) {
      setSelected((prev) => {
        const next = new Set(prev);
        for (const path of removed) next.delete(path);
        return next;
      });
      showMsg("error", String(e));
    } finally {
      if (removed.length > 0) dropRepos(removed);
      batchLock.current = false;
      setBatchBusy(false);
    }
  };

  /**
   * A directory scan can take a few seconds on a cold network drive, so the
   * trigger shows progress and cannot be pressed twice.
   */
  const startScan = async (source: "add" | string) => {
    if (scanningPath) return;
    setScanningPath(source === "add" ? "__add__" : source);
    try {
      if (source === "add") {
        const dir = await invokePickDirectory();
        if (!dir) return;
        if (await invokeGitIsRepo(dir)) {
          await addRecentProject({ path: dir, name: projectNameFromPath(dir) });
          if (!currentGitRepo) setCurrentGitRepo(dir);
          showMsg("success", t("workbench.added"));
          // Only the new entry needs a git read — the rest of the list is cached.
          await refreshOne(dir);
          return;
        }
        const found = await invokeGitScanRepos(dir, 1);
        if (found.length === 0) {
          showMsg("error", t("workbench.notGitRepo"));
          return;
        }
        setScanState({ rootPath: dir, repos: found });
        return;
      }
      const found = await invokeGitScanRepos(source, 1);
      if (found.length === 0) {
        showMsg("error", t("workbench.notGitRepo"));
        return;
      }
      setScanState({ rootPath: source, repos: found });
    } catch (e) {
      showMsg("error", String(e));
    } finally {
      setScanningPath(null);
    }
  };

  const handleRemoveWorkspace = async (ws: GitWorkspace) => {
    const ok = await confirm({
      title: t("workspace.removeTitle"),
      message: t("workspace.removeConfirm", { name: ws.name }),
      confirmText: t("workspace.remove"),
      icon: "danger",
    });
    if (!ok) return;
    await removeWorkspace(ws.id);
    showMsg("success", t("workspace.removed"));
  };

  const handleRemove = async (id: number, path: string) => {
    const ok = await confirm({
      title: t("workbench.removeTitle"),
      message: t("workbench.removeConfirm", { name: projectNameFromPath(path) }),
      confirmText: t("workbench.remove"),
      icon: "danger",
    });
    if (!ok) return;
    await removeRecentProject(id);
    dropRepos([path]);
    setSelected((prev) => {
      const next = new Set(prev);
      next.delete(path);
      return next;
    });
    if (currentGitRepo === path) setCurrentGitRepo(undefined);
    showMsg("success", t("workbench.removed"));
  };

  const handleSelect = (path: string) => {
    setCurrentGitRepo(path);
    showMsg("success", t("workbench.selected"));
  };

  const handleGoCommit = (path: string) => {
    if (!onOpenCommit) return;
    if (!currentGitRepo || pathKey(currentGitRepo) !== pathKey(path)) setCurrentGitRepo(path);
    onOpenCommit(path);
  };

  const handleCopyPath = async (path: string) => {
    try {
      await navigator.clipboard.writeText(path);
      showMsg("success", t("repos.pathCopied"));
    } catch (e) {
      showMsg("error", String(e));
    }
  };

  const handleOpenFolder = async (path: string) => {
    try {
      await invokeOpenRuntimeFolder(path);
    } catch (e) {
      showMsg("error", String(e));
    }
  };

  /** Re-read one card after a write instead of hammering every repo again. */
  const refreshOne = useCallback(async (path: string) => {
    invalidateRepos([path]);
    await refreshRepos([path]).catch(() => {});
  }, []);

  const handlePush = async (path: string) => {
    if (syncingPath) return;
    const s = summaries[path];
    // 快进推送保持一键；首次发布（会在 origin 建分支）和落后于远端（会被拒）先看清单。
    if (s && (!s.hasUpstream || s.behind > 0)) {
      if (!(await askPushPreview([{ path, label: repoLabel(path), summary: s }]))) return;
    }
    setSyncingPath(path);
    try {
      await invokeGitPush(path);
      showMsg("success", t("workbench.pushOk"));
      await refreshOne(path);
    } catch (e) {
      showMsg("error", String(e));
      await refreshOne(path);
    } finally {
      setSyncingPath(null);
    }
  };

  const handlePull = async (path: string) => {
    if (syncingPath) return;
    setSyncingPath(path);
    try {
      await invokeGitPull(path);
      showMsg("success", t("workbench.pullOk"));
      await refreshOne(path);
    } catch (e) {
      showMsg("error", String(e));
      await refreshOne(path);
    } finally {
      setSyncingPath(null);
    }
  };

  const handleFetch = async (path: string) => {
    if (syncingPath) return;
    setSyncingPath(path);
    try {
      await invokeGitFetch(path);
      showMsg("success", t("workbench.fetchOk"));
      await refreshOne(path);
    } catch (e) {
      showMsg("error", String(e));
      await refreshOne(path);
    } finally {
      setSyncingPath(null);
    }
  };

  const handleApplyPreset = async (path: string, userName: string, email: string) => {
    if (applyingPath) return;
    setApplyingPath(path);
    try {
      await invokeSetRepoGitConfig(path, userName, email);
      showMsg("success", t("repos.applied"));
      await refreshOne(path);
    } catch (e) {
      showMsg("error", t("repos.applyFailed", { error: String(e) }));
    } finally {
      setApplyingPath(null);
    }
  };

  const handleUnbind = async (path: string, name: string) => {
    const ok = await confirm({
      title: t("repos.unbindTitle"),
      message: t("repos.unbindConfirm", { name }),
      confirmText: tc("actions.delete"),
      icon: "warning",
    });
    if (!ok) return;
    try {
      await deleteRepoConfig(path);
      showMsg("success", t("repos.unbound"));
      // Only the binding record changed; the repo's git state is untouched.
    } catch (e) {
      showMsg("error", String(e));
    }
  };

  const renderRow = (p: RecentProject) => {
    const preset = findPreset(p.path, repoConfigs);
    return <RepoRow key={p.path} project={p} summary={summaries[p.path]} preset={preset}
      current={!!currentGitRepo && pathKey(currentGitRepo) === pathKey(p.path)}
      checked={selected.has(p.path)} busy={batchBusy} syncing={syncingPath === p.path} syncDisabled={!!syncingPath} applying={!!applyingPath}
      onCheck={() => toggleSelected(p.path)} onSelect={() => handleSelect(p.path)}
      onCommit={() => handleGoCommit(p.path)} onReport={() => onOpenReport?.({ kind: "repo", path: p.path })}
      onBind={() => setBindingPath(p.path)} onUnbind={() => preset && void handleUnbind(p.path, preset.name)}
      onApply={() => preset && void handleApplyPreset(p.path, preset.userName, preset.email)}
      onPull={() => void handlePull(p.path)} onPush={() => void handlePush(p.path)}
      onFetch={() => void handleFetch(p.path)} onFolder={() => void handleOpenFolder(p.path)}
      onCopy={() => void handleCopyPath(p.path)} onRemove={() => void handleRemove(p.id, p.path)} />;
  };

  return (
    <div className="page-scrollable git-workbench">
      <div className="repo-browser-toolbar">
        <div className="repo-search-field">
          <Search size={15} aria-hidden />
          <input type="search" value={repoQuery} onChange={(e) => setRepoQuery(e.target.value)}
            placeholder={t("browser.search")} aria-label={t("browser.search")} disabled={batchBusy} />
          {repoQuery && <button type="button" className="repo-search-clear" onClick={() => setRepoQuery("")} aria-label={t("repos.clearSearch")} disabled={batchBusy}><X size={13} /></button>}
        </div>
        <div className="repo-browser-tools">
          <button type="button" className="btn btn-secondary btn-small repo-refresh-button" aria-label={t("browser.refresh")} onClick={() => void refresh({ force: true })} disabled={loading || batchBusy} title={t("browser.refreshHint")}>
            {loading ? <Loader2 size={14} className="spin" /> : <RefreshCw size={14} />}<span>{t("browser.refresh")}</span>
          </button>
          <button type="button" className="btn btn-secondary btn-small" onClick={handleFetchScope} disabled={loading || batchBusy || visiblePaths.size === 0} title={t("browser.fetchScopeHint", { count: visiblePaths.size })}>
            <CloudDownload size={14} /><span>{t("browser.fetchScope")}</span>
          </button>
          <button type="button" className="btn btn-primary btn-small" onClick={() => void startScan("add")} disabled={batchBusy || scanningPath !== null}>
            {scanningPath === "__add__" ? <Loader2 size={14} className="spin" /> : <FolderPlus size={14} />}<span>{t("workbench.addRepo")}</span>
          </button>
        </div>
      </div>
      {loadError && <div className="repo-load-error" role="alert"><XCircle size={14} /><span>{t("browser.loadError", { error: loadError })}</span><button type="button" className="repo-text-button" onClick={() => void refresh({ force: true })} disabled={loading || batchBusy}>{t("browser.retry")}</button></div>}
      <div className="repo-browser-shell">
        <RepoWorkspaceNav groups={workspaceGroups} scope={scopeKey} summaries={summaries} presets={repoConfigs} disabled={batchBusy}
          onScope={handleScopeChange} />
        <section className="repo-browser-content" aria-label={scopeName}>
          <div className="repo-scope-heading">
            <div><h2>{scopeName}<span>{t("browser.repoCount", { count: visiblePaths.size })}</span></h2>
              {scopeGroup?.workspace && <p title={scopeGroup.workspace.path}>{scopeGroup.workspace.path}</p>}
            </div>
            {refreshedLabel && <span className="repos-refreshed" title={t("browser.refreshHint")}>{refreshedLabel}</span>}
            {scopeGroup?.workspace && <DropdownMenu label={t("browser.workspaceActions")} triggerClassName="btn commit-icon-btn" disabled={batchBusy} items={[
              { label: t("workspace.rescan"), icon: <RefreshCw size={13} />, disabled: scanningPath !== null, onClick: () => void startScan(scopeGroup.workspace!.path) },
              { label: t("testReport.openFolder", { count: visiblePaths.size }), icon: <ClipboardList size={13} />, onClick: () => onOpenReport?.(scopeGroup.repo ? { kind: "repo", path: scopeGroup.repo.path } : { kind: "folder", name: scopeName, paths: [...visiblePaths].filter((path) => summaries[path]?.isGit) }), disabled: visiblePaths.size === 0 },
              { divider: true },
              { label: t("workspace.remove"), icon: <Trash2 size={13} />, danger: true, onClick: () => void handleRemoveWorkspace(scopeGroup.workspace!) },
            ]}><MoreHorizontal size={14} /></DropdownMenu>}
          </div>
          <div className="repo-status-filters" role="group" aria-label={t("repos.filterLabel")}>
            {REPO_FILTERS.map((f) => <button key={f} type="button" aria-pressed={filter === f} className={`repo-filter${filter === f ? " is-active" : ""}`} onClick={() => setFilter(f)} disabled={batchBusy}>
              {t(`repos.filter.${f}`)}<span>{filterCounts[f]}</span>
            </button>)}
            {narrowed && <button type="button" className="repo-text-button repo-clear-filters" onClick={clearNarrowing} disabled={batchBusy}>{t("repos.clearFilter")}</button>}
          </div>
          {(selected.size > 0 || batchBusy) && <RepoBatchBar count={batchPaths.length} hiddenCount={hiddenSelected} roster={roster} busy={batchBusy} hasAccounts={accounts.length > 0}
            progress={batchProgress} canceling={batchCanceling} onToggle={toggleSelected} onClear={clearSelected} onCancel={requestBatchCancel}
            onBind={() => setShowBatchBind(true)} onCreateBranch={() => setBranchModal("create")} onSwitchBranch={() => setBranchModal("switch")}
            onFetch={handleBatchFetch} onPull={handleBatchPull} onPush={handleBatchPush} onRefresh={handleBatchRefresh} onRemove={() => void handleBatchRemove()} />}
      {batchReport && (
        <BatchReport
          key={batchReport.title + batchReport.rows.map((r) => `${r.path}:${r.status}:${r.detail ?? ""}`).join("|")}
          title={batchReport.title}
          rows={batchReport.rows}
          busy={batchBusy}
          onClose={() => setBatchReport(null)}
          onRetry={(paths) => retryBatch(paths, batchReport.action)}
        />
      )}

      {message && (
        <div className={`toast toast-${message.type}`} role="status">
          <span className="toast-icon">
            {message.type === "success" ? <Check size={14} /> : <XCircle size={14} />}
          </span>
          <span className="toast-text">{message.text}</span>
        </div>
      )}

          {visiblePaths.size > 0 && <div className="repo-list-columns">
            <RepoCheckbox checked={allVisibleSelected} indeterminate={batchPaths.length > 0 && !allVisibleSelected} disabled={batchBusy} onChange={toggleVisibleSelection} label={t("batch.selectAllVisible", { count: visiblePaths.size })} />
            <span className="repo-list-selection-label">{t("browser.repository")}<button type="button" className="repo-text-button" onClick={toggleVisibleSelection} disabled={batchBusy}>{t(allVisibleSelected ? "batch.clearVisible" : "browser.selectAll")}</button></span>
            <span>{t("browser.branch")}</span><span>{t("browser.status")}</span><span>{t("browser.identity")}</span><span className="repo-list-actions-label">{t("browser.actions")}</span>
          </div>}
          <div className="repo-list-scroll" aria-busy={loading || repoQuery !== deferredQuery}>
            {!hasLoadedRef.current && !loadError ? <div className="runtime-empty"><Loader2 size={18} className="spin" /><span>{tc("status.loading")}</span></div>
              : recentProjects.length === 0 && !loadError ? <div className="runtime-empty"><FolderPlus size={24} /><strong>{t("workbench.empty")}</strong><p>{t("workbench.emptyHint")}</p><button type="button" className="btn btn-primary btn-small" onClick={() => void startScan("add")} disabled={scanningPath !== null}>{t("workbench.addRepo")}</button></div>
              : visiblePaths.size === 0 ? <div className="runtime-empty"><Search size={22} /><strong>{t(loadError ? "browser.unavailable" : "repos.noMatch")}</strong><p>{t("browser.noMatchHint")}</p>{narrowed && <button type="button" className="btn btn-secondary btn-small" onClick={clearNarrowing}>{t("repos.clearFilter")}</button>}</div>
              : groups.map((g) => <div key={g.key} className="repo-list-group">
                {scopeKey === "all" && <div className="repo-list-group-heading">
                  <RepoCheckbox checked={g.projects.every((p) => selected.has(p.path))} indeterminate={g.projects.some((p) => selected.has(p.path))} disabled={batchBusy} onChange={() => toggleGroupSelection(g.projects)} label={t("workspace.selectGroup", { count: g.projects.length })} />
                  <button type="button" className="repo-group-link" onClick={() => handleScopeChange(g.key)} disabled={batchBusy}>{g.name}<span>{g.projects.length}</span></button>
                  {g.workspace && <span className="repo-group-path" title={g.workspace.path}>{g.workspace.path}</span>}
                  <button type="button" className="repo-text-button" onClick={() => onOpenReport?.(g.repo ? { kind: "repo", path: g.repo.path } : { kind: "folder", name: g.name, paths: g.projects.filter((p) => summaries[p.path]?.isGit).map((p) => p.path) })} disabled={batchBusy || !g.projects.some((p) => summaries[p.path]?.isGit)}><ClipboardList size={12} />{t("tabs.report")}</button>
                </div>}
                {g.projects.map(renderRow)}
              </div>)}
          </div>
          <div className="repo-browser-footnote"><span>{t("browser.localStateHint")}</span><span>{t("browser.selectionHint")}</span></div>
        </section>
      </div>

      {bindingPath !== null && (
        <RepoBindingModal
          repoPath={bindingPath}
          onClose={() => setBindingPath(null)}
          onSaved={() => {
            setBindingPath(null);
            void refresh({ force: true });
          }}
        />
      )}

      {showBatchBind && (
        <BatchIdentityModal
          selectedCount={batchPaths.length}
          onClose={() => setShowBatchBind(false)}
          onPick={handleBatchBind}
        />
      )}

      {branchModal && (
        <BatchBranchModal
          mode={branchModal}
          paths={batchPaths}
          onClose={() => setBranchModal(null)}
          onConfirm={handleBranchConfirm}
        />
      )}

      {pushPreviewDialog}

      {scanState && (
        <ScanReposModal
          rootPath={scanState.rootPath}
          initialRepos={scanState.repos}
          onClose={() => setScanState(null)}
          onAdded={(addedCount) => {
            const root = scanState.rootPath;
            setScanState(null);
            void addWorkspace(root).then(() => {
              showMsg("success", t("scan.addedN", { count: addedCount }));
              void refresh({ force: true });
            });
          }}
        />
      )}
    </div>
  );
}

export default GitReposPage;
