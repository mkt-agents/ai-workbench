import { useEffect, useLayoutEffect, useMemo, useState, useRef } from "react";
import { useTranslation } from "react-i18next";
import GitManager, { GIT_SUBTAB_KEY } from "./components/GitManager";
import SettingsPage, { type SettingsTab } from "./components/Settings";
import UpdateBanner from "./components/UpdateBanner";
import UpdateModal from "./components/UpdateModal";
import { ConfirmDialogProvider } from "./components/ConfirmModal";
import {
  Settings,
  Minus,
  Square,
  X,
  PanelLeftClose,
  PanelLeftOpen,
  Check,
  XCircle,
} from "lucide-react";
import HostsManager from "./components/HostsManager";
import AccountQuotaPanel from "./components/AccountQuotaPanel";
import PluginBrowser from "./components/PluginBrowser";
import CursorManager from "./components/CursorManager";
import AIAssistant from "./components/AIAssistant";
import SnippetsManager from "./components/SnippetsManager";
import DeepSeekHarness from "./components/DeepSeekHarness";
import VersionSwitcher from "./components/VersionSwitcher";
import CloudflaredManager from "./components/CloudflaredManager";
import DraftsManager from "./components/DraftsManager";
import DevTools from "./components/DevTools";
import DesktopAppsPage from "./components/DesktopAppsPage";
import ImBotPage from "./components/ImBotPage";
import CapabilityCenter from "./components/CapabilityCenter";
import { allowCapabilityNavigation, canonicalCapabilityRoute } from "./lib/capabilities/navigation";
import { allowProfileNavigation } from "./lib/im/profileEditor";
import ReverseDocPage from "./components/ReverseDocPage";
import AppLogoMark from "./components/AppLogoMark";
import { bootApp } from "./core/boot";
import { useImStore } from "./lib/im/store";
import { configureReverseDoc } from "./lib/reverseDocBootstrap";
import { applyTianjiApi } from "./lib/tianjiApi";
import { useGlobalStore } from "./core/store";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { emit } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { registerAiHubShortcut } from "./lib/aiHubShortcut";
import { syncPluginHotkeys } from "./lib/pluginHotkeys";
import { applyDocumentTheme, normalizeAppTheme } from "./lib/theme";
import { useTauriEvent } from "./hooks/useTauriEvent";
import { NAV_NODES, TIANJI_SETTINGS_ROUTE, type Tab } from "./lib/navStructure";
import {
  applyNavCustomization,
  normalizeNavCustomization,
} from "./lib/navCustomize";
import { localDateKey } from "./components/workTodo/utils";
import "./styles/index.css";

/** Persist rehydration is async even for localStorage. Cap the wait so boot cannot hang. */
function waitForSettingsHydration(timeoutMs = 2000): Promise<void> {
  const persistApi = useGlobalStore.persist;
  if (persistApi.hasHydrated()) return Promise.resolve();
  return new Promise((resolve) => {
    const timer = window.setTimeout(() => {
      unsub();
      resolve();
    }, timeoutMs);
    const unsub = persistApi.onFinishHydration(() => {
      window.clearTimeout(timer);
      unsub();
      resolve();
    });
  });
}

const NARROW_COLLAPSE_PX = 720;
const WIDE_EXPAND_PX = 900;

const SETTINGS_ROUTES = {
  general: "settings",
  menu: "settings/menu",
  tianji: TIANJI_SETTINGS_ROUTE,
  data: "settings/data",
  about: "settings/about",
} as const satisfies Record<SettingsTab, string>;

type MainRoute = Tab | (typeof SETTINGS_ROUTES)[SettingsTab];
const MAIN_ROUTES: readonly MainRoute[] = [
  ...NAV_NODES.flatMap((node) => ("children" in node ? node.children.map((leaf) => leaf.id) : [node.id])),
  ...Object.values(SETTINGS_ROUTES),
];

function resolveMainRoute(target: string): MainRoute | undefined {
  target = canonicalCapabilityRoute(target);
  if (target.startsWith("capability-center?") || target === "capability-center") return "capability-center";
  if (/^im-bots\?(?:.*&)?(?:view|tab)=(skills|connectors|mcp)/.test(target)) return "capability-center";
  target = target.split("?")[0];
  if (target === "tianji-assistant") return TIANJI_SETTINGS_ROUTE;
  if (target === "ai-prompt") return "snippets";
  if (target === "app-launcher" || target === "/app-launcher") return "devtools";
  return MAIN_ROUTES.find((route) => route === target);
}

function App() {
  const [desktopFocused, setDesktopFocused] = useState(false);
  const { t } = useTranslation("navigation");
  const { t: tc } = useTranslation("common");
  const { t: tp } = useTranslation("plugins");
  const { i18n } = useTranslation();
  const settings = useGlobalStore((s) => s.settings);
  const docScene = settings.aiSceneModels?.aiHub;
  useEffect(() => {
    void configureReverseDoc(useGlobalStore.getState().settings).catch((error) => console.warn("reverse doc model setting failed:", error));
  }, [docScene]);
  const setSettings = useGlobalStore((s) => s.setSettings);
  const webPlugins = useGlobalStore((s) => s.webPlugins);
  const workTasks = useGlobalStore((s) => s.workTasks);
  // 侧栏徽标按“今天”统计；应用常整夜开着，日期必须自己滚，否则要等任务变更重渲染才更新。
  const [todayKey, setTodayKey] = useState(() => localDateKey());
  useEffect(() => {
    const sync = () =>
      setTodayKey((prev) => {
        const next = localDateKey();
        return prev === next ? prev : next;
      });
    const onVis = () => {
      if (document.visibilityState === "visible") sync();
    };
    document.addEventListener("visibilitychange", onVis);
    window.addEventListener("focus", sync);
    const id = window.setInterval(sync, 60_000);
    return () => {
      document.removeEventListener("visibilitychange", onVis);
      window.removeEventListener("focus", sync);
      window.clearInterval(id);
    };
  }, []);
  const todayOpenCount = useMemo(() => {
    return workTasks.reduce(
      (n, task) => (task.status === "open" && task.workDate === todayKey ? n + 1 : n),
      0
    );
  }, [workTasks, todayKey]);

  const [activeRoute, setActiveRoute] = useState<MainRoute>(
    () => resolveMainRoute(window.location.hash.slice(1)) ?? "ai-chat",
  );
  const settingsTab = (Object.keys(SETTINGS_ROUTES) as SettingsTab[]).find(
    (tab) => SETTINGS_ROUTES[tab] === activeRoute,
  );
  const activeTab = settingsTab ? "settings" : activeRoute;
  useEffect(() => { if (activeTab !== "desktop-apps") setDesktopFocused(false); }, [activeTab]);

  const goTab = async (target: string) => {
    const route = resolveMainRoute(target);
    if (!route) return;
    if (activeRoute === "capability-center" && route !== activeRoute && !await allowCapabilityNavigation()) return;
    if (activeRoute === "im-bots" && route !== activeRoute && !await allowProfileNavigation()) return;
    setActiveRoute(route);
    if (window.location.hash !== `#${route}`) window.location.hash = route;
  };

  useEffect(() => {
    let activeHash = window.location.hash;
    let routeRevision = 0;
    const syncRoute = () => {
      const request = ++routeRevision;
      const original = window.location.hash.slice(1);
      const target = canonicalCapabilityRoute(original);
      if (target !== original) window.history.replaceState(null,"",`#${target}`);
      const route = target ? resolveMainRoute(target) : "ai-chat";
      if (!route) return;
      const leaving = /^#\/?capability-center(?:\?|$)/.test(activeHash) && route !== "capability-center";
      const leavingProfile = /^#\/?im-bots(?:\?|$)/.test(activeHash) && route !== "im-bots";
      const applyRoute = async () => {
        if (leaving && !await allowCapabilityNavigation()) { if (request === routeRevision) window.history.replaceState(null, "", activeHash); return; }
        if (leavingProfile && !await allowProfileNavigation()) { if (request === routeRevision) window.history.replaceState(null, "", activeHash); return; }
        if (request !== routeRevision) return;
        setActiveRoute(route);
        if (target && target !== route && !target.includes("?")) window.history.replaceState(null, "", `#${route}`);
        activeHash = window.location.hash;
      };
      void applyRoute();
    };
    syncRoute();
    const rememberProfileLocation = () => { activeHash = window.location.hash; };
    window.addEventListener("im-profile-location-changed", rememberProfileLocation);
    window.addEventListener("hashchange", syncRoute);
    return () => { window.removeEventListener("hashchange", syncRoute); window.removeEventListener("im-profile-location-changed", rememberProfileLocation); };
  }, []);
  const [gitMounted, setGitMounted] = useState(false);
  const [dshMounted, setDshMounted] = useState(true);
  /** 升级弹窗的目标版本；横幅与设置页都往这里写，弹窗只挂一份。 */
  const [updateTarget, setUpdateTarget] = useState<{ version: string; htmlUrl: string } | null>(
    null
  );
  /** 设置页手动检查发现的新版：交给 UpdateBanner 挂浮框（与启动检查同一条）。 */
  const [updateNotice, setUpdateNotice] = useState<{
    version: string;
    htmlUrl: string;
  } | null>(null);
  const collapsed = settings.sidebarCollapsed;
  const collapseMotionSkip = useRef(true);
  const autoCollapsedByWidth = useRef(false);
  const userOverrideCollapse = useRef(false);

  const setCollapsed = (value: boolean | ((prev: boolean) => boolean)) => {
    const next = typeof value === "function" ? value(settings.sidebarCollapsed) : value;
    userOverrideCollapse.current = true;
    autoCollapsedByWidth.current = false;
    setSettings({ sidebarCollapsed: next });
  };
  const [openGroups, setOpenGroups] = useState<Set<string>>(
    () => new Set(NAV_NODES.flatMap((node) => "group" in node && node.defaultOpen ? [node.group] : []))
  );
  const [isReady, setIsReady] = useState(false);
  const [trayToast, setTrayToast] = useState<string | null>(null);
  const [hotkeyToast, setHotkeyToast] = useState<string | null>(null);

  // Bookmark shortcuts belong to the app, not to the 常用站点 page: that page unmounts on
  // every tab switch, and a page-level registration dies with it.
  useEffect(() => {
    let cancelled = false;
    void syncPluginHotkeys(webPlugins).then((failed) => {
      if (cancelled) return;
      setHotkeyToast(
        failed.length ? tp("hotkeyRegisterFailed", { list: failed.slice(0, 3).join(", ") }) : null
      );
    });
    return () => {
      cancelled = true;
    };
  }, [webPlugins, tp]);

  useEffect(() => {
    if (!hotkeyToast) return;
    const timer = setTimeout(() => setHotkeyToast(null), 5000);
    return () => clearTimeout(timer);
  }, [hotkeyToast]);

  useEffect(() => {
    let cancelled = false;

    // Immediately render the UI; load data in background. This avoids blocking the
    // message pump on first launch (WebView2 env creation + SQLite setup), which was
    // preventing the OS from marking the window as "Not Responding".
    setIsReady(true);

    bootApp()
      .then(async () => {
        if (cancelled) return;
        const s = useGlobalStore.getState().settings;
        const result = await registerAiHubShortcut(s.aiHubShortcut);
        if (!result.ok) {
          console.warn("ai-hub shortcut failed:", result.error);
        }
        // 企微通道：等 settings 从 localStorage 水合后再起长连接，避免读到默认空配置就跳过
        try {
          await waitForSettingsHydration();
          const st = useGlobalStore.getState();
          await configureReverseDoc(st.settings, true).catch((error) => console.warn("reverse doc setup failed:", error));
          await useImStore.getState().initialize();
          await useImStore.getState().apply();
        } catch (e) {
          console.warn("IM channel setup failed:", e);
        }
        // 天玑 OpenAI 兼容端点
        try {
          const st = useGlobalStore.getState();
          if (st.settings.tianjiApiEnabled) {
            await applyTianjiApi({
              settings: st.settings,
              models: st.aiModels,
              mcpServers: st.mcpServers,
            });
          }
        } catch (e) {
          console.warn("tianji api apply failed:", e);
        }
        try {
          // Drop legacy top-right positions that cover the titlebar (pre-fix HiDPI bug).
          const pos = s.aiHubBubblePos;
          const unsafeTopRight =
            pos &&
            Number.isFinite(pos.x) &&
            Number.isFinite(pos.y) &&
            pos.y < 120;
          if (unsafeTopRight) {
            setSettings({ aiHubBubblePos: undefined });
          }
          await invoke("set_ai_hub_bubble_visible", {
            visible: s.aiHubBubbleEnabled !== false,
            x: unsafeTopRight ? null : (pos?.x ?? null),
            y: unsafeTopRight ? null : (pos?.y ?? null),
          });
        } catch (e) {
          console.warn("ai-hub bubble sync failed:", e);
        }
      })
      .catch(console.error);
    {
      const theme = normalizeAppTheme(settings.theme);
      if (theme !== settings.theme) setSettings({ theme });
      applyDocumentTheme(theme);
    }
    if (i18n.language !== settings.language) {
      i18n.changeLanguage(settings.language);
    }
    return () => {
      cancelled = true;
    };
  }, []);

  useTauriEvent<string>("navigate-tab", (event) => goTab(event.payload));

  const { t: tWorkTodo } = useTranslation("workTodo");
  useTauriEvent<{ openCount: number; todayCount: number; backlogCount: number }>(
    "work-todo-remind",
    (event) => {
      const p = event.payload;
      if (!p) return;
      setTrayToast(
        tWorkTodo("remindToast", {
          open: p.openCount,
          today: p.todayCount,
          backlog: p.backlogCount,
        })
      );
      goTab("drafts");
      window.setTimeout(() => setTrayToast(null), 8000);
    },
    [tWorkTodo]
  );

  useTauriEvent<string>("navigate-git-subtab", (event) => {
    const sub = event.payload;
    if (sub !== "repos" && sub !== "commit" && sub !== "report") return;
    localStorage.setItem(GIT_SUBTAB_KEY, sub);
    window.dispatchEvent(new Event("workbench-git-subtab"));
  });

  // 托盘「显示/隐藏桌宠」：桌宠的显隐与位置只记在主窗 settings 里，托盘只发一条意向。
  useTauriEvent("ai-hub-pet-toggle", () => {
    const s = useGlobalStore.getState().settings;
    const on = s.aiHubBubbleEnabled === false;
    const pos = s.aiHubBubblePos;
    setSettings({ aiHubBubbleEnabled: on });
    void invoke("set_ai_hub_bubble_visible", {
      visible: on,
      x: pos?.x ?? null,
      y: pos?.y ?? null,
    }).catch(() => {});
  }, [setSettings]);

  useTauriEvent("tray-minimized", () => {
    const s = useGlobalStore.getState().settings;
    if (!s.trayHintShown) {
      setTrayToast(tc("trayMinimizedHint"));
      setSettings({ trayHintShown: true });
      setTimeout(() => setTrayToast(null), 4000);
    }
  }, [setSettings, tc]);

  const toggleGroup = (group: string) => {
    setOpenGroups((prev) => {
      const next = new Set(prev);
      if (next.has(group)) next.delete(group);
      else next.add(group);
      return next;
    });
  };

  // 侧栏唯一事实在 lib/navStructure；这里按用户的菜单自定义（改名/排序/换组）
  // 投影出实际渲染结构。改菜单管理页即改 settings，本组件跟着重渲。
  const navCustom = useMemo(
    () => normalizeNavCustomization(settings.navCustomization),
    [settings.navCustomization],
  );
  const effectiveNav = useMemo(() => applyNavCustomization(NAV_NODES, navCustom), [navCustom]);
  // 自定义分组没有 labelKey，名字存在 renames 里；万一覆盖项被清掉，回落到
  // 「新分组」（与菜单管理页一致），而不是另一个叫法。
  const groupLabel = (g: { id: string; labelKey: string | null }) =>
    navCustom.renames[`group:${g.id}`] ||
    (g.labelKey ? t(g.labelKey) : t("menuTool.defaultName"));
  const leafLabel = (leaf: { id: string; labelKey: string }) =>
    navCustom.renames[leaf.id] || t(leaf.labelKey);

  // 新建的自定义分组默认展开（用户仍可手动收起）。
  useEffect(() => {
    setOpenGroups((prev) => {
      const missing = effectiveNav.filter((g) => g.custom && !prev.has(g.id));
      if (missing.length === 0) return prev;
      const next = new Set(prev);
      for (const g of missing) next.add(g.id);
      return next;
    });
  }, [effectiveNav]);

  const NAV_MAP: Record<string, string> = {
    settings: t("settings"),
  };
  for (const g of effectiveNav) {
    for (const child of g.children) NAV_MAP[child.id] = leafLabel(child);
  }

  const renderLeafButton = (leaf: { id: Tab; labelKey: string; icon: React.ReactNode }, className = "") => {
    const showTodayBadge = leaf.id === "drafts" && todayOpenCount > 0;
    const label = leafLabel(leaf);
    const title = showTodayBadge
      ? `${label} · ${tWorkTodo("navTodayOpen", { count: todayOpenCount })}`
      : label;
    return (
      <button
        key={leaf.id}
        onClick={() => goTab(leaf.id)}
        className={`sidebar-nav-item ${className} ${activeTab === leaf.id ? "active" : ""}`.trim()}
        title={title}
      >
        <span className="nav-icon">
          {leaf.icon}
          {showTodayBadge && (
            <span className="nav-badge-dot" aria-hidden />
          )}
        </span>
        <span className="nav-label">{label}</span>
        {showTodayBadge && (
          <span className="nav-badge" aria-label={tWorkTodo("navTodayOpen", { count: todayOpenCount })}>
            {todayOpenCount > 99 ? "99+" : todayOpenCount}
          </span>
        )}
      </button>
    );
  };

  useLayoutEffect(() => {
    if (collapseMotionSkip.current) {
      collapseMotionSkip.current = false;
      return;
    }
    // Before paint, so the first frame of the width change is already unblurred.
    // useEffect would run after that frame and the blur would eat the animation.
    const sidebar = document.querySelector<HTMLElement>(".sidebar");
    document.body.classList.add("sidebar-collapsing");
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      requestAnimationFrame(() => document.body.classList.remove("sidebar-collapsing"));
    };
    const onEnd = (event: Event) => {
      const transition = event as TransitionEvent;
      if (transition.target === sidebar && transition.propertyName === "width") finish();
    };
    sidebar?.addEventListener("transitionend", onEnd);
    const timer = window.setTimeout(finish, 400);
    return () => {
      sidebar?.removeEventListener("transitionend", onEnd);
      window.clearTimeout(timer);
      document.body.classList.remove("sidebar-collapsing");
    };
  }, [collapsed]);

  useEffect(() => {
    let idleTimer: number | undefined;
    let frame = 0;

    const applyWidthRules = () => {
      const w = window.innerWidth;
      const { sidebarCollapsed } = useGlobalStore.getState().settings;

      if (w < NARROW_COLLAPSE_PX && !sidebarCollapsed && !userOverrideCollapse.current) {
        autoCollapsedByWidth.current = true;
        useGlobalStore.getState().setSettings({ sidebarCollapsed: true });
      } else if (
        w >= WIDE_EXPAND_PX &&
        autoCollapsedByWidth.current &&
        sidebarCollapsed &&
        !userOverrideCollapse.current
      ) {
        autoCollapsedByWidth.current = false;
        useGlobalStore.getState().setSettings({ sidebarCollapsed: false });
      }

      // Crossing back to wide clears manual override so auto-collapse can re-apply later
      if (w >= WIDE_EXPAND_PX) {
        userOverrideCollapse.current = false;
      }
    };

    const onResize = () => {
      // Must stay synchronous: the blurred surfaces have to be gone before the frame
      // that paints the new size.
      document.body.classList.add("resizing");
      if (idleTimer) window.clearTimeout(idleTimer);
      idleTimer = window.setTimeout(() => document.body.classList.remove("resizing"), 300);

      // A drag-resize fires per pixel; the width rules only need to run once per frame.
      if (frame) return;
      frame = window.requestAnimationFrame(() => {
        frame = 0;
        applyWidthRules();
      });
    };

    applyWidthRules();
    window.addEventListener("resize", onResize);
    return () => {
      window.removeEventListener("resize", onResize);
      if (idleTimer) window.clearTimeout(idleTimer);
      if (frame) window.cancelAnimationFrame(frame);
    };
  }, []);

  useEffect(() => {
    if (activeTab === "git") setGitMounted(true);
    if (activeTab === "ai-chat") setDshMounted(true);
  }, [activeTab]);

  const handleMinimize = async () => {
    await getCurrentWindow().minimize();
  };

  const handleMaximize = async () => {
    const win = getCurrentWindow();
    if (await win.isMaximized()) {
      await win.unmaximize();
    } else {
      await win.maximize();
    }
  };

  const handleClose = async () => {
    // Prefer hide over close(): tray CloseRequested also hides, but a direct hide
    // is more reliable if an always-on-top overlay previously stole clicks.
    const win = getCurrentWindow();
    await win.hide();
    try {
      await emit("tray-minimized");
    } catch {
      /* ignore */
    }
  };

  if (!isReady) {
    return null;
  }

  return (
    <ConfirmDialogProvider>
      <div className={`app-layout${activeTab === "desktop-apps" && desktopFocused ? " is-desktop-focused" : ""}`}>
        <aside className={`sidebar ${collapsed ? "collapsed" : ""}`}>
        <div className="sidebar-logo">
          <AppLogoMark
            size={28}
            className="sidebar-logo-icon"
          />
          <span className="sidebar-logo-text">{tc("app.name")}</span>
        </div>

        <nav className="sidebar-nav">
          {effectiveNav.map((node) => {
            const isOpen = openGroups.has(node.id);
            const hasActive = node.children.some((c) => c.id === activeTab);
            const label = groupLabel(node);
            // Collapsed rail still lists every page. Headers stay mounted and
            // collapse via CSS so the list doesn't remount mid-animation.
            const showChildren = collapsed || isOpen;
            return (
              <div key={node.id} className="sidebar-group">
                <button
                  className={`sidebar-group-header ${hasActive ? "has-active" : ""}`}
                  onClick={() => toggleGroup(node.id)}
                  type="button"
                  aria-expanded={isOpen}
                  tabIndex={collapsed ? -1 : undefined}
                >
                  <span className="nav-label">{label}</span>
                </button>
                {showChildren &&
                  node.children.map((child) =>
                    renderLeafButton(child, "sidebar-group-item")
                  )}
              </div>
            );
          })}
        </nav>

        <div className="sidebar-nav-footer">
          <button
            onClick={() => {
              if (activeTab !== "settings") goTab("settings");
            }}
            className={`sidebar-nav-item ${activeTab === "settings" ? "active" : ""}`}
            title={t("settings")}
            type="button"
          >
            <span className="nav-icon">
              <Settings size={16} />
            </span>
            <span className="nav-label">{t("settings")}</span>
          </button>
          <button
            onClick={() => setCollapsed(!collapsed)}
            className="sidebar-collapse-btn"
            type="button"
            title={collapsed ? t("expandSidebar") : t("collapseSidebar")}
            aria-label={collapsed ? t("expandSidebar") : t("collapseSidebar")}
          >
            {collapsed ? <PanelLeftOpen size={16} /> : <PanelLeftClose size={16} />}
          </button>
        </div>
      </aside>

      <div className="right-area">
        <div className="titlebar" data-tauri-drag-region>
          <div className="titlebar-drag" data-tauri-drag-region />
          {/* Dev-instance badge (Vite compile-time flag): only rendered when
              launched via the dev server (npm run tauri dev); dead code in
              packaged builds — never ships. */}
          {import.meta.env.DEV && (
            <span className="dev-badge" data-tauri-drag-region={false}>
              DEV
            </span>
          )}
          <div className="titlebar-controls" data-tauri-drag-region={false}>
            <button
              className="titlebar-btn"
              data-tauri-drag-region={false}
              onClick={handleMinimize}
            >
              <Minus size={12} />
            </button>
            <button
              className="titlebar-btn"
              data-tauri-drag-region={false}
              onClick={handleMaximize}
            >
              <Square size={10} />
            </button>
            <button
              className="titlebar-btn titlebar-close"
              data-tauri-drag-region={false}
              onClick={handleClose}
            >
              <X size={12} />
            </button>
          </div>
        </div>

        <main className="main-content">
          <div
            className={`main-header ${["ai-chat", "ai-models", "capability-center", "im-bots", "desktop-apps", "drafts", "snippets", "git"].includes(activeTab) ? "hidden" : ""}`}
          >
            <h1>{NAV_MAP[activeTab]}</h1>
          </div>
          <div
            className={`main-body${["ai-chat", "desktop-apps"].includes(activeTab) ? " is-flush" : ""}${activeTab === "drafts" ? " is-work-todo" : ""}`}
          >
            <div className="page-in">
              {gitMounted && (
                <div
                  className={activeTab === "git" ? "page-panel is-active" : "page-panel"}
                  aria-hidden={activeTab !== "git"}
                >
                  <GitManager active={activeTab === "git"} />
                </div>
              )}
              {activeTab === "hosts" && <HostsManager />}
              {activeTab === "runtime" && <VersionSwitcher />}
              {activeTab === "cursor-accounts" && <CursorManager />}
              {activeTab === "account-quota" && <AccountQuotaPanel />}
              {activeTab === "ai-models" && <AIAssistant />}
              {activeTab === "snippets" && <SnippetsManager />}
              {dshMounted && (
                <div
                  className={activeTab === "ai-chat" ? "page-panel is-active" : "page-panel"}
                  aria-hidden={activeTab !== "ai-chat"}
                >
                  <DeepSeekHarness active={activeTab === "ai-chat"} />
                </div>
              )}
              {activeTab === "drafts" && <DraftsManager />}
              {activeTab === "plugins" && <PluginBrowser />}
              {activeTab === "cloudflared" && <CloudflaredManager />}
              {activeTab === "devtools" && (
                <DevTools active={activeTab === "devtools"} />
              )}
              {activeTab === "desktop-apps" && (
                <div className="page-panel is-active">
                  <DesktopAppsPage focused={desktopFocused} onFocusChange={setDesktopFocused} />
                </div>
              )}
              {activeTab === "im-bots" && <ImBotPage />}
              {activeTab === "capability-center" && <CapabilityCenter />}
              {activeTab === "reverse-docs" && <ReverseDocPage />}
              {settingsTab && (
                <SettingsPage
                  tab={settingsTab}
                  onTabChange={(tab) => goTab(SETTINGS_ROUTES[tab])}
                  onNoticeUpdate={setUpdateNotice}
                />
              )}
              {trayToast && (
                <div className="toast toast-success" role="status">
                  <span className="toast-icon">
                    <Check size={16} />
                  </span>
                  <span className="toast-text">{trayToast}</span>
                </div>
              )}
              {hotkeyToast && (
                <div className="toast toast-error" role="alert">
                  <span className="toast-icon">
                    <XCircle size={16} />
                  </span>
                  <span className="toast-text">{hotkeyToast}</span>
                </div>
              )}
              <UpdateBanner
                onOpen={setUpdateTarget}
                external={updateNotice}
                onClearExternal={() => setUpdateNotice(null)}
              />
              {updateTarget && (
                <UpdateModal
                  version={updateTarget.version}
                  fallbackHtmlUrl={updateTarget.htmlUrl}
                  onClose={() => setUpdateTarget(null)}
                />
              )}
            </div>
          </div>
        </main>
      </div>
      </div>
    </ConfirmDialogProvider>
  );
}

export default App;
