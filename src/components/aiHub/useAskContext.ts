import { useCallback, useMemo, useRef, useState } from "react";
import { useGlobalStore } from "../../core/store";
import { pathKey } from "../../core/pathUtils";
import type { GitRepoSummary, GitStatusEntry, AiHubChips } from "../../core/types";
import {
  CONTEXT_LIMIT,
  CONTEXT_TTL_MS,
  DIRTY_FILE_LIMIT,
  MAX_DIFF_FILES_PRIMARY,
  MAX_DIFF_PER_FILE,
  truncate,
} from "./config";
import { formatDailyNotes, localDayStart, type DailyRepoNote } from "./dailyReport";
import type { AskMode } from "./route";

/** Max concurrent git processes to avoid saturating the thread pool. */
const GIT_CONCURRENCY = 4;
/** Several focused services: commit logs from at most this many. */
const MULTI_LOG_REPOS = 4;
/** Several dirty focused services share this many full-diff files in total. */
const MULTI_DIFF_FILE_BUDGET = 12;
const MULTI_DIFF_PER_FILE = 1200;

/** Run async tasks with a concurrency cap to avoid overwhelming the git backend. */
async function withConcurrency<T>(tasks: Array<() => Promise<T>>, limit: number): Promise<T[]> {
  const results: T[] = [];
  let idx = 0;
  async function worker(): Promise<void> {
    while (idx < tasks.length) {
      const i = idx++;
      results[i] = await tasks[i]();
    }
  }
  const workers = Array.from({ length: Math.min(limit, tasks.length) }, () => worker());
  await Promise.all(workers);
  return results;
}

function statusMark(e: GitStatusEntry): string {
  return e.group === "untracked" ? "??" : `${e.indexStatus || " "}${e.workTreeStatus || " "}`;
}

export type ContextPart = keyof AiHubChips;

/** What one request actually carried — shown in the answer source line. */
export type ContextSummary = { repos: string[]; parts: ContextPart[] };

export type ContextResult = { text: string; truncated: boolean; summary: ContextSummary };

const EMPTY_SUMMARY: ContextSummary = { repos: [], parts: [] };

function repoName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() || path;
}

/**
 * Workbench context collection (workspace / git identity / dirty diffs).
 * with a TTL cache so a burst of sends doesn't re-spawn git for every question.
 *
 * `focusedRepos` are resolved service paths (workspace tokens already expanded
 * by `resolveFocus`). An empty focus uses the active workspace, when present.
 */
export function useAskContext(chips: AiHubChips, focusedRepos: string[], activeRoot: string) {
  // 设置项「复用上下文缓存」：关掉时 TTL 归零，每问一次都重新采集
  const contextTtlMs = useGlobalStore((s) =>
    s.settings.agentFreshContext === false ? 0 : CONTEXT_TTL_MS
  );
  const invokeGitIsRepo = useGlobalStore((s) => s.invokeGitIsRepo);
  const invokeGitRepoSummary = useGlobalStore((s) => s.invokeGitRepoSummary);
  const invokeWorkspaceFingerprint = useGlobalStore((s) => s.invokeWorkspaceFingerprint);
  const invokeGitStatus = useGlobalStore((s) => s.invokeGitStatus);
  const invokeGitDiff = useGlobalStore((s) => s.invokeGitDiff);
  const invokeGitLog = useGlobalStore((s) => s.invokeGitLog);
  const invokeGitLogFiles = useGlobalStore((s) => s.invokeGitLogFiles);

  const [preview, setPreview] = useState<{ signature: string; result: ContextResult } | null>(null);
  const [loadingScope, setLoadingScope] = useState<string | null>(null);
  const cacheRef = useRef<{ result: ContextResult; at: number; signature: string; fingerprints: string[] } | null>(null);
  const cacheEpoch = useRef(0);
  const requestId = useRef(0);
  const focusList = useMemo(() => activeRoot
    ? (focusedRepos.length ? focusedRepos : [activeRoot])
    : [], [activeRoot, focusedRepos]);
  const signature = JSON.stringify([chips.workspace, chips.git, chips.dirty, focusList.map(pathKey)]);

  const fingerprintsNow = useCallback(() => withConcurrency(focusList.map((path) => async () => {
    try {
      const result = await invokeWorkspaceFingerprint(path);
      return result.fingerprint;
    } catch {
      return "";
    }
  }), GIT_CONCURRENCY), [focusList, invokeWorkspaceFingerprint]);

  const collectGitRoots = useCallback(async () => {
    // Git sees the parent repository when invoked in a selected subfolder.
    const roots = await withConcurrency(focusList.map((path) => async () => {
      try {
        return await invokeGitIsRepo(path, true) ? path : null;
      } catch {
        return undefined;
      }
    }), GIT_CONCURRENCY);
    return { roots: roots.filter((path): path is string => Boolean(path)), complete: !roots.includes(undefined) };
  }, [focusList, invokeGitIsRepo]);

  const collectContext = useCallback(async (): Promise<{ result: ContextResult; complete: boolean }> => {
    const parts: string[] = [];
    const included = new Set<ContextPart>();
    const { roots: gitRoots, complete } = chips.git || chips.dirty
      ? await collectGitRoots()
      : { roots: [], complete: true };
    const repoNames = new Set<string>();

    if (chips.workspace) {
      parts.push("Selected folders:\n" + focusList.map((path) => "  " + path).join("\n"));
      included.add("workspace");
      focusList.forEach((path) => repoNames.add(repoName(path)));
    }

    const logRepos = chips.git ? gitRoots.slice(0, MULTI_LOG_REPOS) : [];
    const summaryPaths = chips.dirty ? gitRoots : logRepos;
    const summaries = await withConcurrency(summaryPaths.map((path) => async () => {
      try {
        const summary: GitRepoSummary = await invokeGitRepoSummary(path);
        return summary.isGit ? { path, summary } : null;
      } catch {
        return null;
      }
    }), GIT_CONCURRENCY);
    const gitEntries = summaries.filter((entry) => entry !== null);

    if (logRepos.length > 0) {
      const perRepo = gitRoots.length === 1 ? 5 : 2;
      const logs = await withConcurrency(gitEntries.filter(({ path }) => logRepos.includes(path)).map(({ path, summary }) => async () => {
        const name = summary.name || repoName(path);
        const lines: string[] = [];
        if (summary.userName || summary.userEmail) {
          lines.push(`Git identity (${name}): ${summary.userName} <${summary.userEmail}>`);
        }
        try {
          const commits = await invokeGitLog(path, perRepo);
          if (commits.length > 0) {
            lines.push(`Recent commits (${name}):`, ...commits.map((c) => `  ${c[0]} ${c[1]} (${c[2]})`));
          }
        } catch {
          /* Git identity is still useful for unborn branches. */
        }
        return { name, lines };
      }), GIT_CONCURRENCY);
      for (const { name, lines } of logs) {
        if (!lines.length) continue;
        parts.push(lines.join("\n"));
        included.add("git");
        repoNames.add(name);
      }
    }

    if (chips.dirty) {
      // Dirty services first (most changes first); clean ones collapse into one line.
      const dirtyFocus = gitEntries
        .filter((r) => r.summary.dirtyCount > 0)
        .sort((a, b) => b.summary.dirtyCount - a.summary.dirtyCount);
      const cleanFocus = gitEntries.filter((r) => r.summary.dirtyCount === 0);
      // Share the diff budget across dirty services instead of 8 full files each.
      const diffFilesPerRepo =
        dirtyFocus.length <= 1
          ? MAX_DIFF_FILES_PRIMARY
          : Math.max(2, Math.floor(MULTI_DIFF_FILE_BUDGET / dirtyFocus.length));
      const diffCharsPerFile = dirtyFocus.length <= 1 ? MAX_DIFF_PER_FILE : MULTI_DIFF_PER_FILE;

      // Full-diff block for every dirty focused repo (concurrency-capped across repos).
      const focusLines = await withConcurrency(
        dirtyFocus.map(({ path: repo, summary: s }) => async (): Promise<string | null> => {
          const lines: string[] = [`[FOCUS] ${s.name || repo} (${s.branch}): ${s.dirtyCount} changes`];
          try {
            const entries = await invokeGitStatus(repo);
            const shown = entries.slice(0, DIRTY_FILE_LIMIT);
            for (const e of shown) lines.push(`  ${statusMark(e)} ${e.path}`);
            if (entries.length > DIRTY_FILE_LIMIT) {
              lines.push(`  …(+${entries.length - DIRTY_FILE_LIMIT} more)`);
            }
            const diffFiles = entries.filter((e) => e.group !== "untracked").slice(0, diffFilesPerRepo);
            if (diffFiles.length > 0) {
              const diffs = await withConcurrency(
                diffFiles.map((e) => async () => {
                  try {
                    const diff = await invokeGitDiff(repo, e.path, e.group === "staged");
                    if (!diff || diff === "（无差异）") return null;
                    const clipped = diff.length > diffCharsPerFile
                      ? diff.slice(0, diffCharsPerFile) + "\n  …(truncated)"
                      : diff;
                    return `  --- ${e.path} ---\n  ${clipped.split("\n").join("\n  ")}`;
                  } catch {
                    return null;
                  }
                }),
                GIT_CONCURRENCY
              );
              const validDiffs = diffs.filter((d): d is string => d !== null);
              if (validDiffs.length > 0) {
                lines.push("  Changes:");
                lines.push(...validDiffs);
              }
            }
          } catch {
            /* summary line alone is still useful */
          }
          return lines.join("\n");
        }),
        GIT_CONCURRENCY
      );
      const focusBlocks = focusLines.filter((block): block is string => Boolean(block));
      if (cleanFocus.length > 0) {
        focusBlocks.push(
          `[FOCUS] Clean (no uncommitted changes): ${cleanFocus
            .map(({ path, summary: s }) => `${s.name || repoName(path)} (${s.branch})`)
            .join(", ")}`
        );
      }
      if (focusBlocks.length > 0) {
        parts.push(focusBlocks.join("\n\n"));
        included.add("dirty");
        for (const { path, summary: s } of gitEntries) repoNames.add(s.name || repoName(path));
      }
    }

    const joined = parts.join("\n\n");
    const result = joined ? truncate(joined, CONTEXT_LIMIT) : { text: "", truncated: false };
    const out: ContextResult = {
      text: result.text,
      truncated: result.truncated,
      summary: {
        repos: Array.from(repoNames),
        parts: (["dirty", "git", "workspace"] as ContextPart[]).filter((p) => included.has(p)),
      },
    };
    return { result: out, complete: complete && gitEntries.length === summaryPaths.length };
  }, [chips.workspace, chips.git, chips.dirty, collectGitRoots, focusList, invokeGitRepoSummary, invokeGitStatus, invokeGitDiff, invokeGitLog]);

  const getContext = useCallback(async (mode: AskMode = "project"): Promise<ContextResult> => {
    const request = ++requestId.current;
    const show = (result: ContextResult) => {
      if (request === requestId.current) setPreview({ signature, result });
      return result;
    };
    if (mode === "chat" || focusList.length === 0 || !(chips.workspace || chips.git || chips.dirty)) {
      setLoadingScope(null);
      return show({ text: "", truncated: false, summary: EMPTY_SUMMARY });
    }
    const epoch = cacheEpoch.current;
    const cached = cacheRef.current;
    setLoadingScope(signature);
    try {
      // Read fingerprints before collection so a save during collection
      // cannot make old context look current.
      const fingerprints = contextTtlMs > 0 ? await fingerprintsNow() : [];
      const readable = fingerprints.length === focusList.length && fingerprints.every(Boolean);
      if (readable && cached && epoch === cacheEpoch.current && cached.signature === signature
        && Date.now() - cached.at < contextTtlMs
        && fingerprints.every((fingerprint, index) => fingerprint === cached.fingerprints[index])) {
        return show(cached.result);
      }
      if (request === requestId.current && cached === cacheRef.current) cacheRef.current = null;
      const { result, complete } = await collectContext();
      if (readable && complete && epoch === cacheEpoch.current && request === requestId.current) {
        cacheRef.current = { result, signature, fingerprints, at: Date.now() };
      }
      return show(result);
    } finally {
      if (request === requestId.current) setLoadingScope(null);
    }
  }, [chips.workspace, chips.git, chips.dirty, focusList.length, signature, contextTtlMs, fingerprintsNow, collectContext]);

  /** Force the next getContext() to rebuild (e.g. after the window is re-shown). */
  const invalidateContext = useCallback(() => {
    cacheEpoch.current += 1;
    cacheRef.current = null;
  }, []);

  /**
   * Today's commits plus a coarse "still dirty" area list. No patches — a daily
   * report should talk about the work, not quote the diff.
   */
  const collectDailyBrief = useCallback(async (): Promise<{ text: string; repos: string[] }> => {
    const since = localDayStart();
    const notes = await withConcurrency(
      focusList.slice(0, 6).map((repo) => async (): Promise<DailyRepoNote | null> => {
        try {
          if (!await invokeGitIsRepo(repo, true)) return null;
          const summary = await invokeGitRepoSummary(repo);
          if (!summary.isGit) return null;
          const commits = await invokeGitLogFiles(repo, 30, since);
          let dirtyPaths: string[] = [];
          if (summary.dirtyCount > 0) {
            try {
              const entries = await invokeGitStatus(repo);
              dirtyPaths = entries.slice(0, DIRTY_FILE_LIMIT).map((e) => e.path);
            } catch {
              dirtyPaths = [];
            }
          }
          return {
            name: summary.name || repoName(repo),
            commits: commits
              .map((c) => ({
                subject: (c.subject || "").trim(),
                when: c.when || "",
                files: c.files || [],
              }))
              .filter((c) => c.subject),
            dirtyPaths,
          };
        } catch {
          return {
            name: repoName(repo),
            commits: [],
            dirtyPaths: [],
            unreadable: true,
          };
        }
      }),
      GIT_CONCURRENCY,
    );
    const repos = notes.filter((n): n is DailyRepoNote => n !== null);
    return { text: formatDailyNotes(repos), repos: repos.map((r) => r.name) };
  }, [focusList, invokeGitIsRepo, invokeGitRepoSummary, invokeGitLogFiles, invokeGitStatus]);

  const currentPreview = preview?.signature === signature ? preview.result : null;
  return {
    ctxPreview: currentPreview?.text ?? "",
    ctxTruncated: currentPreview?.truncated ?? false,
    ctxLoading: loadingScope === signature,
    getContext,
    invalidateContext,
    collectDailyBrief,
  };
}
