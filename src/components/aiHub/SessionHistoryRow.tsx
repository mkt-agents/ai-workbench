import { Check, MessageSquare, MoreHorizontal, Pencil, Trash2, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { AiHubSession } from "../../core/types";
import DropdownMenu from "../DropdownMenu";

export default function SessionHistoryRow({
  session, active, hasDraft, busy, selectMode, picked, query, contentMatch, renaming, renameDraft,
  setRenameDraft, onStartRename, onCommitRename, onCancelRename, onOpen, onRemove, onToggle,
}: {
  session: AiHubSession;
  active: boolean;
  hasDraft?: boolean;
  busy: boolean;
  selectMode: boolean;
  picked: boolean;
  query: string;
  contentMatch: boolean;
  renaming: boolean;
  renameDraft: string;
  setRenameDraft: (value: string) => void;
  onStartRename: () => void;
  onCommitRename: () => void;
  onCancelRename: () => void;
  onOpen: () => void;
  onRemove: () => void;
  onToggle: () => void;
}) {
  const { t, i18n } = useTranslation("aihub");
  const title = session.title || t("newChat");
  const index = query ? title.toLocaleLowerCase().indexOf(query.toLocaleLowerCase()) : -1;
  const date = new Date(session.updatedAt);
  const validDate = Number.isFinite(date.getTime());
  const dateLabel = validDate ? new Intl.DateTimeFormat(i18n.language, {
    month: "short", day: "numeric", hour: "2-digit", minute: "2-digit", hour12: false,
  }).format(date) : "";
  const protectedSession = busy && active;
  const disabled = selectMode ? protectedSession : busy;
  return (
    <div className={`qa-session-item${active ? " active" : ""}${picked ? " is-selected" : ""}`} role="listitem">
      {renaming && !selectMode ? (
        <div className="qa-session-rename">
          <Pencil size={14} aria-hidden="true" />
          <input
            className="qa-rename-input"
            value={renameDraft}
            autoFocus
            aria-label={t("renameSession")}
            onFocus={(e) => e.currentTarget.select()}
            onChange={(e) => setRenameDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              if (e.key === "Enter") {
                e.preventDefault();
                if (renameDraft.trim()) onCommitRename();
              }
              if (e.key === "Escape") {
                e.stopPropagation();
                onCancelRename();
              }
            }}
          />
          <button type="button" className="btn-icon" disabled={!renameDraft.trim()} onClick={onCommitRename} title={t("renameSave")} aria-label={t("renameSave")}>
            <Check size={14} />
          </button>
          <button type="button" className="btn-icon" onClick={onCancelRename} title={t("renameCancel")} aria-label={t("renameCancel")}>
            <X size={14} />
          </button>
        </div>
      ) : (
        <button
          type="button"
          className="qa-session-main"
          disabled={disabled}
          onClick={selectMode ? onToggle : onOpen}
          aria-current={!selectMode && active ? "true" : undefined}
          aria-pressed={selectMode ? picked : undefined}
          title={disabled ? t(protectedSession && selectMode ? "historyView.runningProtected" : "busyHint") : title}
        >
          {selectMode ? (
            <span className={`qa-session-check${picked ? " is-on" : ""}`} aria-hidden="true">
              {picked && <Check size={11} />}
            </span>
          ) : <MessageSquare size={15} className="qa-session-row-icon" aria-hidden="true" />}
          <span className="qa-session-copy">
            <span className="qa-session-title">
              {index < 0 ? title : <>{title.slice(0, index)}<mark>{title.slice(index, index + query.length)}</mark>{title.slice(index + query.length)}</>}
            </span>
            <span className="qa-session-meta">
              {active && <span className="qa-session-current">{t(busy ? "historyView.running" : "historyView.current")}</span>}
              {hasDraft && <span className="qa-session-draft">{t("historyView.draft")}</span>}
              <span>{session.total > 0 ? t("turnsCount", { n: Math.ceil(session.total / 2) }) : t("historyView.noReply")}</span>
              {dateLabel && <time dateTime={session.updatedAt} title={date.toLocaleString(i18n.language)}>{dateLabel}</time>}
              {contentMatch && index < 0 && <span className="qa-session-content-hit">{t("historyView.contentMatch")}</span>}
            </span>
          </span>
        </button>
      )}
      {!selectMode && !renaming && (
        <div className="qa-session-actions">
          <DropdownMenu
            label={t("historyView.sessionActions", { title })}
            triggerClassName="btn-icon qa-session-more"
            portal
            items={[
              { label: t("renameSession"), icon: <Pencil size={14} />, onClick: onStartRename },
              { divider: true },
              { label: t("deleteSession"), icon: <Trash2 size={14} />, danger: true, disabled: protectedSession, onClick: onRemove },
            ]}
          >
            <MoreHorizontal size={16} />
          </DropdownMenu>
        </div>
      )}
    </div>
  );
}
