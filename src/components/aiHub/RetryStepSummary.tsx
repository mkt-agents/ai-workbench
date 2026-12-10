import { useTranslation } from "react-i18next";
import type { AiHubRetryInfo } from "../../core/types";

/** New events carry structured fields; historical steps retain their exact recorded reason. */
export default function RetryStepSummary({ retry, summary }: { retry?: AiHubRetryInfo; summary: string }) {
  const { t } = useTranslation("aihub");
  if (!retry) return <>{summary.trim() || t("agent.retryNote")}</>;
  const values = {
    model: retry.model,
    nextModel: retry.nextModel ?? "",
    status: retry.status ?? "",
    attempt: retry.attempt ?? 1,
    max: retry.maxRetries ?? 1,
    seconds: ((retry.waitMs ?? 0) / 1000).toFixed(1),
    tokens: retry.outputTokens ?? "",
  };
  switch (retry.kind) {
    case "http": return <>{t("agent.retryInfo.http", values)}</>;
    case "connection": return <>{t("agent.retryInfo.connection", values)}</>;
    case "fallback": return <>{t("agent.retryInfo.fallback", values)}</>;
    case "stream": return <>{t("agent.retryInfo.stream", values)}</>;
    case "reasoning": return <>{t("agent.retryInfo.reasoning", values)}</>;
    case "empty": return <>{t("agent.retryInfo.empty", values)}</>;
    default: return <>{summary.trim() || t("agent.retryNote")}</>;
  }
}
