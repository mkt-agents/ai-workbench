const PENDING_HIDE_TIMEOUT_MS = 250;
type WindowOperationQueue = Map<string, Promise<unknown>>;

export function enqueueWindowOperation<T>(
  queue: WindowOperationQueue,
  processName: string,
  operation: () => Promise<T>,
): Promise<T> {
  const key = processName.trim().toLowerCase();
  const next = (queue.get(key) ?? Promise.resolve()).then(operation, operation);
  queue.set(key, next);
  const cleanup = () => {
    if (queue.get(key) === next) queue.delete(key);
  };
  void next.then(cleanup, cleanup);
  return next;
}

// A late hide must not land after a show when the user switches back quickly.
const showQueues: WindowOperationQueue = new Map();
export const enqueueShow = (processName: string, op: () => Promise<void>): Promise<void> =>
  enqueueWindowOperation(showQueues, processName, async () => {
    try {
      await op();
    } finally {
      // The new window has arrived or cleared. Retire any outgoing window.
      flushPendingHostedHides(processName);
    }
  });

// Both pane effects and reveal paths resize the same window during a handoff.
// Drain old placements before issuing new ones, even across effect lifetimes.
export const relayoutQueues: WindowOperationQueue = new Map();
// A cancelled wait can finish after retry has already started. Serialize
// adoption for each process so the two requests never take over one HWND twice.
export const attachmentQueues: WindowOperationQueue = new Map();

// Shared across route mounts: an old list/attach reply may arrive after the
// user has already returned and opened the same pane in a new component.
let currentPanes: ((key: string) => boolean) | undefined;
export function registerDesktopPanes(owns: (key: string) => boolean): () => void {
  currentPanes = owns;
  return () => { if (currentPanes === owns) currentPanes = undefined; };
}

export function hideUnusedPane(process: string, show: (name: string, visible: boolean) => Promise<void>) {
  const key = process.trim().toLowerCase();
  if (!key || currentPanes?.(key)) return Promise.resolve();
  return enqueueShow(process, async () => {
    // Native relayout captures the shown flag before moving the HWND. Let an
    // in-flight placement finish before issuing the final hide for this pane.
    await relayoutQueues.get(key)?.catch(() => undefined);
    if (!currentPanes?.(key)) await show(process, false).catch(() => undefined);
  });
}

// A DOM hide is enough for tabs within this page. On route exit the guest
// must stop being a child: a second-instance launch can call ShowWindow itself.
export function parkOnRouteExit(process: string, park: (name: string) => Promise<void>) {
  const key = process.trim().toLowerCase();
  if (!key || currentPanes?.(key)) return Promise.resolve();
  return enqueueShow(process, async () => {
    await Promise.allSettled([attachmentQueues.get(key), relayoutQueues.get(key)]);
    if (!currentPanes?.(key)) await park(process);
  });
}

/**
 * Outgoing tab windows waiting to leave. The hide must not race the incoming
 * window's show: hiding first exposed the slot background as a white flash
 * whenever the show took longer than the old fixed delay. Instead the hide is
 * parked here and runs when ANY visibility op settles (the incoming window is
 * on screen and covers this one) or the safety timeout fires — whichever first.
 */
export type PendingHostedHide = { hide: () => void; timer: number };
export const pendingHostedHides = new Map<string, PendingHostedHide>();

/** Run every parked hide except `except` (the window that just came on screen). */
export function flushPendingHostedHides(except?: string): void {
  for (const [process, entry] of [...pendingHostedHides]) {
    if (process === except) continue;
    window.clearTimeout(entry.timer);
    pendingHostedHides.delete(process);
    entry.hide();
  }
}

/** The window is coming back on screen: its parked hide must not fire. */
export function cancelPendingHostedHide(processName: string): void {
  const entry = pendingHostedHides.get(processName);
  if (entry) {
    window.clearTimeout(entry.timer);
    pendingHostedHides.delete(processName);
  }
}

export function parkHostedHide(process: string, hide: () => void): void {
  cancelPendingHostedHide(process);
  pendingHostedHides.set(process, { hide, timer: window.setTimeout(() => {
    pendingHostedHides.delete(process);
    hide();
  }, PENDING_HIDE_TIMEOUT_MS) });
}
