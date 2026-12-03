import { Activity, ArrowRight, Gauge } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { WecomStatus } from "../lib/wecomChannel";
import { reportedCount } from "./wecomBotView";

type Props = {
  status: WecomStatus | null;
  onOpenRequest: (requestId: string) => void;
};

/** The three latest snapshots can cover different requests. Keep each ID with its own measurements. */
export default function WecomChannelSnapshot({ status, onOpenRequest }: Props) {
  const { t } = useTranslation("settings");
  const performance = status?.lastPerformance;
  const investigation = status?.lastInvestigation;
  const crossQuery = status?.lastCrossQuery;
  if (!performance && !investigation && !crossQuery) return null;

  const notReported = t("wecom.diag.notReported");
  const count = (value?: number | null) => reportedCount(value, notReported);
  const reportedMs = (value?: number | null) => typeof value === "number" && Number.isFinite(value) && value >= 0
    ? `${value} ms`
    : notReported;
  const phaseLabel = (phase: string) => phase
    ? t(`wecom.diag.phases.${phase}`, { defaultValue: phase })
    : notReported;
  const reportedEffort = (value?: string | null) => !value || value === "default"
    ? t("wecom.diag.effortDefault")
    : value;
  const performanceSummary = performance?.summary?.requestId === performance?.requestId
    ? performance?.summary
    : null;
  const decisionGaps = Array.isArray(investigation?.decisionGaps)
    && investigation.decisionGaps.every((gap) => typeof gap === "string")
    ? investigation.decisionGaps
    : null;

  const requestButton = (requestId?: string) => requestId?.trim() ? (
    <button type="button" className="wecom-session-action" onClick={() => onOpenRequest(requestId)}>
      {t("wecom.diag.requests.select")} <code>{requestId}</code> <ArrowRight size={12} aria-hidden />
    </button>
  ) : null;

  return (
    <section className="wecom-channel-card wecom-channel-snapshot" aria-label={t("wecom.channelSnapshots")}>
      <div className="wecom-diag-head-main">
        <span className="wecom-diag-icon" aria-hidden><Gauge size={13} /></span>
        <h3>{t("wecom.channelSnapshots")}</h3>
      </div>
      <p className="setting-hint">{t("wecom.diag.snapshotHint")}</p>
      {performance && <div className="wecom-channel-snapshot-entry">
        <div className="wecom-channel-snapshot-head">
          <h4>{t("wecom.diag.performance")}</h4>
          {requestButton(performance.requestId)}
        </div>
        <div className="wecom-diag-strip">
          <span className="wecom-chip">{t("wecom.diag.lastPhase", { phase: phaseLabel(performance.phase) })}</span>
          <span className="wecom-chip">{t(performance.phase === "total" ? "wecom.diag.totalElapsed" : "wecom.diag.phaseElapsed", {
            duration: reportedMs(performance.elapsedMs),
          })}</span>
          <span className="wecom-chip">{t("wecom.diag.firstEvent", { duration: reportedMs(performance.firstEventMs) })}</span>
          <span className="wecom-chip">{t("wecom.diag.inputChars", { countText: count(performance.inputChars) })}</span>
          <span className="wecom-chip">{t("wecom.diag.outputChars", { countText: count(performance.outputChars) })}</span>
          <span className="wecom-chip">{t("wecom.diag.toolEvents", { countText: count(performance.toolEvents) })}</span>
        </div>
        {performanceSummary ? (
          <details className="wecom-hint wecom-diag-phases" key={performanceSummary.requestId}>
            <summary>{t("wecom.diag.phaseTable")}</summary>
            <div className="wecom-diag-detail">
              <p className="setting-hint">{t("wecom.diag.phaseTableHint")}</p>
              <div className="wecom-diag-strip">
                <span className="wecom-chip">{t("wecom.diag.totalElapsed", { duration: reportedMs(performanceSummary.totalMs) })}</span>
                <span className="wecom-chip">{t("wecom.diag.queueElapsed", { duration: reportedMs(performanceSummary.queueMs) })}</span>
                <span className="wecom-chip">{t("wecom.diag.elapsedWithQueue", { duration: reportedMs(performanceSummary.elapsedWithQueueMs) })}</span>
                <span className="wecom-chip">{t("wecom.diag.sessionAction", {
                  action: performanceSummary.sessionAction
                    ? t(`wecom.diag.sessionActions.${performanceSummary.sessionAction}`, { defaultValue: performanceSummary.sessionAction })
                    : notReported,
                })}</span>
              </div>
              <p className="setting-hint">{t("wecom.diag.modelReported", { model: performanceSummary.model || notReported, effort: reportedEffort(performanceSummary.effort) })}</p>
              {Array.isArray(performanceSummary.phases) && performanceSummary.phases.length > 0 ? (
                <div className="wecom-diag-tablebox" tabIndex={0} role="region" aria-label={t("wecom.diag.phaseTable")}>
                  <table className="wecom-diag-table">
                    <thead><tr>
                      {(["phase", "elapsed", "calls", "input", "output", "tools", "first"] as const).map((column) => (
                        <th scope="col" key={column}>{t(`wecom.diag.columns.${column}`)}</th>
                      ))}
                    </tr></thead>
                    <tbody>{performanceSummary.phases.map((row, index) => (
                      <tr key={`${row.phase}-${index}`} className={row.phase === "total" ? "is-total" : undefined}>
                        <th scope="row">{phaseLabel(row.phase)} <code>{row.phase}</code></th>
                        <td>{reportedMs(row.elapsedMs)}</td>
                        <td>{count(row.calls)}</td>
                        <td>{count(row.inputChars)}</td>
                        <td>{count(row.outputChars)}</td>
                        <td>{count(row.toolEvents)}</td>
                        <td>{reportedMs(row.firstEventMs)}</td>
                      </tr>
                    ))}</tbody>
                  </table>
                </div>
              ) : <p className="setting-hint">{notReported}</p>}
              <p className="setting-hint">{t("wecom.diag.validationFailures", {
                countText: typeof performanceSummary.validationFailureCount === "number"
                  && Number.isFinite(performanceSummary.validationFailureCount) && performanceSummary.validationFailureCount >= 0
                  ? count(performanceSummary.validationFailureCount)
                  : t("wecom.diag.validationNotReported"),
              })}</p>
              {performanceSummary.validationFailures?.map((failure, index) => (
                <p className="setting-hint" key={`${index}-${failure}`}>{failure}</p>
              ))}
            </div>
          </details>
        ) : null}
        <details className="wecom-hint wecom-diag-notes">
          <summary>{t("wecom.hintMore")}</summary>
          <p className="setting-hint">{t("wecom.diag.performanceHint")}</p>
        </details>
      </div>}
      {investigation && <div className="wecom-channel-snapshot-entry">
        <div className="wecom-channel-snapshot-head">
          <h4>{t("wecom.diag.factTroubleshoot")}</h4>
          {requestButton(investigation.requestId)}
        </div>
        <div className="wecom-diag-strip">
          <span className={`wecom-status-pill${["source_error", "source_failed", "error"].includes(investigation.status) ? " is-error" : ""}`}>
            <i className="wecom-status-dot" aria-hidden />
            {t(`wecom.diag.investigationState.${investigation.status}`, { defaultValue: investigation.status })}
          </span>
          <span className="wecom-chip">{t("wecom.diag.actualRequests", { countText: count(investigation.requestCount) })}</span>
          <span className="wecom-chip">{t("wecom.diag.cacheHits", { countText: count(investigation.cacheHits) })}</span>
          <span className="wecom-chip">{t("wecom.diag.evidenceCount", { countText: count(investigation.evidenceCount) })}</span>
        </div>
        <details className="wecom-hint wecom-diag-notes">
          <summary>{t("wecom.hintMore")}</summary>
          <div className="wecom-diag-strip">
            <span className="wecom-chip">{t("wecom.diag.warnCount", { countText: count(investigation.warnCount) })}</span>
            <span className="wecom-chip">{t("wecom.diag.truncatedCount", { countText: count(investigation.truncatedCount) })}</span>
            <span className="wecom-chip">{t("wecom.diag.incompletePages", { countText: count(investigation.incompletePages) })}</span>
            <span className="wecom-chip">{t("wecom.diag.source", {
              state: typeof investigation.sourceReady === "boolean"
                ? t(investigation.sourceReady ? "wecom.diag.sourceReady" : "wecom.diag.sourceNotReady")
                : notReported,
            })}</span>
          </div>
          {investigation.detail && <p className="setting-hint">{investigation.detail}</p>}
          {investigation.clarification && <p className="setting-hint">{investigation.clarification}</p>}
          <p className="setting-hint">{t("wecom.diag.decisionGaps", { countText: count(decisionGaps?.length) })}</p>
          {decisionGaps?.map((gap, index) => <p className="setting-hint" key={`${index}-${gap}`}>{gap}</p>)}
          <p className="setting-hint">{t("wecom.diag.countHint")}</p>
          <p className="setting-hint">{t("wecom.diag.cacheHitsHint")}</p>
        </details>
      </div>}
      {crossQuery && <div className="wecom-channel-snapshot-entry">
        <div className="wecom-channel-snapshot-head">
          <h4><Activity size={12} aria-hidden /> {t("wecom.diag.factCrossQuery")}</h4>
          {requestButton(crossQuery.requestId)}
        </div>
        <div className="wecom-diag-strip">
          <span className="wecom-chip">{t("wecom.diag.crossDocs", { countText: count(crossQuery.docHits) })}</span>
          <span className="wecom-chip">{t("wecom.diag.crossCode", { countText: count(crossQuery.codeHits) })}</span>
          <span className="wecom-chip">{t("wecom.diag.crossLogs", { countText: count(crossQuery.logHits) })}</span>
          {crossQuery.engine && <span className="wecom-chip" title={crossQuery.summary}>{crossQuery.engine}</span>}
        </div>
      </div>}
    </section>
  );
}
