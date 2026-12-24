import type { HarnessMode, HarnessTrack } from "./harness";

export type StarterScope = "git" | "folder" | "none";

const GIT_CARDS = ["uncommitted", "impact", "commitMsg", "error"] as const;
const FOLDER_CARDS = ["projectOverview", "organizeDocs", "summarize", "error"] as const;
const DOC_CARDS = ["polish", "summarize", "translate"] as const;
const GENERAL_CARDS = ["summarize", "polish", "translate", "error"] as const;

export function starterCards(scope: StarterScope, track: HarnessTrack, pinnedMode?: HarnessMode | null) {
  if (pinnedMode === "chat") return GENERAL_CARDS;
  if (pinnedMode === "doc" || (!pinnedMode && track === "work")) {
    if (scope === "git" && !pinnedMode) return ["polish", "summarize", "tableAsk", "translate"] as const;
    if (scope === "folder") return ["organizeDocs", "projectOverview", ...DOC_CARDS.slice(0, 2)] as const;
    return [...DOC_CARDS, ...(scope === "none" ? ["analyzeData"] as const : ["organizeDocs"] as const)];
  }
  if (pinnedMode === "data") return scope === "none" ? ["analyzeData"] as const : ["analyzeData", "tableAsk"] as const;
  if (pinnedMode === "research") return ["researchBrief", "summarize", "translate"] as const;
  if (pinnedMode === "ops") return ["opsCheck", "error"] as const;
  if (scope === "git") return GIT_CARDS;
  if (scope === "folder") return FOLDER_CARDS;
  return GENERAL_CARDS;
}
