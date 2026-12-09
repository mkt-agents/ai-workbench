import { useState } from "react";
import { useTranslation } from "react-i18next";
import { ArrowLeft, BookOpen, ClipboardCopy, Clock3, CopyPlus, Download, FileText, Loader2, Maximize2, Minimize2, MoreHorizontal, Pencil, Sparkles, Star, Trash2 } from "lucide-react";
import type { Snippet } from "../../core/types";
import { fillParams, parseParamNames, splitTags } from "../../lib/snippets";
import DropdownMenu from "../DropdownMenu";
import PromptParameters from "./PromptParameters";
import MarkdownView from "../MarkdownView";

export default function PromptDetail({ prompt, values, missing, busy, error, hasDraft, expanded, onExpand, onValues, onCopy, onInsert, onEdit, onFavorite, onClone, onDelete, onExport, onBack }: {
  prompt: Snippet; values: Record<string, string>; missing: string[]; busy: boolean; error: string; hasDraft: boolean;
  onValues: (values: Record<string, string>) => void; onCopy: (raw: boolean) => void; onInsert: () => void;
  onEdit: () => void; onFavorite: () => void; onClone: () => void; onDelete: () => void; onExport: () => void; onBack: () => void;
  expanded: boolean; onExpand: () => void;
}) {
  const { t, i18n } = useTranslation("snippets");
  const [contentView, setContentView] = useState<"read" | "source" | "original">("read");
  const names = parseParamNames("", prompt.content);
  const resolved = fillParams(prompt.content, values);
  return <section className="pl-detail" aria-label={prompt.name}>
    <header className="pl-detail-heading">
      <button type="button" className="pl-icon-btn pl-back" onClick={onBack} aria-label={t("library.back")}><ArrowLeft size={16} /></button>
      <div className="pl-detail-title"><h2>{prompt.name}</h2><div className="pl-detail-meta">
        {splitTags(prompt.tags).length ? splitTags(prompt.tags).map(tag => <span className="pl-detail-tag" key={tag}>#{tag}</span>) : <span>{t("noTags")}</span>}
      </div>
        <div className="pl-timestamps"><span><Clock3 size={11} />{t("library.modified", { date: new Date(prompt.updatedAt).toLocaleString(i18n.language, { dateStyle: "medium", timeStyle: "short" }) })}</span>
          <span>{t("used", { count: prompt.useCount || 0 })}</span></div>
      </div>
      <div className="pl-detail-tools">
      <button type="button" className="pl-icon-btn pl-expand" onClick={onExpand} aria-pressed={expanded} title={t(expanded ? "library.restoreSplit" : "library.expandReading")} aria-label={t(expanded ? "library.restoreSplit" : "library.expandReading")}>{expanded ? <Minimize2 size={14} /> : <Maximize2 size={14} />}</button>
      <button type="button" className={`pl-icon-btn${prompt.favorite ? " is-favorite" : ""}`} disabled={busy} onClick={onFavorite} aria-pressed={!!prompt.favorite}
        title={t(prompt.favorite ? "library.unfavorite" : "library.favorite")} aria-label={t(prompt.favorite ? "library.unfavorite" : "library.favorite")}><Star size={16} fill={prompt.favorite ? "currentColor" : "none"} /></button>
      <button type="button" className="btn btn-secondary btn-small" disabled={busy} onClick={onEdit}><Pencil size={13} />{t(hasDraft ? "library.resumeDraft" : "edit")}</button>
      <DropdownMenu label={t("more")} disabled={busy} items={[
        { label: t("library.copyTemplate"), icon: <ClipboardCopy size={14} />, onClick: () => onCopy(true) },
        { label: t("clone"), icon: <CopyPlus size={14} />, onClick: onClone },
        { label: t("library.exportOne"), icon: <Download size={14} />, onClick: onExport },
        { divider: true }, { label: t("delete"), icon: <Trash2 size={14} />, danger: true, onClick: onDelete },
      ]}><MoreHorizontal size={15} /></DropdownMenu>
      </div>
    </header>
    <div className="pl-detail-scroll" tabIndex={-1}>
      <div className="pl-reading-body">
      {names.length > 0 && <PromptParameters names={names} values={values} missing={missing} onChange={onValues} />}
      <div className="pl-content-heading"><b><FileText size={13} />{t(names.length && contentView !== "original" ? "preview" : "library.template")}</b>
        <div className="pl-view-switch pl-content-switch" role="group" aria-label={t("library.contentView")}>
          <button type="button" aria-pressed={contentView === "read"} onClick={() => setContentView("read")}><BookOpen size={12} />{t("library.readView")}</button>
          <button type="button" aria-pressed={contentView === "source"} onClick={() => setContentView("source")}>{t("library.sourceView")}</button>
          {names.length > 0 && <button type="button" aria-pressed={contentView === "original"} onClick={() => setContentView("original")}>{t("library.original")}</button>}
        </div>
      </div>
      {contentView === "read" ? <div className="pl-full-text pl-reading-text" tabIndex={0}><MarkdownView text={resolved} /></div>
        : <pre className="pl-full-text pl-source-text" tabIndex={0}>{contentView === "original" ? prompt.content : resolved}</pre>}
      </div>
    </div>
    <footer className="pl-detail-footer">
      <div className="pl-action-message" role={error ? "alert" : undefined}>{error ? <span className="pl-error">{error}</span> : t(names.length ? "library.parameterHint" : "library.readyHint")}</div>
      <div className="pl-primary-actions">
        <button type="button" className="btn btn-secondary" disabled={busy} onClick={() => onCopy(false)}>{busy ? <Loader2 size={14} className="spin" /> : <ClipboardCopy size={14} />}{t("library.copyContent")}</button>
        <button type="button" className="btn btn-primary" disabled={busy} onClick={onInsert}><Sparkles size={14} />{t("insertAiHub")}</button>
      </div>
    </footer>
  </section>;
}
