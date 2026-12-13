import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
} from "react";
import { useTranslation } from "react-i18next";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  AlertTriangle,
  Columns2,
  ChevronDown,
  Maximize2,
  Minimize2,
  GripVertical,
  FolderSearch,
  Loader2,
  MoreHorizontal,
  MousePointerClick,
  Play,
  Plus,
  RefreshCw,
  Trash2,
  Unplug,
  XCircle,
} from "lucide-react";
import { useGlobalStore } from "../core/store";
import { useConfirm } from "./ConfirmModal";
import ModalTitleRow from "./ModalTitleRow";
import { OrbitalLoadingStage } from "./OrbitalLoadingStage";
import DropdownMenu from "./DropdownMenu";
import AppLibraryPanel from "./desktopApps/AppLibraryPanel";
import AppIcon from "./desktopApps/AppIcon";
import AppTabs from "./desktopApps/AppTabs";
import { clampSplitRatio, isWaiting, parkedPhase, type AppPhase } from "./desktopApps/workspaceState";
import { useTauriEvent } from "../hooks/useTauriEvent";
import { useRunningApps } from "./desktopApps/useRunningApps";
import { observePaneGeometry, type SlotRect } from "./desktopApps/paneSession";
import { enqueueWindowOperation, enqueueShow, attachmentQueues, relayoutQueues, pendingHostedHides, flushPendingHostedHides, cancelPendingHostedHide, parkHostedHide, registerDesktopPanes, hideUnusedPane, parkOnRouteExit } from "./desktopApps/windowOperations";
import type {
  DesktopRelayoutResult,
  DesktopWindowCandidate,
  DesktopWindowInfo,
  InstalledAppInfo,
} from "../core/types";
import {
  BUILTIN_DESKTOP_APPS,
  appIdForProcess,
  dedupeApps,
  floatBarVeilBgr,
  loadActiveId,
  loadActivePaneSide,
  loadCustomApps,
  loadExePath,
  loadInstalledAllCache,
  loadInstalledShortcutsCache,
  loadProcessNames,
  loadSlotBId,
  loadSplitView,
  loadTabOrder,
  matchExe,
  onStorageFailure,
  processNameFromExe,
  pushRecentAppId,
  loadSplitRatio,
  saveSplitRatio,
  saveActiveId,
  saveActivePaneSide,
  saveCustomApps,
  saveExePath,
  saveInstalledAllCache,
  saveInstalledShortcutsCache,
  saveProcessName,
  saveSlotBId,
  saveSplitView,
  saveTabOrder,
  type DesktopAppDef,
  type DesktopPaneSide,
} from "../lib/desktopApps";

type Phase = AppPhase;

type PaneTarget = "active" | "other";
type PaneAction = "attach" | "start";

/** One toolbar button, described once and rendered either in the full row or
 * the narrow "⋯" overflow menu. */
type TbarAction = {
  key: string;
  label: string;
  icon: ReactNode;
  variant: "primary" | "secondary" | "danger";
  title?: string;
  disabled: boolean;
  onClick: () => void;
};

/** Generous, because a cold IDE start (IntelliJ, VS Code) blows past a minute. */
const WINDOW_WAIT_MS = 150_000;
/** One backend attach_wait round: scans every 25ms in-process for this long,
 * then reports nothing found and the outer loop calls again. */
const ATTACH_WAIT_MS = 3_000;

function AppTabIcon({ app, installed, size }: { app: DesktopAppDef; installed: InstalledAppInfo[]; size?: number }) {
  const path = matchExe(app, installed);
  return <AppIcon path={path} icon={installed.find(item => item.exe_path === path)?.icon} size={size} />;
}

/**
 * Host desktop apps (DeepSeek Harness desktop, Cursor, …) inside the workbench.
 *
 * Each app is a tab; the tab body is a slot the backend positions the app's own
 * window over (the app window is reparented into the workbench, so it is not in
 * the DOM at all). Leaving the page parks it as a minimized desktop window;
 * reopening it outside the workbench leaves it independent.
 */
export default function DesktopAppsPage({ focused = false, onFocusChange }: { focused?: boolean; onFocusChange?: (value: boolean) => void }) {
  const { t } = useTranslation("desktopApps");
  const confirm = useConfirm();

  /**
   * Last known phase per app id. Switching apps used to reset every piece of
   * state, so coming back to an app that was still hosted flashed the "not
   * running" hero before the backend answered. The cache only feeds the first
   * frame; the per-app effect still corrects it.
   */
  const phaseCacheRef = useRef<Map<string, Phase>>(new Map());

  const invokeCancelRequest = useGlobalStore(s => s.invokeCancelRequest);
  const invokeLaunchApp = useGlobalStore((s) => s.invokeLaunchApp);
  const invokeKillApp = useGlobalStore((s) => s.invokeKillApp);
  const invokeIsAppRunning = useGlobalStore((s) => s.invokeIsAppRunning);
  const invokeScanInstalledApps = useGlobalStore((s) => s.invokeScanInstalledApps);
  const invokeScanDesktopApps = useGlobalStore((s) => s.invokeScanDesktopApps);
  const invokeDesktopEmbedFind = useGlobalStore((s) => s.invokeDesktopEmbedFind);
  const invokeAttach = useGlobalStore((s) => s.invokeDesktopEmbedAttach);
  const invokeDesktopEmbedAttach = useCallback((args: Parameters<typeof invokeAttach>[0]) =>
    enqueueWindowOperation(attachmentQueues, args.processName, () => invokeAttach(args)), [invokeAttach]);
  const invokeDesktopEmbedAttachWait = useGlobalStore((s) => s.invokeDesktopEmbedAttachWait);
  const invokeRelayout = useGlobalStore((s) => s.invokeDesktopEmbedRelayout);
  const nativeShow = useGlobalStore((s) => s.invokeDesktopEmbedShow);
  const nativePark = useGlobalStore(s => s.invokeDesktopEmbedPark);
  const nativeResume = useGlobalStore(s => s.invokeDesktopEmbedResume);
  const nativeFocus = useGlobalStore((s) => s.invokeDesktopEmbedFocus);
  const invokeDesktopEmbedSetVeilBgr = useGlobalStore((s) => s.invokeDesktopEmbedSetVeilBgr);
  const invokeDesktopEmbedRestore = useGlobalStore((s) => s.invokeDesktopEmbedRestore);
  const invokeDesktopEmbedDetach = useGlobalStore((s) => s.invokeDesktopEmbedDetach);
  const invokeDesktopEmbedCandidates = useGlobalStore((s) => s.invokeDesktopEmbedCandidates);
  const nativePick = useGlobalStore((s) => s.invokeDesktopEmbedAttachWindow);
  const invokeDesktopEmbedAttachWindow = useCallback((args: Parameters<typeof nativePick>[0]) =>
    enqueueWindowOperation(attachmentQueues, args.processName, () => nativePick(args)), [nativePick]);
  const invokeDesktopEmbedList = useGlobalStore((s) => s.invokeDesktopEmbedList);
  const invokeDesktopEmbedProcessForExe = useGlobalStore(
    (s) => s.invokeDesktopEmbedProcessForExe
  );

  const [custom, setCustom] = useState<DesktopAppDef[]>(() => loadCustomApps());
  // Land on the app used last time: always opening on the first built-in app
  // was one of the reasons switching felt like work. A remembered id whose app
  // is gone (a removed custom entry) must fall back, or no tab is selected.
  const [activeId, setActiveId] = useState<string>(() => {
    const remembered = loadActiveId(BUILTIN_DESKTOP_APPS[0].id);
    const known = [...BUILTIN_DESKTOP_APPS, ...loadCustomApps()].some(
      (app) => app.id === remembered
    );
    return known ? remembered : BUILTIN_DESKTOP_APPS[0].id;
  });
  /** Merged shortcuts + full scan — used by matchExe when starting an app. */
  const [installed, setInstalled] = useState<InstalledAppInfo[]>(() => {
    const shortcuts = loadInstalledShortcutsCache();
    const all = loadInstalledAllCache();
    return [...shortcuts, ...all];
  });
  /** Start-Menu/Desktop shortcuts — what the library shows by default. */
  const [installedShortcuts, setInstalledShortcuts] = useState<InstalledAppInfo[]>(() =>
    loadInstalledShortcutsCache()
  );
  /** Registry + Program Files scan — only listed on request (runtimes, SDKs). */
  const [installedAll, setInstalledAll] = useState<InstalledAppInfo[]>(() =>
    loadInstalledAllCache()
  );
  /** Full registry scan is deferred until the user asks for it. */
  const [fullScanLoading, setFullScanLoading] = useState(false);
  const fullScanStartedRef = useRef(false);
  /**
   * App id → the image name that really owns its window. Filled the first time
   * a name derived from the file name fails to find anything (launchers,
   * renamed vendor binaries), and remembered across restarts.
   */
  const [processOverrides, setProcessOverrides] = useState<Record<string, string>>(() =>
    loadProcessNames()
  );
  const [libraryTarget, setLibraryTarget] = useState<PaneTarget | null>(null);
  const libraryTargetRef = useRef(libraryTarget);
  libraryTargetRef.current = libraryTarget;
  const libraryOpen = libraryTarget !== null;
  const pageRef = useRef<HTMLDivElement>(null);
  const [pageWidth, setPageWidth] = useState(0);
  const [splitRatio, setSplitRatio] = useState(loadSplitRatio);
  const [resizingSplit, setResizingSplit] = useState(false);
  const libraryButtonRef = useRef<HTMLButtonElement>(null);
  const libraryOpenerRef = useRef<HTMLElement | null>(null);
  const pickerDialogRef = useRef<HTMLDivElement>(null);
  const launchRequestRef = useRef("");
  const [waitSeconds, setWaitSeconds] = useState(0);
  /**
   * Slot layout. `single` is today's behavior to the pixel; `split` shows a
   * second pane beside the primary one. Launch and executable resolution
   * belong to whichever app is the active tab.
   */
  const [splitRequested, setSplitView] = useState<boolean>(() => loadSplitView());
  const splitView = splitRequested && pageWidth >= 960;
  const libraryDocked = libraryOpen && pageWidth >= 1120 && !splitView;
  const libraryBlocking = libraryOpen && !libraryDocked;
  const [activeSide, setActiveSide] = useState(loadActivePaneSide);
  const otherSide: DesktopPaneSide = activeSide === "left" ? "right" : "left";
  /** App parked in the inactive pane ("" = chooser), independent of its side. */
  const [slotBId, setSlotBId] = useState<string>(() => loadSlotBId());
  const [slotBPhase, setSlotBPhase] = useState<Phase>("checking");
  const [slotBBusy, setSlotBBusy] = useState(false);
  /** One-shot "settings could not be saved" chip (storage full / blocked). */
  const [storageWarn, setStorageWarn] = useState(false);
  /** Tab strip order the user dragged into (persisted; unknown ids sort last). */
  const [tabOrder, setTabOrder] = useState<string[]>(() => loadTabOrder());
  /**
   * Which webview overlay currently covers the slot. The hosted window is a
   * native child painting above the webview, so any of these needs it hidden;
   * visibility is recomputed from the whole set on every transition, so two
   * overlapping overlays (menu → picker, library under picker) can never
   * double-fire a hide/show race or leave the window stuck hidden.
   */
  const overlaysRef = useRef({ library: false, picker: false, menu: false, confirm: false });
  /** Coalescing timer for setOverlay: the last flag set within a tick wins. */
  const overlaySyncTimerRef = useRef(0);
  const overlayWaitersRef = useRef<Array<() => void>>([]);
  /**
   * The name derived from the .exe found nothing and the backend is resolving
   * which image really owns the window (launchers, renamed binaries). Showing
   * this beats a bare "等待窗口出现…" that never explains itself.
   */
  const [locating, setLocating] = useState(false);
  /** The installed-app scan IPC died — the library must say why it is empty. */
  const [installedScanFailed, setInstalledScanFailed] = useState(false);
  const [phase, setPhase] = useState<Phase>("checking");
  const [busy, setBusy] = useState(false);
  const [managementError, setManagementError] = useState("");
  const [windowTitle, setWindowTitle] = useState<string>("");
  /** Win32 class of the adopted window — makes a wrong pick visible on hover. */
  const [windowClass, setWindowClass] = useState<string>("");
  /** Set when the adopted window cannot paint anything (see `verify` in Rust). */
  const [warning, setWarning] = useState<string>("");
  /** Why the last adopt attempt failed, verbatim from the backend. */
  const [errorText, setErrorText] = useState<string>("");
  const noMainWindow = errorText.startsWith("[NO_MAIN_WINDOW]");
  const [waitingForExisting, setWaitingForExisting] = useState(false);
  /** Window picker: open state plus the list it was opened with. */
  const [picking, setPicking] = useState(false);
  const [pickerList, setPickerList] = useState<DesktopWindowCandidate[]>([]);
  const [pickerQuery, setPickerQuery] = useState("");
  const [pickerError, setPickerError] = useState("");
  /** Row highlighted by the arrow keys (-1 = nothing, Enter is a no-op). */
  const [pickerActive, setPickerActive] = useState(-1);

  /**
   * Processes whose window is currently parented into the workbench (backed by
   * `desktop_embed_list` on mount). Switching to one of these can show it right
   * away instead of waiting for `find` to confirm — that round trip was the
   * visible pause on every tab switch.
   */
  const hostedRef = useRef<Set<string>>(new Set());
  /** Explicit attach or launch request to finish after activating a pane. */
  const pendingPaneActionRef = useRef<{ id: string; action: PaneAction } | null>(null);
  const startAndAttachRef = useRef<(() => Promise<void>) | null>(null);
  /**
   * Bumped by "取消": a startAndAttach run whose token no longer matches must
   * unwind without touching state — the canceller already reset it. A token
   * (not a boolean) also makes a rapid start→cancel→start unambiguous.
   */
  const cancelLaunchRef = useRef(0);
  /**
   * The process the ACTIVE slot last attached ("" = none). The next effect
   * start reads this for orphan detection: a window still on screen whose
   * handoff never got registered must be hidden by someone, or it floats
   * over the new tab forever.
   */
  const lastActiveHostedRef = useRef("");
  /** Mirror of the secondary slot's process, read at effect start w/o deps. */
  const slotBProcessRef = useRef("");
  /** Attach the window to the secondary pane's current layout. */
  const attachSlotBRef = useRef<(() => Promise<void>) | null>(null);

  const slotRef = useRef<HTMLDivElement>(null);
  const slotBRef = useRef<HTMLDivElement>(null);
  const paneSyncRef = useRef<{ active?: () => void; other?: () => void }>({});

  useEffect(() => {
    if (!isTauri()) return;
    // A docked top-level window follows the slot in screen coordinates.
    const moved = getCurrentWindow().onMoved(() => {
      paneSyncRef.current.active?.();
      paneSyncRef.current.other?.();
    }).catch(() => undefined);
    return () => { void moved.then((unlisten) => unlisten?.()); };
  }, []);
  const storageWarnTimer = useRef(0);
  const attachedRef = useRef(false);
  const aliveRef = useRef(true);
  const activeIdRef = useRef(activeId);
  /** Live process name for listeners that must not re-subscribe per tab. */
  const processNameRef = useRef(BUILTIN_DESKTOP_APPS[0].processName);
  /** Bumped on every per-app effect run; stale async results must not win. */
  const generationRef = useRef(0);
  const ownsPane = useCallback((key: string) => !!pageRef.current?.isConnected &&
    [processNameRef.current, slotBProcessRef.current].some(name => name.trim().toLowerCase() === key), []);
  const invokeDesktopEmbedShow = useCallback((name: string, visible: boolean) =>
    !visible || ownsPane(name.trim().toLowerCase()) ? nativeShow(name, visible) : Promise.resolve(), [nativeShow, ownsPane]);
  const invokeDesktopEmbedFocus = useCallback((name: string) =>
    ownsPane(name.trim().toLowerCase()) ? nativeFocus(name) : Promise.resolve(), [nativeFocus, ownsPane]);
  const retireAdoption = useCallback((name: string) => {
    if (pageRef.current?.isConnected) return hideUnusedPane(name, nativeShow);
    return parkOnRouteExit(name, nativePark).catch(() => hideUnusedPane(name, nativeShow));
  }, [nativePark, nativeShow]);
  const findPane = useCallback(async (name: string, getRect: () => SlotRect | null, current: () => boolean) => {
    let resumed: DesktopWindowInfo | null = null;
    // Measure after the previous park and the first responsive layout, not
    // before waiting (a saved split can replace the initial single slot).
    await enqueueShow(name, async () => {
      if (!current() || !ownsPane(name.trim().toLowerCase())) return;
      const rect = getRect();
      if (rect && rect.width >= 2 && rect.height >= 2) {
        resumed = await nativeResume({ processName: name, ...rect }).catch(() => null);
      }
    });
    return resumed ?? (current() ? invokeDesktopEmbedFind(name) : null);
  }, [invokeDesktopEmbedFind, nativeResume, ownsPane]);
  const invokeDesktopEmbedRelayout = useCallback((args: Parameters<typeof invokeRelayout>[0]) =>
    enqueueWindowOperation(relayoutQueues, args.processName, async (): Promise<DesktopRelayoutResult> =>
      ownsPane(args.processName.trim().toLowerCase()) ? invokeRelayout(args) : { state: "ok", title: "", class: "", warning: "" }),
    [invokeRelayout, ownsPane]);
  const pickerSearchRef = useRef<HTMLInputElement>(null);
  const pickerListRef = useRef<HTMLUListElement>(null);
  /** Focused element when the picker opened; restored if nothing is embedded. */
  const returnFocusRef = useRef<HTMLElement | null>(null);

  /**
   * Slot rect plus the live devicePixelRatio. The backend maps CSS px to
   * physical px with this instead of the bare DPI scale: WebView2's
   * devicePixelRatio also carries page zoom (Ctrl+wheel) and per-monitor DPI
   * changes, so the hosted window stays glued to the slot in both cases.
   */
  const slotRect = useCallback(
    () => {
      const rect = slotRef.current?.getBoundingClientRect();
      if (!rect) return null;
      return {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
        dpr: window.devicePixelRatio,
      };
    },
    []
  );

  /** Any webview overlay open right now? The effect reads this as a ref. */
  const anyOverlayOpen = useCallback(
    () => Object.values(overlaysRef.current).some(Boolean),
    []
  );

  const syncOtherVisibility = useCallback(() => {
    const process = slotBProcessRef.current;
    if (!process || !hostedRef.current.has(process.trim().toLowerCase())) return;
    return enqueueShow(process, async () => {
      if (slotBProcessRef.current === process) {
        const rect = slotBRef.current?.getBoundingClientRect();
        if (!anyOverlayOpen() && rect && rect.width >= 2 && rect.height >= 2) {
          await invokeDesktopEmbedRelayout({ processName: process, x: rect.x, y: rect.y, width: rect.width, height: rect.height, dpr: window.devicePixelRatio }).catch(() => undefined);
        }
        if (slotBProcessRef.current !== process) return;
        await invokeDesktopEmbedShow(process, !anyOverlayOpen()).catch(() => undefined);
      }
    });
  }, [anyOverlayOpen, invokeDesktopEmbedRelayout, invokeDesktopEmbedShow]);

  /** Coalesce overlay transitions so both native windows stay behind the dialogs. */
  const setOverlay = useCallback(
    (key: "library" | "picker" | "menu" | "confirm", open: boolean): Promise<void> => {
      overlaysRef.current[key] = open;
      window.clearTimeout(overlaySyncTimerRef.current);
      return new Promise<void>((resolve) => {
        overlayWaitersRef.current.push(resolve);
        overlaySyncTimerRef.current = window.setTimeout(() => {
          const waiters = overlayWaitersRef.current.splice(0);
          const primary = processNameRef.current;
          const visibility = [syncOtherVisibility()];
          if (attachedRef.current) {
            visibility.push(enqueueShow(primary, async () => {
              if (attachedRef.current && processNameRef.current === primary) {
                const rect = slotRect();
                if (!anyOverlayOpen() && rect) await invokeDesktopEmbedRelayout({ processName: primary, ...rect }).catch(() => undefined);
                if (!attachedRef.current || processNameRef.current !== primary) return;
                await invokeDesktopEmbedShow(primary, !anyOverlayOpen()).catch(() => undefined);
              }
            }));
          }
          void Promise.all(visibility).then(async () => {
            if (!anyOverlayOpen() && !libraryTargetRef.current && attachedRef.current && processNameRef.current === primary) {
              await invokeDesktopEmbedFocus(primary).catch(() => undefined);
            }
          }).finally(() => { waiters.forEach(done => done()); });
        }, 0);
      });
    },
    [anyOverlayOpen, invokeDesktopEmbedFocus, invokeDesktopEmbedRelayout, invokeDesktopEmbedShow, slotRect, syncOtherVisibility]
  );

  /**
   * For sites that flip an overlay flag DIRECTLY (adopt / switch / remove
   * paths, which manage visibility through the per-app effect): drop any
   * coalescing operation that was computed from the now-stale flag set.
   */
  const cancelOverlaySync = useCallback(() => {
    window.clearTimeout(overlaySyncTimerRef.current);
    overlayWaitersRef.current.splice(0).forEach(done => done());
  }, []);

  useLayoutEffect(() => {
    const el = pageRef.current;
    if (!el) return;
    const observer = new ResizeObserver(() => setPageWidth(el.clientWidth));
    observer.observe(el);
    setPageWidth(el.clientWidth);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (overlaysRef.current.library !== libraryBlocking) void setOverlay("library", libraryBlocking);
  }, [libraryBlocking, setOverlay]);

  useEffect(() => {
    if (!isWaiting(phase)) { setWaitSeconds(0); return; }
    const start = Date.now();
    const timer = window.setInterval(() => setWaitSeconds(Math.floor((Date.now() - start) / 1000)), 1000);
    return () => window.clearInterval(timer);
  }, [phase, activeId]);

  useEffect(() => () => {
    window.clearTimeout(overlaySyncTimerRef.current);
    overlayWaitersRef.current.splice(0).forEach(done => done());
    document.body.classList.remove("resizing");
  }, []);

  const apps = useMemo(() => {
    const all = dedupeApps([...BUILTIN_DESKTOP_APPS, ...custom]);
    // The user's dragged order wins; ids the order does not know yet (a fresh
    // install, a newly added app) keep their natural order at the end — the
    // sort is stable, so equal ranks never reshuffle.
    const rank = new Map(tabOrder.map((id, index) => [id, index]));
    return [...all].sort(
      (a, b) =>
        (rank.get(a.id) ?? Number.MAX_SAFE_INTEGER) -
        (rank.get(b.id) ?? Number.MAX_SAFE_INTEGER)
    );
  }, [custom, tabOrder]);
  const active = useMemo(
    () => apps.find((app) => app.id === activeId) ?? apps[0],
    [apps, activeId]
  );
  /** The name every embed command matches on: the resolved one wins. */
  const processName = processOverrides[active.id] ?? active.processName;
  const configuredExePath = loadExePath(active.id) ?? active.exePath;
  activeIdRef.current = activeId;
  processNameRef.current = processName;

  // Losing an HWND doesn't imply the process exited (close-to-tray apps).
  // Keep the launch button out of the way until we know which action is valid.
  const checkAfterFrameLoss = useCallback(async (name: string, current: () => boolean, update: (p: Phase) => void) => {
    update("checking");
    const runningNow = await invokeIsAppRunning(name).catch(() => true);
    if (current()) update(runningNow ? "running" : "idle");
  }, [invokeIsAppRunning]);

  const activeFrameLost = useCallback(() => {
    const gen = generationRef.current, intent = cancelLaunchRef.current;
    attachedRef.current = false;
    hostedRef.current.delete(processName.trim().toLowerCase());
    void checkAfterFrameLoss(processName, () => aliveRef.current && gen === generationRef.current
      && intent === cancelLaunchRef.current && !attachedRef.current, setPhase);
  }, [checkAfterFrameLoss, processName]);

  /** Everything the backend could host right now: status dots + library list. */
  const running = useRunningApps();

  const label = useCallback(
    (app: DesktopAppDef) => (app.labelKey ? t(app.labelKey) : app.label ?? app.processName),
    [t]
  );

  /** A candidate's human name: its title, or its class when it has none. */
  const winName = useCallback(
    (c: DesktopWindowCandidate) => c.title.trim() || t("win.fallback", { class: c.class }),
    [t]
  );

  // One ordered row list shared by rendering and keyboard navigation, so
  // Enter always adopts the row the arrow keys highlight.
  const pickerRows = useMemo(() => {
    const needle = pickerQuery.trim().toLowerCase();
    const shown = needle
      ? pickerList.filter((c) =>
          [c.title, c.class, c.hwnd, c.processName, String(c.pid)].some((field) =>
            String(field ?? "").toLowerCase().includes(needle)
          )
        )
      : pickerList;
    // Windows shown on the desktop first (recommended on top); the currently
    // hidden ones below. Both are adoptable — taking one over reveals it.
    const visible = shown
      .filter((c) => c.visible || c.current)
      .sort(
        (a, b) =>
          Number(b.current) - Number(a.current) ||
          Number(b.recommended) - Number(a.recommended) ||
          b.area - a.area
      );
    const hidden = shown.filter((c) => !c.visible && !c.current);
    return { shown, visible, hidden, rows: [...visible, ...hidden] };
  }, [pickerList, pickerQuery]);

  useEffect(() => {
    setPickerActive(-1);
  }, [pickerQuery, pickerList]);

  useEffect(() => {
    if (!picking) return;
    (pickerSearchRef.current ?? pickerDialogRef.current)?.focus();
  }, [picking, !!pickerList.length]);

  useEffect(() => {
    if (!picking || pickerActive < 0) return;
    const rows = pickerListRef.current?.querySelectorAll<HTMLElement>(".dapps-picker-row");
    rows?.[pickerActive]?.scrollIntoView({ block: "nearest" });
  }, [pickerActive, picking]);

  // Shortcuts seed the library (and matchExe). The full registry scan is
  // deferred until the user toggles “全部程序” or types a search that needs it.
  // Cache paints the first frame; this quietly refreshes in the background.
  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const shortcuts = await invokeScanDesktopApps();
        if (cancelled) return;
        setInstalledShortcuts(shortcuts);
        saveInstalledShortcutsCache(shortcuts);
        setInstalled((prevAll) => {
          const allOnly = prevAll.filter(
            (item) =>
              !shortcuts.some(
                (shortcut) =>
                  shortcut.exe_path.toLowerCase() === item.exe_path.toLowerCase()
              )
          );
          return [...shortcuts, ...allOnly];
        });
        setInstalledScanFailed(false);
      } catch {
        /* keep the cached list: a failed refresh must not empty the library */
        if (!cancelled && loadInstalledShortcutsCache().length === 0) {
          setInstalledScanFailed(true);
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [invokeScanDesktopApps]);

  // Seed "what we already host" once: a tab whose window is still parented in
  // can be shown immediately instead of going through `find` first.
  useEffect(() => {
    let cancelled = false;
    void invokeDesktopEmbedList()
      .then((list) => {
        if (cancelled) return;
        for (const info of list) {
          if (!info.attached) continue;
          hostedRef.current.add(info.processName.trim().toLowerCase());
          hideUnusedPane(info.processName, nativeShow);
        }
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [invokeDesktopEmbedList, nativeShow]);

  // Keep the phase cache in step with the live state, so switching away always
  // leaves the true phase behind.
  useEffect(() => {
    phaseCacheRef.current.set(activeId, phase);
  }, [activeId, phase]);

  /**
   * Place the slot a couple more times right after an adoption.
   *
   * Shells that restore a saved window size (or re-apply their own decorations)
   * do it a beat after the takeover; the 400ms heartbeat alone can lose that
   * race and leave a window that is parented but visibly smaller than the slot.
   */
  const nudgeGeometry = useCallback(
    (targetId: string, process: string) => {
      for (const delay of [250, 700]) {
        window.setTimeout(() => {
          if (
            !aliveRef.current ||
            activeIdRef.current !== targetId ||
            !attachedRef.current
          ) {
            return;
          }
          const rect = slotRect();
          if (!rect || rect.width < 2 || rect.height < 2) return;
          void invokeDesktopEmbedRelayout({ processName: process, ...rect }).catch(
            () => undefined
          );
        }, delay);
      }
    },
    [invokeDesktopEmbedRelayout, slotRect]
  );

  const flipActiveSide = useCallback(() => {
    setActiveSide(otherSide);
    saveActivePaneSide(otherSide);
  }, [otherSide]);

  /** Give an app the full controls of the active pane while preserving its on-screen side. */
  const switchApp = useCallback(
    (id: string, options: { target?: PaneTarget; action?: PaneAction; clearPrevious?: boolean } = {}) => {
      const previous = activeIdRef.current;
      if (id === previous) return;
      pendingPaneActionRef.current = options.action ? { id, action: options.action } : null;
      cancelLaunchRef.current += 1;
      pushRecentAppId(id);
      if (launchRequestRef.current) void invokeCancelRequest(launchRequestRef.current).catch(() => undefined);
      phaseCacheRef.current.set(previous, parkedPhase(phase));
      setBusy(false);
      if ((splitView && id === slotBId) || (splitView && options.target === "other")) {
        const nextOther = options.clearPrevious ? "" : previous;
        setSlotBId(nextOther);
        saveSlotBId(nextOther);
        setSlotBPhase(nextOther && phase === "attached" ? "attached" : "idle");
        if (splitView) flipActiveSide();
      }
      saveActiveId(id);
      setActiveId(id);
      setPhase(phaseCacheRef.current.get(id) ?? "checking");
      setWarning("");
      setErrorText("");
    },
    [flipActiveSide, invokeCancelRequest, phase, slotBId, splitView]
  );

  /**
   * Drop a dragged tab onto `targetId`: the dragged app moves to the target's
   * position. Persist only after drop; keyboard buttons use the same operation.
   */
  const reorderTabs = useCallback(
    (draggedId: string, targetId: string) => {
      if (draggedId === targetId) return;
      const ids = apps.map((app) => app.id);
      const from = ids.indexOf(draggedId);
      const to = ids.indexOf(targetId);
      if (from < 0 || to < 0) return;
      ids.splice(to, 0, ...ids.splice(from, 1));
      setTabOrder(ids);
      saveTabOrder(ids);
    },
    [apps]
  );

  /** localStorage writes failing must be visible, not silent. */
  useEffect(() => {
    onStorageFailure(() => {
      setStorageWarn(true);
      window.clearTimeout(storageWarnTimer.current);
      storageWarnTimer.current = window.setTimeout(() => setStorageWarn(false), 6_000);
    });
    return () => {
      onStorageFailure(null);
      window.clearTimeout(storageWarnTimer.current);
    };
  }, []);

  /**
   * Which app the secondary pane hosts. "" whenever split is off, nothing is
   * parked there, or the parked app became the active tab (it must not be
   * managed by both panes). Deriving it here keeps the effect below free of
   * `activeId` as a dependency — switching primary tabs does not flicker the
   * secondary pane.
   */
  const slotBAppId = splitView && slotBId && slotBId !== activeId ? slotBId : "";
  const slotBApp = apps.find((app) => app.id === slotBAppId);
  const slotBProcess = slotBApp ? processOverrides[slotBApp.id] ?? slotBApp.processName : "";
  slotBProcessRef.current = slotBProcess;

  useLayoutEffect(() => {
    const unregister = registerDesktopPanes(ownsPane);
    return () => {
      unregister();
      // A desktop shortcut can reveal a hidden child. Unparent and minimize
      // the known frames, then reconcile with the native registry.
      const seen = new Set<string>();
      const park = (name: string) => {
        const key = name.trim().toLowerCase();
        if (!key || seen.has(key)) return;
        seen.add(key);
        void parkOnRouteExit(name, nativePark).catch(() => hideUnusedPane(name, nativeShow));
      };
      [processNameRef.current, slotBProcessRef.current, ...hostedRef.current].forEach(park);
      flushPendingHostedHides();
      void invokeDesktopEmbedList().then(list => list.forEach(info => {
        if (info.attached) park(info.processName);
      })).catch(() => undefined);
    };
  }, [invokeDesktopEmbedList, nativePark, nativeShow, ownsPane]);

  // The secondary pane probes for an existing window and tracks its geometry
  // once hosted. Only the pane's attach button can take over a new window.
  useEffect(() => {
    if (!slotBProcess) {
      setSlotBBusy(false);
      return;
    }
    const name = slotBProcess;
    const hostedKey = name.trim().toLowerCase();
    cancelPendingHostedHide(name);
    let alive = true;
    let attached = false;
    const rectOf = (): SlotRect | null => {
      const rect = slotBRef.current?.getBoundingClientRect();
      if (!rect) return null;
      return {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
        dpr: window.devicePixelRatio,
      };
    };

    const geometry = observePaneGeometry({
      element: slotBRef.current, rect: rectOf, current: () => alive,
      attached: () => attached,
      relayout: rect => invokeDesktopEmbedRelayout({ processName: name, ...rect }),
      onResult: result => {
        if (result.state !== "lost") return;
        attached = false;
        hostedRef.current.delete(hostedKey);
        void checkAfterFrameLoss(name, () => alive && !attached, setSlotBPhase);
      },
    });
    paneSyncRef.current.other = geometry.sync;

    const showHosted = () => {
      attached = true;
      hostedRef.current.add(hostedKey);
      setSlotBPhase("attached");
      void enqueueShow(name, async () => {
        if (!alive || anyOverlayOpen()) return;
        const rect = rectOf();
        if (rect && rect.width >= 2 && rect.height >= 2) {
          await invokeDesktopEmbedRelayout({ processName: name, ...rect }).catch(() => undefined);
        }
        if (alive && !anyOverlayOpen()) {
          await invokeDesktopEmbedShow(name, true).catch(() => undefined);
        }
      });
    };

    attachSlotBRef.current = async () => {
      const rect = rectOf();
      if (!alive || !rect || rect.width < 2 || rect.height < 2) return;
      setSlotBBusy(true);
      try {
        await invokeDesktopEmbedAttach({ processName: name, ...rect });
        if (alive) showHosted();
        else {
          void retireAdoption(name);
        }
      } catch {
        const runningNow = await invokeIsAppRunning(name).catch(() => true);
        if (alive) setSlotBPhase(runningNow ? "error" : "idle");
      } finally {
        if (alive) setSlotBBusy(false);
      }
    };

    setSlotBBusy(true);
    void (async () => {
      const found = await findPane(name, rectOf, () => alive).catch(() => null);
      if (!alive) return;
      if (found?.attached) showHosted();
      else {
        hostedRef.current.delete(hostedKey);
        const runningNow = !!found || await invokeIsAppRunning(name).catch(() => false);
        if (!alive) return;
        setSlotBPhase(runningNow ? "running" : "idle");
      }
      setSlotBBusy(false);
    })();

    return () => {
      alive = false;
      attachSlotBRef.current = null;
      paneSyncRef.current.other = undefined;
      geometry.dispose();
      if (attached && processNameRef.current !== name) {
        hideUnusedPane(name, invokeDesktopEmbedShow);
      }
    };
  }, [
    anyOverlayOpen,
    invokeDesktopEmbedAttach,
    findPane,
    retireAdoption,
    invokeDesktopEmbedRelayout,
    invokeDesktopEmbedShow,
    invokeIsAppRunning,
    slotBProcess,
    checkAfterFrameLoss,
  ]);

  /** Open the picker: the candidates at this moment, adoptable by handle. */
  const openPicker = useCallback(async () => {
    // The picker outlives a tab switch unless every step is pinned to the
    // app it was opened for: a late candidate list must never surface under
    // the next app's name.
    const gen = generationRef.current;
    const process = processName;
    const isCurrent = () => aliveRef.current && generationRef.current === gen;
    // Opening from the toolbar/menu keeps that control as the return target;
    // the in-dialog refresh button must not overwrite it.
    if (!picking) {
      returnFocusRef.current =
        document.activeElement instanceof HTMLElement ? document.activeElement : null;
    }
    setPickerActive(-1);
    setBusy(true);
    setPickerError("");
    try {
      let list = await invokeDesktopEmbedCandidates(process).catch(() => []);
      if (!isCurrent()) return;
      // relayout drops its map entry between remove and re-attach; if we came
      // back attached but no row is flagged current, that is the race — read
      // once more so the picker still marks the embedded window.
      if (attachedRef.current && !list.some((c) => c.current)) {
        list = await invokeDesktopEmbedCandidates(process).catch(() => list);
        if (!isCurrent()) return;
      }
      // The hosted window paints over the webview, so it would cover the very
      // dialog that is meant to replace it: hide it while choosing.
      setOverlay("picker", true);
      setPickerList(list);
      setPickerQuery("");
      setPicking(true);
    } finally {
      if (isCurrent()) setBusy(false);
    }
  }, [invokeDesktopEmbedCandidates, picking, processName, setOverlay]);

  /** Close the picker, bringing the adopted window back if it is still ours. */
  const closePicker = useCallback(() => {
    setPicking(false);
    setPickerActive(-1);
    // One show+focus, computed from the whole overlay set: the library may
    // still be open underneath, in which case the window stays hidden.
    void setOverlay("picker", false);
    if (!attachedRef.current) {
      // Nothing to hand focus to: put it back on the control that opened the
      // dialog (the menu item that triggered it is already unmounted, so fall
      // back to the toolbar's picker button / overflow trigger).
      const target = returnFocusRef.current;
      if (target?.isConnected) {
        target.focus();
        return;
      }
      const pickerAction = Array.from(
        document.querySelectorAll<HTMLElement>('[data-action="picker"]')
      ).find((el) => el.offsetParent !== null);
      (
        pickerAction ??
        document.querySelector<HTMLElement>('.dapps-actions [aria-haspopup="menu"]')
      )?.focus();
    }
  }, [setOverlay]);

  /** Adopt exactly the window the user clicked. */
  const attachPicked = useCallback(
    async (hwnd: string) => {
      const rect = slotRect();
      if (!rect) return;
      const gen = generationRef.current;
      const process = processName;
      const isCurrent = () => aliveRef.current && generationRef.current === gen;
      setBusy(true);
      try {
        const info: DesktopWindowInfo = await invokeDesktopEmbedAttachWindow({
          processName: process,
          hwnd,
          ...rect,
        });
        if (!isCurrent()) {
          // Adopted after the user left this app: undo the visibility exactly
          // like the auto-attach path, so it cannot float over the workbench.
          void retireAdoption(process);
          return;
        }
        hostedRef.current.add(process.trim().toLowerCase());
        attachedRef.current = true;
        lastActiveHostedRef.current = process;
        setErrorText("");
        setWindowTitle(info.title);
        setWindowClass(info.class);
        setWarning(info.warning);
        setPhase("attached");
        nudgeGeometry(active.id, process);
        closePicker();
      } catch (err) {
        if (isCurrent()) {
          const message = err instanceof Error ? err.message : String(err);
          setPickerError(message);
          // A failed replacement leaves the existing hosted frame intact.
          if (!attachedRef.current) {
            setErrorText(message);
            setPhase("error");
          }
          // Stay in the picker and refresh the list — closing then reopening
          // is a worse recovery loop than correcting the pick in place.
          const list = await invokeDesktopEmbedCandidates(process).catch(() => []);
          if (isCurrent()) setPickerList(list);
        }
      } finally {
        if (isCurrent()) setBusy(false);
      }
    },
    [
      active.id,
      closePicker,
      invokeDesktopEmbedAttachWindow,
      invokeDesktopEmbedCandidates,
      retireAdoption,
      nudgeGeometry,
      processName,
      slotRect,
    ]
  );

  /** Arrow keys move the highlight, Enter adopts it; focus stays in search. */
  const onPickerKeyDown = useCallback(
    (event: ReactKeyboardEvent<HTMLDivElement>) => {
      if (event.key === 'Tab') {
        const controls = [...event.currentTarget.querySelectorAll<HTMLElement>('button:enabled, input:enabled')];
        const first = controls[0], last = controls[controls.length - 1];
        if (!first) event.preventDefault();
        else if (event.shiftKey && (document.activeElement === first || document.activeElement === event.currentTarget)) { event.preventDefault(); last.focus(); }
        else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first.focus(); }
        return;
      }
      if (event.key !== "ArrowDown" && event.key !== "ArrowUp" && event.key !== "Enter") return;
      const adoptable = pickerRows.rows
        .map((candidate, index) => (candidate.current ? -1 : index))
        .filter((index) => index >= 0);
      if (adoptable.length === 0) return;
      if (event.nativeEvent.isComposing || event.keyCode === 229) return;
      if (event.key === "Enter") {
        // Enter belongs to the focused button (adopt / refresh) unless the
        // search box itself has focus.
        if (event.target !== pickerSearchRef.current || busy || pickerActive < 0) return;
        const candidate = pickerRows.rows[pickerActive];
        if (!candidate || candidate.current) return;
        event.preventDefault();
        void attachPicked(candidate.hwnd);
        return;
      }
      event.preventDefault();
      const at = adoptable.indexOf(pickerActive);
      const next =
        event.key === "ArrowDown"
          ? adoptable[at < 0 ? 0 : Math.min(at + 1, adoptable.length - 1)]
          : adoptable[at < 0 ? adoptable.length - 1 : Math.max(at - 1, 0)];
      setPickerActive(next);
    },
    [attachPicked, busy, pickerActive, pickerRows]
  );

  /** Adopt the app's window into the slot. `false` = no window to adopt. */
  const attach = useCallback(
    async (): Promise<boolean> => {
      const rect = slotRect();
      if (!rect || rect.width < 2 || rect.height < 2) return false;
      const gen = generationRef.current;
      const isCurrent = () => aliveRef.current && generationRef.current === gen;
      try {
        const info: DesktopWindowInfo = await invokeDesktopEmbedAttach({
          processName,
          ...rect,
        });
        if (!isCurrent()) {
          // Adopted while the user already left: the effect cleanup for this
          // app has already run, so nothing else would hide this window — it
          // would keep floating over the workbench. Undo the adoption's
          // visibility here, exactly like startAndAttach does.
          void retireAdoption(processName);
          return true;
        }
        hostedRef.current.add(processName.trim().toLowerCase());
        attachedRef.current = true;
        lastActiveHostedRef.current = processName;
        setErrorText("");
        setWindowTitle(info.title);
        setWindowClass(info.class);
        setWarning(info.warning);
        setPhase("attached");
        nudgeGeometry(active.id, processName);
        if (anyOverlayOpen()) {
          // An attach forces the native window visible; with a dialog up it
          // would cover it, so re-apply the visibility the overlay set wants.
          void setOverlay("library", overlaysRef.current.library);
        }
        await enqueueShow(processName, async () => {
          if (!isCurrent() || anyOverlayOpen()) return;
          const latest = slotRect();
          if (latest) await invokeDesktopEmbedRelayout({ processName, ...latest });
          if (!isCurrent() || anyOverlayOpen()) return;
          await invokeDesktopEmbedShow(processName, true);
          if (isCurrent() && !anyOverlayOpen() && !libraryTargetRef.current) await invokeDesktopEmbedFocus(processName);
        });
        return true;
      } catch (err) {
        if (isCurrent()) {
          attachedRef.current = false;
          setErrorText(err instanceof Error ? err.message : String(err));
        }
        return false;
      }
    },
    [
      active.id,
      anyOverlayOpen,
      invokeDesktopEmbedAttach,
      invokeDesktopEmbedFocus,
      invokeDesktopEmbedRelayout,
      invokeDesktopEmbedShow,
      retireAdoption,
      nudgeGeometry,
      processName,
      setOverlay,
      slotRect,
    ]
  );

  const reattach = useCallback(async () => {
    const gen = generationRef.current;
    ++cancelLaunchRef.current;
    setLocating(false);
    setBusy(true);
    try {
      if (await attach()) return;
      const runningNow = await invokeIsAppRunning(processName).catch(() => true);
      if (aliveRef.current && generationRef.current === gen && activeIdRef.current === active.id) {
        if (!runningNow) setErrorText("");
        setPhase(runningNow ? "error" : "idle");
      }
    } finally {
      if (aliveRef.current && generationRef.current === gen) setBusy(false);
    }
  }, [active.id, attach, invokeIsAppRunning, processName]);

  // Probe the active app and restore windows already hosted by the workbench.
  // An external window stays independent until the user requests an attach.
  useEffect(() => {
    // `aliveRef` alone cannot tell one app's effect from the next: the new
    // effect flips it back to true while the old app's async work is still in
    // flight. A generation token is what makes "this result is mine" decidable.
    const gen = ++generationRef.current;
    const isCurrent = () => aliveRef.current && generationRef.current === gen;
    // A slow route-entry probe must not replace a newer explicit launch/attach.
    const probeIntent = cancelLaunchRef.current;
    const probeCurrent = () => isCurrent() && cancelLaunchRef.current === probeIntent;
    aliveRef.current = true;
    attachedRef.current = false;
    // This window is coming back on screen (or about to be adopted): its own
    // parked hide must never fire mid-show.
    cancelPendingHostedHide(processName);
    // Orphan guard: the outgoing window is normally parked for a hide by this
    // effect's cleanup (attached → switch). But when the heartbeat had already
    // declared it lost (attachedRef false → no handoff registered), nobody
    // would ever hide it — the window floats over the new tab forever, its
    // map entry stale while the actual window is alive and shown. Hide it
    // here, unless the normal handoff did register, or it now lives in the
    // secondary pane.
    const previousHosted = lastActiveHostedRef.current;
    lastActiveHostedRef.current = "";
    if (
      previousHosted &&
      previousHosted !== processName.trim().toLowerCase() &&
      previousHosted !== slotBProcessRef.current &&
      !pendingHostedHides.has(previousHosted)
    ) {
      hideUnusedPane(previousHosted, invokeDesktopEmbedShow);
    }
    setWindowTitle("");
    setWindowClass("");
    setManagementError("");
    setWarning("");
    setErrorText("");
    setLocating(false);
    // A picker opened for the previous app must not survive the switch: its
    // list carries old HWNDs and would be adopted under the new process name.
    setPicking(false);
    setPickerList([]);
    setPickerQuery("");
    // The window checks run every 400ms and some engines blink their frame
    // (Electron re-composition) — a warn chip must not flash for one bad
    // tick, nor stick forever once the state has cleared.
    let warnStreak = 0;
    let warnCode = "";
    /**
     * Whether this effect run already revealed the window. The optimistic
     * path shows it before `find` answers; when `find` then confirms, a
     * second show would re-run the backend focus cycle (hide → focus → show)
     * — the visible double blink on every tab switch.
     */
    let shownThisRun = false;

    const applyRelayout = (result: DesktopRelayoutResult) => {
      if (!isCurrent() || !attachedRef.current) return;
      // The backend repairs the link itself: take over a window the app
      // un-parented, or adopt the fresh frame that replaced a dead one.
      if (result.state === "lost") {
        activeFrameLost();
        return;
      }
      // Every result refreshes the triad — including plain "ok", so a
      // stale warn chip cannot outlive its cause.
      if (result.title) setWindowTitle(result.title);
      if (result.class) setWindowClass(result.class);
      const code = result.warning || "";
      if (!code) {
        warnStreak = 0;
        warnCode = "";
        setWarning("");
        return;
      }
      // Only surface a condition that persists (~1.2s): one-tick blips
      // while the app repaints its frame are not worth shouting about.
      if (code === warnCode) warnStreak += 1;
      else {
        warnCode = code;
        warnStreak = 1;
      }
      if (warnStreak >= 3) setWarning(code);
    };

    const geometry = observePaneGeometry({
      element: slotRef.current, rect: slotRect, current: isCurrent,
      attached: () => attachedRef.current,
      relayout: rect => invokeDesktopEmbedRelayout({ processName, ...rect }),
      onResult: applyRelayout,
    });

    /**
     * Reveal the hosted window — unless a webview overlay (library, picker,
     * menu, confirm) is on screen, in which case it must stay hidden: it is a
     * native child and would paint over the dialog. `overlaysRef` is read as a
     * ref because this effect must not re-subscribe on every dialog toggle.
     *
     * Order matters against flicker: `show(true)` displays at the LAST known
     * rect (SWP_NOMOVE|NOSIZE), so showing first and relayouting second made a
     * switched-to app visibly land at its stale geometry and then jump. Park
     * it at the slot's current rect while still hidden (relayout places with
     * HIDEWINDOW while the shown flag is 0), THEN show — the window appears
     * once, at the right place.
     */
    const showHosted = () => {
      if (anyOverlayOpen()) {
        void enqueueShow(processName, () =>
          invokeDesktopEmbedShow(processName, false).catch(() => undefined)
        );
        return;
      }
      shownThisRun = true;
      void enqueueShow(processName, async () => {
        if (!isCurrent() || anyOverlayOpen()) return;
        const rect = slotRect();
        if (rect && rect.width >= 2 && rect.height >= 2) {
          await invokeDesktopEmbedRelayout({ processName, ...rect }).catch(() => undefined);
        }
        if (!isCurrent() || anyOverlayOpen()) return;
        await invokeDesktopEmbedShow(processName, true).catch(() => undefined);
        if (isCurrent() && !anyOverlayOpen() && !libraryTargetRef.current) await invokeDesktopEmbedFocus(processName).catch(() => undefined);
      });
    };

    // Optimistic path: a window we already host can go back on screen before
    // `find` answers. The call below still runs and corrects us either way.
    const hostedKey = processName.trim().toLowerCase();
    if (hostedRef.current.has(hostedKey)) {
      const rect = slotRect();
      if (rect) {
        attachedRef.current = true;
        lastActiveHostedRef.current = processName;
        setPhase("attached");
        showHosted();
        void invokeDesktopEmbedRelayout({ processName, ...rect })
          .then((result) => {
            if (isCurrent()) applyRelayout(result);
          })
          .catch(() => undefined);
      }
    }

    void (async () => {
      setBusy(true);
      try {
        const found = await findPane(processName, slotRect, probeCurrent).catch(() => null);
        if (!probeCurrent()) return;
        if (!found) {
          hostedRef.current.delete(hostedKey);
          // Undo the optimistic state: the window is gone (app quit, or it was
          // never ours), and a stale `attached` would keep the heartbeat alive.
          attachedRef.current = false;
          // The name came from the .exe file name. Ask the backend which image
          // actually owns a window for the launch path: a launcher hands the
          // window to a differently named binary, and without this the app
          // never embeds no matter how often it is started.
          if (configuredExePath) setLocating(true);
          const resolved = configuredExePath
            ? await invokeDesktopEmbedProcessForExe(configuredExePath).catch(() => null)
            : null;
          if (!probeCurrent()) return;
          setLocating(false);
          const real = resolved?.trim() ?? "";
          if (real && real.toLowerCase() !== hostedKey) {
            saveProcessName(active.id, real);
            setProcessOverrides((prev) => ({ ...prev, [active.id]: real }));
            // The effect re-runs with the resolved name and finds the window.
            return;
          }
          const runningNow = await invokeIsAppRunning(processName).catch(() => false);
          if (!probeCurrent()) return;
          const pending = pendingPaneActionRef.current;
          if (pending?.id === active.id) pendingPaneActionRef.current = null;
          flushPendingHostedHides();
          setPhase(runningNow ? "running" : "idle");
          if (pending?.id === active.id) {
            if (runningNow) await reattach();
            else if (pending.action === "start") await startAndAttachRef.current?.();
          }
          return;
        }
        const action = pendingPaneActionRef.current?.id === active.id
          ? pendingPaneActionRef.current.action : undefined;
        if (action) pendingPaneActionRef.current = null;
        if (found.attached) {
          hostedRef.current.add(hostedKey);
          attachedRef.current = true;
          lastActiveHostedRef.current = processName;
          setWindowTitle(found.title);
          setWindowClass(found.class);
          // No setWarning here: the condition may have cleared while the page
          // was away, and a direct set would bypass the debounce below and
          // flash a stale chip until the first heartbeat corrects it.
          setPhase("attached");
          // The optimistic path may have shown it already: a second show
          // re-runs the backend focus cycle (hide → focus → show) — flicker.
          if (!shownThisRun) showHosted();
          if (!anyOverlayOpen()) {
            window.setTimeout(() => {
              if (isCurrent()) geometry.sync();
            }, 0);
          }
          return;
        }
        hostedRef.current.delete(hostedKey);
        attachedRef.current = false;
        // The placeholder has no incoming native show to flush the old window.
        flushPendingHostedHides();
        setPhase("running");
        if (action) await reattach();
      } finally {
        if (probeCurrent()) setBusy(false);
      }
    })();

    paneSyncRef.current.active = geometry.sync;

    return () => {
      aliveRef.current = false;
      cancelLaunchRef.current += 1;
      if (launchRequestRef.current) void invokeCancelRequest(launchRequestRef.current).catch(() => undefined);
      paneSyncRef.current.active = undefined;
      geometry.dispose();
      // Hide, do not detach: the app keeps its window and its state.
      if (!attachedRef.current) return;
      attachedRef.current = false;
      const genAtCleanup = gen;
      const previousActiveId = active.id;
      const processToHide = processName;
      const hide = () => {
        // But if this app became the active tab again, its effect has
        // already shown the window — hiding here would tuck away a live
        // pane (and the heartbeat would keep it hidden, shown=0).
        if (aliveRef.current && activeIdRef.current === previousActiveId) return;
        if (aliveRef.current && slotBProcessRef.current === processToHide) return;
        if (generationRef.current === genAtCleanup && aliveRef.current) return;
        hideUnusedPane(processToHide, invokeDesktopEmbedShow);
      };
      // Park only in-page tab switches. Route exit has already scheduled
      // hides for the full registry in the layout effect's cleanup.
      queueMicrotask(() => {
        if (!aliveRef.current) return;
        parkHostedHide(processToHide, hide);
      });
    };
  }, [
    active.id,
    anyOverlayOpen,
    configuredExePath,
    activeFrameLost,
    invokeIsAppRunning,
    invokeCancelRequest,
    findPane,
    invokeDesktopEmbedFocus,
    invokeDesktopEmbedProcessForExe,
    invokeDesktopEmbedShow,
    invokeDesktopEmbedRelayout,
    processName,
    reattach,
    slotRect,
  ]);

  // Keep the native reactivate veil in sync with `--float-bar-bg` so hide/show
  // flashes the theme's solid float surface instead of bare webview white.
  useEffect(() => {
    const sync = () => {
      void invokeDesktopEmbedSetVeilBgr(floatBarVeilBgr()).catch(() => undefined);
    };
    sync();
    window.addEventListener("app-theme-changed", sync);
    return () => window.removeEventListener("app-theme-changed", sync);
  }, [invokeDesktopEmbedSetVeilBgr]);

  // Launch only after explicit intent, then reveal the current request's result.
  const startAndAttach = useCallback(async (waitOnly = false) => {
    setBusy(true);
    setLocating(false);
    setErrorText("");
    setWaitingForExisting(waitOnly);
    // Token-scoped: "取消" bumps the ref and this run unwinds silently.
    const cancelToken = ++cancelLaunchRef.current;
    const launchGeneration = generationRef.current;
    const cancelled = () => cancelLaunchRef.current !== cancelToken || generationRef.current !== launchGeneration;
    const current = () => aliveRef.current && activeIdRef.current === active.id && !cancelled();
    try {
      const exe = matchExe(active, installed);
      if (!exe && !waitOnly) {
        // A tab switch while this was in flight must not rewrite the new tab's
        // phase; same guard as the rest of this callback.
        if (current()) setPhase("missing");
        return;
      }
      // Shared launch/resolve steps for both paths below.
      const launchNow = async (): Promise<boolean> => {
        if (cancelled() || !exe || waitOnly) return false;
        if (current()) setPhase("launching");
        try {
          await invokeLaunchApp(exe, active.args?.join(" "));
          return true;
        } catch (err) {
          if (current()) {
            setErrorText(
              t("error.launch", {
                message: err instanceof Error ? err.message : String(err),
              })
            );
            setPhase("error");
          }
          return false;
        }
      };
      // A window may already exist under a differently named image (launchers,
      // renamed vendor binaries): handing over to the per-app effect with the
      // real name beats launching a duplicate. Returns true when corrected.
      const resolveRealName = async (): Promise<boolean> => {
        if (!exe) return false;
        setLocating(true);
        const resolved = await invokeDesktopEmbedProcessForExe(exe).catch(() => null);
        if (!aliveRef.current || activeIdRef.current !== active.id || cancelled()) return false;
        setLocating(false);
        const real = resolved?.trim() ?? "";
        if (real && real.toLowerCase() !== processName.trim().toLowerCase()) {
          pendingPaneActionRef.current = { id: active.id, action: "attach" };
          saveProcessName(active.id, real);
          setProcessOverrides((prev) => ({ ...prev, [active.id]: real }));
          return true;
        }
        return false;
      };

      // Cold start fast path: no process → launch right away, no 3s detour.
      const runningNow = waitOnly || await invokeIsAppRunning(processName).catch(() => false);
      if (!aliveRef.current || activeIdRef.current !== active.id || cancelled()) return;
      let launchAttempted = false;
      if (!runningNow) {
        if (await resolveRealName()) return;
        if (cancelled()) return;
        launchAttempted = true;
        if (!(await launchNow())) return;
      }
      if (!aliveRef.current || activeIdRef.current !== active.id || cancelled()) return;
      setPhase("polling");
      // The backend hunts in a tight loop (25ms), so a window appearing on
      // the desktop is adopted within one frame of showing up — a JS timer
      // poll would leave it flashing there for a full tick first. Each call
      // waits ATTACH_WAIT_MS; loop until the overall deadline.
      const deadline = Date.now() + WINDOW_WAIT_MS;
      let lastError = "";
      while (Date.now() < deadline) {
        if (!aliveRef.current || activeIdRef.current !== active.id || cancelled()) return;
        const rect = slotRect();
        let info: DesktopWindowInfo | null = null;
        const requestId = `desktop-${crypto.randomUUID()}`;
        launchRequestRef.current = requestId;
        try {
          info = await enqueueWindowOperation(attachmentQueues, processName, () => current() ? invokeDesktopEmbedAttachWait({
            processName,
            requestId,
            x: rect?.x ?? 0,
            y: rect?.y ?? 0,
            width: rect?.width ?? 1,
            height: rect?.height ?? 1,
            dpr: rect?.dpr ?? window.devicePixelRatio,
            waitMs: waitOnly ? WINDOW_WAIT_MS : ATTACH_WAIT_MS,
          }) : Promise.resolve(null));
        } catch (err) {
          lastError = err instanceof Error ? err.message : String(err);
        } finally {
          if (launchRequestRef.current === requestId) launchRequestRef.current = "";
        }
        if (!current()) {
          // Within this route a newer request can own this hidden adoption.
          // Once unmounted, it must not remain a child over the next page.
          if (info && !pageRef.current?.isConnected) void retireAdoption(processName);
          return;
        }
        if (info) {
          attachedRef.current = true;
          lastActiveHostedRef.current = processName;
          hostedRef.current.add(processName.trim().toLowerCase());
          setErrorText("");
          setWindowTitle(info.title);
          setWindowClass(info.class);
          setWarning(info.warning);
          setPhase("attached");
          if (anyOverlayOpen()) {
            // The user opened a dialog while the app was still starting:
            // keep the freshly adopted window behind it.
            void setOverlay("library", overlaysRef.current.library);
          }
          await enqueueShow(processName, async () => {
            if (!current() || anyOverlayOpen()) return;
            const latest = slotRect();
            if (latest) await invokeDesktopEmbedRelayout({ processName, ...latest });
            if (!current() || anyOverlayOpen()) return;
            await invokeDesktopEmbedShow(processName, true);
            if (current() && !anyOverlayOpen() && !libraryTargetRef.current) await invokeDesktopEmbedFocus(processName);
          });
          nudgeGeometry(active.id, processName);
          return;
        }
        if (waitOnly || (lastError && !lastError.startsWith("[NO_MAIN_WINDOW]"))) break;
        if (!launchAttempted) {
          // The process IS running (the fast path skipped the launch) but a
          // full wait round produced no window: close-to-tray and
          // background-instance shells (360ChromeX keeps eight processes with
          // nothing to adopt) mistake `is_app_running` for "usable". A launch
          // is what makes a single-instance app surface its window — and for
          // genuinely multi-instance apps, a new window is what 启动 means.
          launchAttempted = true;
          if (await resolveRealName()) return;
          if (cancelled()) return;
          if (!(await launchNow())) return;
          if (!aliveRef.current || activeIdRef.current !== active.id || cancelled()) return;
          setPhase("polling");
          continue;
        }
        // Nothing adopted yet. The launch may have handed the window to a
        // differently named image (launchers, renamed vendor binaries) — that
        // is the single most common reason a freshly added app never embeds.
        // Ask the backend which process owns a window for the path we started
        // and hand over to the per-app effect with the real name.
        if (await resolveRealName()) return;
      }
      if (current()) {
        setErrorText(lastError);
        setPhase("error");
      }
    } catch (err) {
      if (current()) {
        setErrorText(err instanceof Error ? err.message : String(err));
        setPhase("error");
      }
    } finally {
      if (current()) setBusy(false);
    }
  }, [
    active,
    anyOverlayOpen,
    installed,
    invokeDesktopEmbedAttachWait,
    invokeDesktopEmbedFocus,
    invokeDesktopEmbedRelayout,
    invokeDesktopEmbedShow,
    invokeDesktopEmbedProcessForExe,
    invokeIsAppRunning,
    invokeLaunchApp,
    nudgeGeometry,
    retireAdoption,
    processName,
    setOverlay,
    t,
  ]);

  startAndAttachRef.current = startAndAttach;

  /**
   * Open the app library; the hosted windows must step aside while it is up.
   * The hide is fired, not awaited: the queue may still be settling a previous
   * show, and the dialog can appear a frame later without being covered.
   */
  const openLibrary = useCallback((target: PaneTarget = "active", opener?: HTMLElement) => {
    // Flip the flag before anything async: an attach that lands between this
    // click and the next render must already know the dialog is coming.
    const blocking = pageWidth < 1120 || splitView;
    libraryOpenerRef.current = opener ?? libraryButtonRef.current;
    overlaysRef.current.library = blocking;
    setLibraryTarget(target);
    void setOverlay("library", blocking);
    void running.refresh();
  }, [pageWidth, running, setOverlay, splitView]);

  const closeLibrary = useCallback(() => {
    setLibraryTarget(null);
    void setOverlay("library", false).then(() => {
      if (!libraryTargetRef.current && pageRef.current?.isConnected) {
        const opener = libraryOpenerRef.current;
        (opener?.isConnected && !opener.matches(':disabled') ? opener : libraryButtonRef.current)?.focus();
      }
    });
  }, [setOverlay]);

  /** Re-run the installed-app scan (the library's empty state offers this). */
  const rescanInstalled = useCallback(async () => {
    fullScanStartedRef.current = true;
    setFullScanLoading(true);
    try {
      const [registry, shortcuts] = await Promise.all([
        invokeScanInstalledApps(),
        invokeScanDesktopApps(),
      ]);
      setInstalledShortcuts(shortcuts);
      setInstalledAll(registry);
      setInstalled([...shortcuts, ...registry]);
      saveInstalledShortcutsCache(shortcuts);
      saveInstalledAllCache(registry);
      setInstalledScanFailed(false);
    } catch {
      /* keep the previous list: a failed rescan must not empty the library,
         but flag it so the empty state can offer the retry again */
      setInstalledScanFailed(true);
    } finally {
      setFullScanLoading(false);
    }
  }, [invokeScanInstalledApps, invokeScanDesktopApps]);

  /** Pull the full registry scan once — used when the library needs “all programs”. */
  const ensureFullScan = useCallback(() => {
    if (fullScanStartedRef.current) return;
    fullScanStartedRef.current = true;
    setFullScanLoading(true);
    void (async () => {
      try {
        const registry = await invokeScanInstalledApps();
        setInstalledAll(registry);
        saveInstalledAllCache(registry);
        setInstalled((prev) => {
          const shortcutOnly = prev.filter(
            (item) =>
              !registry.some(
                (entry) => entry.exe_path.toLowerCase() === item.exe_path.toLowerCase()
              )
          );
          return [...shortcutOnly, ...registry];
        });
        setInstalledScanFailed(false);
      } catch {
        setInstalledScanFailed(true);
        fullScanStartedRef.current = false;
      } finally {
        setFullScanLoading(false);
      }
    })();
  }, [invokeScanInstalledApps]);

  const detach = useCallback(async () => {
    if (!attachedRef.current) return;
    const gen = generationRef.current;
    const current = () => aliveRef.current && generationRef.current === gen && activeIdRef.current === active.id;
    const key = processName.trim().toLowerCase();
    // Stop new placements before draining the last one: relayout can re-adopt
    // a window that just became top-level, undoing the user's return action.
    attachedRef.current = false;
    setBusy(true);
    setManagementError("");
    setPhase("returning");
    try {
      await enqueueShow(processName, async () => {
        await relayoutQueues.get(key)?.catch(() => undefined);
        await invokeDesktopEmbedShow(processName, false).catch(() => undefined);
        await invokeDesktopEmbedDetach(processName, true);
      });
      hostedRef.current.delete(key);
      if (lastActiveHostedRef.current === processName) lastActiveHostedRef.current = "";
      if (current()) {
        setWarning("");
        setPhase("running");
      }
    } catch (error) {
      // A late restoration error may occur after Windows has already
      // unparented the frame. Probe before offering a retry or revealing it.
      const found = await invokeDesktopEmbedFind(processName).catch(() => undefined);
      if (current()) {
        setManagementError(t("error.detach", { name: label(active), message: String(error) }));
        attachedRef.current = found === undefined ? hostedRef.current.has(key) : !!found?.attached;
        if (attachedRef.current) {
          setPhase("attached");
          await enqueueShow(processName, async () => {
            if (current() && attachedRef.current) await invokeDesktopEmbedShow(processName, !anyOverlayOpen()).catch(() => undefined);
          });
        } else {
          hostedRef.current.delete(key);
          setPhase(found ? "running" : "idle");
        }
      }
    } finally {
      if (current()) setBusy(false);
    }
  }, [active, anyOverlayOpen, invokeDesktopEmbedDetach, invokeDesktopEmbedFind, invokeDesktopEmbedShow, label, processName, t]);

  /** Clear an app-side minimize/maximize, then re-place it in the slot now. */
  const restoreWindow = useCallback(async () => {
    const rect = slotRect();
    setBusy(true);
    try {
      await invokeDesktopEmbedRestore(processName);
      if (!rect) return;
      const result = await invokeDesktopEmbedRelayout({ processName, ...rect });
      if (!aliveRef.current || activeIdRef.current !== active.id) return;
      if (result.state === "lost") {
        activeFrameLost();
        return;
      }
      if (result.title) setWindowTitle(result.title);
      if (result.class) setWindowClass(result.class);
      setWarning(result.warning || "");
    } catch {
      if (aliveRef.current && activeIdRef.current === active.id) setWarning("restore-failed");
    } finally {
      if (aliveRef.current && activeIdRef.current === active.id) setBusy(false);
    }
  }, [
    active.id,
    invokeDesktopEmbedRelayout,
    invokeDesktopEmbedRestore,
    activeFrameLost,
    processName,
    slotRect,
  ]);

  /** The hosted window paints above the menu; hide it while the menu is up. */
  const setOverflowOpen = useCallback(
    (open: boolean) => {
      void setOverlay("menu", open);
    },
    [setOverlay]
  );

  const killApp = useCallback(async () => {
    const gen = generationRef.current;
    const current = () => aliveRef.current && generationRef.current === gen && activeIdRef.current === active.id;
    // The hosted window is a native child placed above the webview, so it
    // would cover the confirm dialog: the dialog only "flashes" and its
    // buttons cannot be clicked. Hide it while the dialog is up, exactly like
    // the picker does, and bring it back if the user backs out.
    // Awaited: the hide lands before the dialog renders, so the native window
    // can never cover the confirm for even one frame.
    await setOverlay("confirm", true);
    const ok = await confirm({
      title: t("kill.title"),
      message: t("kill.message", { name: label(active) }),
      confirmText: t("kill.confirm"),
      icon: "danger",
    });
    if (!ok || !current()) {
      // Backed out: restore exactly per the overlay set (nothing else open).
      void setOverlay("confirm", false);
      return;
    }
    // Keep the closing window hidden while restoring the other pane.
    overlaysRef.current.confirm = false;
    void syncOtherVisibility();
    setBusy(true);
    setManagementError("");
    setPhase("closing");
    try {
      // Kill FIRST, while the window is still our child: terminating the
      // process destroys the child window in place. Detaching first would
      // release the window as a floating top-level frame on top of the
      // workbench for the whole (potentially seconds-long) kill.
      // Desktop apps (DeepSeek Harness, Cursor) are close-to-tray: a soft kill
      // only hides them, so force a tree kill instead.
      await invokeKillApp(processName, true);
      // Trust the window, not the tasklist: kill_app may report success while
      // the process is still alive (image-name mismatch, stubborn shut-down).
      // Detaching in that state would release a live window as a top-level
      // frame parked over the whole workbench, which looks like a freeze.
      const stillRunning = await invokeIsAppRunning(processName).catch(() => true);
      if (stillRunning) {
        if (!current()) return;
        if (attachedRef.current) {
          setPhase("attached");
          setWarning("kill-failed");
          // It survived — it is only hidden right now, so bring it back.
          void enqueueShow(processName, () =>
            invokeDesktopEmbedShow(processName, true).catch(() => undefined)
          );
        } else {
          setPhase("running");
          setManagementError(t("error.killExternal", { name: label(active) }));
        }
        return;
      }
      // The unparent entry is now stale; drop it so the next attach starts
      // clean even if the kill saw the window as "not running".
      await invokeDesktopEmbedDetach(processName).catch(() => undefined);
      hostedRef.current.delete(processName.trim().toLowerCase());
      if (current()) {
        attachedRef.current = false;
        setPhase("idle");
      }
    } catch (e) {
      if (!current()) return;
      // The window is still embedded (its process survived); keep phase
      // attached so nothing floats over the workbench.
      if (attachedRef.current) {
        setPhase("attached");
        setWarning("kill-failed");
        void enqueueShow(processName, () =>
          invokeDesktopEmbedShow(processName, true).catch(() => undefined)
        );
      } else {
        const runningNow = await invokeIsAppRunning(processName).catch(() => true);
        if (current()) {
          setPhase(runningNow ? "running" : "idle");
          setManagementError(t("error.killRequest", { name: label(active), message: String(e) }));
        }
      }
    } finally {
      if (current()) setBusy(false);
    }
  }, [
    active,
    confirm,
    invokeDesktopEmbedDetach,
    invokeDesktopEmbedShow,
    invokeIsAppRunning,
    invokeKillApp,
    label,
    processName,
    setOverlay,
    syncOtherVisibility,
    t,
  ]);

  const addLibraryApp = useCallback((def: DesktopAppDef) => {
    if (apps.some(app => [app.processName, processOverrides[app.id]].some(name => name?.trim().toLowerCase() === def.processName.trim().toLowerCase()))) return;
    const next = dedupeApps([...custom, def]);
    setCustom(next);
    saveCustomApps(next);
  }, [apps, custom, processOverrides]);

  /** Add or select a library app. Only the running list requests a new attach. */
  const selectLibraryApp = useCallback(
    (def: DesktopAppDef, attachRequested = false) => {
      const key = def.processName.trim().toLowerCase();
      const existing = apps.find((app) =>
        [app.processName, processOverrides[app.id]].some(
          (name) => name?.trim().toLowerCase() === key
        )
      );
      const target = existing ?? def;
      if (!existing) {
        const next = dedupeApps([...custom, def]);
        setCustom(next);
        saveCustomApps(next);
        phaseCacheRef.current.delete(target.id);
      }

      if (target.id === activeIdRef.current) {
        pushRecentAppId(target.id);
        closeLibrary();
        if (attachRequested && !attachedRef.current) void reattach();
        return;
      }

      // The switch effect handles visibility for the incoming tab.
      overlaysRef.current.library = false;
      cancelOverlaySync();
      setLibraryTarget(null);
      if (libraryTarget !== "other" && target.id !== slotBId) void syncOtherVisibility();
      switchApp(target.id, {
        target: libraryTarget ?? "active",
        action: attachRequested ? "attach" : undefined,
      });
    },
    [apps, cancelOverlaySync, closeLibrary, custom, libraryTarget, processOverrides,
      reattach, slotBId, switchApp, syncOtherVisibility]
  );

  /**
   * Pick an .exe. With `targetId` the path is remembered for that existing
   * entry ("指定程序" on a missing app) instead of adding a second tab.
   */
  const addAppFromFile = useCallback(
    async (targetId?: string) => {
      const path = await invoke<string>("browse_app_file").catch(() => null);
      if (!path) return;
      const stem = processNameFromExe(path);
      const target = targetId ? apps.find((app) => app.id === targetId) : undefined;
      const clashes = apps.some(
        (app) =>
          app.id !== target?.id && app.processName.trim().toLowerCase() === stem.toLowerCase()
      );

      if (target && !clashes) {
        saveExePath(target.id, path);
        if (target.custom) {
          const next = custom.map((app) =>
            app.id === target.id ? { ...app, exePath: path } : app
          );
          setCustom(next);
          saveCustomApps(next);
        }
        closeLibrary();
        if (activeIdRef.current === target.id) setPhase("idle");
        return;
      }

      addLibraryApp({
        id: appIdForProcess(stem),
        label: stem,
        processName: stem,
        matchNames: [stem.toLowerCase()],
        exePath: path,
        custom: true,
      });
    },
    [addLibraryApp, apps, closeLibrary, custom]
  );

  const removeApp = useCallback(async (app: DesktopAppDef = active) => {
    if (!app.custom) return;
    await setOverlay("confirm", true);
    const ok = await confirm({ title: t("remove.title"), message: t("remove.message", { name: label(app) }), confirmText: t("remove.confirm"), icon: "danger" });
    if (!ok) { await setOverlay("confirm", false); return; }
    const process = processOverrides[app.id] ?? app.processName;
    try {
      await invokeDesktopEmbedDetach(process);
      hostedRef.current.delete(process.trim().toLowerCase());
      const next = custom.filter(item => item.id !== app.id);
      setCustom(next);
      saveCustomApps(next);
      phaseCacheRef.current.delete(app.id);
      if (app.id === activeIdRef.current) {
        attachedRef.current = false;
        if (slotBApp) switchApp(slotBApp.id, { clearPrevious: true });
        else { setActiveId(BUILTIN_DESKTOP_APPS[0].id); saveActiveId(BUILTIN_DESKTOP_APPS[0].id); }
      } else if (app.id === slotBId) { setSlotBId(""); saveSlotBId(""); }
      setManagementError("");
    } catch (error) {
      setManagementError(t("error.remove", { message: String(error) }));
    } finally { await setOverlay("confirm", false); }
  }, [active, confirm, custom, invokeDesktopEmbedDetach, label, processOverrides, setOverlay, slotBApp, slotBId, switchApp, t]);

  const statusText = (() => {
    // The resolve detour is the confusing beat of a first launch: name it,
    // instead of a bare "waiting…" that never explains what is happening.
    if (locating) return t("status.locating");
    switch (phase) {
      case "checking":
        return t("status.checking");
      case "attached":
        return t("status.attached");
      case "running":
        return t("status.running");
      case "launching":
        return t("status.launching");
      case "polling":
        return t("status.polling");
      case "closing":
        return t("status.closing");
      case "returning":
        return t("status.returning");
      case "missing":
        return t("status.missing");
      case "error":
        return t("status.error");
      default:
        return t("status.idle");
    }
  })();

  /**
   * Stop waiting for the window: the launched process keeps running in the
   * background (killing it here would be surprising), the in-flight
   * startAndAttach unwinds via its token, and the tab goes back to idle.
   */
  const cancelLaunch = useCallback(() => {
    const token = ++cancelLaunchRef.current;
    pendingPaneActionRef.current = null;
    if (launchRequestRef.current) void invokeCancelRequest(launchRequestRef.current).catch(() => undefined);
    setErrorText("");
    setBusy(false);
    setLocating(false);
    setPhase("idle");
    const id = active.id;
    void invokeIsAppRunning(processName).then(runningNow => {
      if (aliveRef.current && activeIdRef.current === id && cancelLaunchRef.current === token) setPhase(runningNow ? "running" : "idle");
    }).catch(() => undefined);
  }, [active.id, invokeCancelRequest, invokeIsAppRunning, processName]);

  /**
   * The single action that matters right now. Everything diagnostic moved into
   * the ⋯ menu: "重新嵌入 / 手动选窗口 / 脱离窗口" were never everyday verbs.
   */
  const primaryAction: TbarAction | null = (() => {
    switch (phase) {
      case "attached": {
        // Blank slot while the native window is minimized / clamped / hidden:
        // surface restore as the everyday primary action, not a chip link.
        if (
          warning === "minimized" ||
          warning === "maximized" ||
          warning === "size-mismatch" ||
          warning === "invisible" ||
          warning === "size" ||
          warning === "restore-failed"
        ) {
          return {
            key: "restore",
            label: t("warn.restore"),
            icon: <RefreshCw size={13} />,
            variant: "primary",
            disabled: busy,
            onClick: () => void restoreWindow(),
          };
        }
        if (warning === "not-child") {
          return {
            key: "reattach",
            label: t("warn.reattach"),
            icon: <RefreshCw size={13} />,
            variant: "primary",
            disabled: busy,
            onClick: () => void reattach(),
          };
        }
        return null;
      }
      // Waiting up to 150s with only a disabled spinner used to trap the user
      // (a tab switch was the only way out): launching/polling now offer the
      // everyday escape — cancel the wait, keep the app running.
      case "launching":
      case "polling":
        return {
          key: "cancel",
          label: t("actions.cancel"),
          icon: <XCircle size={13} />,
          variant: "secondary",
          disabled: false,
          title: t("actions.cancelHint"),
          onClick: cancelLaunch,
        };
      case "closing":
        return {
          key: "busy",
          label: statusText,
          icon: <Loader2 size={13} className="dapps-spin" />,
          variant: "secondary",
          disabled: true,
          onClick: () => undefined,
        };
      case "checking":
      case "returning":
        return null;
      case "missing":
        return {
          key: "choose-exe",
          label: t("actions.chooseExe"),
          icon: <FolderSearch size={13} />,
          variant: "primary",
          disabled: false,
          onClick: () => void addAppFromFile(active.id),
        };
      case "running":
        return {
          key: "attach",
          label: t("actions.attach"),
          icon: <Play size={13} />,
          variant: "primary",
          disabled: busy,
          onClick: () => void reattach(),
        };
      // The usual reason an attach failed is a wrong/missing window pick, so
      // the manual picker — not "retry the same thing" — is the main path.
      case "error":
        if (noMainWindow) return {
          key: "wait-existing", label: t("actions.waitExisting"), icon: <RefreshCw size={13} />,
          variant: "primary", disabled: busy, onClick: () => void startAndAttach(true),
        };
        return {
          key: "picker",
          label: t("picker.action"),
          icon: <MousePointerClick size={13} />,
          variant: "primary",
          disabled: busy,
          onClick: () => void openPicker(),
        };
      default:
        return {
          key: "start",
          label: t("actions.start"),
          icon: <Play size={13} />,
          variant: "primary",
          disabled: busy,
          onClick: () => void startAndAttach(),
        };
    }
  })();

  const menuActions: TbarAction[] = [
    {
      key: "reattach",
      label: t("actions.reattach"),
      icon: <RefreshCw size={13} />,
      variant: "secondary",
      disabled: busy || phase === "idle" || phase === "missing",
      onClick: () => void reattach(),
    },
    {
      key: "picker",
      label: t("actions.picker"),
      icon: <MousePointerClick size={13} />,
      variant: "secondary",
      title: t("picker.hint"),
      disabled: busy || phase === "idle",
      onClick: () => void openPicker(),
    },
    {
      key: "kill",
      label: t("actions.kill"),
      icon: <XCircle size={13} />,
      variant: "danger",
      disabled: busy || phase === "idle" || phase === "missing",
      onClick: () => void killApp(),
    },
    ...(active.custom
      ? [
          {
            key: "remove",
            label: t("actions.remove"),
            icon: <Trash2 size={13} />,
            variant: "danger" as const,
            disabled: busy,
            onClick: () => void removeApp(),
          },
        ]
      : []),
  ];

  const paneTransition = isWaiting(phase) || phase === "closing" || phase === "returning";
  const layoutBusy = busy || slotBBusy || paneTransition;
  const navigationBusy = phase === "closing" || (busy && !isWaiting(phase));
  const appActions = (
    <>
      {primaryAction && (paneTransition || phase === "attached") ? (
        <button
          type="button"
          data-action={primaryAction.key}
          className={`btn btn-${primaryAction.variant} btn-small dapps-primary`}
          disabled={primaryAction.disabled}
          title={primaryAction.title ?? primaryAction.label}
          onClick={primaryAction.onClick}
        >
          {primaryAction.icon}
          <span className="dapps-primary-label">{primaryAction.label}</span>
        </button>
      ) : null}
      {(phase === "attached" || phase === "returning") && <button type="button" className="btn btn-secondary btn-small dapps-detach" disabled={busy} title={t("actions.detachHint", { name: label(active) })} onClick={() => void detach()}><Unplug size={14} /><span>{t("actions.detach")}</span></button>}
      <DropdownMenu
        label={t("actions.more")}
        triggerClassName="btn btn-secondary btn-small"
        portal
        onOpenChange={setOverflowOpen}
        items={menuActions.flatMap((a) => [...(a.key === "kill" ? [{ divider: true as const }] : []), ({
          label: a.label,
          icon: a.icon,
          danger: a.variant === "danger",
          disabled: a.disabled,
          onClick: a.onClick,
        })])}
      >
        <MoreHorizontal size={13} />
      </DropdownMenu>
    </>
  );

  const layoutToggle = (
    <button
      type="button"
      className={`btn btn-secondary btn-small dapps-split-btn${splitRequested ? " is-on" : ""}`}
      title={t(splitRequested ? "slot.single" : "slot.split")}
      aria-label={t(splitRequested ? "slot.single" : "slot.split")}
      aria-pressed={splitRequested}
      disabled={layoutBusy || (!splitRequested && pageWidth < 960)}
      onClick={() => {
        const next = !splitRequested;
        setSplitView(next);
        saveSplitView(next);
      }}
    >
      <Columns2 size={14} /><span className="dapps-layout-label">{t(splitRequested ? "slot.singleLabel" : "slot.splitLabel")}</span>
    </button>
  );

  const renderPaneHeader = (target: PaneTarget) => {
    const isActive = target === "active";
    const side = isActive ? activeSide : otherSide;
    const app = isActive ? active : slotBApp;
    const panePhase = isActive ? phase : slotBPhase;
    const appName = app ? label(app) : t("slot.empty");
    const state = isActive ? statusText : t(slotBBusy ? "status.locating" : `status.${panePhase}`);
    const chooseLabel = t(app ? "slot.change" : "slot.choose");
    return (
      <div
        className={`dapps-pane-header${isActive ? " is-active" : ""}`}
        role="group"
        aria-label={t(`slot.${side}`)}
      >
        {app ? (
          <button
            type="button"
            className="dapps-pane-select"
            aria-pressed={isActive}
            disabled={!isActive && layoutBusy}
            title={t("slot.focus", { app: appName })}
            onClick={() => switchApp(app.id)}
          >
            <AppTabIcon app={app} installed={installed} />
            <span className="dapps-pane-name">{appName}</span>
            <span className={`dapps-status is-${panePhase}`} title={state}>
              <span className="dapps-dot" />
              <span className="dapps-pane-status">{state}</span>
            </span>
          </button>
        ) : (
          <span className="dapps-pane-name is-empty">{appName}</span>
        )}
        <div className="dapps-pane-actions">
          <button
            type="button"
            className="btn btn-secondary btn-small dapps-pane-icon-button"
            disabled={layoutBusy}
            aria-label={chooseLabel}
            title={chooseLabel}
            onClick={event => void openLibrary(target, event.currentTarget)}
          >
            {app ? <FolderSearch size={13} /> : <Plus size={14} />}
          </button>
          {app && (!isActive || slotBApp) ? (
            <button
              type="button"
              className="btn btn-secondary btn-small dapps-pane-icon-button"
              disabled={layoutBusy}
              aria-label={t("slot.clear")}
              title={t("slot.clear")}
              onClick={() => {
                if (isActive && slotBApp) switchApp(slotBApp.id, { clearPrevious: true });
                else {
                  setSlotBId("");
                  saveSlotBId("");
                  setSlotBPhase("idle");
                }
              }}
            >
              <XCircle size={13} />
            </button>
          ) : null}
        </div>
      </div>
    );
  };

  const slotBPanel = (() => {
    const app = slotBApp;
    if (app && (slotBPhase === "attached" || slotBPhase === "checking")) return null;
    if (!app) {
      return (
        <div className="dapps-hint is-idle">
          <div className="dapps-hint-actions">
            <button
              type="button"
              className="btn btn-secondary dapps-hint-primary"
              disabled={layoutBusy}
              onClick={event => void openLibrary("other", event.currentTarget)}
            >
              <Plus size={14} />
              {t("slot.choose")}
            </button>
          </div>
        </div>
      );
    }
    const canAttach = slotBPhase === "running" || slotBPhase === "error";
    return (
      <div className="dapps-hint is-idle">
        <div className="dapps-idle-hero" aria-hidden="true">
          <div className="dapps-idle-icon">
            <AppTabIcon app={app} installed={installed} />
          </div>
        </div>
        <div className="dapps-hint-body">
          <p className="dapps-hint-title">{label(app)}</p>
          <p className="dapps-hint-text">
            {slotBBusy ? t("status.locating") : slotBPhase === "error" ? t("slot.bAttachFailed")
              : canAttach ? t("hint.running") : t("hint.idle")}
          </p>
          <div className="dapps-hint-actions">
            <button
              type="button"
              className="btn btn-primary dapps-hint-primary"
              disabled={layoutBusy}
              onClick={() => canAttach
                ? void attachSlotBRef.current?.()
                : switchApp(app.id, { action: "start" })}
            >
              <Play size={13} />
              {t(canAttach ? "actions.attach" : "actions.start")}
            </button>
          </div>
        </div>
      </div>
    );
  })();

  const showWindowWarning = phase === "attached" && Boolean(warning);
  const toolbarNotices = (
    <>
      {showWindowWarning ? (
        <span className="dapps-warn">
          <AlertTriangle size={13} />
          {t(`warn.${warning}`, { defaultValue: "" })}
          {warning === "minimized" ||
          warning === "maximized" ||
          warning === "size-mismatch" ||
          warning === "restore-failed" ? (
            <button
              type="button"
              className="dapps-warn-fix is-emphasis"
              disabled={busy}
              onClick={() => void restoreWindow()}
            >
              {t("warn.restore")}
            </button>
          ) : null}
          {/* The app undid our work (restored its own frame, hid the window,
              clamped its size): one click re-runs the whole takeover. */}
          {warning === "not-child" ||
          warning === "invisible" ||
          warning === "size" ||
          warning === "restore-failed" ? (
            <button
              type="button"
              className="dapps-warn-fix"
              disabled={busy}
              onClick={() => void reattach()}
            >
              {t("warn.reattach")}
            </button>
          ) : null}
        </span>
      ) : null}

      {storageWarn ? (
        <span className="dapps-storage-warn" role="status">
          <AlertTriangle size={12} />
          {t("storage.warn")}
        </span>
      ) : null}
    </>
  );

  const phaseFor = (app: DesktopAppDef): Phase => {
    if (app.id === active.id) return phase;
    if (splitView && app.id === slotBApp?.id) return slotBPhase;
    const key = (processOverrides[app.id] ?? app.processName).trim().toLowerCase();
    if (hostedRef.current.has(key)) return "attached";
    if (running.byProcess.has(key)) return "running";
    const cached = parkedPhase(phaseCacheRef.current.get(app.id) ?? "idle");
    return cached === "attached" || cached === "running" ? "idle" : cached;
  };

  useTauriEvent<{ processName: string }>("desktop-embed-focused", event => {
    if (!splitView || layoutBusy || anyOverlayOpen()) return;
    const name = event.payload.processName.trim().toLowerCase();
    if (slotBApp && name === slotBProcess.trim().toLowerCase()) switchApp(slotBApp.id);
  });

  const resizeSplit = (clientX: number) => {
    const rect = document.getElementById("dapps-workspace")?.getBoundingClientRect();
    if (!rect) return;
    const ratio = clampSplitRatio((clientX - rect.left) / rect.width);
    setSplitRatio(ratio);
    saveSplitRatio(ratio);
  };


  return (
    <div className={`dapps-page${libraryDocked ? " has-library" : ""}`} ref={pageRef}>
      <div className="dapps-bar dapps-workspace-toolbar" title={phase === "attached" ? `${windowTitle} · ${windowClass}` : undefined}>
        <button ref={libraryButtonRef} type="button" className={`dapps-library-button${libraryOpen ? " is-on" : ""}`} aria-expanded={libraryOpen} disabled={navigationBusy}
          onClick={() => libraryOpen ? closeLibrary() : openLibrary()}><span>{t("library.button")}</span><ChevronDown size={13} /></button>
        <AppTabs apps={apps} installed={installed} activeId={active.id} label={label} phaseFor={phaseFor} disabled={navigationBusy} onSelect={switchApp} onReorder={reorderTabs} />
        <div className="dapps-actions"><div className="dapps-app-actions">{appActions}</div>{layoutToggle}
          <button type="button" className={`btn btn-secondary btn-small${focused ? " is-on" : ""}`} aria-pressed={focused} title={t(focused ? "focus.exit" : "focus.enter")} onClick={() => onFocusChange?.(!focused)}>
            {focused ? <Minimize2 size={14} /> : <Maximize2 size={14} />}<span className="dapps-focus-label">{t(focused ? "focus.exit" : "focus.enter")}</span></button>
        </div>
      </div>
      {showWindowWarning || storageWarn || managementError ? <div className="dapps-notices" role="status">{toolbarNotices}{managementError && <span>{managementError}</span>}</div> : null}
      {splitRequested && !splitView && <div className="dapps-compact-note">{t("slot.narrow")}</div>}
      <div className="dapps-workspace-layout">
      <div className="dapps-body" id="dapps-workspace" role="tabpanel" aria-label={label(active)}>
        <div className={`dapps-slot-area${splitView ? ` is-split active-${activeSide}` : ""}`} style={splitView ? { gridTemplateColumns: `minmax(0, ${splitRatio}fr) 10px minmax(0, ${1 - splitRatio}fr)` } : undefined}>
          <section className="dapps-slot-wrap is-active-pane" aria-busy={phase === "checking"}>
          {splitView && renderPaneHeader("active")}
          <div className="dapps-slot-content">
            <div className="dapps-slot" ref={slotRef} />
            {phase !== "attached" && phase !== "checking" && (
          isWaiting(phase) || phase === "closing" ? (
            <OrbitalLoadingStage
              variant={phase === "closing" ? "stopping" : "starting"}
              icon={<AppTabIcon app={active} installed={installed} size={42} />}
              title={label(active)}
              status={t(phase === "closing" ? "hint.closingLabel" : phase === "launching" ? "hint.startingLabel" : "hint.waitingLabel")}
              hint={t(phase === "closing" ? "hint.closing" : waitingForExisting ? "hint.openMain" : waitSeconds >= 15 ? "hint.waitOther" : phase === "launching" ? "hint.starting" : "hint.waiting")}
            />
          ) : phase === "returning" ? (
            <div className="dapps-hint dapps-wait" role="status" aria-live="polite">
              <div className="dapps-idle-icon"><AppTabIcon app={active} installed={installed} /></div>
              <p className="dapps-hint-title">{label(active)}</p>
              <p className="dapps-wait-status"><Loader2 size={15} className="dapps-spin" />{statusText}</p>
              <p className="dapps-hint-text">{t("hint.returning")}</p>
            </div>
          ) : (
          <div className="dapps-hint is-idle">
            <div className="dapps-idle-hero" aria-hidden="true">
              <span className="dapps-idle-glow" />
              <div className="dapps-idle-icon">
                <AppTabIcon app={active} installed={installed} />
              </div>
            </div>
            <div className="dapps-hint-body">
              <p className="dapps-hint-title">{label(active)}</p>
              <p className="dapps-hint-text">
                {phase === "missing"
                  ? t("hint.missing")
                  : phase === "running"
                    ? t("hint.running")
                    : phase === "error"
                      ? t(noMainWindow ? "hint.noMain" : "hint.error")
                      : t("hint.idle")}
              </p>
              <div className="dapps-hint-actions">
                {primaryAction ? (
                  <button
                    type="button"
                    className={`btn btn-${primaryAction.variant} dapps-hint-primary`}
                    disabled={primaryAction.disabled}
                    onClick={primaryAction.onClick}
                  >
                    {primaryAction.icon}
                    {primaryAction.label}
                  </button>
                ) : null}
                {phase === "error" ? (
                  <button
                    type="button"
                    className="btn btn-secondary btn-small"
                    disabled={busy}
                    onClick={() => noMainWindow ? void openPicker() : void reattach()}
                  >
                    {noMainWindow ? <MousePointerClick size={12} /> : <RefreshCw size={12} />}
                    {t(noMainWindow ? "picker.action" : "actions.attach")}
                  </button>
                ) : null}
                {!splitView ? (
                  <button
                    type="button"
                    className="dapps-hint-link"
                    onClick={event => void openLibrary("active", event.currentTarget)}
                  >
                    {t("hint.pickAnother")}
                  </button>
                ) : null}
              </div>
              {!splitView ? <p className="dapps-hint-note">{t("hint.note")}</p> : null}
            </div>

            {/* Failure detail lives here when the rescue picker was closed.
                The window list itself lives in the picker — not duplicated. */}
            {errorText ? (
              <div className="dapps-error">
                <p className="dapps-error-head">
                  <AlertTriangle size={13} />
                  {t("error.title")}
                </p>
                <p className="dapps-error-text">{t(noMainWindow ? "hint.openMain" : "error.plain")}</p>
                {/* The verbatim backend message (class names, handles, pids)
                    is for diagnosis, not for reading: kept one click away. */}
                <details className="dapps-error-details">
                  <summary>{t("error.details")}</summary>
                  <p className="dapps-error-text">{noMainWindow ? errorText.slice("[NO_MAIN_WINDOW]".length).trim() : errorText}</p>
                </details>

              </div>
            ) : null}
          </div>
          )
        )}
          </div>
          </section>
          {splitView && <div className={`dapps-divider${resizingSplit ? " is-dragging" : ""}`} role="separator" aria-orientation="vertical" tabIndex={0}
            aria-label={t("slot.resize")} aria-valuemin={30} aria-valuemax={70} aria-valuenow={Math.round(splitRatio * 100)}
            style={{ order: 1 }}
            onPointerDown={event => { event.currentTarget.setPointerCapture(event.pointerId); setResizingSplit(true); document.body.classList.add("resizing"); }}
            onPointerMove={event => { if (event.currentTarget.hasPointerCapture(event.pointerId)) resizeSplit(event.clientX); }}
            onPointerUp={event => { event.currentTarget.releasePointerCapture(event.pointerId); setResizingSplit(false); document.body.classList.remove("resizing"); }}
            onLostPointerCapture={() => { setResizingSplit(false); document.body.classList.remove("resizing"); }}
            onDoubleClick={() => { setSplitRatio(0.5); saveSplitRatio(0.5); }}
            onKeyDown={event => {
              if (!["ArrowLeft", "ArrowRight", "Home"].includes(event.key)) return;
              event.preventDefault(); const value = event.key === "Home" ? 0.5 : clampSplitRatio(splitRatio + (event.key === "ArrowLeft" ? -0.02 : 0.02)); setSplitRatio(value); saveSplitRatio(value);
            }}><GripVertical size={12} /></div>}
          {splitView ? (
            <section className="dapps-slot-wrap" style={{ order: activeSide === "left" ? 2 : 0 }}>
              {renderPaneHeader("other")}
              <div className="dapps-slot-content">
                <div className="dapps-slot" ref={slotBRef} />
                {slotBPanel}
              </div>
            </section>
          ) : null}
        </div>
      </div>

      {libraryTarget ? <AppLibraryPanel
        occupiedId={splitView && libraryTarget === 'other' ? active.id : undefined}
        title={splitView ? t("slot.libraryTitle", { pane: t(libraryTarget === "active" ? `slot.${activeSide}` : `slot.${otherSide}`) }) : undefined}
        docked={libraryDocked} apps={apps} installed={installedShortcuts} installedAll={installedAll} running={running.apps}
        processOverrides={processOverrides} phaseFor={phaseFor} fullScanLoading={fullScanLoading || running.loading}
        scanFailed={installedScanFailed || running.error} onRefresh={() => { void running.refresh(); void rescanInstalled(); }} onNeedFullScan={ensureFullScan}
        onAdd={addLibraryApp} onView={selectLibraryApp} onRemove={app => void removeApp(app)} onReorder={reorderTabs} onPickFile={() => void addAppFromFile()} onClose={closeLibrary}
      /> : null}
      </div>

      {picking ? (
        <div className="modal-overlay" onClick={() => { if (!busy) closePicker(); }}>
          <div
            className="modal modal-lg dapps-picker"
            ref={pickerDialogRef} role="dialog" aria-modal="true" aria-label={t("picker.title", { name: label(active) })} tabIndex={-1}
            onClick={(event) => event.stopPropagation()}
            onKeyDown={onPickerKeyDown}
          >
            <ModalTitleRow
              title={t("picker.title", { name: label(active) })}
              onClose={closePicker}
              disabled={busy}
              badge={
                <span className="card-title-badge">
                  {t("picker.count", { count: pickerList.length })}
                </span>
              }
            />
            <p className="dapps-picker-hint">
              {phase === "error" ? t("picker.rescueHint") : t("picker.hint")}
            </p>
            {pickerError && <p className="dapps-error" role="alert">{pickerError}</p>}
            {pickerList.length === 0 ? (
              <p className="dapps-picker-empty">{t("picker.empty", { process: processName })}</p>
            ) : (
              (() => {
                const { shown, visible, hidden } = pickerRows;
                const grouped = visible.length > 0 && hidden.length > 0;
                const row = (c: DesktopWindowCandidate, index: number) => {
                  const isHidden = !c.visible && !c.current;
                  return (
                    <li
                      key={`${c.pid}-${c.hwnd}`}
                      className={`dapps-picker-row${
                        c.current ? " is-current" : isHidden ? " is-hidden-row" : ""
                      }${pickerActive === index ? " is-active" : ""}`}
                      onMouseEnter={() => setPickerActive(index)}
                    >
                      <div className="dapps-picker-main">
                        <span className="dapps-picker-title">
                          <span className="dapps-picker-name" title={winName(c)}>{winName(c)}</span>
                          {c.current ? (
                            <em className="dapps-picker-badge">{t("picker.current")}</em>
                          ) : c.recommended ? (
                            <em className="dapps-picker-badge is-recommended">
                              {t("picker.recommended")}
                            </em>
                          ) : null}
                        </span>
                        <span className="dapps-picker-meta">
                          {c.width > 0 && c.height > 0 ? (
                            <span className="dapps-error-tag">
                              {t("picker.size", { w: c.width, h: c.height })}
                            </span>
                          ) : c.area > 0 ? (
                            <span className="dapps-error-tag">
                              {t("picker.area", { k: Math.round(c.area / 1000) })}
                            </span>
                          ) : null}
                          <span className="dapps-error-tag" title={c.hwnd}>
                            {c.class}
                          </span>
                        </span>
                      </div>
                      {c.current ? (
                        <span className="dapps-picker-adopted">{t("picker.current")}</span>
                      ) : (
                        <>
                          {isHidden ? (
                            <span className="dapps-picker-blocked">
                              {t("picker.hiddenNote")}
                            </span>
                          ) : null}
                          <button
                            type="button"
                            className="btn btn-primary btn-small"
                            disabled={busy}
                            onClick={() => void attachPicked(c.hwnd)}
                          >
                            {t("picker.adopt")}
                          </button>
                        </>
                      )}
                    </li>
                  );
                };
                return (
                  <>
                    <input
                      ref={pickerSearchRef}
                      className="dapps-picker-search"
                      type="text"
                      placeholder={t("picker.search")}
                      aria-label={t("picker.search")}
                      value={pickerQuery}
                      onChange={(event) => setPickerQuery(event.target.value)}
                      spellCheck={false}
                    />
                    {shown.length === 0 ? (
                      <p className="dapps-picker-empty">{t("picker.noMatch")}</p>
                    ) : (
                      <>
                        <p className="dapps-picker-note">{t("picker.visibleTip")}</p>
                        <ul className="dapps-picker-list" ref={pickerListRef}>
                          {grouped ? (
                            <li className="dapps-picker-group">{t("picker.adoptable")}</li>
                          ) : null}
                          {visible.map((c, index) => row(c, index))}
                          {grouped ? (
                            <li className="dapps-picker-group">{t("picker.hiddenGroup")}</li>
                          ) : null}
                          {hidden.map((c, index) => row(c, visible.length + index))}
                        </ul>
                      </>
                    )}
                  </>
                );
              })()
            )}
            <div className="dapps-picker-foot">
              <button
                type="button"
                className="btn btn-secondary btn-small"
                disabled={busy}
                onClick={() => void openPicker()}
              >
                <RefreshCw size={12} />
                {t("error.refresh")}
              </button>
            </div>
          </div>
        </div>
      ) : null}


    </div>
  );
}
