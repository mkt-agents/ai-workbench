import { MessageSquarePlus, PanelLeftOpen, Settings } from "lucide-react";
import { useTranslation } from "react-i18next";

/** Collapsed navigation stays on the left of the content, below the title bar. */
export default function AiHubSidebarRail({ busy, onExpand, onNewChat, onOpenSettings }: {
  busy: boolean;
  onExpand: () => void;
  onNewChat: () => void;
  onOpenSettings: () => void;
}) {
  const { t } = useTranslation("aihub");
  return (
    <nav className="qa-sidebar-rail" aria-label={t("historyView.sidebarTitle")}>
      <button
        type="button"
        className="qa-rail-action qa-rail-expand qa-history-btn"
        onClick={onExpand}
        title={t("historyView.expand")}
        aria-label={t("historyView.expand")}
        aria-expanded="false"
        aria-controls="qa-workspace-sidebar"
      >
        <PanelLeftOpen size={18} />
        <span>{t("historyView.expandShort")}</span>
      </button>
      <button type="button" className="qa-rail-action" onClick={onNewChat} disabled={busy} title={`${t("newChat")} (Ctrl+N)`} aria-label={t("newChat")}>
        <MessageSquarePlus size={18} />
        <span>{t("historyView.railNew")}</span>
      </button>
      <button type="button" className="qa-rail-action qa-rail-settings" onClick={onOpenSettings} title={t("openSettings")} aria-label={t("openSettings")}>
        <Settings size={18} />
        <span>{t("historyView.railSettings")}</span>
      </button>
    </nav>
  );
}
