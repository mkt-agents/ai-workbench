import type { ReactNode } from "react";
import "../styles/orbital-loading.css";

type OrbitalLoadingVariant = "starting" | "stopping";

interface OrbitalLoadingStageProps {
  variant?: OrbitalLoadingVariant;
  icon: ReactNode;
  title: string;
  status: string;
  hint: string;
  className?: string;
}

/**
 * Harness launch / wait / close stage. Owns its orbital animation styles so
 * changes to other pages cannot remove the hero's image bounds or motion.
 */
export function OrbitalLoadingStage({
  variant = "starting",
  icon,
  title,
  status,
  hint,
  className,
}: OrbitalLoadingStageProps) {
  const classes = [
    "orbital-loading",
    variant === "stopping" ? "is-stopping" : "is-starting",
    className,
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <div className={classes} role="status" aria-busy="true">
      <div className="orbital-loading-stage" aria-hidden="true">
        <span className="orbital-loading-aurora" />
        <span className="orbital-loading-aurora is-alt" />
        <span className="orbital-loading-grid" />
      </div>
      <div className="orbital-loading-hero" aria-hidden="true">
        <span className="orbital-loading-glow" />
        <span className="orbital-loading-ring is-halo" />
        <span className="orbital-loading-ring is-dashed" />
        <div className="orbital-loading-orbit">
          <span className="orbital-loading-orbit-track" />
          <span className="orbital-loading-orbit-arc" />
          <span className="orbital-loading-orbit-arc is-secondary" />
          <span className="orbital-loading-spark" />
          <span className="orbital-loading-spark is-lag" />
          <div className="orbital-loading-icon">
            <span className="orbital-loading-sheen" />
            {icon}
          </div>
        </div>
      </div>
      <div className="orbital-loading-copy">
        <p className="orbital-loading-title">{title}</p>
        <div className="orbital-loading-status">
          <span>{status}</span>
          <span className="orbital-loading-dots">
            <i />
            <i />
            <i />
          </span>
        </div>
        <div className="orbital-loading-bar">
          <span />
        </div>
        <p className="orbital-loading-text">{hint}</p>
      </div>
    </div>
  );
}
