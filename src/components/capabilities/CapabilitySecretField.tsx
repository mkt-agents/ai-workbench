import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useConfirm } from "../ConfirmModal";
import CapabilityField from "./CapabilityField";

/** Stored plaintext and DPAPI ciphertext are both kept out of the input until an explicit replacement. */
export default function CapabilitySecretField({ label, hint, value = "", disabled, onChange, onPendingChange }: { label: string; hint?: string; value?: string; disabled: boolean; onChange: (value: string) => void; onPendingChange: (pending: boolean) => void }) {
  const { t } = useTranslation("capabilities");
  const confirm = useConfirm();
  const [replacing, setReplacing] = useState(false);
  const [replacement, setReplacement] = useState("");
  useEffect(() => { onPendingChange(!!replacement); }, [replacement, onPendingChange]);
  useEffect(() => () => { onPendingChange(false); }, [onPendingChange]);
  const clear = async () => {
    if (await confirm({ title: t("detail.secret.clearTitle"), message: t("detail.secret.clearConfirm", { name: label }), icon: "warning", confirmText: t("detail.secret.clear") })) { onChange(""); setReplacement(""); setReplacing(false); }
  };
  const status = t(value ? "detail.secret.kept" : "detail.secret.empty");
  return <CapabilityField wide label={label} hint={hint ? hint + " " + status : status}>{id => <div className="cap-detail-secret">
    {replacing || !value ? <>
      <input id={id} className="input-field cap-detail-code" type="password" autoComplete="new-password" value={replacement} placeholder={t("detail.secret.placeholder")} disabled={disabled} onChange={event => setReplacement(event.target.value)} />
      <button type="button" className="btn btn-secondary btn-small" disabled={disabled || !replacement.trim()} onClick={() => { onChange(replacement); setReplacement(""); setReplacing(false); }}>{t("detail.secret.use")}</button>
      {value ? <button type="button" className="btn btn-ghost btn-small" disabled={disabled} onClick={() => { setReplacing(false); setReplacement(""); }}>{t("detail.cancel")}</button> : null}
    </> : <>
      <input id={id} className="input-field" type="password" value="" placeholder="••••••••" readOnly disabled={disabled} />
      <button type="button" className="btn btn-secondary btn-small" disabled={disabled} onClick={() => setReplacing(true)}>{t("detail.secret.replace")}</button>
    </>}
    {value ? <button type="button" className="btn btn-ghost btn-small" disabled={disabled} onClick={() => void clear()}>{t("detail.secret.clear")}</button> : null}
  </div>}</CapabilityField>;
}
