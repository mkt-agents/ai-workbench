import Select from "../Select";
import { useEffect, useRef, useState } from "react";
import { ChevronDown, Copy, Download, Search, Terminal, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { formatLogLine, type LogEntry } from "./model";

type Props = {
  open: boolean;
  onToggle: () => void;
  logs: LogEntry[];
  sources: { id: string; tag: string; label: string }[];
  filterId: string;
  onFilter: (id: string) => void;
  onClear: () => void;
  onCopy: (text: string) => void;
  onExport: (logs: LogEntry[]) => void;
};

export default function TunnelLogs(props: Props) {
  const { t } = useTranslation("cloudflared");
  const [query, setQuery] = useState("");
  const [autoScroll, setAutoScroll] = useState(true);
  const logRef = useRef<HTMLPreElement>(null);
  const tag = props.sources.find((source) => source.id === props.filterId)?.tag;
  const visible = props.logs.filter(
    (entry) =>
      (props.filterId === "all" ||
        entry.id === props.filterId ||
        (!entry.id && !!tag && entry.tag === tag)) &&
      formatLogLine(entry).toLowerCase().includes(query.trim().toLowerCase()),
  );
  const content = visible.map(formatLogLine).join("\n");
  useEffect(() => {
    if (props.open && autoScroll && logRef.current)
      logRef.current.scrollTop = logRef.current.scrollHeight;
  }, [content, props.open, autoScroll]);

  return (
    <section className="card cf-logs">
      <button
        className="cf-logs-toggle"
        onClick={props.onToggle}
        aria-expanded={props.open}
        aria-controls="cf-log-content"
      >
        <Terminal size={15} />
        <strong>{t("logsTitle")}</strong>
        <span className="cf-muted">{t("logLineCount", { count: props.logs.length })}</span>
        <ChevronDown size={15} className={props.open ? "cf-rotated" : ""} />
      </button>
      {props.open && (
        <div id="cf-log-content" className="cf-log-content">
          <div className="cf-log-tools">
            <Select
              className="input-field cf-log-source"
              aria-label={t("logSource")}
              value={props.filterId}
              onValueChange={value => props.onFilter(value)}
            >
              <option value="all">{t("allTunnels")}</option>
              {props.sources.map((source) => (
                <option key={source.id} value={source.id}>
                  {source.label}
                </option>
              ))}
            </Select>
            <div className="cf-search">
              <Search size={13} />
              <input
                className="input-field"
                type="search"
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                placeholder={t("logsSearch")}
                aria-label={t("logsSearch")}
              />
            </div>
            <button
              className={`btn btn-secondary btn-small${autoScroll ? " is-active" : ""}`}
              aria-pressed={autoScroll}
              onClick={() => setAutoScroll(!autoScroll)}
            >
              {t("autoScroll")}
            </button>
            <button
              className="btn cloudflared-icon-btn"
              title={t("copyLogs")}
              aria-label={t("copyLogs")}
              disabled={!visible.length}
              onClick={() => props.onCopy(content)}
            >
              <Copy size={13} />
            </button>
            <button
              className="btn cloudflared-icon-btn"
              title={t("exportLogs")}
              aria-label={t("exportLogs")}
              disabled={!visible.length}
              onClick={() => props.onExport(visible)}
            >
              <Download size={13} />
            </button>
            <button
              className="btn cloudflared-icon-btn"
              title={t("clearLogs")}
              aria-label={t("clearLogs")}
              disabled={!props.logs.length}
              onClick={() => {
                props.onClear();
                setQuery("");
              }}
            >
              <Trash2 size={13} />
            </button>
          </div>
          <pre ref={logRef} className={`cf-log-output${visible.length ? "" : " is-empty"}`}>
            {content || t(props.logs.length ? "logsNoMatch" : "noLogsHint")}
          </pre>
          <p className="cf-muted cf-log-footnote">{t("logLimitHint", { count: 400 })}</p>
        </div>
      )}
    </section>
  );
}
