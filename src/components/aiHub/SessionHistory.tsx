import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronRight, Download, Folder, FolderPlus, HardDrive, ListChecks, Loader2, MessageSquarePlus, MoreHorizontal, PanelLeftClose, Plus, Search, Settings, Trash2, X } from "lucide-react";
import { searchAiHubSessions } from "../../core/store/invocations";
import type { AiHubSession } from "../../core/types";
import DropdownMenu from "../DropdownMenu";
import SessionHistoryRow from "./SessionHistoryRow";
import { defaultVisibleSessions, historyGroupExpanded, workspaceHistoryGroups } from "./historyGrouping";
import type { PickerGroup } from "./repoSelection";
import { isPathUnder, pathKey } from "../../core/pathUtils";

type Props = {
  sessions: AiHubSession[];
  activeSessionId: string | null;
  draftSessionIds?: ReadonlySet<string>;
  busy: boolean;
  renamingId: string | null;
  renameDraft: string;
  setRenameDraft: (value: string) => void;
  onStartRename: (session: AiHubSession) => void;
  onCommitRename: (id: string, title: string) => void;
  onCancelRename: () => void;
  onOpen: (session: AiHubSession) => void;
  onRemove: (session: AiHubSession) => void;
  onRemoveMany: (sessions: AiHubSession[]) => void;
  onExportAll: () => void;
  maxSessions: number;
  onClose: () => void;
  onNewChat: () => void;
  onOpenSettings: () => void;
  workspaces: PickerGroup[];
  currentRoot: string;
  onSelectWorkspace: (group: PickerGroup | string) => void;
  onAddWorkspace: () => void;
  scanning: boolean;
};

/** Search and switch conversations; management actions stay out of the reading path. */
export default function SessionHistory(props: Props) {
  const { t } = useTranslation("aihub");
  const {
    sessions, activeSessionId, draftSessionIds, busy, renamingId, renameDraft, setRenameDraft,
    onStartRename, onCommitRename, onCancelRename, onOpen, onRemove, onRemoveMany,
    onExportAll, maxSessions, onClose, onNewChat, onOpenSettings, workspaces, currentRoot, onSelectWorkspace, onAddWorkspace, scanning,
  } = props;
  const [query, setQuery] = useState("");
  const [selectMode, setSelectMode] = useState(false);
  const [selected, setSelected] = useState<string[]>([]);
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const [searchExpanded, setSearchExpanded] = useState<Record<string, boolean>>({});
  const [showAll, setShowAll] = useState<Set<string>>(new Set());
  const searchRef = useRef<HTMLInputElement | null>(null);
  const rootRef = useRef<HTMLDivElement | null>(null);
  useEffect(() => {
    searchRef.current?.focus();
    return () => { document.querySelector<HTMLButtonElement>(".qa-history-btn")?.focus({ preventScroll: true }); };
  }, []);
  const q = query.trim().toLocaleLowerCase();
  const updateQuery = (value: string) => {
    if (value.trim().toLocaleLowerCase() !== q) setSearchExpanded({});
    setQuery(value);
  };
  const [search, setSearch] = useState<{ query: string; sessions: AiHubSession[]; ids: string[]; failed: boolean }>();
  // Pending is derived: never announce "no results" while a new full-text search is in flight.
  const searching = Boolean(q) && (search?.query !== q || search.sessions !== sessions);
  useEffect(() => {
    if (!q) return;
    let active = true;
    const finish = (ids: string[], failed: boolean) => {
      if (!active) return;
      setSearch({ query: q, sessions, ids, failed });
    };
    const timer = window.setTimeout(() => {
      void searchAiHubSessions(q).then((ids) => finish(ids, false), () => finish([], true));
    }, 180);
    return () => { active = false; window.clearTimeout(timer); };
  }, [q, sessions]);
  const contentMatches = useMemo(() => new Set(search?.query === q && search.sessions === sessions ? search.ids : []), [q, search, sessions]);
  const groups = useMemo(() => {
    const allGroups = workspaceHistoryGroups(sessions, workspaces);
    if (currentRoot && !allGroups.some((group) => group.kind === "general")) {
      allGroups.push({ key: "general", kind: "general", name: "", path: null, sessions: [] });
    }
    if (!q) return allGroups;
    return allGroups.flatMap((group) => {
      const label = group.kind === "workspace" ? group.name : t(`historyView.${group.kind}`);
      if ([label, group.path ?? ""].some((value) => value.toLocaleLowerCase().includes(q))) return [group];
      const matches = group.sessions.filter((session) => contentMatches.has(session.id) || session.title.toLocaleLowerCase().includes(q));
      return matches.length ? [{ ...group, sessions: matches }] : [];
    });
  }, [sessions, workspaces, currentRoot, q, contentMatches, t]);
  const visibleCount = groups.reduce((sum, group) => sum + group.sessions.length, 0);
  const exitSelect = () => { setSelectMode(false); setSelected([]); };
  const startSelect = () => { onCancelRename(); setSelectMode(true); setSelected([]); };
  const toggleOne = (id: string) => setSelected((previous) => previous.includes(id)
    ? previous.filter((value) => value !== id) : [...previous, id]);
  const currentGroup = currentRoot
    ? groups.filter((group) => group.path && (pathKey(currentRoot) === pathKey(group.path) || isPathUnder(currentRoot, group.path)))
      .sort((a, b) => pathKey(b.path ?? "").length - pathKey(a.path ?? "").length)[0]?.key
    : groups.find((group) => group.kind === "general")?.key;
  const groupLabel = (group: typeof groups[number]) => group.kind === "workspace" ? group.name : t(`historyView.${group.kind}`);
  const searchingGroups = Boolean(q);
  const groupExpanded = (group: typeof groups[number]) => historyGroupExpanded(group, currentGroup, q ? searchExpanded : expanded, searchingGroups);
  const toggleGroup = (group: typeof groups[number]) => {
    const setGroupExpanded = q ? setSearchExpanded : setExpanded;
    setGroupExpanded((previous) => ({ ...previous, [group.key]: !historyGroupExpanded(group, currentGroup, previous, searchingGroups) }));
  };
  const shownGroups = [...groups].sort((a, b) => Number(b.key === currentGroup) - Number(a.key === currentGroup));
  // Collapsed workspaces and filtered-out rows never enter a bulk deletion.
  const selectable = groups.filter(groupExpanded).flatMap((group) => group.sessions)
    .filter((session) => !(busy && session.id === activeSessionId));
  const chosen = selectable.filter((session) => selected.includes(session.id));
  const allChosen = selectable.length > 0 && chosen.length === selectable.length;

  return (
    <div
      ref={rootRef}
      id="qa-workspace-sidebar"
      className="ai-hub-sessions"
      onKeyDown={(event) => {
        if (event.nativeEvent.isComposing || event.keyCode === 229) return;
        if (event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          const openMenu = rootRef.current?.querySelector<HTMLButtonElement>('[aria-haspopup="menu"][aria-expanded="true"]');
          if (openMenu) { openMenu.click(); openMenu.focus(); }
          else if (selectMode) exitSelect();
          else if (query) { updateQuery(""); searchRef.current?.focus(); }
          else onClose();
        }
        // Enter/Space activates a row. Arrow keys navigate workspaces and their conversations.
        const target = event.target as HTMLElement;
        if (event.key === "Tab" && window.innerWidth < 900 && rootRef.current?.contains(target)) {
          const controls = Array.from(rootRef.current.querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled)'))
            .filter((element) => element.getClientRects().length > 0);
          const first = controls[0];
          const last = controls[controls.length - 1];
          if (event.shiftKey && target === first) { event.preventDefault(); last?.focus(); }
          else if (!event.shiftKey && target === last) { event.preventDefault(); first?.focus(); }
        }
        const fromSearch = target === searchRef.current;
        const workspaceButton = target.matches(".qa-workspace-toggle");
        const sessionButton = target.matches(".qa-session-main");
        if (workspaceButton && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
          event.preventDefault();
          const isOpen = target.getAttribute("aria-expanded") === "true";
          if ((event.key === "ArrowRight") !== isOpen) target.click();
          else if (event.key === "ArrowRight") target.closest(".qa-session-group")?.querySelector<HTMLButtonElement>(".qa-session-main:not(:disabled)")?.focus();
          return;
        }
        if (sessionButton && event.key === "ArrowLeft") {
          event.preventDefault();
          target.closest(".qa-session-group")?.querySelector<HTMLButtonElement>(".qa-workspace-toggle")?.focus();
          return;
        }
        if ((event.key !== "ArrowDown" && event.key !== "ArrowUp") || (!fromSearch && !sessionButton && !workspaceButton)) return;
        const buttons = Array.from(rootRef.current?.querySelectorAll<HTMLButtonElement>(".qa-workspace-toggle, .qa-session-main:not(:disabled)") ?? []);
        if (!buttons.length) return;
        event.preventDefault();
        const at = buttons.indexOf(target as HTMLButtonElement);
        if (!fromSearch && at === 0 && event.key === "ArrowUp") { searchRef.current?.focus(); return; }
        const next = fromSearch ? (event.key === "ArrowDown" ? 0 : buttons.length - 1)
          : (at + (event.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length;
        buttons[next]?.focus();
      }}
    >
      <div className="qa-sessions-head">
        <div className="qa-history-heading">
          <h2>{t("historyView.sidebarTitle")}</h2>
        </div>
        <div className="qa-sessions-head-actions">
          <button type="button" className="btn-icon qa-sidebar-settings" onClick={onOpenSettings} title={t("openSettings")} aria-label={t("openSettings")}><Settings size={15} /></button>
          <button type="button" className="btn-icon qa-history-btn" onClick={onClose} title={t("historyView.collapse")} aria-label={t("historyView.collapse")} aria-expanded="true"><PanelLeftClose size={17} /></button>
        </div>
      </div>
      <div className="qa-history-tools">
        <button type="button" className="qa-sidebar-new" onClick={onNewChat} disabled={busy} title={`${t("newChat")} (Ctrl+N)`} aria-label={t("newChat")}><MessageSquarePlus size={16} /><span>{t("newChat")}</span><kbd aria-hidden="true">Ctrl N</kbd></button>
        <label className="qa-sessions-filter">
          {searching ? <Loader2 size={14} className="spin" /> : <Search size={14} />}
          <input
            ref={searchRef}
            className="qa-filter-input"
            value={query}
            onChange={(event) => updateQuery(event.target.value)}
            placeholder={t("historySearch")}
            aria-label={t("historySearch")}
            autoFocus
          />
          {query && <button type="button" className="qa-filter-clear" onClick={() => { updateQuery(""); searchRef.current?.focus(); }} title={t("historyClear")} aria-label={t("historyClear")}><X size={12} /></button>}
        </label>
        <div className="qa-history-list-meta">
          <span className="qa-history-section-label" role="status" aria-live="polite">{searching ? t("historyView.searching") : q ? t("historyView.results", { n: visibleCount }) : <>{t("ctx.reposHead")}<span className="qa-history-workspace-count">{groups.filter((group) => group.kind === "workspace").length}</span></>}</span>
          <div className="qa-history-section-actions">
            <button type="button" className="btn-icon qa-sidebar-add" onClick={onAddWorkspace} disabled={busy || scanning} title={t("historyView.addWorkspace")} aria-label={t("historyView.addWorkspace")}>
              {scanning ? <Loader2 size={15} className="spin" /> : <FolderPlus size={15} />}
            </button>
            {selectMode ? (
              <button type="button" className="qa-mini-btn" onClick={exitSelect}>{t("historyView.done")}</button>
            ) : (
              <DropdownMenu
                label={t("historyView.manage")}
                triggerClassName="btn-icon"
                portal
                items={[
                  { label: t("historyView.select"), icon: <ListChecks size={14} />, disabled: !sessions.length, onClick: startSelect },
                  { divider: true },
                  { label: t("exportAll"), icon: <Download size={14} />, disabled: !sessions.length, onClick: onExportAll },
                ]}
              ><MoreHorizontal size={16} /></DropdownMenu>
            )}
          </div>
        </div>
      </div>
      {search?.query === q && search.failed && !searching && <p className="qa-history-search-note" role="status">{t("historyView.searchFailed")}</p>}
      <div className="qa-session-list" role="list" aria-label={t("history")} aria-busy={searching}>
        {shownGroups.map((group) => {
          const open = groupExpanded(group);
          const defaultRows = defaultVisibleSessions(group.sessions, activeSessionId);
          const hiddenCount = group.sessions.length - defaultRows.length;
          const expandedRows = Boolean(q) || selectMode || showAll.has(group.key);
          const rows = expandedRows ? group.sessions : defaultRows;
          const canStart = group.kind !== "unassigned";
          const startHere = () => onSelectWorkspace(group.workspace ?? group.path ?? "");
          return (
          <div key={group.key} className="qa-session-group" role="presentation">
            <div className={`qa-workspace-heading${currentGroup === group.key ? " is-current" : ""}`}>
              <button type="button" className="qa-workspace-toggle" aria-label={t("historyView.toggleWorkspace", { name: groupLabel(group) })} aria-expanded={open} aria-current={currentGroup === group.key ? "location" : undefined} onClick={() => toggleGroup(group)} title={group.path ?? groupLabel(group)}>
                <ChevronRight size={13} className="qa-workspace-chevron" /><Folder size={14} /><span className="qa-workspace-label">{groupLabel(group)}</span>{group.sessions.length > 0 && <span className="qa-workspace-count">{group.sessions.length}</span>}
              </button>
              {canStart && <button type="button" className="btn-icon qa-workspace-new" disabled={busy} onClick={startHere} aria-label={t("historyView.newInWorkspace", { name: groupLabel(group) })} title={t("historyView.newInWorkspace", { name: groupLabel(group) })}><Plus size={14} /></button>}
            </div>
            {open && rows.map((session) => (
              <SessionHistoryRow
                key={session.id}
                session={session}
                active={session.id === activeSessionId}
                hasDraft={draftSessionIds?.has(session.id)}
                busy={busy}
                selectMode={selectMode}
                picked={chosen.some((item) => item.id === session.id)}
                query={q}
                contentMatch={contentMatches.has(session.id)}
                renaming={renamingId === session.id}
                renameDraft={renameDraft}
                setRenameDraft={setRenameDraft}
                onStartRename={() => onStartRename(session)}
                onCommitRename={() => onCommitRename(session.id, renameDraft)}
                onCancelRename={onCancelRename}
                onOpen={() => onOpen(session)}
                onRemove={() => onRemove(session)}
                onToggle={() => toggleOne(session.id)}
              />
            ))}
            {open && !q && !selectMode && hiddenCount > 0 && (
              <button type="button" className="qa-workspace-show-more" onClick={() => setShowAll((previous) => { const next = new Set(previous); if (next.has(group.key)) next.delete(group.key); else next.add(group.key); return next; })}>
                {t(expandedRows ? "historyView.showLess" : "historyView.showMore", { n: hiddenCount })}
              </button>
            )}
            {open && group.sessions.length === 0 && (
              <div className="qa-workspace-empty">
                <span>{t("historyView.noWorkspaceChats")}</span>
                {canStart && <button type="button" className="qa-mini-btn" disabled={busy} onClick={startHere}><Plus size={12} />{t("historyView.startChat")}</button>}
              </div>
            )}
          </div>
          );
        })}
        {!searching && shownGroups.length === 0 && (
          <div className="qa-history-empty">
            {q ? <Search size={26} strokeWidth={1.4} /> : <Folder size={26} strokeWidth={1.4} />}
            <strong>{t(q ? "historyNoMatch" : "historyEmpty")}</strong>
            <p>{t(q ? "historyView.noMatchHint" : "historyView.emptyHint")}</p>
            {q && <button type="button" className="qa-mini-btn" onClick={() => { updateQuery(""); searchRef.current?.focus(); }}>{t("historyView.clearSearch")}</button>}
          </div>
        )}
      </div>
      {selectMode ? (
        <div className="qa-history-batch">
          <div className="qa-history-batch-summary">
            <span>{t("historySelected", { n: chosen.length })}</span>
            <button type="button" className="qa-mini-btn" onClick={() => setSelected(allChosen ? [] : selectable.map((session) => session.id))} disabled={!selectable.length}>{t(allChosen ? "historySelectNone" : "historyView.selectVisible")}</button>
          </div>
          <button type="button" className="btn btn-danger btn-small" disabled={!chosen.length} onClick={() => onRemoveMany(chosen)}><Trash2 size={13} />{t("deleteManyConfirm", { n: chosen.length })}</button>
        </div>
      ) : (
        <div className="qa-history-footer">
          <HardDrive size={12} aria-hidden="true" />
          <span title={sessions.length >= maxSessions ? t("historyAtCap", { n: maxSessions }) : undefined}>{t("historyView.localCount", { n: sessions.length, max: maxSessions })}</span>
        </div>
      )}
    </div>
  );
}
