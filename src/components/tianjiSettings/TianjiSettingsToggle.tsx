export default function TianjiSettingsToggle({ checked, disabled, onChange, labelId, hintId }: {
  checked: boolean;
  disabled?: boolean;
  onChange: (value: boolean) => void;
  labelId: string;
  hintId: string;
}) {
  return <label className="toggle">
    <input type="checkbox" role="switch" aria-labelledby={labelId} aria-describedby={hintId}
      checked={checked} disabled={disabled} onChange={(event) => onChange(event.target.checked)} />
    <span className="toggle-slider" />
  </label>;
}
