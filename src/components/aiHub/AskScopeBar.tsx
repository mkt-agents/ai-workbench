import type { ReactNode } from "react";
import { ChevronDown, Code2, FileText, Folder } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { HarnessTrack } from "./harness";

/** Persistent task scope, separate from the message being composed. */
export default function AskScopeBar({
  repoControl, modeChip, track = "code", onTrack, label, onOpenSidebar, sidebarOpen,
}: {
  repoControl: ReactNode;
  modeChip?: ReactNode;
  track?: HarnessTrack;
  onTrack?: (track: HarnessTrack) => void;
  label: string;
  onOpenSidebar: () => void;
  sidebarOpen: boolean;
}) {
  const { t } = useTranslation("aihub");
  return (
    <div className="qa-scope-bar">
      <div className="qa-scope-project">
        <button
          type="button"
          className={`qa-current-workspace${sidebarOpen ? "" : " is-collapsed"}`}
          onClick={onOpenSidebar}
          title={t(sidebarOpen ? "historyView.sidebarTitle" : "historyView.expand")}
          aria-label={`${t(sidebarOpen ? "historyView.sidebarTitle" : "historyView.expand")} · ${label}`}
          aria-expanded={sidebarOpen}
          aria-controls="qa-workspace-sidebar"
        >
          <Folder size={14} /><span className="qa-current-workspace-name">{label}</span>
          <ChevronDown size={13} className="qa-current-workspace-caret" />
        </button>
        {repoControl}
        {modeChip}
      </div>
      {onTrack && (
        <div className="qa-track-switch" role="group" aria-label={t("track.label")}>
          {(["code", "work"] as const).map((value) => {
            const Icon = value === "code" ? Code2 : FileText;
            return (
              <button
                key={value}
                type="button"
                className={`qa-track-btn${track === value ? " is-active" : ""}`}
                aria-pressed={track === value}
                onClick={() => onTrack(value)}
                title={t(`track.${value}Desc`)}
              >
                <Icon size={13} /> {t(`track.${value}`)}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
