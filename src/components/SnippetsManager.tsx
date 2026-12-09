import Select from "./Select";
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, Download, ListChecks, Loader2, MoreHorizontal, Plus, Search, Sparkles, Star, Trash2, Upload, X } from "lucide-react";
import { getVersion } from "@tauri-apps/api/app";
import { useGlobalStore } from "../core/store";
import type { Snippet } from "../core/types";
import { fillParams, missingParamNames, parseParamNames, splitTags } from "../lib/snippets";
import { exportPrompts, filterPrompts, mergePromptTags, preparePromptImport, resolvePromptImport, sortPrompts, uniquePromptName, type PromptImportPlan, type PromptSort } from "../lib/promptLibrary";
import { useConfirm } from "./ConfirmModal";
import DropdownMenu from "./DropdownMenu";
import PromptDetail from "./promptLibrary/PromptDetail";
import PromptEditor from "./promptLibrary/PromptEditor";
import PromptImportDialog from "./promptLibrary/PromptImportDialog";
import PromptList from "./promptLibrary/PromptList";
import useLibraryState from "./promptLibrary/useLibraryState";

const NEW = "$new";
function readOrder(): string[] {
  try { const value: unknown = JSON.parse(localStorage.getItem("snippets-order") || "[]"); return Array.isArray(value) ? value.filter((id): id is string => typeof id === "string") : []; }
  catch { return []; }
}

export default function SnippetsManager() {
  const { t } = useTranslation("snippets");
  const { t: tn } = useTranslation("navigation");
  const confirm = useConfirm();
  const snippets = useGlobalStore(state => state.snippets);
  const loadSnippets = useGlobalStore(state => state.loadSnippets);
  const { view, changeView, drafts, changeDraft, storageFailed } = useLibraryState();
  const [order, setOrder] = useState(readOrder);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [undo, setUndo] = useState<Snippet[]>([]);
  const [managing, setManaging] = useState(false);
  const [readingExpanded, setReadingExpanded] = useState(false);
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [bulkTags, setBulkTags] = useState("");
  const [importing, setImporting] = useState<{ plan: PromptImportPlan; raw: string } | null>(null);
  const [valuesById, setValuesById] = useState<Record<string, Record<string, string>>>({});
  const [missing, setMissing] = useState<string[]>([]);
  const search = useRef<HTMLInputElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const noticeTimer = useRef<ReturnType<typeof setTimeout>>();
  const undoTimer = useRef<ReturnType<typeof setTimeout>>();
  const sorted = useMemo(() => sortPrompts(snippets, view.sort, order), [snippets, view.sort, order]);
  const prompts = useMemo(() => filterPrompts(sorted, view), [sorted, view.query, view.tag, view.scope]);
  const selected = prompts.find(prompt => prompt.id === view.selectedId) || prompts[0];
  const editing = view.editingId ? drafts[view.editingId] : undefined;
  const allTags = useMemo(() => [...new Set(snippets.flatMap(prompt => splitTags(prompt.tags)))].sort((a, b) => a.localeCompare(b)), [snippets]);
  const draftIds = Object.keys(drafts);
  const selectedPrompts = snippets.filter(prompt => selectedIds.includes(prompt.id));

  useEffect(() => {
    let alive = true;
    void loadSnippets().catch(e => { if (alive) setError(String(e)); }).finally(() => { if (alive) setLoading(false); });
    return () => { alive = false; clearTimeout(noticeTimer.current); clearTimeout(undoTimer.current); };
  }, [loadSnippets]);
  useEffect(() => {
    const key = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229 || importing) return;
      const target = document.activeElement;
      if (event.key === "/" && !editing && !target?.matches("input, textarea, select, .mp-trigger, .mp-menu, [contenteditable=true]")) {
        event.preventDefault(); search.current?.focus();
      }
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, [editing, importing]);
  useEffect(() => {
    if (!storageFailed) return;
    const warn = (event: BeforeUnloadEvent) => { event.preventDefault(); event.returnValue = ""; };
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, [storageFailed]);

  const flash = (message: string) => {
    clearTimeout(noticeTimer.current); setNotice(message);
    noticeTimer.current = setTimeout(() => setNotice(""), 4000);
  };
  const perform = async (action: () => Promise<void>) => {
    if (pending.current) return;
    pending.current = true; setBusy(true); setError("");
    try { await action(); } catch (e) { setError(String(e)); }
    finally { pending.current = false; setBusy(false); }
  };
  const pick = (id: string) => { changeView({ selectedId: id, editingId: "", detailOpen: true }); setMissing([]); setError(""); };
  const create = () => {
    if (!drafts[NEW]) changeDraft(NEW, { name: "", content: "", tags: "", params: "", kind: "prompt", scenario: "general", savedAt: new Date().toISOString() });
    changeView({ editingId: NEW, detailOpen: true }); setError("");
  };
  const edit = (prompt: Snippet) => {
    if (!drafts[prompt.id]) changeDraft(prompt.id, { name: prompt.name, content: prompt.content, tags: mergePromptTags(prompt.tags, prompt.scenario), params: prompt.params, kind: "prompt", scenario: "general", favorite: prompt.favorite, baseUpdatedAt: prompt.updatedAt, savedAt: new Date().toISOString() });
    changeView({ editingId: prompt.id, detailOpen: true }); setError("");
  };
  const clearFilters = () => changeView({ query: "", tag: "", scope: "all" });

  const save = (asCopy = false) => void perform(async () => {
    const draft = drafts[view.editingId];
    if (!draft?.name.trim() || !draft.content.trim()) return;
    const current = useGlobalStore.getState().snippets;
    const target = current.find(prompt => prompt.id === view.editingId);
    if (view.editingId !== NEW && !asCopy && !target) throw new Error(t("library.deletedWhileEditing"));
    if (target && !asCopy && draft.baseUpdatedAt && draft.baseUpdatedAt !== target.updatedAt) throw new Error(t("library.editConflict"));
    const names = new Set(current.filter(prompt => asCopy || prompt.id !== view.editingId).map(prompt => prompt.name.toLocaleLowerCase()));
    if (!asCopy && names.has(draft.name.trim().toLocaleLowerCase())) throw new Error(t("nameDuplicate"));
    const input = { name: asCopy ? uniquePromptName(draft.name.trim(), names) : draft.name.trim(), content: draft.content, tags: mergePromptTags(draft.tags),
      params: parseParamNames("", draft.content).join(", "), scenario: "general", kind: "prompt" as const, favorite: target?.favorite ?? !!draft.favorite };
    let id = target?.id || "";
    if (asCopy || view.editingId === NEW) { const created = await useGlobalStore.getState().importSnippets([input]); id = created[0].id; }
    else await useGlobalStore.getState().updateSnippet(id, input);
    changeDraft(view.editingId, null); changeView({ selectedId: id, editingId: "", detailOpen: true, query: "", tag: "", scope: "all" });
    flash(t("library.saved"));
  });

  const usePrompt = (id: string, destination: "copy" | "insert" | "raw") => {
    const prompt = snippets.find(item => item.id === id);
    if (!prompt || pending.current) return;
    const values = valuesById[id] || {};
    const names = parseParamNames("", prompt.content);
    const absent = destination === "raw" ? [] : missingParamNames(names, values);
    if (absent.length) {
      changeView({ query: "", tag: "", scope: "all" });
      pick(id); setMissing(absent); setError(t("library.missingParameters", { names: absent.join("、") }));
      requestAnimationFrame(() => root.current?.querySelector<HTMLTextAreaElement>("textarea[aria-invalid=true]")?.focus()); return;
    }
    const content = destination === "raw" ? prompt.content : fillParams(prompt.content, values);
    void perform(async () => {
      const store = useGlobalStore.getState();
      if (destination === "insert") await store.invokeOpenAiHubWithText(content);
      else await store.invokeCopyToClipboard(content);
      try { await store.bumpSnippetUse(id); } catch { flash(t("library.usageSaveFailed")); return; }
      flash(t(destination === "insert" ? "library.inserted" : "copiedToast"));
    });
  };
  const favorite = (prompt: Snippet) => void perform(() => useGlobalStore.getState().setSnippetFavorite(prompt.id, !prompt.favorite));
  const clone = (prompt: Snippet) => void perform(async () => {
    const name = uniquePromptName(prompt.name, new Set(snippets.map(item => item.name.toLocaleLowerCase())));
    const [created] = await useGlobalStore.getState().importSnippets([{ ...prompt, name, useCount: 0, lastUsedAt: undefined }]);
    changeView({ selectedId: created.id, detailOpen: true, query: "", tag: "", scope: "all" }); edit(created);
  });
  const remove = async (removing: Snippet[]) => {
    if (pending.current || !removing.length || !await confirm({ title: t("deleteTitle"),
      message: removing.length === 1 ? t("deleteConfirm", { name: removing[0].name }) : t("library.deleteSelectedHint", { count: removing.length, names: removing.map(prompt => prompt.name).join("\n") }),
      warning: t("deleteWarning"), icon: "danger", size: removing.length > 1 ? "md" : "sm" })) return;
    void perform(async () => {
      const removed = await useGlobalStore.getState().removeSnippets(removing.map(prompt => prompt.id));
      clearTimeout(undoTimer.current); setUndo(removed); undoTimer.current = setTimeout(() => setUndo([]), 8000);
      setSelectedIds([]);
      setReadingExpanded(false);
      changeView({ selectedId: "", editingId: "", detailOpen: false });
    });
  };
  const exportList = (list: Snippet[]) => void perform(async () => {
    let version = ""; try { version = await getVersion(); } catch { /* No native version in browser preview. */ }
    try {
      const output = await useGlobalStore.getState().invokeSaveTextFile(exportPrompts(list, version), `prompts-${new Date().toISOString().slice(0, 10)}.json`, t("export"));
      flash(t("exportDone", { path: output }));
    } catch (e) { if (!String(e).includes("已取消")) throw e; }
  });
  const loadImport = () => void perform(async () => {
    try {
      const raw = await useGlobalStore.getState().invokePickTextFile(t("import")); if (!raw) return;
      let plan: PromptImportPlan;
      try { plan = preparePromptImport(raw, snippets); } catch { throw new Error(t("importInvalid")); }
      setImporting({ plan, raw });
    } catch (e) { if (!String(e).includes("已取消")) throw e; }
  });
  const confirmImport = (mode: "rename" | "skip") => void perform(async () => {
    if (!importing) return;
    const current = useGlobalStore.getState().snippets;
    const plan = preparePromptImport(importing.raw, current);
    const inputs = resolvePromptImport(plan, mode, current);
    if (!inputs.length) { setImporting(null); flash(t("library.importNothing")); return; }
    const created = await useGlobalStore.getState().importSnippets(inputs);
    setImporting(null); changeView({ selectedId: created[0].id, editingId: "", query: "", tag: "", scope: "all", detailOpen: true });
    flash(t("importDone", { added: created.length, skipped: plan.duplicates + plan.invalid + (mode === "skip" ? plan.conflicts.length : 0) }));
  });
  const reorder = (from: string, to: string) => {
    if (from === to || busy || view.sort !== "manual") return;
    const visible = prompts.map(prompt => prompt.id), start = visible.indexOf(from), end = visible.indexOf(to);
    if (start < 0 || end < 0) return;
    visible.splice(end, 0, ...visible.splice(start, 1));
    const visibleSet = new Set(visible); let index = 0;
    const next = sorted.map(prompt => visibleSet.has(prompt.id) ? visible[index++] : prompt.id);
    setOrder(next); try { localStorage.setItem("snippets-order", JSON.stringify(next)); } catch { setError(t("library.preferencesFailed")); }
  };
  const discardDraft = async () => {
    if (!await confirm({ title: t("library.discardDraft"), message: t("library.discardDraftHint"), icon: "warning" })) return;
    setReadingExpanded(false);
    changeDraft(view.editingId, null); changeView({ editingId: "", detailOpen: false }); setError("");
  };

  return <div className={`pl-page${view.detailOpen ? " is-detail-open" : ""}${readingExpanded ? " is-reading-expanded" : ""}`} ref={root}>
    <header className="pl-page-heading">
      <div className="pl-page-identity"><span className="pl-page-mark" aria-hidden><Sparkles size={19} /></span>
        <div><div className="pl-page-title"><h1>{tn("snippets")}</h1><span className="pl-total-count">{snippets.length}</span></div><p>{t("library.pageHint")}</p></div>
      </div>
      <div className="pl-toolbar-actions">
        <button type="button" className="btn btn-secondary btn-small" disabled={busy} aria-pressed={managing} onClick={() => { setManaging(!managing); setSelectedIds([]); }}><ListChecks size={14} /><span>{t(managing ? "library.finishManage" : "library.manage")}</span></button>
        <DropdownMenu label={t("library.libraryActions")} disabled={busy} triggerClassName="btn btn-ghost btn-icon" items={[
          { label: t("import"), icon: <Upload size={14} />, onClick: loadImport }, { divider: true },
          { label: t("library.exportAll"), icon: <Download size={14} />, disabled: !snippets.length, onClick: () => exportList(snippets) },
          { label: t("library.exportFiltered"), icon: <Download size={14} />, disabled: !prompts.length, onClick: () => exportList(prompts) },
        ]}><MoreHorizontal size={17} /></DropdownMenu>
        <button type="button" className="btn btn-primary btn-small" onClick={create} disabled={busy}><Plus size={14} />{t(drafts[NEW] ? "library.newDraft" : "add")}</button>
      </div>
    </header>
    <div className="pl-toolbar"><div className="pl-search"><Search size={14} /><input className="input-field" ref={search} value={view.query} placeholder={t("library.search")}
      aria-label={t("library.search")} onChange={event => changeView({ query: event.target.value })} onKeyDown={event => {
        if (event.nativeEvent.isComposing || event.keyCode === 229) return;
        if (event.key === "Escape") changeView({ query: "" });
        if ((event.key === "Enter" || event.key === "ArrowDown") && prompts.length) {
          event.preventDefault(); pick(prompts[0].id);
          requestAnimationFrame(() => root.current?.querySelector<HTMLElement>(event.key === "ArrowDown" ? ".pl-row-select" : ".pl-detail-scroll")?.focus());
        }
      }} />
      {view.query ? <button type="button" className="pl-icon-btn" onClick={() => changeView({ query: "" })} aria-label={t("clearSearch")}><X size={13} /></button> : <kbd className="pl-search-shortcut">/</kbd>}</div>
    <div className="pl-filters"><div className="pl-view-switch" role="group" aria-label={t("library.scope")}>
      <button type="button" aria-pressed={view.scope === "all"} onClick={() => changeView({ scope: "all" })}>{t("library.all")}</button>
      <button type="button" aria-pressed={view.scope === "favorites"} onClick={() => changeView({ scope: "favorites" })}><Star size={12} />{t("library.favorites")}</button></div>
      <Select className="input-field" value={view.tag} aria-label={t("library.filterTags")} onValueChange={value => changeView({ tag: value })}><option value="">{t("library.allTags")}</option>{allTags.map(tag => <option key={tag}>{tag}</option>)}</Select>
      <Select className="input-field" value={view.sort} aria-label={t("sortLabel")} onValueChange={value => {
        const sort = value as PromptSort; changeView({ sort }); try { localStorage.setItem("snippets-sort", sort); } catch { /* Preferences are optional. */ }
      }}><option value="useCount">{t("sortUseCount")}</option><option value="recent">{t("library.sortRecent")}</option><option value="updated">{t("library.sortModified")}</option><option value="manual">{t("sortManual")}</option></Select>
      {(view.query || view.tag || view.scope !== "all") && <button type="button" className="btn btn-ghost btn-small" onClick={clearFilters}>{t("clearSearch")}</button>}
      <span className="pl-filter-count">{t("countLabel", { shown: prompts.length, total: snippets.length })}</span>
    </div>
    </div>
    {managing && <div className="pl-bulk-actions" role="group" aria-label={t("library.manage")}>
      <label><input type="checkbox" disabled={busy || !prompts.length} checked={prompts.length > 0 && prompts.every(prompt => selectedIds.includes(prompt.id))} onChange={event => setSelectedIds(event.target.checked ? [...new Set([...selectedIds, ...prompts.map(prompt => prompt.id)])] : selectedIds.filter(id => !prompts.some(prompt => prompt.id === id)))} />{t("library.selectVisible")}</label>
      <span>{t("library.selectedCount", { count: selectedPrompts.length })}</span>
      <button type="button" className="btn btn-secondary btn-small" disabled={busy || !selectedPrompts.length} onClick={() => void perform(() => useGlobalStore.getState().organizeSnippets(selectedIds, { favorite: true }))}><Star size={12} />{t("library.favorites")}</button>
      <input className="input-field pl-bulk-tag-input" aria-label={t("library.bulkTags")} placeholder={t("library.bulkTags")} value={bulkTags} disabled={busy || !selectedPrompts.length} onChange={event => setBulkTags(event.target.value)} />
      <button type="button" className="btn btn-secondary btn-small" disabled={busy || !selectedPrompts.length || !splitTags(bulkTags).length} onClick={() => void perform(async () => { await useGlobalStore.getState().organizeSnippets(selectedIds, { tags: bulkTags }); setBulkTags(""); })}>{t("library.addTags")}</button>
      <button type="button" className="btn btn-secondary btn-small" disabled={busy || !selectedPrompts.length} onClick={() => exportList(selectedPrompts)}><Download size={12} />{t("library.exportSelected")}</button>
      <button type="button" className="btn btn-ghost btn-small" disabled={busy || !selectedPrompts.length} onClick={() => void remove(selectedPrompts)}><Trash2 size={12} />{t("delete")}</button>
    </div>}
    {notice && <div className="pl-notice" role="status"><Check size={13} />{notice}</div>}
    {error && !selected && !editing && !importing && <div className="pl-error pl-page-error" role="alert">{error}<button type="button" className="btn btn-ghost btn-small" onClick={() => void perform(loadSnippets)}>{t("library.retry")}</button></div>}
    <div className="pl-workspace">
      <PromptList prompts={prompts} selectedId={selected?.id || ""} manual={view.sort === "manual"} draftIds={draftIds} scrollTop={view.scrollTop}
        query={view.query} loading={loading} busy={busy} managing={managing} selectedIds={selectedIds} onToggle={id => setSelectedIds(current => current.includes(id) ? current.filter(value => value !== id) : [...current, id])} onSelect={pick} onCopy={id => usePrompt(id, "copy")} onFavorite={favorite} onReorder={reorder}
        onScroll={scrollTop => changeView({ scrollTop }, false)} onCreate={create} onClear={clearFilters} />
      {editing ? <PromptEditor key={view.editingId} draft={editing} isNew={view.editingId === NEW} saving={busy} error={error} storageError={storageFailed ? t("library.draftStorageFailed") : ""}
        onChange={draft => changeDraft(view.editingId, draft)} onSave={() => save()} onSaveCopy={() => save(true)} onClose={() => { setReadingExpanded(false); changeView({ editingId: "", detailOpen: false }); setError(""); }} onDiscard={() => void discardDraft()} />
        : selected ? <PromptDetail key={selected.id} prompt={selected} values={valuesById[selected.id] || {}} missing={missing} busy={busy} error={error} hasDraft={!!drafts[selected.id]} expanded={readingExpanded} onExpand={() => setReadingExpanded(!readingExpanded)}
          onValues={values => { setValuesById(current => ({ ...current, [selected.id]: values })); setMissing([]); setError(""); }}
          onCopy={raw => usePrompt(selected.id, raw ? "raw" : "copy")} onInsert={() => usePrompt(selected.id, "insert")} onEdit={() => edit(selected)} onFavorite={() => favorite(selected)}
          onClone={() => clone(selected)} onDelete={() => void remove([selected])} onExport={() => exportList([selected])} onBack={() => { setReadingExpanded(false); changeView({ detailOpen: false }); }} />
        : <section className="pl-detail pl-empty"><Search size={28} /><h2>{t(loading ? "library.loading" : snippets.length ? "noMatch" : "empty")}</h2><p>{t("library.emptyHint")}</p>
          {snippets.length > 0 && <button type="button" className="btn btn-secondary btn-small" onClick={clearFilters}>{t("clearSearch")}</button>}
          <button type="button" className="btn btn-primary" onClick={create}><Plus size={14} />{t("add")}</button></section>}
    </div>
    {importing && <PromptImportDialog plan={importing.plan} busy={busy} error={error} onClose={() => { if (!busy) { setImporting(null); setError(""); } }} onImport={confirmImport} />}
    {undo.length > 0 && <div className="toast toast-warning" role="status"><span>{t("library.deletedCount", { count: undo.length })}</span><button type="button" className="btn btn-secondary btn-small toast-action" disabled={busy} onClick={() => void perform(async () => { await useGlobalStore.getState().restoreSnippets(undo); changeView({ selectedId: undo[0].id, detailOpen: true }); setUndo([]); })}>{t("undoDelete")}</button></div>}
    {busy && <span className="pl-working" role="status"><Loader2 size={12} className="spin" />{t("library.working")}</span>}
  </div>;
}
