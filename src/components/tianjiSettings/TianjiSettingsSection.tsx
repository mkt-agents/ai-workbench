import { type ReactNode } from "react";
import type { LucideIcon } from "lucide-react";

export default function TianjiSettingsSection({ title, description, icon: Icon, children }: {
  title: string;
  description: string;
  icon: LucideIcon;
  children: ReactNode;
}) {
  return (
    <section className="tianji-settings-section card" aria-label={title}>
      <header className="tianji-section-heading">
        <span className="tianji-section-icon"><Icon size={17} aria-hidden="true" /></span>
        <div><h3>{title}</h3><p>{description}</p></div>
      </header>
      <div className="tianji-section-body">{children}</div>
    </section>
  );
}
