import { useState } from "react";
import {
  ArrowRight,
  Copy,
  CopyPlus,
  ExternalLink,
  FileCog,
  Globe,
  Loader2,
  MoreHorizontal,
  Pencil,
  Play,
  Plus,
  Search,
  Square,
  Terminal,
  Trash2,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import type { CloudflaredNamedProfile } from "../../core/types";
import { findNamedTunnel, normalizePublicHost, type TunnelStatus } from "./model";

type Props = {
  profiles: CloudflaredNamedProfile[];
  tunnels: TunnelStatus[];
  disabled: boolean;
  installed: boolean;
  onAdd: () => void;
  onEdit: (profile: CloudflaredNamedProfile) => void;
  onClone: (profile: CloudflaredNamedProfile) => void;
  onDelete: (profile: CloudflaredNamedProfile) => void;
  onToggle: (profiles: CloudflaredNamedProfile[], enabled: boolean) => void;
  pendingIds: string[];
  operation: { enabled: boolean; done: number; total: number; cancelling: boolean } | null;
  onCancel: () => void;
  onSetup: (profile: CloudflaredNamedProfile) => void;
  onCopy: (text: string) => void;
  onOpen: (url: string) => void;
  onLogs: (id: string) => void;
};

export default function BindingList(props: Props) {
  const { t } = useTranslation("cloudflared");
  const { t: tc } = useTranslation("common");
  const [query, setQuery] = useState("");
  const [runningOnly, setRunningOnly] = useState(false);
  const [expanded, setExpanded] = useState<string | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const filtered = props.profiles.filter((profile) => {
    const matches = `${profile.name} ${profile.hostname} ${profile.localUrl}`
      .toLowerCase()
      .includes(query.trim().toLowerCase());
    return matches && (!runningOnly || !!findNamedTunnel(profile, props.tunnels));
  });
  const selectedVisible = filtered.filter((profile) => selected.has(profile.id));
  const startable = selectedVisible.filter((profile) => !findNamedTunnel(profile, props.tunnels));
  const stoppable = selectedVisible.filter((profile) => !!findNamedTunnel(profile, props.tunnels));
  const allVisibleSelected = filtered.length > 0 && selectedVisible.length === filtered.length;

  return (
    <section className="card cf-bindings" aria-label={t("fixedDomains")}>
      <div className="cf-section-heading">
        <div>
          <h2>{t("fixedDomains")}</h2>
          <p>{t("fixedHint")}</p>
        </div>
      </div>
      <div className="cf-list-tools">
        {props.profiles.length > 0 && (
          <>
            <div className="cf-search">
              <Search size={14} />
              <input
                className="input-field"
                type="search"
                aria-label={t("searchBindings")}
                placeholder={t("searchBindings")}
                value={query}
                onChange={(event) => setQuery(event.target.value)}
              />
            </div>
            <button
              className={`btn btn-secondary btn-small${runningOnly ? " is-active" : ""}`}
              aria-pressed={runningOnly}
              onClick={() => setRunningOnly(!runningOnly)}
            >
              {t("runningOnly")}
            </button>
            <span className="cf-muted cf-list-count">
              {t("bindingCount", { count: filtered.length })}
            </span>
          </>
        )}
        <div className="cf-list-primary-actions">
          <button
            className="btn btn-primary btn-small cf-add-binding"
            onClick={props.onAdd}
            disabled={props.disabled}
          >
            <Plus size={14} />
            {t("namedAdd")}
          </button>
        </div>
      </div>
      {props.profiles.length > 0 ? (
        <>
          <div className="cf-selection-bar">
            <label className="cf-selection-toggle">
              <input
                type="checkbox"
                checked={allVisibleSelected}
                ref={(input) => {
                  if (input)
                    input.indeterminate = selectedVisible.length > 0 && !allVisibleSelected;
                }}
                disabled={props.disabled || filtered.length === 0}
                onChange={(event) => {
                  const next = new Set(selected);
                  for (const profile of filtered) {
                    if (event.target.checked) next.add(profile.id);
                    else next.delete(profile.id);
                  }
                  setSelected(next);
                }}
              />
              {t("selectVisibleBindings")}
            </label>
            {selectedVisible.length > 0 && (
              <>
                <span className="cf-muted">
                  {t("selectedBindings", { count: selectedVisible.length })}
                </span>
                <button
                  type="button"
                  className="btn btn-secondary btn-small"
                  disabled={props.disabled || !props.installed || !startable.length}
                  onClick={() => props.onToggle(startable, true)}
                >
                  <Play size={12} />
                  {t("startSelected")}
                </button>
                <button
                  type="button"
                  className="btn btn-secondary btn-small"
                  disabled={props.disabled || !stoppable.length}
                  onClick={() => props.onToggle(stoppable, false)}
                >
                  <Square size={12} />
                  {t("stopSelected")}
                </button>
              </>
            )}
            {props.operation && (
              <>
                <span role="status" className="cf-muted">
                  {props.operation.total
                    ? t("bindingProgress", props.operation)
                    : t(props.operation.enabled ? "starting" : "stopping")}
                </span>
                <button
                  type="button"
                  className="btn btn-secondary btn-small"
                  disabled={props.operation.cancelling}
                  onClick={props.onCancel}
                >
                  {tc("actions.cancel")}
                </button>
              </>
            )}
          </div>
          <div className="cf-list-columns" aria-hidden="true">
            <span>{t("bindingColumn")}</span>
            <span>{t("routeColumn")}</span>
            <span>{t("actionsColumn")}</span>
          </div>
          <ul className="cf-binding-list">
            {filtered.map((profile) => {
              const active = findNamedTunnel(profile, props.tunnels);
              const isExpanded = expanded === profile.id;
              const isPending = props.pendingIds.includes(profile.id);
              const publicUrl = `https://${normalizePublicHost(profile.hostname)}`;
              const config =
                (profile.authMode || (profile.configPath ? "config" : "token")) === "config";
              return (
                <li key={profile.id} className={`cf-binding${active ? " is-running" : ""}`}>
                  <div className="cf-binding-row">
                    <div className="cf-binding-identity">
                      <div className="cf-binding-title">
                        <input
                          type="checkbox"
                          className="cf-binding-checkbox"
                          aria-label={t("selectBinding", {
                            name: profile.name || profile.hostname,
                          })}
                          checked={selected.has(profile.id)}
                          disabled={props.disabled}
                          onChange={(event) => {
                            const next = new Set(selected);
                            if (event.target.checked) next.add(profile.id);
                            else next.delete(profile.id);
                            setSelected(next);
                          }}
                        />
                        <span className={`cloudflared-dot${active ? " is-on" : ""}`} />
                        <strong title={profile.name || profile.hostname}>
                          {profile.name || profile.hostname}
                        </strong>
                        <span className={`cf-state${active ? " is-on" : ""}`}>
                          {active ? t("domainEnabled") : t("domainDisabled")}
                        </span>
                      </div>
                      <div className="cf-binding-meta">
                        <span>{config ? t("authModeConfig") : t("authModeToken")}</span>
                      </div>
                    </div>
                    <div className="cf-route">
                      <span title={publicUrl}>{normalizePublicHost(profile.hostname)}</span>
                      <ArrowRight size={12} />
                      <span title={profile.localUrl}>{profile.localUrl || "—"}</span>
                    </div>
                    <div className="cf-row-actions">
                      <button
                        className={`btn ${active ? "btn-secondary" : "btn-primary"} btn-small cf-run-button`}
                        disabled={props.disabled || (!active && !props.installed)}
                        onClick={() => props.onToggle([profile], !active)}
                      >
                        {isPending ? (
                          <Loader2 size={13} className="spin" />
                        ) : active ? (
                          <Square size={12} />
                        ) : (
                          <Play size={12} />
                        )}
                        {isPending
                          ? t(active ? "stopping" : "starting")
                          : t(active ? "stop" : "startBinding")}
                      </button>
                      <div className="cf-row-utilities">
                        <button
                          className="btn cloudflared-icon-btn"
                          title={t("openInBrowser")}
                          aria-label={t("openInBrowser")}
                          onClick={() => props.onOpen(publicUrl)}
                        >
                          <ExternalLink size={14} />
                        </button>
                        <button
                          className="btn cloudflared-icon-btn"
                          title={t("copyUrl")}
                          aria-label={t("copyUrl")}
                          onClick={() => props.onCopy(publicUrl)}
                        >
                          <Copy size={14} />
                        </button>
                        <button
                          className={`btn cloudflared-icon-btn${isExpanded ? " is-active" : ""}`}
                          title={t("bindingDetails")}
                          aria-label={`${t("bindingDetails")} · ${profile.name || profile.hostname}`}
                          aria-expanded={isExpanded}
                          aria-controls={`cf-detail-${profile.id}`}
                          onClick={() => setExpanded(isExpanded ? null : profile.id)}
                        >
                          <MoreHorizontal size={16} />
                        </button>
                      </div>
                    </div>
                  </div>
                  {isExpanded && (
                    <div className="cf-binding-details" id={`cf-detail-${profile.id}`}>
                      {config && (
                        <div className="cf-detail-path">
                          <FileCog size={14} />
                          <code>{profile.configPath}</code>
                        </div>
                      )}
                      <p className="cf-muted">{t(config ? "configRouteHint" : "tokenRouteHint")}</p>
                      <div className="cf-detail-actions">
                        <button
                          className="btn btn-secondary btn-small"
                          onClick={() => props.onClone(profile)}
                          disabled={props.disabled}
                        >
                          <CopyPlus size={12} />
                          {t("cloneBinding")}
                        </button>
                        <button
                          className="btn btn-secondary btn-small"
                          onClick={() => props.onEdit(profile)}
                          disabled={props.disabled || !!active}
                          title={active ? t("stopBeforeEdit") : undefined}
                        >
                          <Pencil size={12} />
                          {tc("actions.edit")}
                        </button>
                        {config && (
                          <button
                            className="btn btn-secondary btn-small"
                            onClick={() => props.onSetup(profile)}
                            disabled={props.disabled || !props.installed}
                          >
                            <FileCog size={12} />
                            {t("configureRoute")}
                          </button>
                        )}
                        {active && (
                          <button
                            className="btn btn-secondary btn-small"
                            onClick={() => props.onLogs(active.logId || active.id)}
                          >
                            <Terminal size={12} />
                            {t("viewLogs")}
                          </button>
                        )}
                        <button
                          className="btn btn-secondary btn-small cf-delete"
                          onClick={() => props.onDelete(profile)}
                          disabled={props.disabled}
                        >
                          <Trash2 size={12} />
                          {tc("actions.delete")}
                        </button>
                      </div>
                    </div>
                  )}
                </li>
              );
            })}
          </ul>
          {filtered.length === 0 && (
            <div className="cf-empty">
              <Search size={22} />
              <strong>{t("noBindingsMatch")}</strong>
              <button
                className="btn btn-secondary btn-small"
                onClick={() => {
                  setQuery("");
                  setRunningOnly(false);
                }}
              >
                {t("resetFilters")}
              </button>
            </div>
          )}
        </>
      ) : (
        <div className="cf-empty">
          <Globe size={28} />
          <strong>{t("noBindingsTitle")}</strong>
          <p>{t("noBindingsHint")}</p>
          <button className="btn btn-secondary" onClick={props.onAdd}>
            <Plus size={14} />
            {t("namedAdd")}
          </button>
        </div>
      )}
    </section>
  );
}
