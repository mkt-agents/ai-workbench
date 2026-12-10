import { useTranslation } from "react-i18next";
import { LoaderCircle } from "lucide-react";
import ModalTitleRow from "../ModalTitleRow";

export type HostNameDialog = {
  kind: "new" | "copy" | "rename";
  name: string;
  content: string;
};
type Props = {
  dialog: HostNameDialog;
  error: string;
  busy: boolean;
  onClose: () => void;
  onNameChange: (name: string) => void;
  onSubmit: () => void;
};
export default function HostsNameModal({
  dialog,
  error,
  busy,
  onClose,
  onNameChange,
  onSubmit,
}: Props) {
  const { t } = useTranslation("hosts");
  const { t: tc } = useTranslation("common");
  const title =
    dialog.kind === "rename"
      ? t("renameProfile")
      : dialog.kind === "copy"
        ? t("saveAsProfile")
        : t("addProfile");
  return (
    <div className="modal-overlay">
      <div
        className="modal hosts-name-modal"
        role="dialog"
        aria-modal="true"
        aria-label={title}
      >
        <ModalTitleRow
          title={title}
          onClose={() => onClose()}
          disabled={busy}
        />
        <p className="hosts-name-hint">
          {dialog.kind === "rename"
            ? t("renameHint")
            : dialog.kind === "copy"
              ? t("copyHint")
              : t("newProfileHint")}
        </p>
        <div className="input-group">
          <label className="input-label" htmlFor="hosts-profile-name">
            {t("name")}
          </label>
          <input
            id="hosts-profile-name"
            className="input-field"
            autoFocus
            value={dialog.name}
            disabled={busy}
            placeholder={t("namePlaceholder")}
            aria-invalid={!!error}
            aria-describedby={error ? "hosts-name-error" : undefined}
            onChange={(event) => {
              onNameChange(event.target.value);
            }}
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing || event.keyCode === 229)
                return;
              if (event.key === "Enter") {
                event.preventDefault();
                onSubmit();
              }
            }}
          />
          {error && (
            <p className="hosts-form-error" id="hosts-name-error" role="alert">
              {error}
            </p>
          )}
        </div>
        <div className="modal-actions">
          <button
            className="btn btn-secondary"
            onClick={() => onClose()}
            disabled={busy}
          >
            {tc("actions.cancel")}
          </button>
          <button
            className="btn btn-primary"
            onClick={onSubmit}
            disabled={busy || !dialog.name.trim()}
          >
            {busy && <LoaderCircle size={13} className="spin" />}
            {tc("actions.save")}
          </button>
        </div>
      </div>
    </div>
  );
}
