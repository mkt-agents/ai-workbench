import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ArrowLeft, BookOpen, Cable, CheckCircle2, ChevronDown, Layers3, Plug, Plus, RefreshCw, Search, ShieldCheck, Upload, X } from "lucide-react";
import type { McpServer } from "../core/types";
import type { ImConnector, ImSkill } from "../lib/im/types";
import { filterCapabilityResources, resourceFingerprint } from "../lib/capabilities/catalog";
import { navigateCapabilityRoute, readCapabilityLocation, registerCapabilityLeaveGuard, type CapabilityLocation } from "../lib/capabilities/navigation";
import { useCapabilityStore } from "../lib/capabilities/store";
import type { CapabilityKind, CapabilityResourceSummary, CapabilityStatus } from "../lib/capabilities/types";
import { useConfirm } from "./ConfirmModal";
import Select from "./Select";
import ImMcpAccess from "./imBot/ImMcpAccess";
import CapabilityDetail from "./capabilities/CapabilityDetail";
import CapabilityList from "./capabilities/CapabilityList";

const UI_KEY = "capability-center-ui";
const KINDS = ["all", "skill", "connector", "mcp"] as const;
const STATUSES: CapabilityStatus[] = ["available", "configured", "verified", "unverified", "disabled", "incomplete", "missing", "failed"];
const ACTIONS = ["skill", "import-skill", "connector", "mcp"] as const;
type UiState = { query: string; kind: typeof KINDS[number]; source: string; status: string; workspacePath: string; selectedKey: string };
const EMPTY_UI: UiState = { query: "", kind: "all", source: "all", status: "all", workspacePath: "all", selectedKey: "" };
function initialUi(): UiState {
  let stored: Partial<UiState> = {};
  try { const parsed: unknown = JSON.parse(localStorage.getItem(UI_KEY) || "{}"); if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) stored = parsed; } catch { /* UI preferences are optional. */ }
  const next = Object.fromEntries(Object.entries(EMPTY_UI).map(([key, value]) => [key, typeof stored[key as keyof UiState] === "string" ? stored[key as keyof UiState] : value])) as UiState;
  if (!KINDS.includes(next.kind)) next.kind = "all";
  const location = readCapabilityLocation();
  if (location.kind && KINDS.includes(location.kind)) next.kind = location.kind;
  if (location.kind && location.id) next.selectedKey = `${location.kind}:${location.id}`;
  return next;
}
function draftFromLocation(location: CapabilityLocation): CapabilityKind | null {
  return location.action === "import-skill" ? "skill" : location.action && ACTIONS.includes(location.action) ? location.action : null;
}

export default function CapabilityCenter() {
  const { t } = useTranslation("capabilities");
  const confirm = useConfirm();
  const { snapshot, resources, loading, busy, error, application, load, save, remove, check } = useCapabilityStore();
  const [ui, setUi] = useState(initialUi);
  const [view, setView] = useState<"resources" | "grants">(() => readCapabilityLocation().view === "grants" ? "grants" : "resources");
  const [draftKind, setDraftKind] = useState<CapabilityKind | null>(() => draftFromLocation(readCapabilityLocation()));
  const [initialImport, setInitialImport] = useState<"skill" | null>(() => readCapabilityLocation().action === "import-skill" ? "skill" : null);
  const [returnTo, setReturnTo] = useState(() => readCapabilityLocation().returnTo || "");
  const [menuOpen, setMenuOpen] = useState(false);
  const [actionError, setActionError] = useState("");
  const [notice, setNotice] = useState("");
  const [detailOpen, setDetailOpen] = useState(() => !!readCapabilityLocation().id || !!readCapabilityLocation().action);
  const [draftSequence, setDraftSequence] = useState(0);
  const dirty = useRef(false);
  const menuRef = useRef<HTMLDivElement>(null);
  const acceptedHash = useRef(window.location.hash);
  const returnRef = useRef(returnTo);
  returnRef.current = returnTo;
  const scope = ui.workspacePath === "all" ? undefined : ui.workspacePath;
  useEffect(() => { void load(scope).catch(cause => setActionError(String(cause))); }, [load, scope]);
  useEffect(() => { try { localStorage.setItem(UI_KEY, JSON.stringify(ui)); } catch { /* Full or disabled browser storage must not block configuration. */ } }, [ui]);
  const allowLeave = useCallback(async () => !busy && (!dirty.current || await confirm({ title: t("unsaved.title"), message: t("unsaved.message"), confirmText: t("unsaved.discard"), icon: "warning" })), [busy, confirm, t]);
  useEffect(() => registerCapabilityLeaveGuard(async () => { const allowed = await allowLeave(); if (allowed) dirty.current = false; return allowed; }), [allowLeave]);
  const setLocation = useCallback((location: CapabilityLocation) => {
    const query = new URLSearchParams();
    Object.entries({ ...location, returnTo: returnRef.current }).forEach(([key, value]) => { if (value) query.set(key, value); });
    const hash = `#/capability-center${query.size ? `?${query}` : ""}`;
    window.history.replaceState(null, "", hash); acceptedHash.current = hash;
  }, []);
  useEffect(() => {
    const onHash = () => {
      if (!/^#\/?capability-center(?:\?|$)/.test(window.location.hash)) return;
      const hash = window.location.hash;
      if (hash === acceptedHash.current) return;
      void (async () => {
        if (!await allowLeave()) { window.history.replaceState(null, "", acceptedHash.current); return; }
        if (hash !== window.location.hash) return;
        const location = readCapabilityLocation();
        dirty.current = false; acceptedHash.current = hash;
        setReturnTo(location.returnTo || ""); setView(location.view === "grants" ? "grants" : "resources");
        setDraftKind(draftFromLocation(location)); setInitialImport(location.action === "import-skill" ? "skill" : null); setDraftSequence(value => value + 1);
        setDetailOpen(!!location.id || !!location.action);
        setUi(current => ({ ...current, ...(location.kind && KINDS.includes(location.kind) ? { kind: location.kind } : {}), selectedKey: location.kind && location.id ? `${location.kind}:${location.id}` : "" }));
      })();
    };
    window.addEventListener("hashchange", onHash); return () => window.removeEventListener("hashchange", onHash);
  }, [allowLeave]);
  useEffect(() => {
    if (!menuOpen) return;
    const pointer = (event: PointerEvent) => { if (!menuRef.current?.contains(event.target as Node)) setMenuOpen(false); };
    const key = (event: KeyboardEvent) => { if (event.key === "Escape") { setMenuOpen(false); menuRef.current?.querySelector<HTMLButtonElement>(".cap-add-trigger")?.focus(); } };
    document.addEventListener("pointerdown", pointer); document.addEventListener("keydown", key);
    menuRef.current?.querySelector<HTMLButtonElement>("[role=menuitem]")?.focus();
    return () => { document.removeEventListener("pointerdown", pointer); document.removeEventListener("keydown", key); };
  }, [menuOpen]);

  const filtered = useMemo(() => filterCapabilityResources(resources, ui), [resources, ui]);
  const selected = draftKind ? null : resources.find(resource => resource.key === ui.selectedKey) || null;
  const selectedEntity = selected?.skill || selected?.connector || selected?.mcp;
  const selectedFingerprint = selectedEntity ? resourceFingerprint(selectedEntity) : undefined;
  const detailIdentity = `${selected?.key || draftKind || "empty"}:${draftSequence}`;
  const baseline = useRef({ identity: detailIdentity, revision: snapshot?.workspace.revision ?? 0, updatedAt: selected?.mcp?.updatedAt, fingerprint: selectedFingerprint });
  // Refresh a clean editor's baseline; an in-progress draft keeps the version it began editing.
  if (baseline.current.identity !== detailIdentity || !dirty.current) baseline.current = { identity: detailIdentity, revision: snapshot?.workspace.revision ?? 0, updatedAt: selected?.mcp?.updatedAt, fingerprint: selectedFingerprint };
  const sources = useMemo(() => [...new Set(resources.map(resource => resource.source))].sort(), [resources]);
  const workspaces = useMemo(() => [...new Set([...(snapshot?.workspace.profiles.map(profile => profile.config.repoPath).filter((path): path is string => !!path) || []), ...resources.map(resource => resource.workspacePath).filter((path): path is string => !!path), ...(scope ? [scope] : [])])], [snapshot, resources, scope]);
  const counts = useMemo(() => Object.fromEntries(KINDS.map(kind => [kind, kind === "all" ? resources.length : resources.filter(resource => resource.kind === kind).length])), [resources]);
  const clearFilters = () => setUi(current => ({ ...current, query: "", kind: "all", source: "all", status: "all" }));
  const selectResource = async (resource: CapabilityResourceSummary) => {
    if (resource.key !== selected?.key || draftKind) { if (!await allowLeave()) return; dirty.current = false; }
    setUi(current => ({ ...current, selectedKey: resource.key })); setDraftKind(null); setInitialImport(null); setDetailOpen(true); setActionError("");
    setLocation({ kind: resource.kind, id: resource.id });
  };
  const create = async (action: typeof ACTIONS[number]) => {
    setMenuOpen(false); if (!await allowLeave()) return;
    dirty.current = false; setDraftKind(action === "import-skill" ? "skill" : action); setInitialImport(action === "import-skill" ? "skill" : null); setDraftSequence(value => value + 1); setView("resources"); setDetailOpen(true); setActionError(""); setNotice(""); setLocation({ action });
  };
  const changeView = async (next: "resources" | "grants") => {
    if (next === view || !await allowLeave()) return;
    dirty.current = false; setView(next); setDraftKind(null); setInitialImport(null); setDetailOpen(false); setLocation({ view: next });
  };
  const navigate = async (route: string) => { if (await allowLeave()) { dirty.current = false; navigateCapabilityRoute(route); } };
  const refresh = async () => {
    if (!await allowLeave()) return;
    dirty.current = false; setActionError(""); setDraftSequence(value => value + 1);
    try { await load(scope); } catch (cause) { setActionError(String(cause)); }
  };
  const saveResource = async (entity: ImSkill | ImConnector | McpServer): Promise<boolean> => {
    if (!snapshot) return false;
    const kind = draftKind || selected?.kind;
    if (!kind) return false;
    const expected = { ...baseline.current };
    if (expected.revision !== snapshot.workspace.revision || expected.updatedAt !== selected?.mcp?.updatedAt || expected.fingerprint !== selectedFingerprint) { setActionError(t("staleDraft")); return false; }
    const id = kind === "skill" ? (entity as ImSkill).name : (entity as ImConnector | McpServer).id;
    const previous = resources.find(resource => resource.kind === kind && resource.id === id);
    if (previous?.usage.length && !await confirm({ title: t("impact.saveTitle"), message: t("impact.saveMessage", { name: previous.name }) + "\n\n" + previous.usage.map(usage => `• ${usage.name}${usage.detail ? ` — ${usage.detail}` : ""}`).join("\n"), warning: t("impact.applyHint"), confirmText: t("save"), size: "md", icon: "warning" })) return false;
    setActionError(""); setNotice("");
    try {
      await save({ kind, id, resource: entity, expectedRevision: expected.revision, expectedUpdatedAt: previous?.mcp ? expected.updatedAt : undefined, expectedFingerprint: previous && previous.key === selected?.key ? expected.fingerprint : undefined, workspacePath: previous?.workspacePath || scope });
      dirty.current = false; setDraftKind(null); setInitialImport(null); setUi(current => ({ ...current, selectedKey: `${kind}:${id}` })); setDetailOpen(true); setNotice(t("saved")); setLocation({ kind, id }); return true;
    } catch (cause) { setActionError(String(cause)); return false; }
  };
  const deleteResource = async () => {
    if (!selected || !snapshot) return;
    const expected = { ...baseline.current };
    if (expected.revision !== snapshot.workspace.revision || expected.updatedAt !== selected.mcp?.updatedAt || expected.fingerprint !== selectedFingerprint) { setActionError(t("staleDraft")); return; }
    const usages = selected.usage;
    if (!await confirm({ title: t("impact.deleteTitle"), message: t("impact.deleteMessage", { name: selected.name }) + (usages.length ? "\n\n" + usages.map(usage => `• ${usage.name}${usage.detail ? ` — ${usage.detail}` : ""}`).join("\n") : ""), warning: t(usages.length ? "impact.detachHint" : "impact.deleteHint"), confirmText: t(usages.length ? "impact.detachDelete" : "delete"), size: "md", icon: "danger" })) return;
    setActionError(""); setNotice("");
    try {
      await remove({ kind: selected.kind, id: selected.id, expectedRevision: expected.revision, expectedUpdatedAt: expected.updatedAt, expectedFingerprint: expected.fingerprint, detach: usages.length > 0, workspacePath: selected.workspacePath || scope });
      dirty.current = false; setUi(current => ({ ...current, selectedKey: "" })); setDetailOpen(false); setNotice(t("deleted")); setLocation({ view: "resources" });
    } catch (cause) { setActionError(String(cause)); }
  };
  const checkResource = async () => { if (!selected) return; setActionError(""); try { await check(selected.kind, selected.id, selected.workspacePath || scope); } catch (cause) { setActionError(String(cause)); } };
  const accountName = (id: string) => snapshot?.workspace.accounts.find(account => account.id === id)?.name || id;

  return <div className={`cap-page${detailOpen ? " is-detail-open" : ""}`}>
    <header className="cap-page-head"><div className="cap-page-heading"><div className="cap-page-eyebrow"><Layers3 size={13} />{t("eyebrow")}</div><h1>{t("title")}</h1><p>{t("subtitle")}</p></div><div className="cap-head-actions">
      {returnTo && !/^#?\/?capability-center(?:\?|$)/.test(returnTo) ? <button type="button" className="btn btn-ghost btn-small" disabled={busy} onClick={() => void navigate(returnTo)}><ArrowLeft size={13} />{t("return")}</button> : null}
      <button type="button" className="btn btn-secondary btn-small cap-refresh" disabled={busy || loading} onClick={() => void refresh()} title={t("refresh")} aria-label={t("refresh")}><RefreshCw size={13} className={loading ? "spin" : ""} /></button>
      <div className="cap-add" ref={menuRef}><button type="button" className="btn btn-primary btn-small cap-add-trigger" disabled={busy || !snapshot} aria-expanded={menuOpen} aria-haspopup="menu" onClick={() => setMenuOpen(value => !value)}><Plus size={14} />{t("add")}<ChevronDown size={12} /></button>{menuOpen ? <div className="cap-add-menu" role="menu" aria-label={t("add")} onKeyDown={event => { if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return; event.preventDefault(); const items = [...event.currentTarget.querySelectorAll<HTMLButtonElement>("[role=menuitem]")]; const index = items.indexOf(document.activeElement as HTMLButtonElement); const next = event.key === "Home" ? 0 : event.key === "End" ? items.length - 1 : (index + (event.key === "ArrowUp" ? -1 : 1) + items.length) % items.length; items[next]?.focus(); }}>{ACTIONS.map(action => { const Icon = action === "skill" ? BookOpen : action === "import-skill" ? Upload : action === "connector" ? Cable : Plug; return <button type="button" role="menuitem" key={action} onClick={() => void create(action)}><Icon size={14} /><span>{t(`addActions.${action}`)}</span></button>; })}</div> : null}</div>
    </div></header>
    <nav className="cap-views" aria-label={t("navigation")}><button type="button" className={view === "resources" ? "is-active" : ""} aria-current={view === "resources" ? "page" : undefined} onClick={() => void changeView("resources")}><Layers3 size={14} />{t("resources")}<span>{resources.length}</span></button><button type="button" className={view === "grants" ? "is-active" : ""} aria-current={view === "grants" ? "page" : undefined} onClick={() => void changeView("grants")}><ShieldCheck size={14} />{t("grants")}</button><span className="cap-local-note"><ShieldCheck size={12} />{t("local")}</span></nav>
    {actionError || error ? <div className="cap-alert" role="alert">{actionError || error}</div> : null}
    {notice ? <div className="cap-notice" role="status"><CheckCircle2 size={14} /><span>{notice}</span><button type="button" onClick={() => setNotice("")} aria-label={t("dismiss")}><X size={13} /></button></div> : null}
    {application ? <div className={`cap-application${application.failed.length ? " has-failures" : ""}`} role="status"><span>{application.applied.length ? t("application.appliedNames", { names: application.applied.map(accountName).join("、") }) : t("application.applied", { count: 0 })}</span>{application.notRunning.length ? <span>{t("application.notRunning", { names: application.notRunning.map(accountName).join("、") })}</span> : null}{application.failed.map(failure => <span key={failure.id}>{t("application.failed", { name: accountName(failure.id), message: failure.message })}</span>)}</div> : null}
    {loading && !snapshot ? <div className="cap-empty"><RefreshCw size={25} className="spin" /><h2>{t("loading")}</h2></div> : !snapshot ? <div className="cap-empty"><Layers3 size={28} /><h2>{t("loadFailed")}</h2><button type="button" className="btn btn-primary btn-small" onClick={() => void refresh()}>{t("retry")}</button></div> : view === "grants" ? <main className="cap-grants"><ImMcpAccess workspace={snapshot.workspace} /></main> : <>
      <div className="cap-toolbar"><div className="cap-kind-tabs" role="group" aria-label={t("filter.kind")}>{KINDS.map(kind => <button type="button" key={kind} className={ui.kind === kind ? "is-active" : ""} aria-pressed={ui.kind === kind} onClick={() => setUi(current => ({ ...current, kind }))}>{t(kind === "all" ? "all" : `kinds.${kind}`)}<span>{counts[kind]}</span></button>)}</div><label className="cap-search"><Search size={14} /><input value={ui.query} onChange={event => setUi(current => ({ ...current, query: event.target.value }))} placeholder={t("search")} aria-label={t("search")} />{ui.query ? <button type="button" onClick={() => setUi(current => ({ ...current, query: "" }))} aria-label={t("clearSearch")}><X size={13} /></button> : null}</label></div>
      <div className="cap-filters"><Select value={ui.source} onValueChange={source => setUi(current => ({ ...current, source }))} className="input-field cap-filter-select" aria-label={t("filter.source")}><option value="all">{t("filter.allSources")}</option>{[...new Set([...sources, ...(ui.source !== "all" ? [ui.source] : [])])].map(source => <option key={source} value={source}>{t(`sources.${source}`, { defaultValue: source })}</option>)}</Select><Select value={ui.status} onValueChange={status => setUi(current => ({ ...current, status }))} className="input-field cap-filter-select" aria-label={t("filter.status")}><option value="all">{t("filter.allStatuses")}</option>{STATUSES.map(status => <option key={status} value={status}>{t(`status.${status}`)}</option>)}</Select><Select value={ui.workspacePath} onValueChange={workspacePath => { void (async () => { if (!await allowLeave()) return; dirty.current = false; setUi(current => ({ ...current, workspacePath, selectedKey: "" })); setDraftKind(null); setDetailOpen(false); setLocation({ view: "resources" }); })(); }} className="input-field cap-filter-workspace" aria-label={t("filter.workspace")}><option value="all">{t("filter.allWorkspaces")}</option>{workspaces.map(path => <option key={path} value={path}>{path}</option>)}</Select>{ui.query || ui.kind !== "all" || ui.source !== "all" || ui.status !== "all" ? <button type="button" className="btn btn-ghost btn-small cap-clear-filters" onClick={clearFilters}>{t("clearFilters")}</button> : null}</div>
      <main className="cap-workbench"><CapabilityList resources={filtered} selectedKey={selected?.key || ""} total={resources.length} loading={loading} disabled={busy} onSelect={resource => void selectResource(resource)} onClearFilters={clearFilters} onCreate={() => void create("skill")} /><section className="cap-detail-pane" aria-label={t("detailLabel")}><button type="button" className="btn btn-ghost btn-small cap-back-list" disabled={busy} onClick={() => setDetailOpen(false)}><ArrowLeft size={13} />{t("backToList")}</button>{selected || draftKind ? <CapabilityDetail key={`${selected?.key || draftKind}:${draftSequence}`} resource={selected} draftKind={draftKind} initialImport={initialImport} snapshot={snapshot} busy={busy} onDirtyChange={value => { dirty.current = value; }} onSave={saveResource} onDelete={deleteResource} onCheck={checkResource} onRefresh={refresh} onNavigate={route => void navigate(route)} /> : <div className="cap-empty cap-detail-empty"><Layers3 size={28} /><h2>{t(ui.selectedKey ? "empty.missingTitle" : "empty.detailTitle")}</h2><p>{t(ui.selectedKey ? "empty.missingHint" : "empty.detailHint")}</p></div>}</section></main>
    </>}
  </div>;
}
