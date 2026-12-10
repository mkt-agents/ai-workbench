import { useTranslation } from "react-i18next";
import { Archive, History, RotateCw, Trash2 } from "lucide-react";
import ModalTitleRow from "../ModalTitleRow";
import { formatHostBackup } from "../../lib/hosts";

export interface HostBackup {
  path: string;
  name: string;
}

type Props = {
  backups: HostBackup[];
  error: string;
  busy: boolean;
  canRestore: boolean;
  onClose: () => void;
  onRetry: () => void;
  onBackup: () => void;
  onRestore: (backup: HostBackup) => void;
  onDelete: (backup: HostBackup) => void;
};

export default function HostsBackupsModal({
  backups,
  error,
  busy,
  canRestore,
  onClose,
  onRetry,
  onBackup,
  onRestore,
  onDelete,
}: Props) {
  const { t } = useTranslation("hosts");
  const { t: tc } = useTranslation("common");
  return (
    <div className="modal-overlay">
      <section
        className="modal modal-md hosts-backups-modal"
        role="dialog"
        aria-modal="true"
        aria-label={t("backups")}
        aria-busy={busy}
      >
        <ModalTitleRow title={t("backups")} onClose={onClose} disabled={busy} />
        <div className="hosts-backups-intro">
          <div>
            <h3 id="hosts-backups-title">{t("backupProtection")}</h3>
            <p>{t("backupsHint")}</p>
          </div>
          <button
            className="btn btn-secondary btn-small"
            onClick={onBackup}
            disabled={busy}
          >
            <Archive size={13} />
            {t("backupNow")}
          </button>
        </div>
        {!canRestore && (
          <p className="hosts-inline-note">{t("backupAdminHint")}</p>
        )}
        {error ? (
          <div className="hosts-empty" role="alert">
            <p>{error}</p>
            <button
              className="btn btn-secondary btn-small"
              onClick={onRetry}
              disabled={busy}
            >
              {t("retry")}
            </button>
          </div>
        ) : backups.length === 0 ? (
          <div className="hosts-empty">
            <History size={28} strokeWidth={1.4} />
            <strong>{t("noBackups")}</strong>
            <p>{t("noBackupsHint")}</p>
          </div>
        ) : (
          <ul className="hosts-backup-list">
            {backups.map((backup, index) => (
              <li key={backup.path} className="hosts-backup-row">
                <span className="hosts-row-icon">
                  <History size={15} />
                </span>
                <div className="hosts-backup-info">
                  <strong>{formatHostBackup(backup.name)}</strong>
                  <span>{index === 0 ? t("latestBackup") : backup.name}</span>
                </div>
                <button
                  className="btn btn-secondary btn-small"
                  onClick={() => onRestore(backup)}
                  disabled={busy || !canRestore}
                  title={!canRestore ? t("cannotWrite") : undefined}
                >
                  <RotateCw size={12} />
                  {t("restore")}
                </button>
                <button
                  className="hosts-icon-btn is-danger"
                  onClick={() => onDelete(backup)}
                  disabled={busy}
                  aria-label={`${tc("actions.delete")} ${formatHostBackup(backup.name)}`}
                  title={tc("actions.delete")}
                >
                  <Trash2 size={14} />
                </button>
              </li>
            ))}
          </ul>
        )}
        <div className="modal-actions">
          <span className="hosts-modal-meta">
            {t("backupsCount", { count: backups.length })}
          </span>
          <button
            className="btn btn-secondary"
            onClick={onClose}
            disabled={busy}
          >
            {tc("actions.close")}
          </button>
        </div>
      </section>
    </div>
  );
}
