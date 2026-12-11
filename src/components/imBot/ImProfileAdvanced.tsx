import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { RefreshCw, Wrench } from "lucide-react";
import { imApi } from "../../lib/im/api";
import { fetchWecomWorkspaceSyncStatus, setWecomWorkspaceSyncEnabled, type WecomWorkspaceSyncStatus } from "../../lib/wecomChannel";
import { useConfirm } from "../ConfirmModal";
import ImField from "./ImField";

export default function ImProfileAdvanced({ dsh, jobs, onJobsChange, disabled, onBusyChange, onSynced }: { dsh: boolean; jobs: string; onJobsChange: (value: string) => void; disabled: boolean; onBusyChange: (busy: boolean) => void; onSynced: () => void }) {
  const { t } = useTranslation("imBot");
  const confirm = useConfirm();
  const [sync, setSync] = useState<WecomWorkspaceSyncStatus | null>(null);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [busy, setBusy] = useState(false);
  const [jobsTouched, setJobsTouched] = useState(false);
  const invalidJobs = !/^\d+$/.test(jobs) || Number(jobs) < 1 || Number(jobs) > 32;
  useEffect(() => {
    if (!dsh) return;
    let alive = true;
    void fetchWecomWorkspaceSyncStatus().then(value => { if (alive) setSync(value); }, cause => { if (alive) setError(String(cause)); });
    return () => { alive = false; };
  }, [dsh]);
  const maintain = async (kind: "mirror" | "workspace") => {
    if (busy || disabled) return;
    setBusy(true); onBusyChange(true);
    try {
      if (!await confirm({ title: t(kind === "mirror" ? "engine.syncTitle" : "profiles.syncTitle"), message: t(kind === "mirror" ? "engine.syncConfirm" : "profiles.syncConfirm"), icon: "warning" })) return;
      setError(""); setNotice("");
      if (kind === "mirror") { const result = await imApi.dshSync(); setNotice(result.warning || t("profiles.synced")); onSynced(); }
      else { const result = await setWecomWorkspaceSyncEnabled(!sync?.installed); setSync(result); setNotice(result.detail || t(result.active ? "profiles.syncActive" : "profiles.syncRestart")); }
    } catch (cause) { setError(String(cause)); }
    finally { setBusy(false); onBusyChange(false); }
  };
  return <div className="ip-section-stack">
    <ImField label={t("profiles.maxJobs")} hint={t("profiles.maxJobsHint")}><input name="maxJobs" aria-label={t("profiles.maxJobs")} aria-invalid={jobsTouched && invalidJobs} type="number" min={1} max={32} step={1} className="input-field" value={jobs} disabled={disabled || busy} onBlur={() => setJobsTouched(true)} onChange={event => onJobsChange(event.target.value)} />{jobsTouched && invalidJobs ? <span className="im-danger">{t("workbench.jobsInvalid")}</span> : null}</ImField>
    {dsh ? <section className="ip-maintenance"><header><Wrench size={17} /><div><h3>{t("workbench.maintenance")}</h3><p>{t("workbench.immediate")}</p></div><span className="ip-scope-tag">{t("workbench.global")}</span></header>
      <div className="ip-maintenance-row"><div><strong>{t("profiles.syncDsh")}</strong><p>{t("workbench.mirrorHint")}</p></div><button type="button" className="btn btn-secondary" disabled={disabled || busy} onClick={() => void maintain("mirror")}><RefreshCw size={13} className={busy ? "spin" : ""} />{t("workbench.syncNow")}</button></div>
      <div className="ip-maintenance-row"><div><strong>{t("profiles.workspaceSync")}</strong><p>{t("profiles.workspaceSyncHint")}</p><small>{sync ? t(sync.installed ? sync.active ? "profiles.syncActive" : "profiles.syncRestart" : "workbench.syncOff") : t("loading")}</small></div><label className="toggle"><input aria-label={t("profiles.workspaceSync")} type="checkbox" checked={sync?.installed ?? false} disabled={!sync || disabled || busy} onChange={() => void maintain("workspace")} /><span className="toggle-slider" /></label></div>
      {error ? <p className="im-alert" role="alert">{error}</p> : null}{notice ? <p className="ip-notice" role="status">{notice}</p> : null}
    </section> : null}
  </div>;
}
