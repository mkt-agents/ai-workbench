import { Activity, ChevronRight, RotateCw, Server, Terminal } from "lucide-react";
import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import type { WecomBotProfile } from "../core/types";
import type { WecomBotRuntimeStatus, WecomStatus } from "../lib/wecomChannel";
import { wecomBotLabel } from "../lib/wecomBots";
import WecomDiagnosticsPage, { type WecomDiagnosticView } from "./WecomDiagnosticsPage";
import WecomChannelSnapshot from "./WecomChannelSnapshot";
import {
  fmtWecomDuration,
  maskWecomBotId,
  reportedCount,
  wecomStatusClass,
} from "./wecomBotView";

export type WecomChannelPageProps = {
  /** 已接入的机器人（含停用的，停用那台只有配置没有运行态） */
  bots: WecomBotProfile[];
  runtimeByBotId: Record<string, WecomBotRuntimeStatus | undefined>;
  status: WecomStatus | null;
  busy: boolean;
  restarting: boolean;
  onRestart: () => void;
  /** 点对照表里的一行 → 切到这台机器人的配置页 */
  onOpenBot: (id: string) => void;
};

const CHANNEL_TABS = [
  { id: "overview", label: "wecom.channelOverview", icon: Server },
  { id: "requests", label: "wecom.channelRequests", icon: Activity },
  { id: "logs", label: "wecom.channelLogs", icon: Terminal },
] as const;

/**
 * 通道汇总（全部机器人）。
 *
 * 和单台配置彻底分开：这里只出现「所有机器人合起来才成立」的数字——
 * 在线数、并发合计、共享任务合计；概览有数据时显示最近快照。
 * 单台信息一律回左栏点机器人看，避免再把汇总当成本机配置。
 */
export default function WecomChannelPage({
  bots,
  runtimeByBotId,
  status,
  busy,
  restarting,
  onRestart,
  onOpenBot,
}: WecomChannelPageProps) {
  const { t } = useTranslation("settings");
  const [tab, setTab] = useState<"overview" | WecomDiagnosticView>("overview");
  const [requestSelection, setRequestSelection] = useState<{ requestId: string; revision: number } | null>(null);
  const openRequest = (requestId: string) => {
    setRequestSelection((previous) => ({ requestId, revision: (previous?.revision ?? 0) + 1 }));
    setTab("requests");
  };
  const tabsId = useId();
  const notReported = t("wecom.diag.notReported");
  const online = status?.botsOnline ?? 0;
  const total = status?.botsTotal ?? bots.filter((bot) => bot.enabled).length;

  const kpis = [
    {
      id: "online",
      label: t("wecom.kpi.online"),
      value: `${online} / ${total}`,
      accent: online > 0,
    },
    {
      id: "active",
      label: t("wecom.kpi.active"),
      value: reportedCount(status?.activeJobs, notReported),
    },
    {
      id: "max",
      label: t("wecom.kpi.max"),
      value: reportedCount(status?.maxJobs, notReported),
    },
    {
      id: "waiting",
      label: t("wecom.kpi.waiting"),
      value: reportedCount(status?.waitingJobs, notReported),
    },
    {
      id: "shared",
      label: t("wecom.kpi.shared"),
      value: reportedCount(status?.sharedTasks, notReported),
    },
  ];

  return (
    <div className="wecom-channel-page">
      <header className="wecom-channel-head">
        <span className="wecom-block-icon" aria-hidden>
          <Server size={14} />
        </span>
        <h2 className="wecom-channel-title">{t("wecom.channelPage")}</h2>
        <span className="wecom-global-tag">{t("wecom.scopeAll")}</span>
        <div className="wecom-channel-actions">
          <button
            type="button"
            className="btn btn-secondary btn-small"
            disabled={busy || !bots.some((bot) => bot.enabled)}
            onClick={onRestart}
          >
            <RotateCw size={13} className={restarting ? "spin" : undefined} aria-hidden />
            {t(restarting ? "wecom.diag.restartingAll" : "wecom.diag.restartAll")}
          </button>
        </div>
        <div className="wecom-channel-tabs-row">
          <div className="wecom-channel-tabs" role="tablist" aria-label={t("wecom.channelPage")}>
            {CHANNEL_TABS.map(({ id, label, icon: Icon }, index) => (
              <button
                key={id}
                id={`${tabsId}-${id}-tab`}
                type="button"
                role="tab"
                aria-controls={`${tabsId}-${id}-panel`}
                aria-selected={tab === id}
                tabIndex={tab === id ? 0 : -1}
                className={`wecom-log-tab${tab === id ? " is-active" : ""}`}
                onClick={() => setTab(id)}
                onKeyDown={(event) => {
                  const count = CHANNEL_TABS.length;
                  let next: number;
                  switch (event.key) {
                    case "ArrowRight": next = (index + 1) % count; break;
                    case "ArrowLeft": next = (index + count - 1) % count; break;
                    case "Home": next = 0; break;
                    case "End": next = count - 1; break;
                    default: return;
                  }
                  event.preventDefault();
                  const nextId = CHANNEL_TABS[next].id;
                  setTab(nextId);
                  event.currentTarget.parentElement?.querySelectorAll("button")[next]?.focus();
                }}
              >
                <Icon size={14} aria-hidden />
                {t(label)}
              </button>
            ))}
          </div>
        </div>
      </header>

      <div className="wecom-channel-pane" id={`${tabsId}-overview-panel`} role="tabpanel"
        aria-labelledby={`${tabsId}-overview-tab`} tabIndex={0} hidden={tab !== "overview"}>
          <div className="wecom-kpi-grid">
        {kpis.map((kpi) => (
          <div key={kpi.id} className={`wecom-kpi${kpi.accent ? " is-accent" : ""}`}>
            <span className="wecom-kpi-value">{kpi.value}</span>
            <span className="wecom-kpi-label">{kpi.label}</span>
          </div>
        ))}
      </div>

      <section className="wecom-channel-card">
        <div className="wecom-diag-head">
          <div className="wecom-diag-head-main">
            <span className="wecom-diag-icon" aria-hidden>
              <Activity size={13} />
            </span>
            <span>{t("wecom.botTableTitle")}</span>
          </div>
        </div>
        {bots.length === 0 ? (
          <p className="setting-hint">{t("wecom.botTableEmpty")}</p>
        ) : (
          <div className="wecom-channel-table-wrap" tabIndex={0} role="region" aria-label={t("wecom.botTableTitle")}>
            <table className="wecom-channel-table">
              <thead>
                <tr>
                  <th>{t("wecom.colBot")}</th>
                  <th>{t("wecom.colState")}</th>
                  <th>{t("wecom.colEngine")}</th>
                  <th>{t("wecom.colUptime")}</th>
                  <th>{t("wecom.colLoad")}</th>
                  <th>{t("wecom.colShared")}</th>
                </tr>
              </thead>
              <tbody>
                {bots.map((bot) => {
                  const runtime = bot.botId ? runtimeByBotId[bot.botId] : undefined;
                  const state = bot.enabled ? runtime?.state : undefined;
                  const stateText = !bot.enabled
                    ? t("wecom.sectionOff")
                    : runtime?.state === "connected"
                      ? t("wecom.railOnline")
                      : runtime?.state
                        ? t(`wecom.state.${runtime.state}`, { defaultValue: runtime.state })
                        : t("wecom.railWaiting");
                  const uptime = fmtWecomDuration(runtime?.connectedMs);
                  return (
                    <tr key={bot.id}>
                      <td>
                        <button
                          type="button"
                          className="wecom-channel-bot-link"
                          title={runtime?.lastError || t("wecom.colOpen")}
                          onClick={() => onOpenBot(bot.id)}
                        >
                          <span>{wecomBotLabel(bot, t("wecom.botUntitled"))}</span>
                          <span className="mono">{maskWecomBotId(bot.botId)}</span>
                          <ChevronRight size={13} aria-hidden />
                        </button>
                      </td>
                      <td>
                        <span className={`wecom-status-pill ${wecomStatusClass(state)}`}>
                          <i className="wecom-status-dot" aria-hidden />
                          {stateText}
                        </span>
                      </td>
                      <td>
                        {(runtime?.engine ?? bot.engine) === "dsh"
                          ? t("wecom.engineDsh")
                          : t("wecom.engineTianji")}
                      </td>
                      <td className="tabular-nums">{uptime || notReported}</td>
                      <td className="tabular-nums">
                        {bot.enabled
                          ? `${reportedCount(runtime?.activeJobs, notReported)} / ${reportedCount(
                              runtime?.maxJobs,
                              notReported,
                            )}`
                          : notReported}
                      </td>
                      <td className="tabular-nums">
                        {bot.enabled ? reportedCount(runtime?.sharedTasks, notReported) : notReported}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </section>
        <WecomChannelSnapshot status={status} onOpenRequest={openRequest} />
      </div>
      <WecomDiagnosticsPage
        status={status}
        view={tab === "overview" ? null : tab}
        tabsId={tabsId}
        requestSelection={requestSelection}
        onOpenRequest={openRequest}
      />
    </div>
  );
}
