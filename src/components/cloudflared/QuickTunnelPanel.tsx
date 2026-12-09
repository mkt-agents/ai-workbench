import {
  ArrowRight,
  AlertTriangle,
  Copy,
  ExternalLink,
  Globe,
  Loader2,
  Play,
  Square,
  Terminal,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import type { TunnelStatus } from "./model";
import { buildLocalUrl, validLocalUrl } from "./model";

type Props = {
  localUrl: string;
  onChange: (value: string) => void;
  recentPorts: number[];
  tunnels: TunnelStatus[];
  busy: boolean;
  installed: boolean;
  pendingAction: string;
  creatingShare: boolean;
  retrySeconds: number;
  retryLabel: string;
  failure: "rateLimited" | "quickProvisioning" | "generic" | null;
  onFixedDomains: () => void;
  onStart: () => void;
  onStop: (id: string) => void;
  onCopy: (value: string) => void;
  onOpen: (value: string) => void;
  onLogs: (id: string) => void;
};

export default function QuickTunnelPanel(props: Props) {
  const { t } = useTranslation("cloudflared");
  const active = props.tunnels.find((tunnel) => tunnel.localUrl === buildLocalUrl(props.localUrl));
  return (
    <section className="card cf-quick-panel" aria-label={t("quickShare")}>
      <div className="cf-section-heading">
        <div>
          <h2>{t("quickShare")}</h2>
          <p>{t("quickShareHint")}</p>
        </div>
        <Globe size={22} className="cf-muted" />
      </div>
      <form
        className="cf-quick-form"
        onSubmit={(event) => {
          event.preventDefault();
          if (
            !props.busy &&
            props.installed &&
            !active &&
            !props.creatingShare &&
            !props.retrySeconds
          )
            props.onStart();
        }}
      >
        <label htmlFor="cf-local-url" className="input-label">
          {t("localUrl")}
        </label>
        <div className="cf-quick-input-row">
          <input
            id="cf-local-url"
            className="input-field"
            value={props.localUrl}
            onChange={(event) => props.onChange(event.target.value)}
            placeholder={t("localUrlPlaceholder")}
            disabled={props.busy}
            onKeyDown={(event) => {
              if (event.key === "Enter" && (event.nativeEvent.isComposing || event.keyCode === 229))
                event.preventDefault();
            }}
          />
          <button
            className="btn btn-primary"
            type="submit"
            disabled={
              props.busy ||
              !props.installed ||
              !!active ||
              props.creatingShare ||
              props.retrySeconds > 0 ||
              !validLocalUrl(props.localUrl)
            }
          >
            {props.creatingShare ? <Loader2 size={14} className="spin" /> : <Play size={14} />}
            {t(
              props.retrySeconds > 0
                ? "quickRetryCountdown"
                : props.creatingShare
                  ? "waitingAddress"
                  : active
                    ? "alreadyRunning"
                    : "createShare",
              { count: props.retryLabel },
            )}
          </button>
        </div>
        {props.recentPorts.length > 0 && (
          <div className="cloudflared-port-chips">
            <span className="cloudflared-port-label">{t("recentPorts")}</span>
            {props.recentPorts.map((port) => (
              <button
                key={port}
                type="button"
                className={`cloudflared-port-chip${buildLocalUrl(props.localUrl) === `http://localhost:${port}` ? " is-active" : ""}`}
                onClick={() => props.onChange(`http://localhost:${port}`)}
                disabled={props.busy}
              >
                :{port}
              </button>
            ))}
          </div>
        )}
        <p className="cf-muted cf-quick-note">{t("shareExpires")}</p>
        {props.failure && (
          <div className="cf-quick-error" role="alert">
            <AlertTriangle size={17} />
            <div>
              <strong>
                {t(props.failure === "rateLimited" ? "quickRateLimitTitle" : "quickFailureTitle")}
              </strong>
              <p>
                {t(
                  props.failure === "rateLimited"
                    ? "quickRateLimitHint"
                    : props.failure === "quickProvisioning"
                      ? "failure.quickProvisioning"
                      : "quickStartDiedHint",
                )}
              </p>
              {props.failure === "rateLimited" && (
                <>
                  <p className="cf-muted">
                    {t(props.retrySeconds > 0 ? "quickRetryProtection" : "quickRetryReady", {
                      count: props.retryLabel,
                    })}
                  </p>
                  <button
                    type="button"
                    className="btn btn-secondary btn-small"
                    onClick={props.onFixedDomains}
                  >
                    {t("useFixedDomain")}
                  </button>
                </>
              )}
            </div>
          </div>
        )}
      </form>
      <div className="cf-quick-results">
        <h3>{t("activeShares", { count: props.tunnels.length })}</h3>
        {props.tunnels.length === 0 ? (
          <div className="cf-empty cf-empty-compact">
            <ArrowRight size={22} />
            <p>{t("noSharesHint")}</p>
          </div>
        ) : (
          <ul className="cf-binding-list">
            {props.tunnels.map((tunnel) => (
              <li className="cf-share" key={tunnel.id}>
                <div className="cf-binding-title">
                  <span className="cloudflared-dot is-on" />
                  <strong>{tunnel.localUrl}</strong>
                  <span className="cf-state is-on">
                    {t(tunnel.publicUrl ? "addressReady" : "waitingAddress")}
                  </span>
                </div>
                <div className="cf-share-url">
                  {tunnel.publicUrl ? (
                    <button className="cf-url-link" onClick={() => props.onOpen(tunnel.publicUrl!)}>
                      {tunnel.publicUrl}
                      <ExternalLink size={12} />
                    </button>
                  ) : (
                    <span className="cf-muted">
                      <Loader2 size={13} className="spin" />
                      {t("waitingUrl")}
                    </span>
                  )}
                </div>
                <div className="cf-detail-actions">
                  <button
                    className="btn btn-primary btn-small"
                    disabled={!tunnel.publicUrl}
                    onClick={() => props.onCopy(tunnel.publicUrl!)}
                  >
                    <Copy size={13} />
                    {t("copyShareUrl")}
                  </button>
                  <button
                    className="btn btn-secondary btn-small"
                    onClick={() => props.onLogs(tunnel.id)}
                  >
                    <Terminal size={13} />
                    {t("viewLogs")}
                  </button>
                  <button
                    className="btn btn-secondary btn-small cf-delete"
                    disabled={props.busy}
                    onClick={() => props.onStop(tunnel.id)}
                  >
                    {props.pendingAction === `stop:${tunnel.id}` ? (
                      <Loader2 size={12} className="spin" />
                    ) : (
                      <Square size={12} />
                    )}
                    {t("stop")}
                  </button>
                </div>
              </li>
            ))}
          </ul>
        )}
      </div>
    </section>
  );
}
