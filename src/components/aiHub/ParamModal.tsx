import { useTranslation } from "react-i18next";
import ModalTitleRow from "../ModalTitleRow";
import { missingParamNames } from "../../lib/snippets";

type Props = {
  paramValues: Record<string, string>;
  setParamValues: (v: Record<string, string>) => void;
  onClose: () => void;
  onConfirm: () => void;
};

/** Modal to fill {{param}} placeholders of a picked snippet. */
export default function ParamModal(props: Props) {
  const { t } = useTranslation("aihub");
  const { paramValues, setParamValues, onClose, onConfirm } = props;
  const missing = missingParamNames(Object.keys(paramValues), paramValues);
  return (
    <div className="modal-overlay">
      <div className="modal snippets-modal">
        <ModalTitleRow title={t("fillParams")} onClose={onClose} />
        {Object.keys(paramValues).map((key) => (
          <div className="input-group" key={key}>
            <label className="input-label">{key}</label>
            <textarea
              className="input-field pl-param-input"
              rows={3}
              value={paramValues[key]}
              onChange={(e) => setParamValues({ ...paramValues, [key]: e.target.value })}
              onKeyDown={(e) => {
                // 输入法选词中的 Enter 不算「插入片段」
                if (e.nativeEvent.isComposing || e.keyCode === 229) return;
                if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && missing.length === 0) {
                  e.preventDefault();
                  onConfirm();
                }
              }}
              autoFocus={Object.keys(paramValues)[0] === key}
            />
          </div>
        ))}
        <div className="modal-actions">
          <button type="button" className="btn btn-secondary" onClick={onClose}>
            {t("cancel")}
          </button>
          <button type="button" className="btn btn-primary" onClick={onConfirm} disabled={missing.length > 0}>
            {t("insertSnippet")}
          </button>
        </div>
      </div>
    </div>
  );
}
