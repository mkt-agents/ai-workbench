import { useId, type ReactNode } from "react";

export default function CapabilityField({ label, hint, wide, children }: { label: string; hint?: string; wide?: boolean; children: (id: string) => ReactNode }) {
  const id = useId();
  return <div className={`cap-detail-field${wide ? " cap-detail-field-wide" : ""}`}>
    <label htmlFor={id}>{label}</label>
    {children(id)}
    {hint ? <span className="cap-detail-hint">{hint}</span> : null}
  </div>;
}
