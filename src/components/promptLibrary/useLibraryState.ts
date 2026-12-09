import { useRef, useState } from "react";
import type { PromptScope, PromptSort } from "../../lib/promptLibrary";
import { mergePromptTags } from "../../lib/promptLibrary";
import type { PromptDraft } from "./PromptEditor";

const UI_KEY = "prompt-library-ui-v1";
const DRAFT_KEY = "prompt-library-drafts-v1";
let volatileDrafts: Record<string, PromptDraft> | null = null;
export interface LibraryViewState {
  query: string; tag: string; scope: PromptScope; sort: PromptSort;
  selectedId: string; editingId: string; detailOpen: boolean; scrollTop: number;
}
function readView(): LibraryViewState {
  let raw: Record<string, unknown> = {};
  try { raw = JSON.parse(sessionStorage.getItem(UI_KEY) || "{}") || {}; } catch { /* UI storage is optional. */ }
  let legacySort = "";
  try { legacySort = localStorage.getItem("snippets-sort") || ""; } catch { /* Use default. */ }
  const sort = raw.sort || legacySort;
  return {
    query: typeof raw.query === "string" ? raw.query : "",
    tag: typeof raw.tag === "string" ? raw.tag : "", scope: raw.scope === "favorites" ? "favorites" : "all",
    sort: sort === "manual" || sort === "updated" || sort === "recent" ? sort : "useCount",
    selectedId: typeof raw.selectedId === "string" ? raw.selectedId : "", editingId: typeof raw.editingId === "string" ? raw.editingId : "",
    detailOpen: raw.detailOpen === true, scrollTop: typeof raw.scrollTop === "number" ? raw.scrollTop : 0,
  };
}
function readDrafts(): Record<string, PromptDraft> {
  if (volatileDrafts) return volatileDrafts;
  try {
    const raw: unknown = JSON.parse(localStorage.getItem(DRAFT_KEY) || "{}");
    if (!raw || typeof raw !== "object") return {};
    return Object.fromEntries(Object.entries(raw)
      .filter(([, value]) => value && typeof value.name === "string" && typeof value.content === "string" && typeof value.tags === "string")
      .map(([key, value]) => [key, { ...value, tags: mergePromptTags(value.tags, value.scenario), scenario: "general" }]));
  } catch { return {}; }
}
export default function useLibraryState() {
  const [view, setView] = useState(readView);
  const viewRef = useRef(view);
  const [drafts, setDrafts] = useState(readDrafts);
  const draftsRef = useRef(drafts);
  // A failed storage write keeps drafts alive across page remounts in this window.
  const [storageFailed, setStorageFailed] = useState(() => volatileDrafts !== null);
  const changeView = (patch: Partial<LibraryViewState>, render = true) => {
    const next = { ...viewRef.current, ...patch };
    viewRef.current = next;
    if (render) setView(next);
    try { sessionStorage.setItem(UI_KEY, JSON.stringify(next)); } catch { /* Filtering still works. */ }
  };
  const changeDraft = (key: string, draft: PromptDraft | null) => {
    const next = { ...draftsRef.current };
    if (draft) next[key] = { ...draft, savedAt: new Date().toISOString() };
    else delete next[key];
    draftsRef.current = next; setDrafts(next);
    try { localStorage.setItem(DRAFT_KEY, JSON.stringify(next)); volatileDrafts = null; setStorageFailed(false); }
    catch { volatileDrafts = next; setStorageFailed(true); }
  };
  return { view, changeView, drafts, changeDraft, storageFailed };
}
