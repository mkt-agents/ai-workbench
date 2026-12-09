import { useLayoutEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Braces, ClipboardCopy, GripVertical, Plus, Search, Star } from "lucide-react";
import type { Snippet } from "../../core/types";
import { parseParamNames, splitTags } from "../../lib/snippets";
import PromptMatch from "./PromptMatch";

export default function PromptList({ prompts, selectedId, query, manual, draftIds, scrollTop, loading, busy, managing, selectedIds, onToggle, onSelect, onCopy, onFavorite, onReorder, onScroll, onCreate, onClear }: {
  prompts: Snippet[]; selectedId: string; manual: boolean; draftIds: string[]; scrollTop: number;
  query: string;
  loading: boolean; busy: boolean;
  managing: boolean; selectedIds: string[]; onToggle: (id: string) => void;
  onSelect: (id: string) => void; onCopy: (id: string) => void; onFavorite: (prompt: Snippet) => void;
  onReorder: (from: string, to: string) => void; onScroll: (top: number) => void;
  onCreate: () => void; onClear: () => void;
}) {
  const { t } = useTranslation("snippets");
  const scroll = useRef<HTMLDivElement>(null);
  const dragged = useRef("");
  const restored = useRef(false);
  const initialScroll = useRef(scrollTop);
  useLayoutEffect(() => {
    if (!restored.current && prompts.length && scroll.current) {
      scroll.current.scrollTop = initialScroll.current;
      restored.current = true;
    }
  }, [prompts.length]);
  return (
    <section className="pl-browser" aria-label={t("library.list")}>
      <div className="pl-list-heading"><span className="pl-list-caption"><b>{t("library.list")}</b><span className="pl-list-count">{prompts.length}</span></span>
        <span className="pl-list-key-hint" title={t("library.listKeyboardHint")}>{t("library.listKeyboardLabel")}</span>
      </div>
      <div className="pl-list-scroll" ref={scroll} onScroll={event => onScroll(event.currentTarget.scrollTop)}>
        {prompts.length ? <ul className="pl-list">
          {prompts.map((prompt, index) => {
            const params = parseParamNames("", prompt.content);
            return <li key={prompt.id} className={`pl-row${selectedId === prompt.id ? " is-selected" : ""}`}
              onDragOver={event => { if (manual && dragged.current) { event.preventDefault(); event.currentTarget.classList.add("is-drop-target"); } }}
              onDragLeave={event => event.currentTarget.classList.remove("is-drop-target")}
              onDrop={event => { event.preventDefault(); event.currentTarget.classList.remove("is-drop-target"); if (dragged.current) onReorder(dragged.current, prompt.id); dragged.current = ""; }}>
              {managing && <input type="checkbox" className="pl-row-checkbox" disabled={busy} checked={selectedIds.includes(prompt.id)} onChange={() => onToggle(prompt.id)} aria-label={t("library.selectPrompt", { name: prompt.name })} />}
              {manual && <span className="pl-grip" draggable title={t("library.dragHint")}
                onDragStart={event => { dragged.current = prompt.id; event.dataTransfer.setData("text/plain", prompt.id); event.dataTransfer.effectAllowed = "move"; }}
                onDragEnd={() => { dragged.current = ""; }}><GripVertical size={13} /></span>}
              <button type="button" className="pl-row-select" aria-pressed={selectedId === prompt.id} disabled={busy}
                onClick={() => onSelect(prompt.id)} onKeyDown={event => {
                  if (event.nativeEvent.isComposing || event.keyCode === 229) return;
                  const next = event.key === "ArrowDown" ? index + 1 : event.key === "ArrowUp" ? index - 1 : -1;
                  if (next >= 0 && next < prompts.length) {
                    event.preventDefault(); onSelect(prompts[next].id);
                    const buttons = scroll.current?.querySelectorAll<HTMLButtonElement>(".pl-row-select");
                    buttons?.[next]?.focus();
                  }
                }}>
                <span className="pl-row-title"><PromptMatch text={prompt.name} query={query} />{draftIds.includes(prompt.id) && <i title={t("library.draftAvailable")} />}</span>
                <span className="pl-row-excerpt"><PromptMatch text={prompt.content.replace(/\s+/g, " ").trim()} query={query} /></span>
                <span className="pl-row-meta">
                  {splitTags(prompt.tags).slice(0, 2).map(tag => <span key={tag}>#{tag}</span>)}
                  {!splitTags(prompt.tags).length && <span>{t("noTags")}</span>}
                  {params.length > 0 && <span className="pl-variable-count" title={t("library.variableCount", { count: params.length })}><Braces size={10} />{params.length}</span>}
                </span>
              </button>
              <div className="pl-row-actions">
                <button type="button" className={`pl-icon-btn${prompt.favorite ? " is-favorite" : ""}`} disabled={busy} aria-pressed={!!prompt.favorite}
                  aria-label={t(prompt.favorite ? "library.unfavorite" : "library.favorite")} title={t(prompt.favorite ? "library.unfavorite" : "library.favorite")} onClick={() => onFavorite(prompt)}><Star size={13} fill={prompt.favorite ? "currentColor" : "none"} /></button>
                <button type="button" className="pl-icon-btn" disabled={busy} title={t("copy")} aria-label={`${t("copy")} ${prompt.name}`} onClick={() => onCopy(prompt.id)}><ClipboardCopy size={13} /></button>
              </div>
            </li>;
          })}
        </ul> : <div className="pl-empty"><Search size={25} /><b>{t(loading ? "library.loading" : "noMatch")}</b>
          {!loading && <><button type="button" className="btn btn-secondary btn-small" onClick={onClear}>{t("clearSearch")}</button>
            <button type="button" className="btn btn-ghost btn-small" onClick={onCreate}><Plus size={13} />{t("add")}</button></>}
        </div>}
      </div>
    </section>
  );
}
