import { useTranslation } from "react-i18next";
import { ArrowUpRight, Bug, FilePenLine, Files, FileSearch, FolderTree, GitCommitHorizontal, GitCompareArrows, Languages, ListChecks, Search, Sparkles, Table2 } from "lucide-react";
import type { HarnessMode, HarnessTrack } from "./harness";
import { starterCards, type StarterScope } from "./starterCards";

const STARTER_ICONS = {
  uncommitted: GitCompareArrows,
  impact: FileSearch,
  commitMsg: GitCommitHorizontal,
  error: Bug,
  polish: FilePenLine,
  summarize: ListChecks,
  tableAsk: Table2,
  translate: Languages,
  projectOverview: FolderTree,
  organizeDocs: Files,
  analyzeData: Table2,
  researchBrief: Search,
  opsCheck: ListChecks,
};

export default function AskEmpty({
  onExample,
  track = "code",
  pinnedMode,
  scope = "none",
}: {
  onExample: (text: string) => void;
  track?: HarnessTrack;
  /** `/mode` 钉住；chat 时用纯问答口径，避免仍说「改文件」。 */
  pinnedMode?: HarnessMode | null;
  scope?: StarterScope;
}) {
  const { t } = useTranslation("aihub");
  const chatPinned = pinnedMode === "chat";
  const starters = starterCards(scope, track, pinnedMode);
  const titleKey = chatPinned ? "emptyHintChat" : track === "work" ? "emptyHintWork" : "emptyHint";
  const subKey = chatPinned
    ? "emptyHintSubChat"
    : scope === "none"
      ? "emptyHintSubNoWorkspace"
      : scope === "folder"
        ? "emptyHintSubFolder"
        : track === "work"
          ? "emptyHintSubWork"
          : "emptyHintSub";
  return (
    <div className="qa-empty">
      <div className="qa-welcome">
        <div className="qa-welcome-heading">
          <div className="qa-welcome-mark"><Sparkles size={23} strokeWidth={1.5} /></div>
          <h1 className="qa-empty-title">{t(titleKey)}</h1>
        </div>
        <p className="qa-empty-sub">{t(subKey)}</p>
        <div className="qa-starters">
          {starters.map((key) => {
            const Icon = STARTER_ICONS[key];
            return (
              <button key={key} type="button" className="qa-starter" onClick={() => onExample(t(`examples.${key}`))}>
                <Icon size={17} strokeWidth={1.7} className="qa-starter-icon" />
                <span className="qa-starter-copy">
                  <span className="qa-starter-title">{t(`starters.${key}.title`)}</span>
                  <span className="qa-starter-desc">{t(`starters.${key}.desc`)}</span>
                </span>
                <ArrowUpRight size={14} className="qa-starter-arrow" />
              </button>
            );
          })}
        </div>
      </div>
    </div>
  );
}
