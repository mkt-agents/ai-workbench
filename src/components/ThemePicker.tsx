import { useId } from "react";
import { useTranslation } from "react-i18next";
import { Check } from "lucide-react";
import type { AppTheme } from "../core/types";
import { APP_THEMES } from "../lib/theme";

function preview(theme: Exclude<AppTheme, "system">) {
  return (
    <span className="theme-sample" data-theme={theme}>
      <span className="theme-window">
        <span className="theme-window-bar" />
        <span className="theme-window-nav" />
        <span className="theme-window-body" />
      </span>
    </span>
  );
}

export default function ThemePicker({ value, onChange }: {
  value: AppTheme;
  onChange: (theme: AppTheme) => void;
}) {
  const { t } = useTranslation("settings");
  const name = useId();
  return (
    <div className="setting-stack theme-picker">
      <span id={name} className="setting-label">{t("general.theme")}</span>
      <div className="theme-selector" role="radiogroup" aria-labelledby={name}>
        {APP_THEMES.map(theme => (
          <label key={theme} className="theme-choice">
            <input type="radio" name={name} value={theme} checked={value === theme} onChange={() => onChange(theme)} />
            <span className="theme-preview" aria-hidden="true">
              {theme === "system" ? <>{preview("light")}{preview("dark")}</> : preview(theme)}
            </span>
            <span className="theme-caption">
              {t("general.theme" + theme.charAt(0).toUpperCase() + theme.slice(1))}
              {value === theme && <Check size={14} strokeWidth={3} aria-hidden="true" />}
            </span>
          </label>
        ))}
      </div>
    </div>
  );
}
