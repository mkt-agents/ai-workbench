import { useEffect, useState } from "react";
import { useGlobalStore } from "../../core/store";
import type { StarterScope } from "./starterCards";

/** Check selected paths only. Multi-service workspaces can contain Git roots. */
export function useStarterScope(root: string, focusedRepos: string[]): StarterScope {
  const invokeGitIsRepo = useGlobalStore((s) => s.invokeGitIsRepo);
  const scopeKey = JSON.stringify(root ? (focusedRepos.length ? focusedRepos : [root]) : []);
  const [gitScopeKey, setGitScopeKey] = useState<string | null>(null);
  useEffect(() => {
    let active = true;
    const paths: string[] = JSON.parse(scopeKey);
    setGitScopeKey(null);
    void (async () => {
      for (const path of paths) {
        if (!active) return;
        const isGit = await invokeGitIsRepo(path, true).catch(() => false);
        if (isGit) {
          if (active) setGitScopeKey(scopeKey);
          return;
        }
      }
    })();
    return () => { active = false; };
  }, [scopeKey, invokeGitIsRepo]);
  if (!root) return "none";
  return scopeKey === gitScopeKey ? "git" : "folder";
}
