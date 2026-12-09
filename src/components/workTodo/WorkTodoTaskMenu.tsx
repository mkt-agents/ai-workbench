import { useEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { CalendarDays, Check, Copy, MoreHorizontal, Pin, Sparkles, Trash2 } from "lucide-react";
import type { WorkTask } from "../../core/types";
import type { WorkTodoTaskActions } from "./WorkTodoTaskRow";
import { shiftDateKey } from "./utils";

/** Portalled so menus remain usable in the daily and kanban scroll containers. */
export default function WorkTodoTaskMenu({ task, actions, todayKey, copied, kind }: {
  task: WorkTask; actions: WorkTodoTaskActions; todayKey: string; copied: boolean; kind: "schedule" | "more";
}) {
  const { t } = useTranslation("workTodo");
  const [position, setPosition] = useState<{ top: number; left: number } | null>(null);
  const [date, setDate] = useState(task.workDate || todayKey);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  const close = () => { setPosition(null); triggerRef.current?.focus(); };
  const anchor = () => {
    const rect = triggerRef.current!.getBoundingClientRect();
    return { left: Math.max(8, Math.min(window.innerWidth - 240, rect.right - 232)),
      top: rect.bottom + 300 < window.innerHeight ? rect.bottom + 5 : Math.max(8, rect.top - 295) };
  };
  useEffect(() => {
    if (!position) return;
    const outside = (event: MouseEvent) => {
      if (!panelRef.current?.contains(event.target as Node) && !triggerRef.current?.contains(event.target as Node)) setPosition(null);
    };
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape") { event.stopPropagation(); close(); }
      if ((event.key === "ArrowDown" || event.key === "ArrowUp") && (event.target as HTMLElement).tagName !== "INPUT") {
        const items = Array.from(panelRef.current?.querySelectorAll<HTMLElement>('button:not(:disabled), input') || []);
        const index = items.indexOf(document.activeElement as HTMLElement);
        event.preventDefault(); items[(index + (event.key === "ArrowDown" ? 1 : items.length - 1)) % items.length]?.focus();
      }
    };
    const dismiss = (event: Event) => { if (!panelRef.current?.contains(event.target as Node)) setPosition(null); };
    const scroll = (event: Event) => {
      if (!panelRef.current || panelRef.current.contains(event.target as Node)) return;
      const next = anchor();
      panelRef.current.style.top = `${next.top}px`;
      panelRef.current.style.left = `${next.left}px`;
    };
    const focus = (event: FocusEvent) => {
      if (!panelRef.current?.contains(event.target as Node) && !triggerRef.current?.contains(event.target as Node)) setPosition(null);
    };
    document.addEventListener("mousedown", outside); document.addEventListener("keydown", key); document.addEventListener("focusin", focus);
    window.addEventListener("resize", dismiss); window.addEventListener("scroll", scroll, true);
    panelRef.current?.querySelector<HTMLElement>("button, input")?.focus({ preventScroll: true });
    return () => {
      document.removeEventListener("mousedown", outside); document.removeEventListener("keydown", key); document.removeEventListener("focusin", focus);
      window.removeEventListener("resize", dismiss); window.removeEventListener("scroll", scroll, true);
    };
  }, [position]);
  const schedule = (next: string | null) => { close(); actions.onReschedule(task, next); };
  const label = kind === "more" ? t("moreActions", { title: task.title }) : t("rescheduleTask", { title: task.title });
  const item = (text: string, action: () => void, icon?: ReactNode, danger = false) =>
    <button type="button" role="menuitem" className={`dd-item${danger ? " is-danger" : ""}`}
      onClick={() => { close(); action(); }}>{icon}{text}</button>;
  return <>
    <button type="button" ref={triggerRef} className="wt-row-tool" aria-label={label} title={label}
      aria-expanded={!!position} aria-haspopup="menu" onClick={() => {
        if (position) { close(); return; }
        setDate(task.workDate || todayKey);
        setPosition(anchor());
      }}>{kind === "more" ? <MoreHorizontal size={17} /> : <><CalendarDays size={13} /><span>{t("reschedule")}</span></>}</button>
    {position && createPortal(<div ref={panelRef} className="wt-task-menu" role="menu" aria-label={label}
      style={{ top: position.top, left: position.left }}>
      {kind === "schedule" ? <>
        <span className="wt-menu-label">{t("reschedule")}</span>
        {item(t("scheduleToday"), () => schedule(todayKey), <CalendarDays size={14} />)}
        {item(t("scheduleTomorrow"), () => schedule(shiftDateKey(todayKey, 1)), <CalendarDays size={14} />)}
        {item(t("moveToBacklog"), () => schedule(null))}
        <form className="wt-menu-date" onSubmit={e => { e.preventDefault(); if (date) schedule(date); }}>
          <label>{t("customDate")}<input type="date" className="input-field" value={date} required
            onChange={e => setDate(e.target.value)} /></label>
          <button type="submit" className="btn btn-primary btn-small" disabled={!date}>{t("applyDate")}</button>
        </form>
      </> : <>
        {item(task.pinned ? t("unpin") : t("pin"), () => actions.onTogglePin(task), <Pin size={14} />)}
        {item(t("insertAiHub"), () => actions.onInsertAiHub(task), <Sparkles size={14} />)}
        {item(copied ? t("copied") : t("copy"), () => actions.onCopy(task), copied ? <Check size={14} /> : <Copy size={14} />)}
        <div className="dd-divider" />
        {item(t("delete"), () => actions.onDelete(task), <Trash2 size={14} />, true)}
      </>}
    </div>, document.body)}
  </>;
}
