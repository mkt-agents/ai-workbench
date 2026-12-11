import { BookOpen, Cable, ChevronRight, Layers3, Plug, Search, Users } from "lucide-react";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { CapabilityResourceSummary } from "../../lib/capabilities/types";

export default function CapabilityList({ controls, resources, selectedKey, total, loading, disabled, onSelect, onClearFilters, onCreate }: {
  controls?: ReactNode;
  resources: CapabilityResourceSummary[]; selectedKey: string; total: number; loading: boolean; disabled?: boolean;
  onSelect: (resource: CapabilityResourceSummary) => void; onClearFilters: () => void; onCreate: () => void;
}) {
  const { t } = useTranslation("capabilities");
  return <section className="cap-list-pane" aria-label={t("resources")} aria-busy={loading}>
    {controls ? <div className="cap-list-controls">{controls}</div> : null}
    <div className="cap-list-caption"><span>{t("listCount", { count: resources.length })}</span><span>{t("polish.keyboardBrowse")}</span></div>
    {resources.length ? <div className="cap-list" onKeyDown={event => {
      if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key) || event.target !== (event.target as HTMLElement).closest(".cap-row")) return;
      event.preventDefault();
      const rows = [...event.currentTarget.querySelectorAll<HTMLButtonElement>(".cap-row:not(:disabled)")];
      const index = rows.indexOf(event.target as HTMLButtonElement);
      const next = event.key === "Home" ? 0 : event.key === "End" ? rows.length - 1 : Math.max(0, Math.min(rows.length - 1, index + (event.key === "ArrowUp" ? -1 : 1)));
      rows[next]?.focus(); rows[next]?.scrollIntoView({ block: "nearest" });
    }}>{resources.map(resource => {
      const Icon = resource.kind === "skill" ? BookOpen : resource.kind === "connector" ? Cable : Plug;
      return <button type="button" key={resource.key} className={`cap-row${selectedKey === resource.key ? " is-selected" : ""}`} disabled={disabled} aria-pressed={selectedKey === resource.key} onClick={() => onSelect(resource)}>
        <span className={`cap-row-icon is-${resource.kind}`}><Icon size={17} /></span>
        <span className="cap-row-main"><span className="cap-row-title"><strong>{resource.name}</strong><span className={`cap-status is-${resource.status}`}>{t(`status.${resource.status}`)}</span></span>
          <span className="cap-row-description">{resource.kind === "connector" ? t(`connectorKinds.${resource.connector?.kind}`) : resource.description || t(`kindDescription.${resource.kind}`)}</span>
          <span className="cap-row-meta"><span>{t(`sources.${resource.source}`, { defaultValue: resource.source })}</span>{resource.environment ? <span className={`cap-environment is-${resource.environment}`}>{t(`environment.${resource.environment}`)}</span> : null}<span className="cap-row-usage" title={t("usageCount", { count: resource.usage.length })}><Users size={11} />{resource.usage.length}</span></span>
        </span><ChevronRight className="cap-row-chevron" size={14} />
      </button>;
    })}</div> : <div className="cap-empty cap-list-empty">{total ? <Search size={26} /> : <Layers3 size={28} />}<h2>{t(total ? "empty.filteredTitle" : "empty.title")}</h2><p>{t(total ? "empty.filteredHint" : "empty.hint")}</p><button type="button" className="btn btn-secondary btn-small" onClick={total ? onClearFilters : onCreate}>{t(total ? "clearFilters" : "add")}</button></div>}
  </section>;
}
