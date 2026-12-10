import type { ReactNode } from "react";

export default function ImField({ label, hint, children, wide = false }: { label: string; hint?: string; children: ReactNode; wide?: boolean }) {
  return <label className={`im-field${wide ? " is-wide" : ""}`}>
    <span className="im-field-label">{label}</span>
    {children}
    {hint ? <span className="im-hint">{hint}</span> : null}
  </label>;
}
