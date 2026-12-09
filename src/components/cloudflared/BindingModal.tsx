import { useState } from "react";
import { Eye, EyeOff, Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import ModalTitleRow from "../ModalTitleRow";

type BindingForm = {
  name: string;
  hostname: string;
  localUrl: string;
  authMode: "config" | "token";
  token: string;
  configPath: string;
};
type Props = {
  editing: boolean;
  cloneSource: string | null;
  form: BindingForm;
  onChange: (form: BindingForm) => void;
  saving: boolean;
  error: string;
  onClose: () => void;
  onSave: () => void;
  onPickConfig: () => void;
};

export default function BindingModal(props: Props) {
  const { t } = useTranslation("cloudflared");
  const { t: tc } = useTranslation("common");
  const [showToken, setShowToken] = useState(false);
  const { form, saving } = props;
  const title = t(props.editing ? "namedEdit" : props.cloneSource ? "cloneBinding" : "namedAdd");
  const change = (field: keyof BindingForm, value: string) =>
    props.onChange({ ...form, [field]: value });
  return (
    <div className="modal-overlay">
      <form
        className="modal modal-md cf-binding-modal"
        role="dialog"
        aria-modal="true"
        aria-label={title}
        onSubmit={(event) => {
          event.preventDefault();
          if (!saving) props.onSave();
        }}
        onKeyDown={(event) => {
          if (event.key === "Enter" && (event.nativeEvent.isComposing || event.keyCode === 229))
            event.preventDefault();
        }}
      >
        <ModalTitleRow title={title} onClose={props.onClose} disabled={saving} />
        {props.cloneSource && (
          <p className="cf-muted cf-clone-note">{t("cloneHint", { name: props.cloneSource })}</p>
        )}
        <fieldset disabled={saving} className="cf-form-fields">
          <div className="input-group">
            <label className="input-label" htmlFor="cf-name">
              {t("namedName")}
            </label>
            <input
              id="cf-name"
              className="input-field"
              value={form.name}
              onChange={(event) => change("name", event.target.value)}
              placeholder={t("namedNamePlaceholder")}
              autoFocus={!props.cloneSource}
            />
          </div>
          <div className="input-group">
            <label className="input-label" htmlFor="cf-hostname">
              {t("namedHostname")}
            </label>
            <input
              id="cf-hostname"
              className="input-field"
              value={form.hostname}
              onChange={(event) => change("hostname", event.target.value)}
              placeholder={t("namedHostnamePlaceholder")}
              autoFocus={!!props.cloneSource}
              required
            />
          </div>
          <div className="input-group">
            <label className="input-label" htmlFor="cf-profile-local">
              {t("localUrl")}
            </label>
            <input
              id="cf-profile-local"
              className="input-field"
              value={form.localUrl}
              onChange={(event) => change("localUrl", event.target.value)}
              placeholder={t("localUrlPlaceholder")}
              required
            />
            <p className="cf-muted cf-field-note">
              {t(form.authMode === "config" ? "configRouteHint" : "tokenRouteHint")}
            </p>
          </div>
          <div className="input-group">
            <label className="input-label">{t("authMode")}</label>
            <div className="scope-tabs" role="group" aria-label={t("authMode")}>
              <button
                type="button"
                className={`scope-tab${form.authMode === "config" ? " active" : ""}`}
                aria-pressed={form.authMode === "config"}
                onClick={() => change("authMode", "config")}
              >
                {t("authModeConfig")}
              </button>
              <button
                type="button"
                className={`scope-tab${form.authMode === "token" ? " active" : ""}`}
                aria-pressed={form.authMode === "token"}
                onClick={() => change("authMode", "token")}
              >
                {t("authModeToken")}
              </button>
            </div>
          </div>
          {form.authMode === "config" ? (
            <div className="input-group">
              <label className="input-label" htmlFor="cf-config-path">
                {t("configPath")}
              </label>
              <div className="qs-path-row">
                <input
                  id="cf-config-path"
                  className="input-field"
                  value={form.configPath}
                  onChange={(event) => change("configPath", event.target.value)}
                  placeholder={t("configPathPlaceholder")}
                  required
                />
                <button type="button" className="btn btn-secondary" onClick={props.onPickConfig}>
                  {t("pickConfig")}
                </button>
              </div>
              <p className="cf-muted cf-field-note">{t("configPathNote")}</p>
            </div>
          ) : (
            <div className="input-group">
              <label className="input-label" htmlFor="cf-token">
                {t("namedToken")}
              </label>
              <div className="cursor-password-input-wrap">
                <input
                  id="cf-token"
                  className="input-field"
                  type={showToken ? "text" : "password"}
                  value={form.token}
                  onChange={(event) => change("token", event.target.value)}
                  placeholder={t("namedTokenPlaceholder")}
                  autoComplete="off"
                  required
                />
                <button
                  type="button"
                  className="btn btn-secondary btn-small cursor-password-toggle"
                  onClick={() => setShowToken(!showToken)}
                  title={t(showToken ? "hideToken" : "showToken")}
                  aria-label={t(showToken ? "hideToken" : "showToken")}
                >
                  {showToken ? <EyeOff size={14} /> : <Eye size={14} />}
                </button>
              </div>
              <p className="cf-muted cf-field-note">{t("namedTokenNote")}</p>
            </div>
          )}
        </fieldset>
        {props.error && (
          <p role="alert" className="cf-form-error">
            {props.error}
          </p>
        )}
        <div className="modal-actions">
          <button
            type="button"
            className="btn btn-secondary"
            onClick={props.onClose}
            disabled={saving}
          >
            {tc("actions.cancel")}
          </button>
          <button
            type="submit"
            className="btn btn-primary"
            disabled={
              saving ||
              !form.hostname.trim() ||
              !form.localUrl.trim() ||
              !(form.authMode === "config" ? form.configPath.trim() : form.token.trim())
            }
          >
            {saving && <Loader2 size={14} className="spin" />}
            {t(saving ? "savingBinding" : "saveBinding")}
          </button>
        </div>
      </form>
    </div>
  );
}
