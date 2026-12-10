import { useTranslation } from "react-i18next";
import { ArrowUpRight, Bug, FilePenLine, FileSearch, GitCommitHorizontal, GitCompareArrows, Languages, ListChecks, Sparkles, Table2 } from "lucide-react";
import type { HarnessMode, HarnessTrack } from "./harness";

const CODE_STARTERS = [
  { key: "uncommitted", icon: GitCompareArrows },
  { key: "impact", icon: FileSearch },
  { key: "commitMsg", icon: GitCommitHorizontal },
  { key: "error", icon: Bug },
];
const WORK_STARTERS = [
  { key: "polish", icon: FilePenLine },
  { key: "summarize", icon: ListChecks },
  { key: "tableAsk", icon: Table2 },
  { key: "translate", icon: Languages },
];
const CHAT_STARTERS = [WORK_STARTERS[0], WORK_STARTERS[1], WORK_STARTERS[3], CODE_STARTERS[3]];

export default function AskEmpty({
  onExample,
  track = "code",
  pinnedMode,
}: {
  onExample: (text: string) => void;
  track?: HarnessTrack;
  /** `/mode` 钉住；chat 时用纯问答口径，避免仍说「改文件」。 */
  pinnedMode?: HarnessMode | null;
}) {
  const { t } = useTranslation("aihub");
  const chatPinned = pinnedMode === "chat";
  const starters = chatPinned
    ? CHAT_STARTERS
    : track === "work"
      ? WORK_STARTERS
      : CODE_STARTERS;
  const titleKey = chatPinned ? "emptyHintChat" : track === "work" ? "emptyHintWork" : "emptyHint";
  const subKey = chatPinned
    ? "emptyHintSubChat"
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
          {starters.map(({ key, icon: Icon }) => (
            <button key={key} type="button" className="qa-starter" onClick={() => onExample(t(`examples.${key}`))}>
              <Icon size={17} strokeWidth={1.7} className="qa-starter-icon" />
              <span className="qa-starter-copy">
                <span className="qa-starter-title">{t(`starters.${key}.title`)}</span>
                <span className="qa-starter-desc">{t(`starters.${key}.desc`)}</span>
              </span>
              <ArrowUpRight size={14} className="qa-starter-arrow" />
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}
