import { useEffect, useRef, useState } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { CheckCircle2, Loader2, Send, TriangleAlert, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { invocations } from "../../core/store/invocations";
import { useInvokeErrorTranslator } from "../../hooks/useInvokeError";
import { reverseDoc, type WebhookService } from "../../lib/reverseDoc";

type Check = { id: string; cancelled: boolean };
type Result = { status: "checking" | "success" | "failed" | "cancelled"; detail?: string };

export default function ReverseDocWebhookField({ projectId, service, inputId, saved, pending, onChange }: {
  projectId: string;
  service: WebhookService;
  inputId: string;
  saved: boolean;
  pending: string | undefined;
  onChange: (value: string | undefined) => void;
}) {
  const { t } = useTranslation("reverseDoc");
  const describeError = useInvokeErrorTranslator();
  const [result, setResult] = useState<Result>();
  const active = useRef<Check | null>(null);
  const channel = t(`webhook.${service}`);
  const removing = saved && pending === "";
  const checking = result?.status === "checking";
  const statusId = `${inputId}-status`;
  const resultId = `${inputId}-result`;

  function stopCheck() {
    const request = active.current;
    if (!request) return;
    request.cancelled = true;
    active.current = null;
    void invocations.invokeCancelRequest(request.id).catch(() => {});
  }

  useEffect(() => stopCheck, []);

  function edit(value: string | undefined) {
    stopCheck();
    setResult(undefined);
    onChange(value);
  }

  async function test() {
    if (active.current || removing || !(pending || saved)) return;
    const request: Check = { id: crypto.randomUUID(), cancelled: false };
    active.current = request;
    setResult({ status: "checking" });
    let unlisten: UnlistenFn | undefined;
    try {
      // The ready event covers cancellation before the backend registers its guard.
      unlisten = await listen<{ requestId: string }>("reverse-doc-webhook-progress", ({ payload }) => {
        if (payload.requestId === request.id && request.cancelled) {
          void invocations.invokeCancelRequest(request.id).catch(() => {});
        }
      });
      if (request.cancelled) return;
      await reverseDoc.testWebhook(projectId, service, pending, request.id);
      if (active.current === request) setResult({ status: "success" });
    } catch (error) {
      if (active.current === request) {
        setResult({ status: "failed", detail: describeError(error) || t("settings.webhookTestFailed") });
      }
    } finally {
      unlisten?.();
      if (active.current === request) active.current = null;
    }
  }

  return (
    <div className="rd-webhook">
      <div className="rd-webhook-label">
        <label htmlFor={inputId}>{channel}</label>
        {saved && (
          <small id={statusId} className="rd-webhook-status" data-removing={removing}>
            {t(removing ? "settings.webhookRemoved" : "settings.webhookSaved")}
          </small>
        )}
      </div>
      <div className="rd-webhook-editor">
        <input
          id={inputId}
          type="password"
          className="input-field rd-code"
          aria-describedby={[saved && statusId, result && resultId].filter(Boolean).join(" ") || undefined}
          autoComplete="new-password"
          value={pending ?? ""}
          placeholder={saved && !removing ? t("settings.webhookReplace") : "https://…"}
          onChange={(event) => edit(event.target.value.trim() || undefined)}
        />
        <div className="rd-webhook-actions">
          {checking ? (
            <button type="button" className="btn btn-secondary btn-small" onClick={() => { stopCheck(); setResult({ status: "cancelled" }); }}>
              <X size={13} />{t("settings.webhookTestCancel")}
            </button>
          ) : (
            <button type="button" className="btn btn-secondary btn-small" disabled={removing || !(pending || saved)} aria-label={t("settings.webhookTestLabel", { channel })} onClick={() => void test()}>
              <Send size={13} />{t("settings.webhookTest")}
            </button>
          )}
          {saved && (
            <button type="button" className="btn btn-secondary btn-small" onClick={() => edit(removing ? undefined : "")}>
              {t(removing ? "action.keepWebhook" : "action.clearWebhook")}
            </button>
          )}
        </div>
        {result && (
          <p id={resultId} className="rd-webhook-result" data-status={result.status} role="status">
            {checking && <Loader2 size={13} className="spin" />}
            {result.status === "success" && <CheckCircle2 size={13} />}
            {result.status === "failed" && <TriangleAlert size={13} />}
            <span>{result.status === "failed" ? result.detail : t(`settings.webhookTest_${result.status}`)}</span>
          </p>
        )}
      </div>
    </div>
  );
}
