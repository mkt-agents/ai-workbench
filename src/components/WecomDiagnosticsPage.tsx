import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, Copy, MessagesSquare, Terminal } from "lucide-react";
import { useGlobalStore } from "../core/store";
import {
  fetchWecomLog,
  fetchWecomSessionLogPage,
  type WecomSessionLogPage,
  type WecomStatus,
  type WecomDiagnosticFilter,
} from "../lib/wecomChannel";
import WecomRequestDiagnostics from "./WecomRequestDiagnostics";

/** 会话日志时间戳（带偏移的 ISO）→ 本机简写：10-28 11:31。 */
function fmtTs(raw: string): string {
  const d = new Date(raw);
  if (Number.isNaN(d.getTime())) return raw;
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** 会话折叠态的一行摘要：取首条有效内容，去掉 markdown 标题井号。 */
function peekLine(text: string): string {
  const line = text
    .split(/\r?\n/)
    .map((s) => s.trim())
    .find(Boolean);
  return (line ?? "").replace(/^#+\s*/, "").slice(0, 160);
}

/**
 * 会话正文的「复制全文」按钮。
 *
 * 旁证里的答案常带 JSON / 表格，直接框选复制会带上折行和滚动条残留；
 * 这里一次性把原文交给系统剪贴板。失败也要说出来（剪贴板可能因焦点
 * 丢失或被策略限制而失败），否则按钮看起来像点坏了。
 */
function SessionCopy({ text }: { text: string }) {
  const { t } = useTranslation("settings");
  const copyToClipboard = useGlobalStore((s) => s.invokeCopyToClipboard);
  const [feedback, setFeedback] = useState<"idle" | "copied" | "failed">("idle");
  const timer = useRef<number | undefined>(undefined);

  useEffect(() => () => window.clearTimeout(timer.current), []);

  const copy = async () => {
    if (!text) return;
    let next: "copied" | "failed" = "copied";
    try {
      await copyToClipboard(text);
    } catch {
      next = "failed";
    }
    window.clearTimeout(timer.current);
    setFeedback(next);
    timer.current = window.setTimeout(() => setFeedback("idle"), next === "failed" ? 2500 : 1500);
  };

  const label = feedback === "copied"
    ? t("wecom.diag.sessionCopied")
    : feedback === "failed"
      ? t("wecom.diag.sessionCopyFailed")
      : t("wecom.diag.sessionCopy");

  return (
    <button
      type="button"
      className={`wecom-session-copy${feedback === "copied" ? " is-copied" : ""}${feedback === "failed" ? " is-failed" : ""}`}
      onClick={() => void copy()}
      title={label}
      aria-label={label}
    >
      {feedback === "copied" ? <Check size={12} aria-hidden /> : <Copy size={12} aria-hidden />}
      <span>{label}</span>
    </button>
  );
}

/**
 * 运行诊断（全通道）。
 *
 * 请求事件、通道日志、会话旁证都是进程级共享数据——所有机器人写进同一份
 * 环形文件，事件本身不区分归属。所以这一页挂在「通道汇总」下，而不是某台
 * 机器人的页签里；页面里不再出现「这是哪台机器人」的错觉。
 */
export type WecomDiagnosticView = "requests" | "logs";

type Props = {
  scope?: Pick<WecomDiagnosticFilter,"channel"|"accountId"|"profileId">;
  status: WecomStatus | null;
  view: WecomDiagnosticView | null;
  tabsId: string;
  requestSelection: { requestId: string; revision: number } | null;
  onOpenRequest: (requestId: string) => void;
};

export default function WecomDiagnosticsPage({ status, view, tabsId, requestSelection, onOpenRequest, scope }: Props) {
  const { t } = useTranslation("settings");
  const requestsPanel = useRef<HTMLDivElement>(null);
  const [logTab, setLogTab] = useState<"session" | "channel">("session");
  const [logText, setLogText] = useState("");
  const [logBusy, setLogBusy] = useState(false);
  const [sessionPage, setSessionPage] = useState<WecomSessionLogPage | null>(null);
  const sessionLog = sessionPage?.entries ?? [];
  const [sessionError, setSessionError] = useState(false);
  const [sessionBusy, setSessionBusy] = useState(false);
  const mounted = useRef(true);
  const logGeneration = useRef(0);
  const sessionGeneration = useRef(0);
  const loadedLogs = useRef(new Set<"channel" | "session">());

  useEffect(() => {
    mounted.current = true;
    // 卸载只翻 mounted，不作废在途请求：StrictMode 双挂载（mount → cleanup → 重跑）
    // 会把 generation 顶高一次，而「只拉一次」的旗标又拦住了重发，
    // 回包就会被 generation 拦下、busy 永远不复位（日志卡空白转圈）。
    // 卸载后再 setState 是 React 18 的无害空操作，删掉作废即可。
    return () => {
      mounted.current = false;
    };
  }, []);

  const loadLog = useCallback(async () => {
    const version = ++logGeneration.current;
    setLogBusy(true);
    try {
      const text = await fetchWecomLog(200);
      if (mounted.current && version === logGeneration.current) setLogText(text);
    } catch (e) {
      if (mounted.current && version === logGeneration.current) setLogText(String(e));
    } finally {
      if (mounted.current && version === logGeneration.current) setLogBusy(false);
    }
  }, []);

  const loadSessionLog = useCallback(async () => {
    const version = ++sessionGeneration.current;
    setSessionBusy(true);
    setSessionError(false);
    try {
      const page = await fetchWecomSessionLogPage(30);
      if (mounted.current && version === sessionGeneration.current) setSessionPage(page);
    } catch {
      if (mounted.current && version === sessionGeneration.current) setSessionError(true);
    } finally {
      if (mounted.current && version === sessionGeneration.current) setSessionBusy(false);
    }
  }, []);

  useEffect(() => {
    if (view !== "logs" || loadedLogs.current.has(logTab)) return;
    loadedLogs.current.add(logTab);
    void (logTab === "channel" ? loadLog() : loadSessionLog());
  }, [view, logTab, loadLog, loadSessionLog]);

  useEffect(() => {
    if (!requestSelection) return;
    const panel = requestsPanel.current;
    if (!panel) return;
    panel.scrollTop = 0;
    panel.focus();
  }, [requestSelection]);

  return (
    <>
      <div className="wecom-channel-pane" id={`${tabsId}-requests-panel`} role="tabpanel"
        aria-labelledby={`${tabsId}-requests-tab`} hidden={view !== "requests"} tabIndex={0} ref={requestsPanel}>
        <WecomRequestDiagnostics key={`${scope?.channel}:${scope?.accountId}:${scope?.profileId}`} selection={requestSelection} scope={scope} />
      </div>
      <div className="wecom-channel-pane" id={`${tabsId}-logs-panel`} role="tabpanel"
        aria-labelledby={`${tabsId}-logs-tab`} hidden={view !== "logs"} tabIndex={0}>
      <section className="wecom-diag-block wecom-diag-workspace wecom-diag-logs">
        <div className="wecom-diag-head">
          <div className="wecom-log-tabs" role="tablist" aria-label={t("wecom.diag.rawLogs")}>
            <button
              type="button"
              role="tab"
              aria-selected={logTab === "session"}
              className={`wecom-log-tab${logTab === "session" ? " is-active" : ""}`}
              onClick={() => setLogTab("session")}
            >
              <MessagesSquare size={13} aria-hidden />
              {t("wecom.diag.sessionLog")}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={logTab === "channel"}
              className={`wecom-log-tab${logTab === "channel" ? " is-active" : ""}`}
              onClick={() => setLogTab("channel")}
            >
              <Terminal size={13} aria-hidden />
              {t("wecom.diag.channelLog")}
            </button>
          </div>
          <button
            type="button"
            className="btn btn-secondary btn-small"
            disabled={logTab === "channel" ? logBusy : sessionBusy}
            onClick={() => void (logTab === "channel" ? loadLog() : loadSessionLog())}
          >
            {t("wecom.diag.refresh")}
          </button>
        </div>
        {logTab === "channel" ? (
          <>
            {status && <p className="setting-hint" title={t("wecom.diag.instanceHint")}>
              {t("wecom.diag.instance", {
                pid: status.processId ?? t("wecom.diag.notReported"),
                build: status.buildLabel || t("wecom.diag.notReported"),
              })}
            </p>}
            {status?.lastError && <p className="wecom-hero-error" title={status.lastError}>
              {t("wecom.diag.lastError", { error: status.lastError })}
            </p>}
            <p className="setting-hint">{t("wecom.diag.logHint")}</p>
            <pre className="wecom-diag-log" aria-label={t("wecom.diag.channelLog")} tabIndex={0}>{logText || (logBusy ? "…" : t("wecom.diag.empty"))}</pre>
          </>
        ) : (
          <>
            <p className="setting-hint">{t("wecom.diag.sessionHint")}</p>
            {/* 会话旁证同样套一张结果卡：和请求事件、日志块的边框对齐，不再是一列浮在底色上的行 */}
            <div className="wecom-diag-result">
              {sessionError ? <p className="setting-hint" role="alert">{t("wecom.diag.sessionReadFailed")}</p> : null}
              {sessionPage ? <>
                <div className="wecom-diag-strip">
                  <span className="wecom-chip">{t("wecom.diag.sessionCoverage", {
                    count: sessionPage.entries.length, bytes: sessionPage.scannedBytes.toLocaleString(),
                  })}</span>
                </div>
                {sessionPage.partial ? <p className="wecom-diag-warn" role="status">{t("wecom.diag.sessionPartial")}</p> : null}
                {sessionPage.readErrors.length > 0 ? <details className="wecom-hint">
                  <summary>{t("wecom.diag.sessionReadErrors", { count: sessionPage.readErrors.length })}</summary>
                  {sessionPage.readErrors.map((code, index) => <p className="setting-hint" key={`${index}-${code}`}><code>{code}</code></p>)}
                </details> : null}
              </> : null}
              {sessionLog.length === 0 ? (
                !sessionError ? <p className="setting-hint">{sessionBusy ? "…" : t("wecom.diag.empty")}</p> : null
              ) : (
                <ul className="wecom-diag-sessions" aria-label={t("wecom.diag.sessionLog")} tabIndex={0}>
                  {sessionLog.map((entry, i) => (
                    <li key={`${entry.session}-${entry.ts}-${i}`}>
                      <details className="wecom-session">
                        <summary>
                          <span className="wecom-diag-ts">{fmtTs(entry.ts)}</span>
                          <span className="wecom-diag-u">{entry.user}</span>
                          <span className="wecom-session-peek">{peekLine(entry.assistant)}</span>
                        </summary>
                        {/* 复制全文放在正文顶上、靠右：不压在文字上，也不挤折行 */}
                        <div className="wecom-session-tools">
                          <SessionCopy text={entry.assistant} />
                        </div>
                        <p className="wecom-session-full">{entry.assistant}</p>
                      </details>
                      {entry.requestId ? (
                        <button type="button" className="wecom-session-action"
                          onClick={() => entry.requestId && onOpenRequest(entry.requestId)}>
                          {t("wecom.diag.requests.select")} <code>{entry.requestId}</code>
                        </button>
                      ) : null}
                    </li>
                  ))}
                </ul>
              )}
            </div>
          </>
        )}
      </section>
      </div>
    </>
  );
}
