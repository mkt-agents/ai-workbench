import Select from "./Select";
import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Check,
  Download,
  Globe,
  Loader2,
  Plus,
  RefreshCw,
  Settings2,
  Terminal,
  XCircle,
} from "lucide-react";
import BindingList from "./cloudflared/BindingList";
import QuickTunnelPanel from "./cloudflared/QuickTunnelPanel";
import TunnelLogs from "./cloudflared/TunnelLogs";
import BindingModal from "./cloudflared/BindingModal";
import {
  formatLogLine,
  buildLocalUrl,
  findNamedTunnel as matchNamedTunnel,
  normalizePublicHost,
  validLocalUrl,
  classifyTunnelFailure,
  type LogEntry,
  type TunnelStatus,
  type TunnelFailure,
} from "./cloudflared/model";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useGlobalStore } from "../core/store";
import { useConfirm } from "./ConfirmModal";
import type { CloudflaredNamedProfile } from "../core/types";

const RECENT_PORTS_KEY = "ai-workbench-cloudflared-recent-ports";
/** Pre-rename key: still read so recent ports survive the rename. */
const LEGACY_RECENT_PORTS_KEY = "wt-cloudflared-recent-ports";
const PROTOCOL_KEY = "ai-workbench-cloudflared-protocol";
const MAX_RECENT = 8;
const MAX_LOG_LINES = 400;
const QUICK_RETRY_KEY = "ai-workbench-cloudflared-quick-retry-at";
// Local retry protection only. Cloudflare's trycloudflare ban often lasts many
// minutes; a 60s unlock lets users dig deeper into the same IP block.
const QUICK_RETRY_DELAY_MS = 10 * 60_000;

function loadQuickRetryAt(): number {
  try {
    const value = Number(localStorage.getItem(QUICK_RETRY_KEY));
    return Number.isFinite(value) && value > Date.now()
      ? Math.min(value, Date.now() + QUICK_RETRY_DELAY_MS)
      : 0;
  } catch {
    return 0;
  }
}

/** Human wait text for the local rate-limit unlock timer. */
function formatRetryWait(totalSeconds: number, zh: boolean): string {
  const seconds = Math.max(0, Math.ceil(totalSeconds));
  const minutes = Math.floor(seconds / 60);
  const rest = seconds % 60;
  if (minutes <= 0) return zh ? `${rest} 秒` : `${rest}s`;
  if (rest === 0) return zh ? `${minutes} 分钟` : `${minutes}m`;
  return zh ? `${minutes} 分 ${rest} 秒` : `${minutes}m ${rest}s`;
}

function loadProtocol(): string {
  try {
    const v = localStorage.getItem(PROTOCOL_KEY);
    return v === "http2" || v === "quic" ? v : "auto";
  } catch {
    return "auto";
  }
}

type CfStatus = {
  installed: boolean;
  version: string;
  path: string;
  message: string;
  customPath: boolean;
};

function parseLogPayload(payload: unknown): LogEntry | null {
  const at = Date.now();
  if (typeof payload === "string") {
    const line = payload.trimEnd();
    if (!line) return null;
    const m = line.match(/^\[([^\]]+)\]\s*([\s\S]*)$/);
    if (m) {
      return { id: "", tag: m[1], line: m[2], at };
    }
    return { id: "", tag: "", line, at };
  }
  if (payload && typeof payload === "object") {
    const obj = payload as { id?: string; tag?: string; line?: string };
    const line = typeof obj.line === "string" ? obj.line.trimEnd() : "";
    if (!line && !obj.tag) return null;
    return {
      id: typeof obj.id === "string" ? obj.id : "",
      tag: typeof obj.tag === "string" ? obj.tag : "",
      line: line || String(obj.line ?? ""),
      at,
    };
  }
  return null;
}

function loadRecentPorts(): number[] {
  try {
    const raw =
      localStorage.getItem(RECENT_PORTS_KEY) ?? localStorage.getItem(LEGACY_RECENT_PORTS_KEY);
    if (!raw) return [3000, 5173, 8080];
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return [3000, 5173, 8080];
    return parsed
      .map((n) => Number(n))
      .filter((n) => Number.isInteger(n) && n > 0 && n < 65536)
      .slice(0, MAX_RECENT);
  } catch {
    return [3000, 5173, 8080];
  }
}

function saveRecentPort(port: number) {
  const next = [port, ...loadRecentPorts().filter((p) => p !== port)].slice(0, MAX_RECENT);
  try {
    localStorage.setItem(RECENT_PORTS_KEY, JSON.stringify(next));
  } catch {
    /* Keep the running tunnel usable if preferences cannot persist. */
  }
  return next;
}

function extractPort(url: string): number | null {
  try {
    const u = new URL(buildLocalUrl(url) || "http://localhost");
    if (u.port) return Number(u.port);
    if (u.protocol === "https:") return 443;
    return 80;
  } catch {
    return null;
  }
}

/** Format cloudflared --version build time: `...T11:16 UTC` → local `YYYY-MM-DD HH:mm`. */
function formatCloudflaredVersion(raw: string): string {
  return raw.replace(
    /built\s+(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2})(?::\d{2})?\s*UTC/gi,
    (_match, date: string, time: string) => {
      const d = new Date(`${date}T${time}:00Z`);
      if (Number.isNaN(d.getTime())) {
        return `built ${date} ${time}`;
      }
      const pad = (n: number) => String(n).padStart(2, "0");
      const local = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(
        d.getHours(),
      )}:${pad(d.getMinutes())}`;
      return `built ${local}`;
    },
  );
}

function CloudflaredManager() {
  const { t, i18n } = useTranslation("cloudflared");
  const { t: tc } = useTranslation("common");
  const confirm = useConfirm();

  const profiles = useGlobalStore((s) => s.cloudflaredProfiles);
  const loadCloudflaredProfiles = useGlobalStore((s) => s.loadCloudflaredProfiles);
  const addCloudflaredProfile = useGlobalStore((s) => s.addCloudflaredProfile);
  const updateCloudflaredProfile = useGlobalStore((s) => s.updateCloudflaredProfile);
  const deleteCloudflaredProfile = useGlobalStore((s) => s.deleteCloudflaredProfile);

  const invokeCloudflaredStatus = useGlobalStore((s) => s.invokeCloudflaredStatus);
  const invokeCloudflaredInstall = useGlobalStore((s) => s.invokeCloudflaredInstall);
  const invokeCloudflaredOpenDownload = useGlobalStore((s) => s.invokeCloudflaredOpenDownload);
  const invokeCloudflaredPickBinary = useGlobalStore((s) => s.invokeCloudflaredPickBinary);
  const invokeCloudflaredClearBinaryPath = useGlobalStore(
    (s) => s.invokeCloudflaredClearBinaryPath,
  );
  const invokeCloudflaredPickConfig = useGlobalStore((s) => s.invokeCloudflaredPickConfig);
  const invokeCloudflaredStartQuickTunnel = useGlobalStore(
    (s) => s.invokeCloudflaredStartQuickTunnel,
  );
  const invokeSetNamedBindings = useGlobalStore((s) => s.invokeCloudflaredSetNamedBindings);
  const invokeCancelRequest = useGlobalStore((s) => s.invokeCancelRequest);
  const invokeCloudflaredStopTunnel = useGlobalStore((s) => s.invokeCloudflaredStopTunnel);
  const invokeCloudflaredTunnelStatus = useGlobalStore((s) => s.invokeCloudflaredTunnelStatus);
  const invokeCloudflaredSetupNewDomain = useGlobalStore((s) => s.invokeCloudflaredSetupNewDomain);
  const invokeCopyToClipboard = useGlobalStore((s) => s.invokeCopyToClipboard);
  const invokeSaveTextFile = useGlobalStore((s) => s.invokeSaveTextFile);

  const [status, setStatus] = useState<CfStatus | null>(null);
  const [tunnels, setTunnels] = useState<TunnelStatus[]>([]);
  const [localUrl, setLocalUrl] = useState("http://localhost:3000");
  const [recentPorts, setRecentPorts] = useState<number[]>(() => loadRecentPorts());
  /** Edge protocol for both quick and named tunnels; "auto" = cloudflared default. */
  const [protocol, setProtocol] = useState<string>(() => loadProtocol());
  const [logs, setLogs] = useState<LogEntry[]>([]);
  const failuresRef = useRef<Map<string, TunnelFailure>>(new Map());
  const [quickFailure, setQuickFailure] = useState<
    "rateLimited" | "quickProvisioning" | "generic" | null
  >(() => (loadQuickRetryAt() ? "rateLimited" : null));
  const [quickRetryAt, setQuickRetryAt] = useState(loadQuickRetryAt);
  const [clockNow, setClockNow] = useState(Date.now);
  const [logFilterId, setLogFilterId] = useState<string>("all");
  const [busy, setBusy] = useState(false);
  const [pendingAction, setPendingAction] = useState("");
  const [namedOperation, setNamedOperation] = useState<{
    id: string;
    ids: string[];
    enabled: boolean;
    done: number;
    total: number;
    cancelling: boolean;
  } | null>(null);
  const [view, setView] = useState<"named" | "quick">("named");
  const [logsOpen, setLogsOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [saving, setSaving] = useState(false);
  const [formError, setFormError] = useState("");
  const logsRef = useRef<HTMLDivElement>(null);
  const messageTimer = useRef<ReturnType<typeof setTimeout>>();
  const recheckTimers = useRef<Map<string, ReturnType<typeof setTimeout>>>(new Map());
  const [installing, setInstalling] = useState(false);
  const [message, setMessage] = useState<{ type: "success" | "error"; text: string } | null>(null);
  const [showModal, setShowModal] = useState(false);
  const [editing, setEditing] = useState<CloudflaredNamedProfile | null>(null);
  const [cloneSource, setCloneSource] = useState<string | null>(null);
  const [form, setForm] = useState({
    name: "",
    hostname: "",
    localUrl: "http://localhost:3000",
    authMode: "config" as "token" | "config",
    token: "",
    configPath: "",
  });
  const runningTunnels = tunnels.filter((t) => t.running);
  const quickTunnels = runningTunnels.filter((t) => t.mode === "quick");
  const processCount = new Set(
    runningTunnels.map((tunnel) => tunnel.pid ?? tunnel.logId ?? tunnel.id),
  ).size;
  const activeQuick = quickTunnels.find((tunnel) => tunnel.localUrl === buildLocalUrl(localUrl));
  const quickRetrySeconds = Math.max(0, Math.ceil((quickRetryAt - clockNow) / 1000));
  const quickRetryLabel = formatRetryWait(quickRetrySeconds, i18n.language.startsWith("zh"));
  const creatingShare =
    pendingAction === "quick" || quickTunnels.some((tunnel) => !tunnel.publicUrl);
  const findNamedTunnel = (profile: CloudflaredNamedProfile) => matchNamedTunnel(profile, tunnels);
  const revealLogs = useCallback(() => {
    requestAnimationFrame(() => logsRef.current?.scrollIntoView({ block: "nearest" }));
  }, []);
  const showLogs = (id = "all") => {
    setLogFilterId(id);
    setLogsOpen(true);
    revealLogs();
  };

  const logSourceTabs = (() => {
    const byId = new Map<string, { id: string; tag: string; label: string }>();
    for (const tn of runningTunnels) {
      const tag =
        tn.mode === "quick"
          ? `quick:${extractPort(tn.localUrl || "") ?? "url"}`
          : `named:${normalizePublicHost(tn.publicUrl || tn.localUrl || tn.id)}`;
      const label =
        tn.mode === "quick"
          ? tn.localUrl || tag
          : tn.publicUrl?.replace(/^https?:\/\//i, "") || tag;
      const id = tn.logId || tn.id;
      if (!byId.has(id)) byId.set(id, { id, tag, label });
    }
    for (const entry of logs) {
      if (!entry.id || byId.has(entry.id)) continue;
      byId.set(entry.id, {
        id: entry.id,
        tag: entry.tag || entry.id,
        label: entry.tag || entry.id,
      });
    }
    return Array.from(byId.values());
  })();
  const logSourceTabIds = logSourceTabs.map((s) => s.id).join("\0");

  useEffect(() => {
    if (logFilterId === "all") return;
    if (!logSourceTabIds.split("\0").includes(logFilterId)) {
      setLogFilterId("all");
    }
  }, [logFilterId, logSourceTabIds]);

  useEffect(
    () => () => {
      clearTimeout(messageTimer.current);
      for (const timer of recheckTimers.current.values()) clearTimeout(timer);
    },
    [],
  );

  const showMsg = useCallback(
    (type: "success" | "error", text: string) => {
      clearTimeout(messageTimer.current);
      setMessage({ type, text });
      if (type === "error") {
        setLogsOpen(true);
        revealLogs();
      }
      messageTimer.current = setTimeout(() => setMessage(null), type === "error" ? 10000 : 5000);
    },
    [revealLogs],
  );

  const reportQuickRateLimit = useCallback(
    (id: string) => {
      const retryAt = Date.now() + QUICK_RETRY_DELAY_MS;
      setQuickRetryAt(retryAt);
      setClockNow(Date.now());
      setQuickFailure("rateLimited");
      setLogFilterId(id || "all");
      try {
        localStorage.setItem(QUICK_RETRY_KEY, String(retryAt));
      } catch {
        /* Keep the in-memory guard. */
      }
      showMsg("error", t("quickRateLimitToast"));
    },
    [showMsg, t],
  );

  useEffect(() => {
    if (!quickRetryAt || quickRetryAt <= Date.now()) return;
    const timer = setInterval(() => {
      const now = Date.now();
      setClockNow(now);
      if (now >= quickRetryAt) clearInterval(timer);
    }, 1000);
    return () => clearInterval(timer);
  }, [quickRetryAt]);

  const handleProtocolChange = (value: string) => {
    setProtocol(value);
    try {
      localStorage.setItem(PROTOCOL_KEY, value);
    } catch {
      /* private mode: the choice just doesn't persist */
    }
  };

  const refreshStatus = useCallback(async () => {
    try {
      const [s, list] = await Promise.all([
        invokeCloudflaredStatus(),
        invokeCloudflaredTunnelStatus(),
      ]);
      setStatus(s);
      setTunnels(Array.isArray(list) ? list : []);
    } catch (e) {
      showMsg("error", t("error", { error: String(e) }));
    }
  }, [invokeCloudflaredStatus, invokeCloudflaredTunnelStatus, showMsg, t]);

  useEffect(() => {
    refreshStatus();
    loadCloudflaredProfiles().catch((error) =>
      showMsg("error", t("loadBindingsFailed", { error: String(error) })),
    );
  }, [refreshStatus, loadCloudflaredProfiles, showMsg, t]);

  /** A quick tunnel may exit before cloudflared receives a public address. */
  const recheckTunnelAlive = useCallback(
    (id: string) => {
      const timer = setTimeout(() => {
        recheckTimers.current.delete(id);
        void (async () => {
          try {
            const list = await invokeCloudflaredTunnelStatus();
            if (!list.some((t) => t.id === id && t.running)) {
              setLogFilterId(id);
              const failure = failuresRef.current.get(id);
              if (failure !== "rateLimited" && failure !== "quickProvisioning") {
                setQuickFailure("generic");
                showMsg("error", t("quickStartDiedHint"));
              }
              await refreshStatus();
            }
          } catch {
            /* ignore — the poller covers the rest */
          }
        })();
      }, 6000);
      clearTimeout(recheckTimers.current.get(id));
      recheckTimers.current.set(id, timer);
    },
    [invokeCloudflaredTunnelStatus, refreshStatus, showMsg, t],
  );

  // cloudflared can die on its own (invalid token, edge unreachable, killed
  // elsewhere). Poll while anything is running so a dead process leaves the UI
  // promptly — a stale "running" card is exactly what makes a hostname answer
  // 1033 Argo Tunnel error while the user thinks the tunnel is up.
  useEffect(() => {
    if (runningTunnels.length === 0 || namedOperation) return;
    let disposed = false;
    const timer = setInterval(() => {
      invokeCloudflaredTunnelStatus()
        .then((list) => {
          if (!disposed) setTunnels(Array.isArray(list) ? list : []);
        })
        .catch(() => {});
    }, 5000);
    return () => {
      disposed = true;
      clearInterval(timer);
    };
  }, [runningTunnels.length, !!namedOperation, invokeCloudflaredTunnelStatus]);

  useEffect(() => {
    let unLog: (() => void) | undefined;
    let unUrl: (() => void) | undefined;
    let cancelled = false;

    (async () => {
      unLog = await listen<unknown>("cloudflared-log", (event) => {
        if (cancelled) return;
        const entry = parseLogPayload(event.payload);
        if (!entry) return;
        setLogs((prev) => [...prev, entry].slice(-MAX_LOG_LINES));
        const failure = classifyTunnelFailure(entry.line);
        if (failure && entry.id) {
          const previous = failuresRef.current.get(entry.id);
          // One attempt can log a rate-limit status followed by a parse error.
          if (previous === "rateLimited" || previous === failure) return;
          failuresRef.current.set(entry.id, failure);
          if (entry.id.startsWith("quick:") || entry.tag.startsWith("quick:")) {
            if (failure === "rateLimited") {
              reportQuickRateLimit(entry.id);
              void invokeCloudflaredStopTunnel(entry.id)
                .then(() => refreshStatus())
                .catch(() => {});
            }
            if (failure === "quickProvisioning") {
              setQuickFailure(failure);
              setLogFilterId(entry.id);
              showMsg("error", t("failure.quickProvisioning"));
              void invokeCloudflaredStopTunnel(entry.id)
                .then(() => refreshStatus())
                .catch(() => {});
            }
          }
        }
      });
      if (cancelled) {
        unLog();
        return;
      }
      unUrl = await listen<unknown>("cloudflared-url", (event) => {
        if (cancelled) return;
        const payload = event.payload;
        let id: string | undefined;
        let url: string | undefined;
        if (typeof payload === "string") {
          url = payload.trim();
        } else if (payload && typeof payload === "object") {
          const obj = payload as { id?: string; url?: string };
          id = obj.id;
          url = typeof obj.url === "string" ? obj.url.trim() : undefined;
        }
        if (!url) return;
        setTunnels((prev) => {
          if (id) {
            const found = prev.some((t) => t.id === id);
            if (found) {
              return prev.map((t) => (t.id === id ? { ...t, running: true, publicUrl: url } : t));
            }
          }
          return prev;
        });
        void refreshStatus();
      });
      if (cancelled) unUrl();
    })().catch((error) => {
      if (!cancelled) showMsg("error", t("error", { error: String(error) }));
    });

    return () => {
      cancelled = true;
      unLog?.();
      unUrl?.();
    };
  }, [refreshStatus, showMsg, t, reportQuickRateLimit, invokeCloudflaredStopTunnel]);

  const handleInstall = async () => {
    setInstalling(true);
    try {
      const msg = await invokeCloudflaredInstall();
      showMsg("success", msg || t("installOk"));
      await refreshStatus();
    } catch (e) {
      showMsg("error", t("error", { error: String(e) }));
    } finally {
      setInstalling(false);
    }
  };

  const handlePickBinary = async () => {
    setBusy(true);
    try {
      const path = await invokeCloudflaredPickBinary();
      if (!path) return;
      showMsg("success", t("pickBinaryOk"));
      await refreshStatus();
    } catch (e) {
      showMsg("error", t("error", { error: String(e) }));
    } finally {
      setBusy(false);
    }
  };

  const handleClearBinary = async () => {
    setBusy(true);
    try {
      const msg = await invokeCloudflaredClearBinaryPath();
      showMsg("success", msg || t("clearBinaryOk"));
      await refreshStatus();
    } catch (e) {
      showMsg("error", t("error", { error: String(e) }));
    } finally {
      setBusy(false);
    }
  };

  const handleStartQuick = async () => {
    if (busy || installing || creatingShare) return;
    if (Math.max(quickRetryAt, loadQuickRetryAt()) > Date.now()) {
      setQuickFailure("rateLimited");
      return;
    }
    const target = buildLocalUrl(localUrl);
    if (!target) {
      showMsg("error", t("needLocalUrl"));
      return;
    }
    try {
      const u = new URL(target);
      if (!u.hostname || !validLocalUrl(target)) throw new Error("invalid URL");
    } catch {
      showMsg("error", t("invalidLocalUrl"));
      return;
    }
    if (!status?.installed) {
      showMsg("error", t("notInstalled"));
      return;
    }
    if (activeQuick) {
      showMsg("error", t("alreadyRunning"));
      return;
    }
    setBusy(true);
    setPendingAction("quick");
    setQuickFailure(null);
    const attemptId = `quick:${target.replace(/\/$/, "")}`;
    failuresRef.current.delete(attemptId);
    try {
      const ts = await invokeCloudflaredStartQuickTunnel(
        target,
        protocol === "auto" ? undefined : protocol,
      );
      setTunnels((prev) => {
        const rest = prev.filter((t) => t.id !== ts.id);
        return [...rest, ts];
      });
      setLocalUrl(target);
      const port = extractPort(target);
      if (port && port !== 80 && port !== 443) {
        setRecentPorts(saveRecentPort(port));
      }
      setLogFilterId(ts.id);
      recheckTunnelAlive(ts.id);
    } catch (e) {
      const failure = classifyTunnelFailure(String(e));
      if (failure === "rateLimited") reportQuickRateLimit(attemptId);
      else if (failure === "quickProvisioning") {
        setQuickFailure(failure);
        showMsg("error", t("failure.quickProvisioning"));
      } else {
        setQuickFailure("generic");
        showMsg("error", t("error", { error: String(e) }));
      }
      await refreshStatus();
    } finally {
      setBusy(false);
      setPendingAction("");
    }
  };

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<{ requestId: string; done: number; total: number }>(
      "cloudflared-binding-progress",
      ({ payload }) => {
        if (!disposed)
          setNamedOperation((current) =>
            current?.id === payload.requestId
              ? { ...current, done: payload.done, total: payload.total }
              : current,
          );
      },
    )
      .then((cleanup) => {
        if (disposed) cleanup();
        else unlisten = cleanup;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  const handleToggleNamed = async (targets: CloudflaredNamedProfile[], enabled: boolean) => {
    if (busy || installing || targets.length === 0 || (enabled && !status?.installed)) return;
    const ids = targets.map((target) => target.id);
    const requestId = crypto.randomUUID();
    setBusy(true);
    try {
      if (
        targets.length > 1 &&
        !(await confirm({
          title: t(enabled ? "startSelected" : "stopSelected"),
          message: targets.map((target) => target.hostname).join("\n"),
          confirmText: t(enabled ? "startSelected" : "stopSelected"),
          icon: "question",
          size: "md",
        }))
      )
        return;
      setNamedOperation({ id: requestId, ids, enabled, done: 0, total: 0, cancelling: false });
      setLogFilterId("all");
      const result = await invokeSetNamedBindings({
        ids,
        enabled,
        requestId,
        protocol: protocol === "auto" ? undefined : protocol,
      });
      await refreshStatus();
      if (result.failed.length > 0) {
        const details = result.failed.map(
          ({ id, error }) =>
            `${targets.find((target) => target.id === id)?.hostname ?? id}: ${error}`,
        );
        showMsg("error", details.join("\n"));
      } else if (result.cancelled) showMsg("success", t("bindingBatchCancelled"));
      else
        showMsg("success", t(enabled ? "domainsStarted" : "domainsStopped", { count: ids.length }));
    } catch (error) {
      await refreshStatus();
      showMsg("error", t("error", { error: String(error) }));
    } finally {
      setNamedOperation(null);
      setBusy(false);
    }
  };

  const cancelNamedOperation = async () => {
    if (!namedOperation) return;
    setNamedOperation({ ...namedOperation, cancelling: true });
    try {
      await invokeCancelRequest(namedOperation.id);
    } catch (error) {
      setNamedOperation((operation) => (operation ? { ...operation, cancelling: false } : null));
      showMsg("error", t("error", { error: String(error) }));
    }
  };

  const handleSetupNewDomain = async (profile: CloudflaredNamedProfile) => {
    if (!status?.installed) {
      showMsg("error", t("notInstalled"));
      return;
    }
    if (!profile.configPath?.trim()) {
      showMsg("error", t("namedConfigRequired"));
      return;
    }
    if (!profile.hostname?.trim()) {
      showMsg("error", t("namedHostnameRequired"));
      return;
    }
    const local = buildLocalUrl(profile.localUrl) || profile.localUrl.trim();
    if (!local) {
      showMsg("error", t("needLocalUrl"));
      return;
    }
    if (
      !(await confirm({
        title: t("configureRoute"),
        message: t("setupConfirm", {
          hostname: normalizePublicHost(profile.hostname),
          localUrl: local,
          path: profile.configPath,
        }),
        warning: t("setupWarning"),
        confirmText: t("configureRoute"),
        icon: "warning",
        size: "md",
      }))
    )
      return;
    setBusy(true);
    try {
      const msg = await invokeCloudflaredSetupNewDomain({
        configPath: profile.configPath || "",
        hostname: profile.hostname,
        localUrl: local,
      });
      showMsg("success", msg || t("setupOk"));
    } catch (e) {
      showMsg("error", t("error", { error: String(e) }));
    } finally {
      setBusy(false);
    }
  };

  const handleStop = async (id: string) => {
    setBusy(true);
    setPendingAction(`stop:${id}`);
    try {
      const msg = await invokeCloudflaredStopTunnel(id);
      clearTimeout(recheckTimers.current.get(id));
      recheckTimers.current.delete(id);
      setTunnels((prev) => prev.filter((tunnel) => tunnel.id !== id));
      showMsg("success", msg || t("stopOk"));
    } catch (error) {
      showMsg("error", t("error", { error: String(error) }));
    } finally {
      setBusy(false);
      setPendingAction("");
      await refreshStatus();
    }
  };

  const handleCopy = async (text?: string | null) => {
    const url = text;
    if (!url) return;
    try {
      await invokeCopyToClipboard(url);
      showMsg("success", t("copied"));
    } catch (e) {
      showMsg("error", `${t("copyFailed")}: ${e}`);
    }
  };

  const handleOpenUrl = async (url?: string | null) => {
    const target = url?.trim();
    if (!target) return;
    try {
      await invoke("open_in_browser", { url: target });
    } catch (e) {
      showMsg("error", t("error", { error: String(e) }));
    }
  };

  const handleExportLogs = async (visibleLogs: LogEntry[]) => {
    if (visibleLogs.length === 0) return;
    try {
      const content = visibleLogs
        .map((e) => `${new Date(e.at).toISOString()} ${formatLogLine(e)}`)
        .join("\n");
      const path = await invokeSaveTextFile(
        content,
        `cloudflared-logs-${new Date().toISOString().slice(0, 10)}.log`,
        t("exportLogs"),
      );
      showMsg("success", t("exportLogsOk", { path }));
    } catch (e) {
      const msg = String(e);
      // The native dialog reports a cancelled save as an error; that is not a failure.
      if (msg.includes("已取消")) return;
      showMsg("error", t("exportLogsFailed", { error: msg }));
    }
  };

  const openAdd = () => {
    setEditing(null);
    setCloneSource(null);
    setFormError("");
    setForm({
      name: "",
      hostname: "",
      localUrl: "http://localhost:3000",
      authMode: "config",
      token: "",
      configPath: "",
    });
    setShowModal(true);
  };

  const openEdit = (p: CloudflaredNamedProfile) => {
    setEditing(p);
    setCloneSource(null);
    setFormError("");
    setForm({
      name: p.name,
      hostname: p.hostname,
      localUrl: p.localUrl,
      authMode: p.authMode || (p.configPath ? "config" : "token"),
      token: p.token || "",
      configPath: p.configPath || "",
    });
    setShowModal(true);
  };

  const openClone = (profile: CloudflaredNamedProfile) => {
    const sourceName = profile.name || profile.hostname;
    setEditing(null);
    setCloneSource(sourceName);
    setFormError("");
    setForm({
      name: t("cloneName", { name: sourceName }),
      hostname: "",
      localUrl: profile.localUrl,
      authMode: profile.authMode || (profile.configPath ? "config" : "token"),
      token: profile.token || "",
      configPath: profile.configPath || "",
    });
    setShowModal(true);
  };

  const handlePickConfig = async () => {
    try {
      const path = await invokeCloudflaredPickConfig();
      if (!path) return;
      setForm((f) => ({ ...f, configPath: path, authMode: "config" }));
    } catch (e) {
      setFormError(t("error", { error: String(e) }));
    }
  };

  const handleSaveProfile = async () => {
    if (saving) return;
    setFormError("");
    const name = form.name.trim() || form.hostname.trim();
    const hostname = normalizePublicHost(form.hostname);
    const token = form.token.trim();
    const configPath = form.configPath.trim();
    const local = buildLocalUrl(form.localUrl) || form.localUrl.trim();
    if (!hostname) {
      setFormError(t("namedHostnameRequired"));
      return;
    }
    if (
      !/^(?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)+[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/i.test(hostname)
    ) {
      setFormError(t("invalidHostname"));
      return;
    }
    if (!validLocalUrl(local)) {
      setFormError(t("invalidLocalUrl"));
      return;
    }
    if (editing && findNamedTunnel(editing)) {
      setFormError(t("stopBeforeEdit"));
      return;
    }
    // One tunnel per hostname: reject duplicates early (edit excludes itself).
    const hostNorm = normalizePublicHost(hostname);
    if (
      profiles.some((p) => p.id !== editing?.id && normalizePublicHost(p.hostname) === hostNorm)
    ) {
      setFormError(t("namedHostnameDuplicate"));
      return;
    }
    if (form.authMode === "config") {
      if (!configPath) {
        setFormError(t("namedConfigRequired"));
        return;
      }
    } else if (!token) {
      setFormError(t("namedTokenRequired"));
      return;
    }
    const payload = {
      name,
      hostname,
      localUrl: local,
      authMode: form.authMode,
      token: form.authMode === "token" ? token : undefined,
      configPath: form.authMode === "config" ? configPath : undefined,
    };
    setSaving(true);
    try {
      if (editing) {
        await updateCloudflaredProfile(editing.id, payload);
        showMsg("success", t("namedUpdated"));
      } else {
        await addCloudflaredProfile(payload);
        showMsg("success", t("namedSaved"));
      }
      setShowModal(false);
    } catch (e) {
      setFormError(t("error", { error: String(e) }));
    } finally {
      setSaving(false);
    }
  };

  const handleDeleteProfile = async (p: CloudflaredNamedProfile) => {
    const running = findNamedTunnel(p);
    const ok = await confirm({
      title: t("namedDeleteTitle"),
      message: t("namedConfirmDelete", { name: p.name || p.hostname }),
      warning: running ? t("namedDeleteRunningWarning") : undefined,
      confirmText: tc("actions.delete"),
      icon: "danger",
    });
    if (!ok) return;
    setBusy(true);
    try {
      if (running) {
        const requestId = crypto.randomUUID();
        setNamedOperation({
          id: requestId,
          ids: [p.id],
          enabled: false,
          done: 0,
          total: 0,
          cancelling: false,
        });
        const result = await invokeSetNamedBindings({
          ids: [p.id],
          enabled: false,
          requestId,
        });
        if (result.cancelled) {
          showMsg("success", t("bindingBatchCancelled"));
          await refreshStatus();
          return;
        }
        if (result.failed.length) throw new Error(result.failed[0].error);
        await refreshStatus();
      }
      await deleteCloudflaredProfile(p.id);
      showMsg("success", t("namedDeleted"));
    } catch (e) {
      showMsg("error", t("error", { error: String(e) }));
    } finally {
      setNamedOperation(null);
      setBusy(false);
    }
  };

  const disabled = busy || installing;
  const closeModal = () => {
    if (!saving) setShowModal(false);
  };

  return (
    <div className="cloudflared-page">
      <div className="cf-workspace">
        <div className="cf-topbar">
          <div className="cf-view-tabs" role="group" aria-label={t("tunnelType")}>
            <button
              className={view === "named" ? "is-active" : ""}
              aria-pressed={view === "named"}
              onClick={() => setView("named")}
            >
              <Globe size={15} />
              {t("fixedDomains")}
              <span>{profiles.length}</span>
            </button>
            <button
              className={view === "quick" ? "is-active" : ""}
              aria-pressed={view === "quick"}
              onClick={() => setView("quick")}
            >
              <Plus size={15} />
              {t("quickShare")}
              {quickTunnels.length > 0 && <span>{quickTunnels.length}</span>}
            </button>
          </div>
          <div className="cf-environment-bar">
            {!status ? (
              <span className="cf-muted">
                <Loader2 size={12} className="spin" />
                {t("checkingEnvironment")}
              </span>
            ) : (
              <span className={status.installed ? "cf-muted" : "cf-install-warning"}>
                <span className={`cloudflared-dot ${status.installed ? "is-on" : "is-off"}`} />
                cloudflared · {t(status.installed ? "ready" : "notInstalled")}
                {status.installed && (
                  <span className="cf-version">
                    {status.version.match(/version\s+([\d.]+)/i)?.[1] || status.version}
                  </span>
                )}
              </span>
            )}
            <span className={`cf-runtime-state${runningTunnels.length ? " is-on" : ""}`}>
              <span className={`cloudflared-dot${runningTunnels.length ? " is-on" : ""}`} />
              {t("processCount", { count: processCount })}
            </span>
            <span className="cf-muted cf-protocol-summary">
              {t("protocol")}: {protocol === "auto" ? t("protocolAuto") : protocol.toUpperCase()}
            </span>
            {status && !status.installed && (
              <button className="btn btn-secondary btn-small" onClick={() => setSettingsOpen(true)}>
                {t("setupEnvironment")}
              </button>
            )}
            <button
              className={`btn btn-secondary btn-small${settingsOpen ? " is-active" : ""}`}
              aria-expanded={settingsOpen}
              aria-controls="cf-settings"
              onClick={() => setSettingsOpen(!settingsOpen)}
            >
              <Settings2 size={14} />
              {t("connectionSettings")}
            </button>
            <button
              className="btn cloudflared-icon-btn"
              onClick={() => void refreshStatus()}
              disabled={disabled}
              title={t("refresh")}
              aria-label={t("refresh")}
            >
              <RefreshCw size={13} />
            </button>
          </div>
        </div>
        {settingsOpen && (
          <section className="card cf-settings" id="cf-settings">
            <div className="cf-section-heading">
              <div>
                <h2>{t("connectionSettings")}</h2>
                <p>{t("settingsHint")}</p>
              </div>
            </div>
            <div className="cf-settings-grid">
              <div>
                <label className="input-label" htmlFor="cf-protocol">
                  {t("protocol")}
                </label>
                <Select
                  className="input-field"
                  id="cf-protocol"
                  value={protocol}
                  onValueChange={value => handleProtocolChange(value)}
                  disabled={disabled}
                >
                  <option value="auto">{t("protocolAuto")}</option>
                  <option value="http2">{t("protocolHttp2")}</option>
                  <option value="quic">{t("protocolQuic")}</option>
                </Select>
                <p className="cf-muted">{t("protocolHint")}</p>
              </div>
              <div className="cf-binary-settings">
                <strong>cloudflared</strong>
                <code>{status?.path || t("notInstalled")}</code>
                <span className="cf-muted">{formatCloudflaredVersion(status?.version || "—")}</span>
                <div className="cf-detail-actions">
                  <button
                    className="btn btn-secondary btn-small"
                    onClick={handlePickBinary}
                    disabled={disabled}
                  >
                    {t("pickBinary")}
                  </button>
                  {status?.customPath && (
                    <button
                      className="btn btn-secondary btn-small"
                      onClick={handleClearBinary}
                      disabled={disabled}
                    >
                      {t("clearBinary")}
                    </button>
                  )}
                  {status && !status.installed && (
                    <button
                      className="btn btn-primary btn-small"
                      onClick={handleInstall}
                      disabled={disabled}
                    >
                      {installing && <Loader2 size={12} className="spin" />}
                      {t(installing ? "installing" : "installWinget")}
                    </button>
                  )}
                  <button
                    className="btn btn-secondary btn-small"
                    onClick={() =>
                      invokeCloudflaredOpenDownload().catch((error) =>
                        showMsg("error", t("error", { error: String(error) })),
                      )
                    }
                  >
                    <Download size={12} />
                    {t("openDownload")}
                  </button>
                </div>
              </div>
            </div>
          </section>
        )}
        {view === "named" ? (
          <BindingList
            profiles={profiles}
            tunnels={tunnels}
            installed={!!status?.installed}
            disabled={disabled}
            pendingIds={namedOperation?.ids ?? []}
            operation={namedOperation}
            onCancel={cancelNamedOperation}
            onAdd={openAdd}
            onEdit={openEdit}
            onClone={openClone}
            onDelete={handleDeleteProfile}
            onToggle={handleToggleNamed}
            onSetup={handleSetupNewDomain}
            onCopy={handleCopy}
            onOpen={handleOpenUrl}
            onLogs={showLogs}
          />
        ) : (
          <QuickTunnelPanel
            localUrl={localUrl}
            onChange={setLocalUrl}
            recentPorts={recentPorts}
            tunnels={quickTunnels}
            busy={disabled}
            installed={!!status?.installed}
            pendingAction={pendingAction}
            creatingShare={creatingShare}
            retrySeconds={quickRetrySeconds}
            retryLabel={quickRetryLabel}
            failure={quickFailure}
            onFixedDomains={() => setView("named")}
            onStart={handleStartQuick}
            onStop={handleStop}
            onCopy={handleCopy}
            onOpen={handleOpenUrl}
            onLogs={showLogs}
          />
        )}
        <div ref={logsRef}>
          <TunnelLogs
            open={logsOpen}
            onToggle={() => setLogsOpen(!logsOpen)}
            logs={logs}
            sources={logSourceTabs}
            filterId={logFilterId}
            onFilter={setLogFilterId}
            onClear={() => {
              setLogs([]);
              setLogFilterId("all");
            }}
            onCopy={handleCopy}
            onExport={handleExportLogs}
          />
        </div>
        <p className="cf-page-note">
          <Terminal size={12} />
          {t("processStatusHint")}
        </p>
      </div>
      {showModal && (
        <BindingModal
          editing={!!editing}
          cloneSource={cloneSource}
          form={form}
          onChange={(next) => {
            setForm(next);
            setFormError("");
          }}
          saving={saving}
          error={formError}
          onClose={closeModal}
          onSave={handleSaveProfile}
          onPickConfig={handlePickConfig}
        />
      )}
      {message && (
        <div className={`toast toast-${message.type}`} role="status">
          <span className="toast-icon">
            {message.type === "success" ? <Check size={16} /> : <XCircle size={16} />}
          </span>
          {message.text}
        </div>
      )}
    </div>
  );
}

export default CloudflaredManager;
