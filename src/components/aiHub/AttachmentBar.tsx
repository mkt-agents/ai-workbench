import { useTranslation } from "react-i18next";
import { ScanText, Scissors, X } from "lucide-react";
import type { AskAttachment } from "../../lib/askAttachments";

/** Light attachments riding along with the next question; × removes one. */
export default function AttachmentBar({
  attachments,
  notice,
  onDismissNotice,
  onRemove,
  onOcr,
}: {
  attachments: AskAttachment[];
  notice?: string;
  onDismissNotice?: () => void;
  onRemove: (id: string) => void;
  /** 对图片附件「识别文字」：把图 OCR 成文本附件（供纯文本模型使用）。省略则不显示该入口。 */
  onOcr?: (id: string) => void;
}) {
  const { t } = useTranslation("aihub");
  if (!attachments.length && !notice) return null;
  return (
    <>
    {attachments.length > 0 && <div className="qa-attach-bar">
      {attachments.map((a) => (
        <span
          key={a.id}
          className={`qa-attach-chip${a.truncated ? " is-cut" : ""}`}
          title={
            a.image
              ? `${a.name} · ${t("attach.image")}`
              : `${a.name} · ${a.content.length} chars${a.truncated ? ` · ${t("attach.truncated")}` : ""}`
          }
        >
          {a.image && (
            <img
              className="qa-attach-thumb"
              src={`data:${a.image.mediaType};base64,${a.image.data}`}
              alt=""
            />
          )}
          <span className="qa-attach-name">{a.name}</span>
          {a.truncated && <Scissors size={10} className="qa-attach-cut" />}
          {a.image && onOcr && (
            <button
              type="button"
              className="qa-attach-chip-ocr"
              onClick={() => onOcr(a.id)}
              title={t("attach.ocr")}
              aria-label={t("attach.ocr")}
            >
              <ScanText size={11} />
            </button>
          )}
          <button
            type="button"
            className="qa-attach-chip-x"
            onClick={() => onRemove(a.id)}
            aria-label={t("attach.remove")}
          >
            <X size={11} />
          </button>
        </span>
      ))}
    </div>}
    {notice && (
      <div className="qa-attach-notice" role="status">
        <span>{notice}</span>
        <button type="button" className="qa-error-close" onClick={onDismissNotice} aria-label={t("dismiss")}>
          <X size={12} />
        </button>
      </div>
    )}
    </>
  );
}
