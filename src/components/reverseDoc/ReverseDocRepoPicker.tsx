import Select from "../Select";
import { useState } from "react";
import { createPortal } from "react-dom";
import { FolderGit2, Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { GitScannedRepo } from "../../core/types";
import { useInvokeErrorTranslator } from "../../hooks/useInvokeError";
import { reverseDocPathKey } from "../../lib/reverseDoc";
import ModalTitleRow from "../ModalTitleRow";

type Props = {
  root: string;
  repos: GitScannedRepo[];
  onClose: () => void;
} & ({ mode: "workspace"; onCreate: (paths: string[], target: string) => Promise<void> }
    | { mode: "sources"; existingPaths: string[]; onAdd: (path: string) => Promise<void> });

export default function ReverseDocRepoPicker(props: Props) {
  const { root, repos, mode, onClose } = props;
  const { t } = useTranslation("reverseDoc");
  const describeError = useInvokeErrorTranslator();
  const [selected, setSelected] = useState<Set<string>>(() => new Set(mode === "workspace" ? repos.map((repo) => reverseDocPathKey(repo.path)) : []));
  const [added, setAdded] = useState<Set<string>>(() => new Set());
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [createError, setCreateError] = useState("");
  const [target, setTarget] = useState(repos.length === 1 ? repos[0].path : "");
  const [busy, setBusy] = useState(false);
  const unavailable = new Set([...(props.mode === "sources" ? props.existingPaths.map(reverseDocPathKey) : []), ...added]);
  const candidates = repos.filter((repo) => !unavailable.has(reverseDocPathKey(repo.path)));
  const pending = candidates.filter((repo) => selected.has(reverseDocPathKey(repo.path)));
  const selectedTarget = pending.find((repo) => repo.path === target)?.path ?? "";
  const close = () => { if (!busy) onClose(); };

  const toggle = (key: string, checked: boolean) => {
    setSelected((current) => {
      const next = new Set(current);
      if (checked) next.add(key);
      else next.delete(key);
      return next;
    });
  };

  const add = async () => {
    setBusy(true);
    if (props.mode === "workspace") {
      try {
        setCreateError("");
        await props.onCreate(pending.map((repo) => repo.path), selectedTarget);
        onClose();
      } catch (error) {
        setCreateError(describeError(error) || t("error.action"));
      } finally { setBusy(false); }
      return;
    }
    setErrors({});
    const failures: Record<string, string> = {};
    for (const repo of pending) {
      const key = reverseDocPathKey(repo.path);
      try {
        await props.onAdd(repo.path);
        setAdded((current) => new Set([...current, key]));
        toggle(key, false);
      } catch (error) {
        failures[key] = describeError(error) || t("error.action");
      }
    }
    setBusy(false);
    setErrors(failures);
    if (!Object.keys(failures).length) onClose();
  };

  return createPortal(
    <div className="modal-overlay" onClick={close}>
      <div className="modal modal-lg rd-modal rd-repo-picker" role="dialog" aria-modal="true" aria-label={t(mode === "workspace" ? "scan.workspaceTitle" : "scan.title")} onClick={(event) => event.stopPropagation()}>
        <ModalTitleRow title={t(mode === "workspace" ? "scan.workspaceTitle" : "scan.title")} onClose={close} disabled={busy} />
        <div className="rd-picker-content">
        <p className="rd-muted">{t(`scan.${mode}`, { count: repos.length })}</p>
        <code className="rd-path" title={root}>{root}</code>
        <div className="scan-repos-toolbar">
          <button type="button" className="btn btn-secondary btn-small" disabled={busy || !candidates.length} onClick={() => setSelected(new Set(candidates.map((repo) => reverseDocPathKey(repo.path))))}>{t("scan.selectAll")}</button>
          <button type="button" className="btn btn-secondary btn-small" disabled={busy || !pending.length} onClick={() => setSelected(new Set())}>{t("scan.clear")}</button>
        </div>
        <ul className="rd-repo-list">
          {repos.map((repo) => {
            const key = reverseDocPathKey(repo.path);
            const isExisting = unavailable.has(key);
            return <li key={key}>
              <label className={`rd-repo-item${isExisting ? " is-existing" : ""}`}>
                <input type="checkbox" aria-label={repo.name} checked={selected.has(key)} disabled={busy || isExisting} onChange={(event) => toggle(key, event.target.checked)} />
                <FolderGit2 size={16} className="scan-repos-icon" />
                <span className="rd-repo-copy"><b title={repo.name}>{repo.name}</b><code title={repo.path}>{repo.path}</code></span>
                {isExisting && <span className="rd-muted">{t("scan.added")}</span>}
              </label>
              {errors[key] && <p className="rd-error" role="alert">{repo.name} · {errors[key]}</p>}
            </li>;
          })}
        </ul>
        </div>
        {mode === "workspace" && <label className="rd-field rd-scan-target">
          <span>{t("field.targetRepo")}</span>
          <Select className="input-field" value={selectedTarget} disabled={busy || !pending.length} onValueChange={value => setTarget(value)}>
            <option value="">{t("scan.pickTarget")}</option>
            {pending.map((repo) => <option key={repo.path} value={repo.path}>{repo.name} · {repo.path}</option>)}
          </Select>
          <small>{t("scan.targetHint")}</small>
        </label>}
        {createError && <p className="rd-error" role="alert">{createError}</p>}
        <div className="modal-actions">
          <button type="button" className="btn btn-secondary" onClick={close} disabled={busy}>{t("action.close")}</button>
          <button type="button" className="btn btn-primary" disabled={busy || !pending.length || (mode === "workspace" && !selectedTarget)} onClick={() => void add()}>
            {busy && <Loader2 size={14} className="spin" />}{t(mode === "workspace" ? "scan.create" : "scan.add", { count: pending.length })}
          </button>
        </div>
      </div>
    </div>, document.body,
  );
}
