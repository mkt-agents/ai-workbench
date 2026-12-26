import { FolderOpen, PackagePlus } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useGlobalStore } from "../../core/store";
import { capabilityApi } from "../../lib/capabilities/api";
import type { SkillPackagePreview } from "../../lib/capabilities/types";

interface Props {
  revision: number;
  disabled: boolean;
  onInstall: (preview: SkillPackagePreview, revision: number) => Promise<void>;
  onDirtyChange: (dirty: boolean) => void;
  onBusyChange: (busy: boolean) => void;
}

export default function CapabilitySkillPackageImport({ revision, disabled, onInstall, onDirtyChange, onBusyChange }: Props) {
  const { t } = useTranslation("capabilities");
  const pickDirectory = useGlobalStore(state => state.invokePickDirectory);
  const [pending, setPending] = useState<{ preview: SkillPackagePreview; revision: number } | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [confirmed, setConfirmed] = useState(false);
  const [sourcePath, setSourcePath] = useState("");
  const callback = useRef({ onDirtyChange, onBusyChange });
  callback.current = { onDirtyChange, onBusyChange };
  useEffect(() => { callback.current.onDirtyChange(!!pending || !!sourcePath.trim()); }, [pending, sourcePath]);
  useEffect(() => () => { callback.current.onDirtyChange(false); callback.current.onBusyChange(false); }, []);

  const run = async (action: () => Promise<void>) => {
    callback.current.onBusyChange(true);
    setBusy(true);
    setError("");
    try { await action(); }
    catch (cause) { setError(String(cause)); }
    finally { setBusy(false); callback.current.onBusyChange(false); }
  };

  const scan = async (path: string) => {
    setPending(null);
    setConfirmed(false);
    const preview = await capabilityApi.previewSkillPackage(path);
    setPending({ preview, revision });
  };
  const locked = disabled || busy;
  const conflicts = pending?.preview.skills.some(skill => skill.conflict) ?? false;
  const stale = !!pending && pending.revision !== revision;

  return <div className="cap-detail">
    <header className="cap-detail-header">
      <div className="cap-detail-icon is-skill"><PackagePlus size={21} aria-hidden="true" /></div>
      <div className="cap-detail-heading"><h2>{t("package.importTitle")}</h2><p>{t("package.importHint")}</p></div>
    </header>
    <div className="cap-detail-body cap-package-body">
      <div className="cap-detail-section">
        <label htmlFor="cap-package-import-path">{t("package.folder")}</label>
        <div className="cap-package-actions">
          <button type="button" className="btn btn-secondary btn-small" disabled={locked} onClick={() => void run(async () => {
            setSourcePath("builtin:b1"); await scan("builtin:b1");
          })}>{t("package.builtinB1")}</button>
          <input id="cap-package-import-path" className="input-field cap-detail-code" value={sourcePath} disabled={locked} onChange={event => {
            setSourcePath(event.target.value);
            setPending(null);
            setConfirmed(false);
            setError("");
          }} />
          <button type="button" className="btn btn-secondary btn-small" disabled={locked} onClick={() => void run(async () => {
            const path = await pickDirectory();
            if (path) { setSourcePath(path); await scan(path); }
          })}><FolderOpen size={15} />{t("package.browse")}</button>
          <button type="button" className="btn btn-secondary btn-small" disabled={locked || !sourcePath.trim()} onClick={() => void run(() => scan(sourcePath.trim()))}>{t("package.scan")}</button>
        </div>
      </div>
      {error ? <div className="cap-detail-alert" role="alert">{error}</div> : null}
      {busy ? <p role="status" className="cap-detail-hint">{t("package.working")}</p> : null}
      {pending ? <>
        <p className="cap-detail-hint">{t(pending.preview.manifestVerified ? "package.manifestVerified" : "package.manifestAbsent")}</p>
        {stale ? <div className="cap-detail-alert" role="alert">{t("package.previewStale")}</div> : null}
        <ul className="cap-package-preview">
          {pending.preview.skills.map(skill => <li key={skill.name}>
            <strong>{skill.name}</strong>
            <p>{skill.description}</p>
            {skill.dependencies.length > 0 && <p>{t("package.dependencies", { names: skill.dependencies.join(t("package.separator")) })}</p>}
            {skill.conflict && <p className="cap-production-note">{t("package.conflict", { version: skill.conflict.version.slice(0, 12) })}</p>}
            <details><summary>{t("package.files", { count: skill.files.length })}</summary><ul>
              {skill.files.map(file => <li key={file}><code>{file}</code></li>)}
            </ul></details>
          </li>)}
        </ul>
        {conflicts ? <label className="cap-detail-toggle"><input type="checkbox" disabled={locked} checked={confirmed} onChange={event => setConfirmed(event.target.checked)} /><span>{t("package.confirmReplace")}</span></label> : null}
      </> : null}
    </div>
    <footer className="cap-detail-footer">
      <span className="cap-detail-hint">{t("package.importFooter")}</span>
      <button type="button" className="btn btn-primary" disabled={locked || !pending || !pending.preview.skills.length || stale || conflicts && !confirmed} onClick={() => {
        if (pending) void run(() => onInstall(pending.preview, pending.revision));
      }}><PackagePlus size={14} />{t(conflicts ? "package.installReplace" : "package.install")}</button>
    </footer>
  </div>;
}
