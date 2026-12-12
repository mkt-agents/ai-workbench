import type { DesktopRelayoutResult } from "../../core/types";

export type SlotRect = { x: number; y: number; width: number; height: number; dpr: number };

/** Shared geometry lifecycle for either native pane. Keep only the latest
 * placement behind an in-flight IPC, then verify the settled layout once more. */
export function observePaneGeometry(options: {
  element: Element | null;
  rect: () => SlotRect | null;
  current: () => boolean;
  attached: () => boolean;
  relayout: (rect: SlotRect) => Promise<DesktopRelayoutResult>;
  onResult: (result: DesktopRelayoutResult) => void;
}) {
  let disposed = false;
  let pending: SlotRect | null = null;
  let inFlight = false;
  let settleTimer = 0;
  let lastRect = "";
  const live = () => !disposed && options.current() && options.attached();
  const flush = () => {
    if (inFlight) return;
    if (!live()) { pending = null; return; }
    if (!pending) return;
    const rect = pending;
    pending = null;
    inFlight = true;
    void options.relayout(rect).then(result => {
      if (live() && !pending) options.onResult(result);
    }).catch(() => {
      // Transient native failures are retried by the heartbeat.
    }).finally(() => {
      inFlight = false;
      if (live() && pending) flush();
      else if (!live()) pending = null;
    });
  };
  const sync = () => {
    if (!live()) return;
    const rect = options.rect();
    if (!rect || rect.width < 2 || rect.height < 2) return;
    const key = `${rect.x},${rect.y},${rect.width},${rect.height},${rect.dpr}`;
    if (key !== lastRect) {
      lastRect = key;
      window.clearTimeout(settleTimer);
      settleTimer = window.setTimeout(sync, 140);
    }
    pending = rect;
    flush();
  };
  const observer = new ResizeObserver(sync);
  if (options.element) observer.observe(options.element);
  window.addEventListener("resize", sync);
  const heartbeat = window.setInterval(sync, 400);
  return {
    sync,
    dispose() {
      disposed = true;
      pending = null;
      observer.disconnect();
      window.clearInterval(heartbeat);
      window.clearTimeout(settleTimer);
      window.removeEventListener("resize", sync);
    },
  };
}
