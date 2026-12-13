import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import { ArrowDown, ArrowUp, Check, FileSearch, Loader2, Plus, RefreshCw, Search, Trash2 } from "lucide-react";
import ModalTitleRow from "../ModalTitleRow";
import AppIcon from "./AppIcon";
import { buildDirectory, type AppPhase, type DirectoryRow } from "./workspaceState";
import { appFromInstalled, appFromRunningApp, matchExe, type DesktopAppDef } from "../../lib/desktopApps";
import type { DesktopRunningApp, InstalledAppInfo } from "../../core/types";

export interface AppLibraryPanelProps {
  title?: string;
  occupiedId?: string;
  docked: boolean;
  apps: DesktopAppDef[];
  installed: InstalledAppInfo[];
  installedAll: InstalledAppInfo[];
  running: DesktopRunningApp[];
  processOverrides: Record<string, string>;
  phaseFor: (app: DesktopAppDef) => AppPhase;
  fullScanLoading: boolean;
  scanFailed: boolean;
  onNeedFullScan: () => void;
  onRefresh: () => void;
  onAdd: (app: DesktopAppDef) => void;
  onView: (app: DesktopAppDef, attach?: boolean) => void;
  onRemove: (app: DesktopAppDef) => void;
  onReorder: (from: string, to: string) => void;
  onPickFile: () => void;
  onClose: () => void;
}

export default function AppLibraryPanel(props: AppLibraryPanelProps) {
  const { t } = useTranslation("desktopApps");
  const [view, setView] = useState<"mine" | "add">("mine");
  const [query, setQuery] = useState("");
  const [showAll, setShowAll] = useState(false);
  const [selected, setSelected] = useState(-1);
  const search = useRef<HTMLInputElement>(null);
  const panel = useRef<HTMLElement>(null);
  const needle = query.trim().toLowerCase();
  useEffect(() => { search.current?.focus(); }, []);
  useEffect(() => { if (view === "add" && (showAll || needle)) props.onNeedFullScan(); }, [view, showAll, needle, props.onNeedFullScan]);
  const rows = useMemo(() => {
    const pool = showAll || needle ? [...props.installed, ...props.installedAll] : props.installed;
    return buildDirectory(props.apps, pool, props.running, props.processOverrides)
      .filter(row => view === "mine" ? !!row.app : !!row.installed || !!row.running)
      .filter(row => !needle || [row.app?.label, row.app?.labelKey ? t(row.app.labelKey) : "", row.processName,
        row.running?.title, row.installed?.display_name, row.installed?.publisher, row.installed?.exe_path]
        .some(value => value?.toLowerCase().includes(needle)));
  }, [props.apps, props.installed, props.installedAll, props.running, props.processOverrides, view, showAll, needle, t]);
  const shown = rows.slice(0, 120);
  useEffect(() => { setSelected(index => Math.min(index, shown.length - 1)); }, [shown.length]);
  useEffect(() => { setSelected(-1); }, [query, view, showAll]);
  useEffect(() => { if (selected >= 0) panel.current?.querySelector(`[data-directory-index="${selected}"]`)?.scrollIntoView({ block: "nearest" }); }, [selected]);
  const name = (row: DirectoryRow) => row.app ? (row.app.labelKey ? t(row.app.labelKey) : row.app.label ?? row.processName) : row.installed?.display_name ?? row.processName;
  const definition = (row: DirectoryRow) => row.app ?? (row.installed ? appFromInstalled(row.installed) : appFromRunningApp(row.running!));
  const occupied = (row: DirectoryRow) => !!row.app && row.app.id === props.occupiedId;
  const activate = (row: DirectoryRow) => {
    if (occupied(row)) return;
    if (row.app) props.onView(row.app); else props.onAdd(definition(row));
  };
  const keyboard = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229 || !shown.length) return;
    if (event.key === "Enter") {
      const result = shown[selected] ?? (needle && shown.length === 1 ? shown[0] : undefined);
      if (result) { event.preventDefault(); activate(result); }
    }
    else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault(); setSelected(index => event.key === "ArrowDown" ? Math.min(index + 1, shown.length - 1) : index < 0 ? shown.length - 1 : Math.max(0, index - 1));
    }
  };
  return <aside ref={panel} className={`dapps-library-panel${props.docked ? " is-docked" : " is-cover"}`} role={props.docked ? "region" : "dialog"}
    aria-modal={props.docked ? undefined : true} aria-label={props.title ?? t("library.title")}
    onKeyDown={event => {
      if (event.key === "Escape" && !event.nativeEvent.isComposing) { event.stopPropagation(); props.onClose(); }
      if (event.key === "Tab" && !props.docked) {
        const controls = [...(panel.current?.querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled), [tabindex="0"]') ?? [])];
        const first = controls[0], last = controls[controls.length - 1];
        if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last?.focus(); }
        else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first?.focus(); }
      }
    }}>
    <ModalTitleRow title={props.title ?? t("library.title")} onClose={props.onClose} />
    <div className="dapps-library-views" role="tablist" aria-label={t("library.title")}>
      {(["mine", "add"] as const).map(item => <button key={item} type="button" role="tab" aria-selected={view === item} tabIndex={view === item ? 0 : -1}
        onKeyDown={event => {
          if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
          event.preventDefault();
          const next = event.key === "Home" ? "mine" : event.key === "End" ? "add" : item === "mine" ? "add" : "mine";
          setView(next);
          const buttons = event.currentTarget.parentElement?.querySelectorAll<HTMLButtonElement>('button');
          buttons?.[next === "mine" ? 0 : 1]?.focus();
        }}
        className={view === item ? "is-active" : ""} onClick={() => { setView(item); search.current?.focus(); }}>{t(`library.${item}`)}{item === "mine" && <span>{props.apps.length}</span>}</button>)}
    </div>
    <div className="dapps-library-search"><Search size={15} /><input ref={search} type="search" value={query} placeholder={t("library.search")}
      aria-label={t("library.search")} onChange={event => setQuery(event.target.value)} onKeyDown={keyboard} /></div>
    <div className="dapps-library-caption"><span>{t(view === "mine" ? "library.mineHint" : "library.addHint")}</span>
      {view === "add" && <button type="button" className="dapps-icon-button" title={t("library.rescan")} aria-label={t("library.rescan")} disabled={props.fullScanLoading} onClick={props.onRefresh}>{props.fullScanLoading ? <Loader2 className="dapps-spin" size={14} /> : <RefreshCw size={14} />}</button>}</div>
    <div className="dapps-library-list">
      {props.scanFailed && view === "add" && <p className="dapps-library-message" role="status">{t("library.scanFailed")} <button type="button" className="dapps-text-button" onClick={props.onRefresh}>{t("library.rescan")}</button></p>}
      {!shown.length && <p className="dapps-library-message">{t(props.fullScanLoading ? "library.loading" : "library.empty")}</p>}
      {shown.map((row, index) => {
        const app = row.app;
        const phase = app ? props.phaseFor(app) : row.running ? "running" : "idle";
        const appName = name(row);
        const sourceIndex = app ? props.apps.findIndex(item => item.id === app.id) : -1;
        return <div key={row.key} className={`dapps-directory-row${selected === index ? " is-selected" : ""}`}>
          <button type="button" data-directory-index={index} className="dapps-directory-main" disabled={occupied(row)} onClick={() => activate(row)}
            onFocus={() => setSelected(index)} aria-label={`${appName} · ${t(occupied(row) ? "library.otherPane" : app ? "library.view" : "library.add")}`}>
            <AppIcon path={app ? matchExe(app, [...props.installed, ...props.installedAll]) : row.installed?.exe_path ?? row.running?.exePath} icon={row.installed?.icon} size={30} />
            <span className="dapps-directory-copy"><strong title={appName}>{appName}</strong><span title={row.running?.title ?? row.processName}>
              <i className={`dapps-dot is-${phase}`} />{occupied(row) ? t('library.otherPane') : app || row.running ? t(`status.${phase}`) : row.installed?.publisher || row.processName}
            </span></span>
            {!app && <Plus size={15} />}
          </button>
          <div className="dapps-directory-actions">
            {view === "mine" && app && <>
              <button type="button" className="dapps-icon-button" disabled={!!needle || sourceIndex <= 0} title={t("library.moveUp")} aria-label={`${appName} · ${t("library.moveUp")}`} onClick={() => props.onReorder(app.id, props.apps[sourceIndex - 1].id)}><ArrowUp size={13} /></button>
              <button type="button" className="dapps-icon-button" disabled={!!needle || sourceIndex >= props.apps.length - 1} title={t("library.moveDown")} aria-label={`${appName} · ${t("library.moveDown")}`} onClick={() => props.onReorder(app.id, props.apps[sourceIndex + 1].id)}><ArrowDown size={13} /></button>
              {app.custom && <button type="button" className="dapps-icon-button is-danger" aria-label={`${appName} · ${t("actions.remove")}`} title={t("actions.remove")} onClick={() => props.onRemove(app)}><Trash2 size={13} /></button>}
            </>}
            {view === "add" && app && <span className="dapps-directory-added"><Check size={12} />{t("library.added")}</span>}
            {row.running && !occupied(row) && (phase === "running" || phase === "error" || phase === "idle") && <button type="button" className="dapps-text-button" aria-label={`${appName} · ${t("actions.attach")}`} onClick={() => props.onView(definition(row), true)}>{t("actions.attach")}</button>}
          </div>
        </div>;
      })}
      {rows.length > shown.length && <p className="dapps-library-message">{t("library.more", { total: rows.length - shown.length })}</p>}
    </div>
    {view === "add" && <div className="dapps-library-bottom"><label><input type="checkbox" checked={showAll} onChange={event => setShowAll(event.target.checked)} />{t("library.showAll")}</label>
      <button type="button" className="btn btn-secondary btn-small" onClick={props.onPickFile}><FileSearch size={14} />{t("library.fileButton")}</button></div>}
    <p className="dapps-library-footer">{t("library.footer")}</p>
  </aside>;
}
