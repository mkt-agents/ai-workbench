import { useEffect, useRef, useState } from "react";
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
  const dragged = useRef("");
  const [dragId, setDragId] = useState("");
  const [edges, setEdges] = useState({ left: false, right: false });
  const measure = () => {
    const el = ref.current;
    if (el) setEdges({ left: el.scrollLeft > 2, right: el.scrollWidth - el.clientWidth - el.scrollLeft > 2 });
  };
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    measure();
    return () => observer.disconnect();
  }, [apps]);
  useEffect(() => {
    ref.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest", inline: "nearest" });
    measure();
  }, [activeId, apps]);
  return <div className="dapps-tab-strip">
    {edges.left && <button type="button" className="dapps-scroll-button" aria-label={t("tabs.previous")} onClick={() => ref.current?.scrollBy({ left: -220, behavior: "smooth" })}><ChevronLeft size={14} /></button>}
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
    {edges.right && <button type="button" className="dapps-scroll-button" aria-label={t("tabs.next")} onClick={() => ref.current?.scrollBy({ left: 220, behavior: "smooth" })}><ChevronRight size={14} /></button>}
  </div>;
}
