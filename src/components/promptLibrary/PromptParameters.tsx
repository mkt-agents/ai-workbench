import { useTranslation } from "react-i18next";
import { missingParamNames } from "../../lib/snippets";

export default function PromptParameters({ names, values, missing, onChange }: {
  names: string[];
  values: Record<string, string>;
  missing: string[];
  onChange: (values: Record<string, string>) => void;
}) {
  const { t } = useTranslation("snippets");
  return (
    <div className="pl-parameters">
      <div className="pl-parameters-heading">
        <b>{t("library.parameters")}</b>
        <span>{t("library.parameterCount", { filled: names.length - missingParamNames(names, values).length, total: names.length })}</span>
      </div>
      <div className="pl-parameter-fields">
        {names.map((name, index) => (
          <label className="pl-field" key={name}>
            <span>{name}</span>
            <textarea className="input-field pl-param-input" rows={2} value={Object.prototype.hasOwnProperty.call(values, name) && typeof values[name] === "string" ? values[name] : ""}
              data-param-index={index} aria-invalid={missing.includes(name)}
              placeholder={t("library.parameterPlaceholder", { name })}
              onChange={event => onChange({ ...values, [name]: event.target.value })} />
            {missing.includes(name) && <small className="pl-error">{t("library.requiredParameter")}</small>}
          </label>
        ))}
      </div>
    </div>
  );
}
