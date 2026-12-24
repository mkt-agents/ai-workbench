import Select from "./Select";
import { useState, useEffect, useCallback, useRef } from "react";
import { useTranslation } from "react-i18next";
import {
  Play,
  Square,
  Loader2,
  RefreshCw,
  ExternalLink,
  Globe,
  Copy,
  Check,
  CircleArrowUp,
  ArrowUpRight,
  Tag,
  Download,
  Rocket,
  X,
  AlertTriangle,
} from "lucide-react";

import { useGlobalStore } from "../core/store";
import type { DshInstance } from "../core/types";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  dismissDshSyncMeta,
  readDshSyncDismissedAt,
  readDshSyncMeta,
  type DshSyncMeta,
} from "../lib/dshSyncMeta";
import { useConfirm } from "./ConfirmModal";
import { OrbitalLoadingStage } from "./OrbitalLoadingStage";

const DSH_HOST = "127.0.0.1";
const DEFAULT_PORT = 3080;

function dshUrl(port: number) {
  return `http://${DSH_HOST}:${port}`;
}

const DSH_PORT_KEY = "workbench-dsh-port";
const DSH_AUTO_START_KEY = "workbench-dsh-autostart";
type UpdateCheckState = "idle" | "checking" | "current" | "error";
/** Same-origin inject: widen DSH's reading column (default clamp tops out ~920px). */
const DSH_EMBED_STYLE_ID = "ai-workbench-dsh-embed";
const DSH_EMBED_CSS = `
.wSkVaW_body,
.wSkVaW_embeddedBody {
  --dsh-chat-user-width: min(calc(100% - 48px), 1320px) !important;
  --dsh-chat-content-width: var(--dsh-chat-user-width) !important;
  --dsh-composer-card-max-width: min(
    calc(100% - 24px),
    calc(var(--dsh-chat-content-width) + 32px)
  ) !important;
}
`;

function injectDshEmbedStyles(iframe: HTMLIFrameElement | null) {
  try {
    const doc = iframe?.contentDocument;
    if (!doc?.head) return false;
    let style = doc.getElementById(DSH_EMBED_STYLE_ID) as HTMLStyleElement | null;
    if (!style) {
      style = doc.createElement("style");
      style.id = DSH_EMBED_STYLE_ID;
      doc.head.appendChild(style);
    }
    if (style.textContent !== DSH_EMBED_CSS) style.textContent = DSH_EMBED_CSS;
    return true;
  } catch {
    return false;
  }
}

function loadStartPort(): number {
  try {
    const n = Number(localStorage.getItem(DSH_PORT_KEY));
    if (Number.isInteger(n) && n > 0 && n < 65536) return n;
  } catch {
    /* ignore */
  }
  return DEFAULT_PORT;
}

function loadAutoStart(): boolean {
  try {
    return localStorage.getItem(DSH_AUTO_START_KEY) === "1";
  } catch {
    return false;
  }
}

function DeepSeekHarness({ active = true }: { active?: boolean }) {
  const { t } = useTranslation("ai");
  const invokeStartDsh = useGlobalStore((s) => s.invokeStartDsh);
  const invokeDshSetEmbed = useGlobalStore((s) => s.invokeDshSetEmbed);
  const invokeDshEmbedReload = useGlobalStore((s) => s.invokeDshEmbedReload);
  const invokeStopDsh = useGlobalStore((s) => s.invokeStopDsh);
  const invokeListDsh = useGlobalStore((s) => s.invokeListDsh);
  const invokeCheckDshHttp = useGlobalStore((s) => s.invokeCheckDshHttp);
  const invokeInstallDsh = useGlobalStore((s) => s.invokeInstallDsh);
  const invokeUpdateDsh = useGlobalStore((s) => s.invokeUpdateDsh);
  const invokeCopyToClipboard = useGlobalStore((s) => s.invokeCopyToClipboard);
  const invokeGetDshVersions = useGlobalStore((s) => s.invokeGetDshVersions);
  const loadDshStatus = useGlobalStore((s) => s.loadDshStatus);
  const refreshDshStatus = useGlobalStore((s) => s.refreshDshStatus);
  const checkDshLatestVersion = useGlobalStore((s) => s.checkDshLatestVersion);
  const confirm = useConfirm();

  const dshNodejsInstalled = useGlobalStore((s) => s.dshNodejsInstalled);
  const dshVersion = useGlobalStore((s) => s.dshVersion);
  const dshLatestVersion = useGlobalStore((s) => s.dshLatestVersion);
  const dshHasUpdate = useGlobalStore((s) => s.dshHasUpdate);

  const [isRunning, setIsRunning] = useState(false);
  const [session, setSession] = useState<DshInstance | null>(null);
  const authUrl = session?.auth_url ?? null;
  const waitingForLogin = !!session?.waiting_for_login && !authUrl;
  const [embedSuspended, setEmbedSuspended] = useState(false);
  const [activePort, setActivePort] = useState(DEFAULT_PORT);
  const [starting, setStarting] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [status, setStatus] = useState<string>("");
  const [iframeKey, setIframeKey] = useState(0);
  const [iframeLoading, setIframeLoading] = useState(false);
  const [copied, setCopied] = useState(false);
  const [updating, setUpdating] = useState(false);
  const [updateProgress, setUpdateProgress] = useState(0);
  const [updateMsg, setUpdateMsg] = useState<string | null>(null);
  const [updateCheckState, setUpdateCheckState] = useState<UpdateCheckState>("idle");

  const [installing, setInstalling] = useState(false);
  const [installProgress, setInstallProgress] = useState(0);
  const [installMsg, setInstallMsg] = useState<string | null>(null);
  const [syncMeta, setSyncMeta] = useState<DshSyncMeta | null>(() => readDshSyncMeta());
  const [syncDismissedAt, setSyncDismissedAt] = useState<string | null>(() =>
    readDshSyncDismissedAt(),
  );
  const syncBarVisible = !!syncMeta && syncDismissedAt !== syncMeta.at;

  useEffect(() => {
    const refresh = () => {
      setSyncMeta(readDshSyncMeta());
      setSyncDismissedAt(readDshSyncDismissedAt());
    };
    const onChanged = () => refresh();
    window.addEventListener("dsh-sync-meta-changed", onChanged);
    window.addEventListener("storage", refresh);
    return () => {
      window.removeEventListener("dsh-sync-meta-changed", onChanged);
      window.removeEventListener("storage", refresh);
    };
  }, []);

  const [versions, setVersions] = useState<string[]>([]);
  const [selectedVersion, setSelectedVersion] = useState<string>("");
  /** Port for the next start; persisted so "port already in use" is fixable in-UI. */
  const [startPort, setStartPort] = useState<number>(() => loadStartPort());
  const startPortValid = Number.isInteger(startPort) && startPort > 0 && startPort < 65536;
  /** Auto-start the service when this page mounts and nothing is running yet. */
  const [autoStart, setAutoStart] = useState<boolean>(() => loadAutoStart());
  const autoStartRef = useRef(autoStart);
  const [alertBanner, setAlertBanner] = useState<string | null>(null);
  const [dismissedAuthWarning, setDismissedAuthWarning] = useState<string | null>(null);
  const authWarning = isRunning && !waitingForLogin ? session?.auth_patch_warning : null;
  const visibleWarning = alertBanner || (authWarning !== dismissedAuthWarning && authWarning);
  /**
   * Full text of the last failed launch (first line = reason, rest = detail). Kept
   * separately from `status` because the toolbar truncates to one ellipsised line and
   * clears after a few seconds — which left "启动失败" as the only visible clue.
   */
  const [startFailure, setStartFailure] = useState<string | null>(null);
  const [failureCopied, setFailureCopied] = useState(false);
  const [showOnboarding, setShowOnboarding] = useState(
    () => localStorage.getItem("workbench-onboarding-dismissed") !== "1"
  );

  const statusTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const updateCheckTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const clearStatusAfter = useCallback((delay = 3000) => {
    if (statusTimerRef.current) clearTimeout(statusTimerRef.current);
    statusTimerRef.current = setTimeout(() => {
      setStatus("");
      statusTimerRef.current = null;
    }, delay);
  }, []);

  const showCriticalAlert = useCallback((text: string) => {
    setAlertBanner(text);
  }, []);

  const dismissOnboarding = () => {
    localStorage.setItem("workbench-onboarding-dismissed", "1");
    setShowOnboarding(false);
  };

  const toggleAutoStart = () => {
    setAutoStart((cur) => {
      const next = !cur;
      autoStartRef.current = next;
      try {
        localStorage.setItem(DSH_AUTO_START_KEY, next ? "1" : "0");
      } catch {
        /* private mode: the toggle just doesn't persist */
      }
      return next;
    });
  };

  const iframeTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const iframeSettleTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const iframeElRef = useRef<HTMLIFrameElement | null>(null);
  const containerRef = useRef<HTMLDivElement | null>(null);
  const authUrlRef = useRef<string | null>(null);
  authUrlRef.current = authUrl;
  /** One soft remount after first paint — DSH often returns 200 before SPA is ready (white screen). */
  const autoReloadDoneRef = useRef(false);
  const startCancelledRef = useRef(false);
  const pollAbortRef = useRef(false);

  const clearIframeTimers = useCallback(() => {
    if (iframeTimerRef.current) {
      clearTimeout(iframeTimerRef.current);
      iframeTimerRef.current = null;
    }
    if (iframeSettleTimerRef.current) {
      clearTimeout(iframeSettleTimerRef.current);
      iframeSettleTimerRef.current = null;
    }
  }, []);

  const remountIframe = useCallback(() => {
    setIframeLoading(true);
    setIframeKey((k) => k + 1);
  }, []);

  useEffect(() => {
    if (dshNodejsInstalled === false) {
      showCriticalAlert(t("dsh.nodejsRequired"));
    }
  }, [dshNodejsInstalled, showCriticalAlert, t]);

  const serviceUrl = dshUrl(activePort);

  const checkStatus = useCallback(async () => {
    try {
      const list = await invokeListDsh();
      if (list.length > 0) {
        const instance = list.find((i) => i.port === DEFAULT_PORT) ?? list[0];
        setActivePort(instance.port);
        setSession(instance);
        setIsRunning(true);
        setStatus(t("dsh.running"));
        if (!instance.auth_url && !instance.waiting_for_login) {
          // Legacy build serves the page with no launch token. Remount so a blank first paint doesn't stick.
          autoReloadDoneRef.current = false;
          setIframeLoading(true);
          setIframeKey((k) => k + 1);
        } else {
          setIframeLoading(false);
        }
      } else {
        setSession(null);
        setIsRunning(false);
        setIframeLoading(false);
      }
    } catch {
      setIsRunning(false);
      setIframeLoading(false);
    }
  }, [invokeListDsh, t]);

  // Stable load/settle handling (avoids ref-callback resetting timers on every render).
  useEffect(() => {
    if (!isRunning) return;
    const el = iframeElRef.current;
    if (!el) return;

    setIframeLoading(true);
    clearIframeTimers();
    let embedTries = 0;
    let embedTimer: ReturnType<typeof setTimeout> | null = null;

    const tryEmbedStyles = () => {
      if (injectDshEmbedStyles(el)) return;
      if (embedTries++ >= 12) return;
      embedTimer = setTimeout(tryEmbedStyles, 250);
    };

    const finishLoading = () => {
      // First successful load: soft remount while mask stays up (avoids brief white flash).
      if (!autoReloadDoneRef.current) {
        autoReloadDoneRef.current = true;
        remountIframe();
        return;
      }
      tryEmbedStyles();
      setIframeLoading(false);
    };

    const onLoad = () => {
      injectDshEmbedStyles(el);
      if (iframeTimerRef.current) {
        clearTimeout(iframeTimerRef.current);
        iframeTimerRef.current = null;
      }
      iframeSettleTimerRef.current = setTimeout(() => {
        iframeSettleTimerRef.current = null;
        finishLoading();
      }, 700);
    };

    el.addEventListener("load", onLoad);
    iframeTimerRef.current = setTimeout(() => {
      iframeTimerRef.current = null;
      finishLoading();
    }, 10000);

    return () => {
      el.removeEventListener("load", onLoad);
      clearIframeTimers();
      if (embedTimer) clearTimeout(embedTimer);
    };
  }, [isRunning, iframeKey, serviceUrl, authUrl, waitingForLogin, clearIframeTimers, remountIframe]);

  useEffect(() => {
    // Nothing here gates rendering: the toolbar/empty state already fall back to
    // "detecting" until the store resolves, and the checks themselves run off the
    // main thread (spawn_blocking), so they cannot freeze the window.
    loadDshStatus();
    // Refresh version / update badge when entering the page
    const refreshTimer = setTimeout(() => {
      refreshDshStatus().catch(() => {});
    }, 50);

    const timer1 = setTimeout(() => {
      checkStatus();
    }, 100);

    const timer2 = setTimeout(() => {
      invokeGetDshVersions()
        .then((v) => {
          setVersions(v);
          if (v.length > 0) {
            setSelectedVersion((cur) => cur || v[v.length - 1]);
          }
        })
        .catch(() => {});
    }, 200);

    return () => {
      clearTimeout(refreshTimer);
      clearTimeout(timer1);
      clearTimeout(timer2);
      pollAbortRef.current = true;
      clearIframeTimers();
      if (statusTimerRef.current) {
        clearTimeout(statusTimerRef.current);
      }
      if (updateCheckTimerRef.current) {
        clearTimeout(updateCheckTimerRef.current);
        updateCheckTimerRef.current = null;
      }
    };
  }, [loadDshStatus, refreshDshStatus, invokeGetDshVersions, checkStatus, clearIframeTimers]);

  // Auto-start once per mount: only when the user opted in, DSH is installed, and
  // nothing is already serving. This page is kept alive across sidebar switches, so
  // it runs exactly once per app session.
  useEffect(() => {
    autoStartRef.current = autoStart;
  }, [autoStart]);

  useEffect(() => {
    const timer = setTimeout(() => {
      void (async () => {
        try {
          const list = await invokeListDsh();
          if (list.length > 0) return; // already serving — checkStatus owns the UI
          if (!autoStartRef.current) return;
          const snapshot = useGlobalStore.getState();
          if (snapshot.dshNodejsInstalled !== true) return;
          if (snapshot.dshVersion === null || snapshot.dshVersion === "") return;
          await startOnPort(loadStartPort());
        } catch {
          /* auto-start is best effort */
        }
      })();
    }, 500);
    return () => clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // A DSH process can die outside this window (crash, killed in another terminal).
  // Poll the backend list while running so the toolbar never claims "running"
  // for a dead service — the dead iframe is the classic symptom this prevents.
  useEffect(() => {
    if (!isRunning || starting || stopping || updating || installing) return;
    let cancelled = false;
    let checking = false;
    const timer = setInterval(() => {
      if (checking) return;
      checking = true;
      void (async () => {
        try {
          const list = await invokeListDsh();
          if (cancelled) return;
          const instance = list.find((item) => item.port === activePort);
          if (!instance) {
            setSession(null);
            setIsRunning(false);
            setIframeLoading(false);
            autoReloadDoneRef.current = false;
            setStatus(t("dsh.serviceDied"));
            clearStatusAfter(6000);
          } else {
            setSession(instance);
            if (instance.auth_url) setIframeLoading(false);
          }
        } catch {
          /* transient — the next tick retries */
        } finally {
          checking = false;
        }
      })();
    }, waitingForLogin && !session?.auth_patch_warning ? 1500 : 8000);
    return () => { cancelled = true; clearInterval(timer); };
  }, [isRunning, activePort, waitingForLogin, session?.auth_patch_warning, starting, stopping, updating, installing, invokeListDsh, t, clearStatusAfter]);

  const embedQueue = useRef(Promise.resolve());
  const embedErrorShown = useRef(false);
  const pushEmbed = useCallback(
    (visible: boolean) => {
      const rect = containerRef.current?.getBoundingClientRect();
      const job = embedQueue.current.then(() =>
        invokeDshSetEmbed({
          url: authUrlRef.current ?? "",
          x: rect?.x ?? 0,
          y: rect?.y ?? 0,
          width: rect?.width ?? 0,
          height: rect?.height ?? 0,
          visible,
        }),
      );
      embedQueue.current = job.then(
        () => undefined,
        (error: unknown) => {
          if (visible && !embedErrorShown.current) {
            embedErrorShown.current = true;
            showCriticalAlert(String(error));
          }
        },
      );
      return job;
    },
    [invokeDshSetEmbed, showCriticalAlert],
  );

  // DSH 0.2's login cookie is SameSite=Strict, so it has to load as the top-level
  // document of its own webview. The slot below is only the positioning target.
  useEffect(() => {
    const wants =
      active && isRunning && !!authUrl && !embedSuspended && !starting && !stopping;
    if (!wants) {
      void pushEmbed(false);
      return;
    }
    let frame = 0;
    const sync = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        void pushEmbed(true);
      });
    };
    sync();
    const observer = new ResizeObserver(sync);
    if (containerRef.current) observer.observe(containerRef.current);
    window.addEventListener("resize", sync);
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
      window.removeEventListener("resize", sync);
      void pushEmbed(false);
    };
  }, [active, isRunning, authUrl, embedSuspended, starting, stopping, pushEmbed]);

  const pauseEmbed = async () => {
    setEmbedSuspended(true);
    try {
      await pushEmbed(false);
    } catch {
      /* the dialog still has to open over the page */
    }
  };

  useEffect(() => {
    const unlisten = listen<{ stage: string; percent: number; message: string }>(
      "dsh:install_progress",
      (event) => {
        const { percent, message } = event.payload;
        setInstallProgress(percent);
        setInstallMsg(message);
      }
    );
    return () => {
      unlisten.then((f) => f());
    };
  }, []);

  useEffect(() => {
    const unlisten = listen<{ stage: string; percent: number; message: string }>(
      "dsh:update_progress",
      (event) => {
        const { percent, message } = event.payload;
        setUpdateProgress(percent);
        setUpdateMsg(message);
      }
    );
    return () => {
      unlisten.then((f) => f());
    };
  }, []);

  const handleInstall = useCallback(
    async (version?: string) => {
      setInstalling(true);
      setInstallProgress(0);
      setInstallMsg(t("dsh.installingProgress"));
      try {
        await invokeInstallDsh(version || undefined);
        setInstallProgress(100);
        setInstallMsg(t("dsh.installDone"));
        await refreshDshStatus();
      } catch (error) {
        setInstallMsg(t("dsh.installFailed", { error: String(error) }));
      } finally {
        setInstalling(false);
        setTimeout(() => {
          setInstallMsg(null);
          setInstallProgress(0);
        }, 3000);
      }
    },
    [invokeInstallDsh, refreshDshStatus, t]
  );

  const cancelStartWait = () => {
    startCancelledRef.current = true;
    setStarting(false);
    // Process may still be coming up — allow Stop
    setIsRunning(true);
    setStatus(t("dsh.cancelWaitHint"));
    clearStatusAfter(5000);
  };

  const startOnPort = async (port: number = DEFAULT_PORT) => {
    // Clear the flags a previous stop/cancel left behind: without this reset the guard
    // below returned right after a successful start, leaving the toolbar on "未启动"
    // while the service was actually running.
    startCancelledRef.current = false;
    pollAbortRef.current = false;
    setStarting(true);
    setDismissedAuthWarning(null);
    setStartFailure(null);
    setStatus(t("dsh.starting"));
    try {
      const result = await invokeStartDsh(port);
      const portUsed = result?.port ?? port;
      if (pollAbortRef.current) return;
      setSession(result);
      setActivePort(portUsed);
      if (startCancelledRef.current) {
        return;
      }
      // The port is listening. Its login link may still arrive through list_dsh.
      autoReloadDoneRef.current = false;
      setIsRunning(true);
      setStatus(t("dsh.running"));
      if (result?.auth_url || result?.waiting_for_login) setIframeLoading(false);
      else remountIframe();
    } catch (error) {
      // Backend failures are multi-line: line 1 is the reason, the rest is diagnostics
      // (start command, Node/DSH versions, guessed cause, tail of the process output).
      // The toolbar keeps the one-line reason; the panel keeps everything until dismissed,
      // because the status line is truncated and cleared after 6s on its own.
      const msg = String(error);
      const [reason] = msg.split("\n");
      setStartFailure(msg);
      setFailureCopied(false);
      setStatus(t("dsh.startFailed", { error: reason }));
      clearStatusAfter(6000);
    } finally {
      setStarting(false);
    }
  };

  const handleStart = async () => {
    await startOnPort(startPortValid ? startPort : DEFAULT_PORT);
  };

  const handleOpenInBrowser = async () => {
    try {
      await invoke("open_in_browser", { url: authUrl || serviceUrl });
    } catch (error) {
      setStatus(t("dsh.startFailed", { error: String(error) }));
      clearStatusAfter(5000);
    }
  };

  const handlePortChange = (raw: string) => {
    const n = Number(raw);
    // Keep the last valid port while typing; an invalid entry just never sticks.
    if (!raw.trim() || !Number.isInteger(n) || n <= 0 || n >= 65536) return;
    setStartPort(n);
    try {
      localStorage.setItem(DSH_PORT_KEY, String(n));
    } catch {
      /* ignore */
    }
  };

  const handleStop = async () => {
    await pauseEmbed();
    const ok = await confirm({
      title: t("dsh.stopTitle"),
      message: t("dsh.stopMessage"),
      confirmText: t("dsh.stopConfirm"),
      cancelText: t("models.cancel"),
    });
    if (!ok) {
      setEmbedSuspended(false);
      return;
    }

    // Abort any in-flight start poll
    startCancelledRef.current = true;
    pollAbortRef.current = true;

    setStopping(true);
    try {
      await invokeStopDsh(activePort);
      // Backend already verifies the port is dead; probe once more so a stale
      // UI state cannot claim "stopped" while HTTP still answers (refresh would
      // then re-adopt the surviving server).
      const stillServing = await invokeCheckDshHttp(activePort).catch(() => false);
      if (stillServing) {
        setStatus(
          t("dsh.stopFailed", {
            error: t("dsh.stillServingAfterStop", { port: activePort }),
          }),
        );
        clearStatusAfter(5000);
        return;
      }
      setSession(null);
      setIsRunning(false);
      setIframeLoading(false);
      autoReloadDoneRef.current = false;
      setStatus(t("dsh.stopped"));
      clearStatusAfter();
    } catch (error) {
      setStatus(t("dsh.stopFailed", { error: String(error) }));
      clearStatusAfter(5000);
    } finally {
      setStopping(false);
      setStarting(false);
      // pauseEmbed() latched this on entry. Without a reset here the embed effect's
      // `wants` stays false after a *successful* stop, so the next start never
      // recreates the dsh-embed webview and the running page renders blank.
      setEmbedSuspended(false);
    }
  };

  const handleRefresh = async () => {
    setStatus(t("dsh.checking"));
    try {
      const list = await invokeListDsh();
      if (list.length > 0) {
        const instance = list.find((i) => i.port === activePort) ?? list[0];
        setActivePort(instance.port);
        setSession(instance);
        setIsRunning(true);
        if (instance.auth_url) {
          // The service is alive, so probing alone changes nothing on screen — this
          // was the "refresh button does nothing" symptom. Reload the embedded page
          // instead; that is what a refresh button is expected to do.
          setIframeLoading(false);
          if (authUrl === instance.auth_url) {
            try {
              await invokeDshEmbedReload();
            } catch {
              // The webview can be gone when the page was hidden. Resync its slot.
              if (active && !embedSuspended) await pushEmbed(true);
            }
          }
        } else if (!instance.waiting_for_login) {
          autoReloadDoneRef.current = false;
          remountIframe();
        }
        setStatus(t("dsh.refreshed"));
        clearStatusAfter(2000);
      } else {
        setSession(null);
        setIsRunning(false);
        setIframeLoading(false);
        setStatus(t("dsh.notRunning"));
        clearStatusAfter();
      }
    } catch {
      setIframeLoading(false);
      setStatus(t("dsh.checkFailed"));
      clearStatusAfter();
    }
  };

  const handleUpdate = async () => {
    if (isRunning) {
      await pauseEmbed();
      const ok = await confirm({
        title: t("dsh.updateTitle"),
        message: t("dsh.updateMessageRunning"),
        confirmText: t("dsh.updateConfirm"),
        cancelText: t("models.cancel"),
      });
      if (!ok) {
        setEmbedSuspended(false);
        return;
      }
    }

    setUpdating(true);
    setUpdateProgress(0);
    setUpdateMsg(t("dsh.updatePreparing"));

    try {
      if (isRunning) {
        setUpdateMsg(t("dsh.updateStopping"));
        startCancelledRef.current = true;
        try {
          await invokeStopDsh(activePort);
        } catch {
          // continue — update may still work
        }
        setIsRunning(false);
        setIframeLoading(false);
      }

      setUpdateMsg(t("dsh.updateInProgress"));
      // Pin the version that was advertised: `latest` can point at the build already
      // installed (DSH ships rc builds on both tags), which made the update a no-op.
      const result = await invokeUpdateDsh(dshLatestVersion);
      setUpdateProgress(100);
      setUpdateMsg(result);
      await refreshDshStatus();

      const startNow = await confirm({
        title: t("dsh.updateTitle"),
        message: t("dsh.updateDoneAskStart"),
        confirmText: t("dsh.updateStartConfirm"),
        cancelText: t("models.cancel"),
      });
      if (startNow) {
        setUpdateMsg(t("dsh.updateDoneStarted"));
        await startOnPort(DEFAULT_PORT);
      } else {
        setUpdateMsg(t("dsh.updateDone"));
      }
    } catch (error) {
      setUpdateProgress(0);
      setUpdateMsg(t("dsh.updateFailed", { error: String(error) }));
    } finally {
      setEmbedSuspended(false);
      setUpdating(false);
      setTimeout(() => {
        setUpdateMsg(null);
        setUpdateProgress(0);
      }, 4000);
    }
  };

  const handleCheckUpdate = useCallback(async () => {
    if (updateCheckState === "checking") return;
    if (updateCheckTimerRef.current) {
      clearTimeout(updateCheckTimerRef.current);
      updateCheckTimerRef.current = null;
    }

    setUpdateCheckState("checking");
    try {
      const result = await checkDshLatestVersion();
      if (result.hasUpdate) {
        setUpdateCheckState("idle");
        setStatus(t("dsh.updateAvailable", { version: result.latestVersion }));
        clearStatusAfter(5000);
        return;
      }
      setUpdateCheckState("current");
      setStatus(t("dsh.upToDate"));
      clearStatusAfter(3500);
    } catch {
      setUpdateCheckState("error");
      setStatus(t("dsh.updateCheckFailed"));
      clearStatusAfter(5000);
    }
    updateCheckTimerRef.current = setTimeout(() => {
      setUpdateCheckState("idle");
      updateCheckTimerRef.current = null;
    }, 3000);
  }, [checkDshLatestVersion, clearStatusAfter, t, updateCheckState]);

  const copyUrl = async () => {
    const url = serviceUrl;
    try {
      await invokeCopyToClipboard(url);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
      return;
    } catch {
      /* fallthrough */
    }
    try {
      await navigator.clipboard.writeText(url);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
      return;
    } catch {
      /* fallthrough */
    }
    try {
      const ta = document.createElement("textarea");
      ta.value = url;
      ta.style.position = "fixed";
      ta.style.left = "-9999px";
      document.body.appendChild(ta);
      ta.select();
      document.execCommand("copy");
      document.body.removeChild(ta);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch (err) {
      console.error("All clipboard methods failed:", err);
    }
  };

  const copyFailure = async () => {
    if (!startFailure) return;
    try {
      await invokeCopyToClipboard(startFailure);
    } catch {
      try {
        await navigator.clipboard.writeText(startFailure);
      } catch {
        return;
      }
    }
    setFailureCopied(true);
    setTimeout(() => setFailureCopied(false), 1500);
  };

  const busy = starting || stopping || updating || installing;
  const installed = !!dshVersion && dshVersion !== "";
  const detecting = dshVersion === null;
  const progressMsg = updateMsg || installMsg;
  const progressPct = updateMsg ? updateProgress : installProgress;
  const progressActive = updating || installing;
  const statusLabel =
    status ||
    (detecting
      ? t("dsh.detecting")
      : isRunning
        ? t("dsh.running")
        : installed
          ? t("dsh.idle")
          : t("dsh.notInstalledShort"));
  const updateCheckTitle =
    updateCheckState === "checking"
      ? t("dsh.checkingUpdate")
      : updateCheckState === "current"
        ? t("dsh.upToDate")
        : updateCheckState === "error"
          ? t("dsh.updateCheckFailed")
          : t("dsh.checkUpdate");
  const failureLines = startFailure ? startFailure.split("\n") : [];
  const failureSummary = failureLines[0] ?? "";
  const failureDetail = failureLines.slice(1).join("\n");

  return (
    <div className="dsh-container">
      {visibleWarning && (
        <div className="alert-banner alert-banner-warning" role="alert">
          <span className="alert-banner-text">{visibleWarning}</span>
          <button
            type="button"
            className="alert-banner-dismiss"
            onClick={() => alertBanner ? setAlertBanner(null) : setDismissedAuthWarning(authWarning ?? null)}
            aria-label={t("dsh.dismiss")}
          >
            <X size={14} />
          </button>
        </div>
      )}
      {startFailure && (
        <div className="dsh-failure-panel" role="alert">
          <div className="dsh-failure-head">
            <span className="dsh-failure-title">
              <AlertTriangle size={13} />
              {t("dsh.startFailedTitle")}
            </span>
            <span className="dsh-failure-summary" title={failureSummary}>
              {failureSummary}
            </span>
            <div className="dsh-failure-actions">
              <button
                type="button"
                className="btn btn-secondary btn-small"
                onClick={() => void copyFailure()}
              >
                {failureCopied ? <Check size={12} /> : <Copy size={12} />}
                {failureCopied ? t("dsh.detailsCopied") : t("dsh.copyDetails")}
              </button>
              <button
                type="button"
                className="btn btn-secondary btn-small"
                onClick={() => void startOnPort(startPortValid ? startPort : DEFAULT_PORT)}
                disabled={busy || dshNodejsInstalled === false}
              >
                <RefreshCw size={12} />
                {t("dsh.retryStart")}
              </button>
              <button
                type="button"
                className="alert-banner-dismiss"
                onClick={() => setStartFailure(null)}
                aria-label={t("dsh.dismiss")}
              >
                <X size={14} />
              </button>
            </div>
          </div>
          {failureDetail && <pre className="dsh-failure-detail">{failureDetail}</pre>}
        </div>
      )}
      {syncBarVisible && syncMeta && (
        <div className="dsh-sync-bar" title={syncMeta.at}>
          <span className="dsh-sync-bar-label">{t("dsh.syncStatusLabel")}</span>
          <span className="dsh-sync-bar-model">
            {syncMeta.modelName}
            <span className="runtime-muted"> · {syncMeta.modelId}</span>
          </span>
          <span className="dsh-sync-bar-time runtime-muted">
            {t("dsh.syncStatusAt", {
              time: new Date(syncMeta.at).toLocaleString(),
            })}
          </span>
          <button
            type="button"
            className="dsh-sync-bar-dismiss"
            onClick={() => {
              dismissDshSyncMeta(syncMeta.at);
              setSyncDismissedAt(syncMeta.at);
            }}
            aria-label={t("dsh.dismiss")}
          >
            <X size={14} />
          </button>
        </div>
      )}
      {showOnboarding && !isRunning && (
        <div className="alert-banner alert-banner-info onboarding-checklist">
          <div className="onboarding-body">
            <div className="onboarding-title">{t("dsh.onboardingTitle")}</div>
            <ol className="onboarding-steps">
              <li className={dshNodejsInstalled ? "done" : ""}>
                {t("dsh.onboardingStep1")}
                {dshNodejsInstalled === false ? (
                  <a
                    className="dsh-onboarding-link"
                    href="https://nodejs.org/"
                    target="_blank"
                    rel="noreferrer"
                    onClick={(e) => {
                      e.preventDefault();
                      void invoke("open_in_browser", { url: "https://nodejs.org/" }).catch(() => {});
                    }}
                  >
                    {t("dsh.nodejsDownload")}
                  </a>
                ) : null}
                {dshNodejsInstalled ? " ✓" : ""}
              </li>
              <li className={dshVersion ? "done" : ""}>
                {t("dsh.onboardingStep2")}
                {dshVersion ? " ✓" : ""}
              </li>
              <li className={syncMeta ? "done" : ""}>
                {t("dsh.onboardingStep3")}
                {syncMeta ? " ✓" : ""}
              </li>
              <li className="dsh-onboarding-tip">{t("dsh.onboardingTipAuth")}</li>
            </ol>
            <div className="onboarding-actions">
              <button type="button" className="btn btn-secondary btn-small" onClick={dismissOnboarding}>
                {t("dsh.onboardingDismiss")}
              </button>
            </div>
          </div>
          <button
            type="button"
            className="alert-banner-dismiss"
            onClick={dismissOnboarding}
            aria-label={t("dsh.dismiss")}
          >
            <X size={14} />
          </button>
        </div>
      )}

      <div className={`dsh-stage ${isRunning ? "is-running" : ""}`}>
        <div className="dsh-toolbar">
          <div className="dsh-toolbar-primary">
            <div className="dsh-toolbar-context">
              <div
                className="dsh-status"
                title={statusLabel}
                aria-label={statusLabel}
              >
                <span
                  className={`dsh-status-dot ${isRunning ? "running" : ""} ${starting || installing || updating ? "busy" : ""}`}
                />
                {/* Running normally shows only the dot; a transient status (refresh,
                    stop failure) still needs a line, otherwise those clicks look dead. */}
                {(!isRunning || status !== "") && (
                  <span className="dsh-status-text">{statusLabel}</span>
                )}
              </div>
              {isRunning && (
                <>
                  <button
                    type="button"
                    className="dsh-url-badge"
                    onClick={copyUrl}
                    title={t("dsh.copyUrl")}
                  >
                    <Globe size={11} />
                    <span>
                      {DSH_HOST}:{activePort}
                    </span>
                    {copied ? <Check size={10} /> : <Copy size={10} />}
                  </button>
                  <button
                    type="button"
                    className="dsh-url-badge"
                    onClick={() => void handleOpenInBrowser()}
                    title={t("dsh.openInBrowser")}
                    aria-label={t("dsh.openInBrowser")}
                  >
                    <ExternalLink size={11} />
                  </button>
                </>
              )}
              {!detecting && (installed || dshHasUpdate) && (
                <div className="dsh-version-controls">
                  <div className="dsh-version-group">
                    <span className="dsh-version-label">
                      <Tag size={10} strokeWidth={1.5} />
                      <span>{installed ? dshVersion : t("dsh.notInstalledShort")}</span>
                    </span>
                    {dshHasUpdate && dshLatestVersion && (
                      <button
                        type="button"
                        className="dsh-update-chip"
                        onClick={handleUpdate}
                        disabled={updating || dshNodejsInstalled === false || installing}
                        title={t("dsh.updateTo", { version: dshLatestVersion })}
                        aria-label={t("dsh.updateTo", { version: dshLatestVersion })}
                      >
                        {updating ? (
                          <Loader2 size={11} className="spin" />
                        ) : (
                          <ArrowUpRight size={11} strokeWidth={2.2} />
                        )}
                        <span className="dsh-update-chip-ver">v{dshLatestVersion}</span>
                      </button>
                    )}
                  </div>
                  {installed && (
                    <button
                      type="button"
                      className={`dsh-version-check-btn${
                        updateCheckState === "current"
                          ? " is-current"
                          : updateCheckState === "error"
                            ? " is-error"
                            : ""
                      }`}
                      onClick={() => void handleCheckUpdate()}
                      disabled={
                        updateCheckState === "checking" || updating || installing
                      }
                      title={updateCheckTitle}
                      aria-label={updateCheckTitle}
                      aria-busy={updateCheckState === "checking"}
                    >
                      {updateCheckState === "checking" ? (
                        <Loader2 size={12} className="spin" />
                      ) : updateCheckState === "current" ? (
                        <Check size={12} strokeWidth={2.2} />
                      ) : updateCheckState === "error" ? (
                        <AlertTriangle size={12} />
                      ) : (
                        <CircleArrowUp size={12} />
                      )}
                    </button>
                  )}
                </div>
              )}
            </div>

            <div className="dsh-toolbar-actions">
              {detecting && (
                <button
                  type="button"
                  className="btn commit-icon-btn"
                  disabled
                  title={t("dsh.detecting")}
                  aria-label={t("dsh.detecting")}
                >
                  <Loader2 size={14} className="spin" />
                </button>
              )}

              {!detecting && !installed && !installing && (
                <>
                  {versions.length > 0 && (
                    <Select
                      className="dsh-version-select"
                      value={selectedVersion}
                      onValueChange={value => setSelectedVersion(value)}
                      aria-label={t("dsh.install")}
                    >
                      {versions.map((v) => (
                        <option key={v} value={v}>
                          {v}
                        </option>
                      ))}
                    </Select>
                  )}
                  <button
                    type="button"
                    className="btn commit-icon-btn commit-icon-btn-primary"
                    onClick={() => handleInstall(selectedVersion || undefined)}
                    disabled={dshNodejsInstalled === false}
                  >
                    <Download size={14} />
                    <span>{t("dsh.install")}</span>
                  </button>
                </>
              )}

              {installing && (
                <button
                  type="button"
                  className="btn commit-icon-btn"
                  disabled
                  title={t("dsh.installing")}
                  aria-label={t("dsh.installing")}
                >
                  <Loader2 size={14} className="spin" />
                </button>
              )}

              {installed && !installing && !isRunning && !starting && (
                <>
                  <input
                    type="number"
                    className="dsh-version-select dsh-port-input"
                    value={startPort}
                    min={1}
                    max={65535}
                    onChange={(e) => handlePortChange(e.target.value)}
                    aria-label={t("dsh.port")}
                    title={t("dsh.port")}
                  />
                  <button
                    type="button"
                    className="btn commit-icon-btn commit-icon-btn-primary"
                    onClick={handleStart}
                    disabled={dshNodejsInstalled === false || updating || !startPortValid}
                  >
                    <Play size={14} />
                    <span>{t("dsh.start")}</span>
                  </button>
                </>
              )}

              {/* Status text on the left already says 「启动中…」— only offer cancel here. */}
              {starting && (
                <button
                  type="button"
                  className="btn commit-icon-btn dsh-cancel-btn"
                  onClick={cancelStartWait}
                  title={t("dsh.cancelWaitTitle")}
                  aria-label={t("dsh.cancelWait")}
                >
                  <X size={14} />
                  <span>{t("dsh.cancelWait")}</span>
                </button>
              )}

              {(isRunning || stopping) && !starting && (
                <button
                  type="button"
                  className="btn commit-icon-btn dsh-stop-btn"
                  onClick={handleStop}
                  disabled={stopping}
                  title={t("dsh.stop")}
                  aria-label={t("dsh.stop")}
                >
                  {stopping ? <Loader2 size={14} className="spin" /> : <Square size={14} />}
                  <span>{t("dsh.stop")}</span>
                </button>
              )}

              {!detecting && (
                <button
                  type="button"
                  className="btn commit-icon-btn"
                  onClick={handleRefresh}
                  disabled={busy}
                  title={t("dsh.refresh")}
                  aria-label={t("dsh.refresh")}
                >
                  <RefreshCw size={14} />
                </button>
              )}

              {installed && !detecting && (
                <>
                  <button
                    type="button"
                    className={`btn commit-icon-btn${autoStart ? " is-active" : ""}`}
                    onClick={toggleAutoStart}
                    disabled={busy}
                    title={t("dsh.autoStartTitle")}
                    aria-label={t("dsh.autoStartTitle")}
                    aria-pressed={autoStart}
                  >
                    <Rocket size={14} />
                  </button>
                </>
              )}
            </div>
          </div>

          {progressMsg && (
            <div className="dsh-progress-row">
              <span className="dsh-progress-text">{progressMsg}</span>
              {progressActive && (
                <div className="dsh-progress-bar">
                  <div
                    className="dsh-progress-fill"
                    style={{ width: `${Math.min(progressPct, 100)}%` }}
                  />
                </div>
              )}
            </div>
          )}
        </div>

        <div className="dsh-iframe-container" ref={containerRef}>
          {stopping || starting ? (
            <OrbitalLoadingStage
              variant={stopping ? "stopping" : "starting"}
              icon={<img src="/deepseek-logo.png" alt="" />}
              title={t("dsh.serviceTitle")}
              status={stopping ? t("dsh.stoppingLabel") : t("dsh.startingLabel")}
              hint={stopping ? t("dsh.stoppingHint") : t("dsh.startingHint")}
            />
          ) : isRunning ? (
            authUrl ? null : waitingForLogin ? (
              <div className="dsh-empty-state" role="status">
                <div className="dsh-empty-state-title">{t("dsh.loginTitle")}</div>
                <div className="dsh-empty-state-desc">{session?.auth_patch_warning || t("dsh.loginWaitHint")}</div>
              </div>
            ) : (
            <>
              <iframe
                key={iframeKey}
                ref={iframeElRef}
                src={serviceUrl}
                className={`dsh-iframe${iframeLoading ? " is-loading" : ""}`}
                title="DeepSeek Harness"
                allow="clipboard-write; clipboard-read"
              />
              {iframeLoading && (
                <OrbitalLoadingStage
                  className="dsh-iframe-loading"
                  icon={<img src="/deepseek-logo.png" alt="" />}
                  title={t("dsh.serviceTitle")}
                  status={t("dsh.loadingUiLabel")}
                  hint={t("dsh.loadingUiHint")}
                />
              )}
            </>
            )
          ) : (
            <div className="dsh-empty-state">
              <div className="dsh-empty-state-icon">
                <img src="/deepseek-logo.png" alt="DeepSeek" />
              </div>
              <div className="dsh-empty-state-title">{t("dsh.serviceTitle")}</div>
              {detecting ? (
                <>
                  <div className="dsh-empty-state-desc">{t("dsh.detecting")}</div>
                  <div className="dsh-empty-state-hint">{t("dsh.detectingHint")}</div>
                </>
              ) : dshNodejsInstalled === false ? (
                <>
                  <div className="dsh-empty-state-desc">{t("dsh.nodejsRequired")}</div>
                  <div className="dsh-empty-state-hint">{t("dsh.nodejsHint")}</div>
                  <a
                    className="btn btn-primary btn-small dsh-install-link"
                    href="https://nodejs.org/"
                    target="_blank"
                    rel="noopener noreferrer"
                  >
                    <ExternalLink size={12} />
                    {t("dsh.nodejsDownload")}
                  </a>
                </>
              ) : !installed ? (
                <>
                  <div className="dsh-empty-state-desc">{t("dsh.notInstalled")}</div>
                  <div className="dsh-empty-state-hint">{t("dsh.clickInstall")}</div>
                  <button
                    type="button"
                    className="btn btn-primary dsh-empty-state-btn"
                    onClick={() => handleInstall(selectedVersion || undefined)}
                    disabled={busy}
                  >
                    <Download size={14} />
                    {t("dsh.install")}
                  </button>
                </>
              ) : (
                <div className="dsh-empty-state-desc">{t("dsh.clickStart")}</div>
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

export default DeepSeekHarness;
