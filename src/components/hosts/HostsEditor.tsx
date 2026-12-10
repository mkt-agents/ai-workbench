import { useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { MessageSquareCode } from "lucide-react";
import { toggleHostsComments } from "../../lib/hosts";

type Props = {
  value: string;
  disabled: boolean;
  onChange: (value: string) => void;
  onSave: () => void;
};

export default function HostsEditor({
  value,
  disabled,
  onChange,
  onSave,
}: Props) {
  const { t } = useTranslation("hosts");
  const editorRef = useRef<HTMLTextAreaElement>(null);
  const gutterRef = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState({ line: 1, column: 1 });
  const lines = useMemo(
    () => value.split("\n").map((_, index) => index + 1),
    [value],
  );

  const updatePosition = (element: HTMLTextAreaElement) => {
    const before = element.value.slice(0, element.selectionStart);
    setPosition({
      line: before.split("\n").length,
      column: before.length - before.lastIndexOf("\n"),
    });
  };

  const toggleComment = () => {
    const editor = editorRef.current;
    if (!editor || disabled) return;
    const next = toggleHostsComments(
      editor.value,
      editor.selectionStart,
      editor.selectionEnd,
    );
    onChange(next.text);
    requestAnimationFrame(() => {
      editor.focus();
      editor.setSelectionRange(next.start, next.end);
      updatePosition(editor);
    });
  };

  return (
    <>
      <div className="hosts-editor-toolbar">
        <span className="hosts-format-hint">
          <code>IP</code>
          <span>→</span>
          <code>{t("domain")}</code>
          <span>{t("formatHint")}</span>
        </span>
        <button
          className="hosts-text-btn"
          onClick={toggleComment}
          disabled={disabled}
          title="Ctrl+/"
        >
          <MessageSquareCode size={13} />
          {t("toggleComment")}
        </button>
      </div>
      <div className="hosts-editor-wrap">
        <div className="hosts-gutter" ref={gutterRef} aria-hidden="true">
          {lines.map((line) => (
            <div key={line}>{line}</div>
          ))}
        </div>
        <textarea
          ref={editorRef}
          className="hosts-editor hosts-editor-page"
          aria-label={t("editorLabel")}
          value={value}
          disabled={disabled}
          onChange={(event) => onChange(event.target.value)}
          onSelect={(event) => updatePosition(event.currentTarget)}
          onScroll={(event) => {
            if (gutterRef.current)
              gutterRef.current.scrollTop = event.currentTarget.scrollTop;
          }}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing || event.keyCode === 229) return;
            if (!(event.ctrlKey || event.metaKey) || event.altKey) return;
            if (event.key.toLowerCase() === "s") {
              event.preventDefault();
              onSave();
            } else if (event.key === "/") {
              event.preventDefault();
              toggleComment();
            }
          }}
          wrap="off"
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
        />
      </div>
      <div className="hosts-editor-status">
        <span>{t("cursorPosition", position)}</span>
        <span>
          {t("lineCount", { count: lines.length })}
          <span className="hosts-status-separator">·</span>Ctrl+S{" "}
          {t("saveShortcut")}
          <span className="hosts-status-separator">·</span>Ctrl+/{" "}
          {t("commentShortcut")}
        </span>
      </div>
    </>
  );
}
