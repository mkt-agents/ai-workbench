import { useId, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

interface Props {
  label: string;
  hint: string;
  detail?: string;
  wide?: boolean;
  children: (ids: { labelId: string; hintId: string }) => ReactNode;
}

/** The explanation stays beside its control at every window size. */
export default function TianjiSettingRow({ label, hint, detail, wide, children }: Props) {
  const id = useId();
  const { t } = useTranslation("settings");
  const labelId = `${id}-label`;
  const hintId = `${id}-hint`;
  return (
    <div className={`setting-item tianji-setting-row${wide ? " is-wide" : ""}`}>
      <div className="tianji-setting-copy">
        <div className="setting-label" id={labelId}>{label}</div>
        <p className="setting-hint" id={hintId}>{hint}</p>
        {detail && <details className="tianji-setting-help"><summary>{t("tianjiLayout.details")}</summary><p>{detail}</p></details>}
      </div>
      <div className="tianji-setting-control">{children({ labelId, hintId })}</div>
    </div>
  );
}
