import { useLayoutEffect, useRef, useState } from "react";
import { ChevronLeft, ChevronRight, Loader2, AlertCircle } from "lucide-react";
import { useTranslation } from "react-i18next";
import AppIcon from "./AppIcon";
import { isWaiting, type AppPhase } from "./workspaceState";
import { matchExe, type DesktopAppDef } from "../../lib/desktopApps";
import type { InstalledAppInfo } from "../../core/types";

export default function AppTabs({ apps, installed, activeId, label, phaseFor, disabled, onSelect, onReorder }: {
  apps: DesktopAppDef[]; installed: InstalledAppInfo[]; activeId: string;
  label: (app: DesktopAppDef) => string; phaseFor: (app: DesktopAppDef) => AppPhase;
  disabled: boolean; onSelect: (id: string) => void; onReorder: (from: string, to: string) => void;
}) {
  const { t } = useTranslation("desktopApps");
  const ref = useRef<HTMLDivElement>(null);
  const strip = useRef<HTMLDivElement>(null);
  const dragged = useRef("");
  const [dragId, setDragId] = useState("");
  const [edges, setEdges] = useState({ left: false, right: false });
  const [overflow, setOverflow] = useState(false);
  const measure = () => {
    const el = ref.current;
    if (!el) return;
    const left = el.scrollLeft > 1, right = el.scrollWidth - el.clientWidth - el.scrollLeft > 1;
    setEdges(prev => prev.left === left && prev.right === right ? prev : { left, right });
  };
  useLayoutEffect(() => {
    const el = ref.current;
    const outer = strip.current;
    if (!el || !outer) return;
    const tabs = [...el.querySelectorAll<HTMLButtonElement>('[role="tab"]')];
    const sync = () => {
      if (!tabs.length) return;
      const width = tabs[tabs.length - 1].getBoundingClientRect().right - tabs[0].getBoundingClientRect().left;
      setOverflow(width > outer.clientWidth + 1);
      // Only scroll this strip, never the page. Honour a keyboard user moving
      // between tabs before pressing Enter to activate one.
      const target = tabs.find(tab => tab === document.activeElement) ?? tabs.find(tab => tab.getAttribute('aria-selected') === 'true');
      if (target) {
        const box = el.getBoundingClientRect(), tab = target.getBoundingClientRect();
        if (tab.left < box.left) el.scrollLeft += tab.left - box.left;
        else if (tab.right > box.right) el.scrollLeft += tab.right - box.right;
      }
      measure();
    };
    const observer = new ResizeObserver(sync);
    observer.observe(outer);
    observer.observe(el);
    tabs.forEach(tab => observer.observe(tab));
    sync();
    return () => observer.disconnect();
  }, [activeId, apps]);
  const scroll = (direction: number) => ref.current?.scrollBy({ left: direction * ref.current.clientWidth * 0.8, behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
  return <div className="dapps-tab-strip" ref={strip}>
    {overflow && <button type="button" className="dapps-scroll-button" disabled={!edges.left} aria-label={t("tabs.previous")} onClick={() => scroll(-1)}><ChevronLeft size={14} /></button>}
    <div ref={ref} className="dapps-tabs" role="tablist" aria-label={t("title")} onScroll={measure}
      onWheel={event => {
        if (Math.abs(event.deltaY) > Math.abs(event.deltaX) && ref.current && ref.current.scrollWidth > ref.current.clientWidth) ref.current.scrollLeft += event.deltaY;
      }}
      onKeyDown={event => {
        if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
        if (event.nativeEvent.isComposing || event.keyCode === 229) return;
        const buttons = [...(ref.current?.querySelectorAll<HTMLButtonElement>('[role="tab"]') ?? [])];
        const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
        if (index < 0 || !buttons.length) return;
        event.preventDefault();
        const next = event.key === "Home" ? 0 : event.key === "End" ? buttons.length - 1 : (index + (event.key === "ArrowRight" ? 1 : -1) + buttons.length) % buttons.length;
        buttons[next].focus();
      }}>
      {apps.map(app => {
        const phase = phaseFor(app);
        const name = label(app);
        return <button key={app.id} data-app-id={app.id} type="button" role="tab" aria-selected={activeId === app.id}
          aria-controls="dapps-workspace" tabIndex={activeId === app.id ? 0 : -1}
          aria-label={`${name} · ${t(`status.${phase}`)}`} title={`${name} · ${t(`status.${phase}`)} · ${t("tabs.reorder")}`}
          className={`dapps-tab${activeId === app.id ? " is-active" : ""}${dragId === app.id ? " is-dragging" : ""}`}
          draggable={!disabled} disabled={disabled} onClick={() => onSelect(app.id)}
          onDragStart={event => { dragged.current = app.id; setDragId(app.id); event.dataTransfer.effectAllowed = "move"; event.dataTransfer.setData("text/plain", app.id); }}
          onDragOver={event => { if (dragged.current && dragged.current !== app.id) { event.preventDefault(); event.dataTransfer.dropEffect = "move"; } }}
          onDrop={event => { if (!dragged.current) return; event.preventDefault(); onReorder(dragged.current, app.id); dragged.current = ""; setDragId(""); }}
          onDragEnd={() => { dragged.current = ""; setDragId(""); }}>
          <AppIcon path={matchExe(app, installed)} />
          <span className="dapps-tab-label">{name}</span>
          {isWaiting(phase) ? <Loader2 size={12} className="dapps-spin" />
            : phase === "error" || phase === "missing" ? <AlertCircle size={12} className="dapps-tab-alert" />
              : <span className={`dapps-tab-dot${phase === "attached" ? " is-attached" : phase === "running" ? " is-running" : ""}`} />}
        </button>;
      })}
    </div>
    {overflow && <button type="button" className="dapps-scroll-button" disabled={!edges.right} aria-label={t("tabs.next")} onClick={() => scroll(1)}><ChevronRight size={14} /></button>}
  </div>;
}
