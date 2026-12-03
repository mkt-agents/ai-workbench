import { useState, useEffect, useCallback, useMemo, useRef } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import { openBrowser, closeBrowser, onBrowserClosed, browserMapKey, getOpenBrowserKeys } from "../lib/browser";
import {
  findHotkeyConflict,
  matchUrlPattern,
  newId,
  normalizeSiteUrl,
  siteDefaultName,
  siteLabel,
  validateHotkey,
} from "../lib/webTools";
import skywalkingPresetCode from "../../scripts/skywalking-log-query.user.js?raw";
import nexusPresetCode from "../../scripts/nexus-batch-query.user.js?raw";
import { useGlobalStore } from "../core/store";
import invocations from "../core/store/invocations";
import { useConfirm } from "./ConfirmModal";
import type { WebPlugin, UserScript, ScriptTemplate } from "../core/types";
import {
  X, Plus, Trash2, Edit2, Check, Globe, ExternalLink, Search, Link2,
  BookmarkPlus, GripVertical, LayoutGrid, List, FolderOpen, Inbox,
  Keyboard, Download, Upload, ChevronDown, ChevronRight, ArrowUpDown, Code,
  Copy, FileText, Zap, ClipboardCopy, Loader2, RefreshCw,
  ArrowDownAZ, Clock, ToggleLeft, ToggleRight, MoreHorizontal, MousePointerClick, Share2, Info,
} from "lucide-react";
import DropdownMenu from "./DropdownMenu";

const VIEW_MODE_KEY = "ai-workbench.webPlugins.viewMode";
const US_FORM_DRAFT_KEY = "ai-workbench.userscripts.formDraft";
const PLUGIN_FORM_DRAFT_KEY = "ai-workbench.webPlugins.formDraft";

type ViewMode = "list" | "card";
type SortMode = "manual" | "recent";
type FormMode = "add" | "edit";

interface UsFormDraft {
  name: string;
  description: string;
  matchPatterns: string[];
  code: string;
}

interface PluginFormDraft {
  name: string;
  url: string;
  group: string;
  tags: string;
  hotkey: string;
}

function loadUsFormDraft(): UsFormDraft | null {
  try {
    const raw = localStorage.getItem(US_FORM_DRAFT_KEY);
    if (!raw) return null;
    const data = JSON.parse(raw) as UsFormDraft;
    if (!data || typeof data.name !== "string") return null;
    return data;
  } catch {
    return null;
  }
}

function saveUsFormDraft(draft: UsFormDraft) {
  try {
    localStorage.setItem(US_FORM_DRAFT_KEY, JSON.stringify(draft));
  } catch {
    // ignore
  }
}

function clearUsFormDraft() {
  try {
    localStorage.removeItem(US_FORM_DRAFT_KEY);
  } catch {
    // ignore
  }
}

function loadPluginFormDraft(): PluginFormDraft | null {
  try {
    const raw = localStorage.getItem(PLUGIN_FORM_DRAFT_KEY);
    if (!raw) return null;
    const data = JSON.parse(raw) as PluginFormDraft;
    if (!data || typeof data.name !== "string") return null;
    return data;
  } catch {
    return null;
  }
}

function savePluginFormDraft(draft: PluginFormDraft) {
  try {
    localStorage.setItem(PLUGIN_FORM_DRAFT_KEY, JSON.stringify(draft));
  } catch {
    // ignore
  }
}

function clearPluginFormDraft() {
  try {
    localStorage.removeItem(PLUGIN_FORM_DRAFT_KEY);
  } catch {
    // ignore
  }
}

function urlKey(url: URL): string {
  return browserMapKey(url.href);
}

function parseTags(tags: string): string[] {
  return tags
    .split(/[,，]/)
    .map((s) => s.trim())
    .filter(Boolean);
}

function compareRecent(a: WebPlugin, b: WebPlugin): number {
  const ta = a.lastOpenedAt ? Date.parse(a.lastOpenedAt) : 0;
  const tb = b.lastOpenedAt ? Date.parse(b.lastOpenedAt) : 0;
  if (tb !== ta) return tb - ta;
  return a.order - b.order;
}

function loadViewMode(): ViewMode {
  try {
    const v = localStorage.getItem(VIEW_MODE_KEY);
    return v === "card" ? "card" : "list";
  } catch {
    return "list";
  }
}

/** Generate a consistent gradient color from a string */
function colorFromString(str: string): [string, string] {
  let hash = 0;
  for (let i = 0; i < str.length; i++) {
    hash = str.charCodeAt(i) + ((hash << 5) - hash);
  }
  const hue = Math.abs(hash) % 360;
  return [
    `hsl(${hue}, 55%, 50%)`,
    `hsl(${(hue + 30) % 360}, 50%, 40%)`,
  ];
}

/** Fallback icon showing the site's initial with a polished gradient background */
function FallbackIcon({ name, host, size = 14 }: { name: string; host?: string; size?: number }) {
  const source = host || name || "?";
  const initial = source.charAt(0).toUpperCase();
  const [color1, color2] = colorFromString(source);
  const dimension = size + 6;
  return (
    <div
      className="plugin-fallback-icon"
      style={{
        width: dimension,
        height: dimension,
        fontSize: Math.max(9, size * 0.65),
        background: `linear-gradient(145deg, ${color1}, ${color2})`,
        boxShadow: `inset 0 1px 1px rgba(255,255,255,0.2), 0 2px 4px ${color1}40`,
      }}
    >
      <span className="plugin-fallback-letter">{initial}</span>
    </div>
  );
}

/** 同一站点多处渲染只请求一次；后端还有落盘缓存，重启后也很快。 */
const siteIconRequests = new Map<string, Promise<string | null>>();

function loadSiteIcon(url: string): Promise<string | null> {
  let req = siteIconRequests.get(url);
  if (!req) {
    req = invocations.invokeFetchSiteIcon(url).catch(() => null);
    siteIconRequests.set(url, req);
  }
  return req;
}

/** 站点图标：后端代取页面声明的 icon / favicon（直接 <img> 常被站点拒绝），取不到显示首字母色块。 */
function SiteIcon({ url, name, host, size }: { url: string; name: string; host: string; size: number }) {
  const [src, setSrc] = useState<string | null>(null);
  const [broken, setBroken] = useState(false);
  useEffect(() => {
    let alive = true;
    setSrc(null);
    setBroken(false);
    void loadSiteIcon(url).then((s) => {
      if (alive) setSrc(s);
    });
    return () => {
      alive = false;
    };
  }, [url]);
  if (!src || broken) return <FallbackIcon name={name} host={host} size={size} />;
  return <img src={src} alt="" draggable={false} onError={() => setBroken(true)} />;
}

/** Preset script templates — users can start from these */
interface ScriptPreset {
  id: string;
  nameKey: string;
  descKey: string;
  matchPatterns: string[];
  code: string;
}

// skywalking-log 预设代码经 ?raw 从 scripts/ 单一来源加载，无需双副本同步。
const SCRIPT_PRESETS: ScriptPreset[] = [
  {
    id: "skywalking-log",
    nameKey: "usPresetSkywalking",
    descKey: "usPresetSkywalkingDesc",
    matchPatterns: ["<all_urls>"],
    code: skywalkingPresetCode,
  },
  {
    id: "remove-ads",
    nameKey: "usPresetRemoveAds",
    descKey: "usPresetRemoveAdsDesc",
    matchPatterns: ["<all_urls>"],
    code: `(function() {
  'use strict';
  // Remove common ad elements
  const adSelectors = [
    '[id*="google_ads"]', '[class*="google-ad"]',
    '[id*="ad-"]', '[class*="ad-"]',
    'iframe[src*="doubleclick"]', 'iframe[src*="ads"]',
    '.adsbygoogle', '[data-ad-slot]',
  ];
  setInterval(() => {
    adSelectors.forEach(sel => {
      document.querySelectorAll(sel).forEach(el => el.remove());
    });
  }, 1000);
})();`,
  },
  {
    id: "nexus-batch",
    nameKey: "usPresetNexusBatch",
    descKey: "usPresetNexusBatchDesc",
    matchPatterns: ["<all_urls>"],
    // 脚本自带 Nexus 页面检测，非 Nexus 页面不激活，所以匹配放行 all_urls 即可。
    code: nexusPresetCode,
  },
];

function formatInvokeError(e: unknown): string {
  if (typeof e === "string") return e;
  if (e && typeof e === "object" && "message" in e) return String((e as { message: unknown }).message);
  return String(e);
}

/** Best-effort syntax check: compile as a function body — exactly how the injected
    script runs. Returns the SyntaxError message, or null when the code parses. */
function checkScriptSyntax(code: string): string | null {
  try {
    // eslint-disable-next-line no-new-func
    new Function(code);
    return null;
  } catch (e) {
    return e instanceof SyntaxError ? e.message : String(e);
  }
}

/** GreasyFork / GitHub blob → 可直接拉取的脚本 URL */
function normalizeUserscriptFetchUrl(url: string): string {
  let fetchUrl = url.trim();
  const gfMatch = fetchUrl.match(/greasyfork\.org\/\w+\/scripts\/(\d+)/);
  if (gfMatch) {
    fetchUrl = `https://greasyfork.org/scripts/${gfMatch[1]}.user.js`;
  }
  if (fetchUrl.includes("github.com") && fetchUrl.includes("/blob/")) {
    fetchUrl = fetchUrl.replace("github.com", "raw.githubusercontent.com").replace("/blob/", "/");
  }
  return fetchUrl;
}

function parseUserscriptMeta(code: string): {
  name: string;
  description: string;
  matchPatterns: string[];
} {
  let name = "";
  let description = "";
  const matchPatterns: string[] = [];
  const metaMatch = code.match(/\/\/ ==UserScript==([\s\S]*?)\/\/ ==\/UserScript==/);
  if (metaMatch) {
    const meta = metaMatch[1];
    const nameMatch = meta.match(/@name\s+(.+)/);
    if (nameMatch) name = nameMatch[1].trim();
    const descMatch = meta.match(/@description\s+(.+)/);
    if (descMatch) description = descMatch[1].trim();
    const matchLines = meta.match(/@match\s+(.+)/g);
    if (matchLines) {
      for (const line of matchLines) {
        const p = line.replace(/@match\s*/, "").trim();
        if (p) matchPatterns.push(p);
      }
    }
  }
  return { name, description, matchPatterns };
}

function findPresetForScript(
  script: UserScript,
  resolveName: (nameKey: string) => string
): ScriptPreset | undefined {
  if (script.presetId) {
    const byId = SCRIPT_PRESETS.find((p) => p.id === script.presetId);
    if (byId) return byId;
  }
  return SCRIPT_PRESETS.find((p) => resolveName(p.nameKey) === script.name);
}

function findInstalledForPreset(
  preset: ScriptPreset,
  scripts: UserScript[],
  resolveName: (nameKey: string) => string
): UserScript | undefined {
  return (
    scripts.find((s) => s.presetId === preset.id) ||
    scripts.find((s) => s.name === resolveName(preset.nameKey))
  );
}

function PluginBrowser() {
  const { t } = useTranslation("plugins");
  const { t: tc } = useTranslation("common");
  const webPlugins = useGlobalStore((s) => s.webPlugins);
  const loadWebPlugins = useGlobalStore((s) => s.loadWebPlugins);
  const addWebPlugin = useGlobalStore((s) => s.addWebPlugin);
  const updateWebPlugin = useGlobalStore((s) => s.updateWebPlugin);
  const deleteWebPlugin = useGlobalStore((s) => s.deleteWebPlugin);
  const reorderWebPlugins = useGlobalStore((s) => s.reorderWebPlugins);
  const recordPluginOpen = useGlobalStore((s) => s.recordPluginOpen);
  const addPresetPlugins = useGlobalStore((s) => s.addPresetPlugins);
  const confirm = useConfirm();
  const userScripts = useGlobalStore((s) => s.userScripts);
  const loadUserScripts = useGlobalStore((s) => s.loadUserScripts);
  const addUserScript = useGlobalStore((s) => s.addUserScript);
  const updateUserScript = useGlobalStore((s) => s.updateUserScript);
  const deleteUserScript = useGlobalStore((s) => s.deleteUserScript);
  const toggleUserScript = useGlobalStore((s) => s.toggleUserScript);
  const scriptTemplates = useGlobalStore((s) => s.scriptTemplates);
  const loadScriptTemplates = useGlobalStore((s) => s.loadScriptTemplates);
  const addScriptTemplate = useGlobalStore((s) => s.addScriptTemplate);
  const updateScriptTemplate = useGlobalStore((s) => s.updateScriptTemplate);
  const deleteScriptTemplate = useGlobalStore((s) => s.deleteScriptTemplate);

  const [address, setAddress] = useState("");
  const [activeKeys, setActiveKeys] = useState<Set<string>>(new Set());
  const [loading, setLoading] = useState(false);
  const [filter, setFilter] = useState("");
  const [message, setMessage] = useState<{ type: "success" | "error"; text: string } | null>(null);
  const [viewMode, setViewMode] = useState<ViewMode>(loadViewMode);
  const [sortMode, setSortMode] = useState<SortMode>("manual");
  const [selectedGroup, setSelectedGroup] = useState<string>("all");
  const [expandedGroups, setExpandedGroups] = useState<Set<string>>(new Set());
  const [renamingGroup, setRenamingGroup] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState("");
  const commitRenameRef = useRef(false);
  const dragIdRef = useRef<string | null>(null);
  const dragOverIdRef = useRef<string | null>(null);
  const didDragRef = useRef(false);
  const reorderedRef = useRef(false);
  const openingRef = useRef(false);

  const [formOpen, setFormOpen] = useState(false);
  const [formMode, setFormMode] = useState<FormMode>("add");
  const [formName, setFormName] = useState(() => loadPluginFormDraft()?.name ?? "");
  const [formUrl, setFormUrl] = useState(() => loadPluginFormDraft()?.url ?? "");
  const [formGroup, setFormGroup] = useState(() => loadPluginFormDraft()?.group ?? "");
  const [formTags, setFormTags] = useState(() => loadPluginFormDraft()?.tags ?? "");
  const [formHotkey, setFormHotkey] = useState(() => loadPluginFormDraft()?.hotkey ?? "");
  const [editingId, setEditingId] = useState<string | null>(null);

  const [activeTab, setActiveTab] = useState<"plugins" | "userscripts">("plugins");
  const [usFormOpen, setUsFormOpen] = useState(false);
  const [usFormName, setUsFormName] = useState(() => loadUsFormDraft()?.name ?? "");
  const [usDesc, setUsDesc] = useState(() => loadUsFormDraft()?.description ?? "");
  const [usMatch, setUsMatch] = useState<string[]>(() => loadUsFormDraft()?.matchPatterns ?? ["<all_urls>"]);
  const [usCode, setUsCode] = useState(() => loadUsFormDraft()?.code ?? "");
  const [usSourceUrl, setUsSourceUrl] = useState<string | null>(null);
  const [usEditingId, setUsEditingId] = useState<string | null>(null);
  const [usSearch, setUsSearch] = useState("");
  const [usShowPresets, setUsShowPresets] = useState(false);
  const [usExpandedCode, setUsExpandedCode] = useState<Set<string>>(new Set());
  const [usTestUrl, setUsTestUrl] = useState("");
  const [usSortMode, setUsSortMode] = useState<"name" | "date" | "status">("date");
  const [usFilterMode, setUsFilterMode] = useState<"all" | "enabled" | "disabled">("all");
  const [usImportUrlOpen, setUsImportUrlOpen] = useState(false);
  const [usImportUrl, setUsImportUrl] = useState("");
  const [usImporting, setUsImporting] = useState(false);
  const [usSyntaxError, setUsSyntaxError] = useState<string | null>(null);
  /** 从预设打开「新建」表单时带上，保存时写入 script.presetId */
  const [usPendingPresetId, setUsPendingPresetId] = useState<string | null>(null);
  /** 模板表单模式：null = 脚本表单；"new" = 新建模板；其余 = 编辑该 id 的模板 */
  const [usTplEditingId, setUsTplEditingId] = useState<string | null>(null);
  const [usUpdatingId, setUsUpdatingId] = useState<string | null>(null);
  const usCodeRef = useRef<HTMLTextAreaElement>(null);

  // Auto-save form drafts to localStorage
  useEffect(() => {
    if (usFormOpen) {
      saveUsFormDraft({ name: usFormName, description: usDesc, matchPatterns: usMatch, code: usCode });
    }
  }, [usFormOpen, usFormName, usDesc, usMatch, usCode]);

  useEffect(() => {
    if (formOpen) {
      savePluginFormDraft({ name: formName, url: formUrl, group: formGroup, tags: formTags, hotkey: formHotkey });
    }
  }, [formOpen, formName, formUrl, formGroup, formTags, formHotkey]);

  const filterInputRef = useRef<HTMLInputElement>(null);
  const canDrag = sortMode === "manual";

  const filteredUserScripts = useMemo(() => {
    const q = usSearch.trim().toLowerCase();
    let list = userScripts;
    // Filter by status
    if (usFilterMode === "enabled") {
      list = list.filter((s) => s.enabled);
    } else if (usFilterMode === "disabled") {
      list = list.filter((s) => !s.enabled);
    }
    // Filter by search
    if (q) {
      list = list.filter((s) =>
        s.name.toLowerCase().includes(q) ||
        s.description.toLowerCase().includes(q) ||
        s.matchPatterns.some((p) => p.toLowerCase().includes(q))
      );
    }
    // Sort
    switch (usSortMode) {
      case "name":
        return [...list].sort((a, b) => a.name.localeCompare(b.name));
      case "status":
        return [...list].sort((a, b) => Number(b.enabled) - Number(a.enabled));
      case "date":
      default:
        return [...list].sort((a, b) => {
          const ta = a.updatedAt || a.createdAt;
          const tb = b.updatedAt || b.createdAt;
          return tb.localeCompare(ta);
        });
    }
  }, [userScripts, usSearch, usSortMode, usFilterMode]);

  const userScriptStats = useMemo(() => {
    const total = userScripts.length;
    const enabled = userScripts.filter((s) => s.enabled).length;
    return { total, enabled, disabled: total - enabled };
  }, [userScripts]);

  const messageTimer = useRef<number | null>(null);
  const showMsg = useCallback((type: "success" | "error", text: string) => {
    // One timer, re-armed: otherwise a message posted just after a previous one gets
    // erased by that earlier timeout, mid-read.
    if (messageTimer.current) window.clearTimeout(messageTimer.current);
    setMessage({ type, text });
    messageTimer.current = window.setTimeout(() => setMessage(null), 3000);
  }, []);

  useEffect(
    () => () => {
      if (messageTimer.current) window.clearTimeout(messageTimer.current);
    },
    []
  );

  const changeViewMode = useCallback((mode: ViewMode) => {
    setViewMode(mode);
    try {
      localStorage.setItem(VIEW_MODE_KEY, mode);
    } catch {
      /* ignore */
    }
  }, []);

  useEffect(() => {
    loadWebPlugins();
    loadUserScripts();
    loadScriptTemplates();
  }, [loadWebPlugins, loadUserScripts, loadScriptTemplates]);

  useEffect(() => {
    setActiveKeys(new Set(getOpenBrowserKeys()));
  }, []);

  useEffect(() => {
    return onBrowserClosed((key) => {
      setActiveKeys((prev) => {
        const next = new Set(prev);
        next.delete(key);
        return next;
      });
    });
  }, []);

  const addressParsed = useMemo(() => normalizeSiteUrl(address), [address]);

  const openPlugin = useCallback(
    async (pluginUrl: string, pluginId?: string) => {
      const parsed = normalizeSiteUrl(pluginUrl);
      if (!parsed) {
        showMsg("error", t("invalidUrlOpen"));
        return;
      }
      // Rapid double clicks raced two createBrowserWindow calls for the same
      // window label; the second one errors out. One in-flight open at a time.
      if (openingRef.current) return;
      openingRef.current = true;
      setLoading(true);
      try {
        const key = urlKey(parsed);
        const win = await openBrowser(parsed.href, 900, 700, key);
        setAddress(parsed.href);
        if (pluginId) void recordPluginOpen(pluginId);
        if (win) {
          setActiveKeys((prev) => new Set(prev).add(key));
          showMsg("success", t("openedInPopup"));
        } else {
          // file:// → system browser (no in-app window to badge as active)
          showMsg("success", t("openedInSystemBrowser"));
        }
      } catch (e) {
        showMsg("error", t("openFailed", { error: formatInvokeError(e) }));
      } finally {
        openingRef.current = false;
        setLoading(false);
      }
    },
    [showMsg, t, recordPluginOpen]
  );

  // Hotkey bindings are owned by `lib/pluginHotkeys.ts` (registered at app level): this
  // page unmounts whenever the user switches tabs, and an effect here would unregister
  // every shortcut the moment they did.

  useEffect(() => {
    if (!formOpen) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") closeForm();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [formOpen]);

  // Ctrl/Cmd+F focuses the site filter (not the address bar) — but never steals
  // the shortcut from text inputs, where the user may be searching their own text.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key === "f") {
        const target = e.target as HTMLElement | null;
        const tag = target?.tagName;
        if (
          target?.isContentEditable ||
          tag === "INPUT" ||
          tag === "TEXTAREA" ||
          tag === "SELECT"
        ) {
          return;
        }
        e.preventDefault();
        filterInputRef.current?.focus();
        filterInputRef.current?.select();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const addressAlreadySaved = useMemo(() => {
    if (!addressParsed) return false;
    const key = urlKey(addressParsed);
    return webPlugins.some((p) => {
      const parsed = normalizeSiteUrl(p.url);
      return parsed ? urlKey(parsed) === key : false;
    });
  }, [addressParsed, webPlugins]);

  // Live validation under the hotkey input: a broken or duplicated shortcut never
  // reaches the app-level registration, which would otherwise fail silently.
  const hotkeyHint = useMemo(() => {
    const trimmed = formHotkey.trim();
    if (!trimmed) return null;
    const v = validateHotkey(trimmed);
    if (v.kind === "need-modifier") return t("hotkeyNeedModifier");
    if (v.kind === "unknown-key") return t("hotkeyUnknownKey", { part: v.part });
    const clash = findHotkeyConflict(trimmed, webPlugins, editingId);
    if (clash) return t("hotkeyConflict", { name: clash.name });
    return null;
  }, [formHotkey, webPlugins, editingId, t]);

  /** 分组的唯一顺序：按站点手动排序取首次出现，筛选标签与分组列表共用，「最近」排序也不打乱。 */
  const groups = useMemo(() => {
    const groupSet = new Set<string>();
    [...webPlugins]
      .sort((a, b) => a.order - b.order)
      .forEach((p) => {
        if (p.group) groupSet.add(p.group);
      });
    return Array.from(groupSet);
  }, [webPlugins]);

  // Default-expand newly seen groups (preserves user collapses)
  useEffect(() => {
    if (groups.length === 0) return;
    setExpandedGroups((prev) => {
      let changed = false;
      const next = new Set(prev);
      for (const g of groups) {
        if (!next.has(g)) {
          next.add(g);
          changed = true;
        }
      }
      return changed ? next : prev;
    });
  }, [groups]);

  const filteredPlugins = useMemo(() => {
    const q = filter.trim().toLowerCase();
    let list = webPlugins;
    if (selectedGroup !== "all") {
      list = list.filter((p) => p.group === selectedGroup);
    }
    if (q) {
      list = list.filter((p) => {
        const parsed = normalizeSiteUrl(p.url);
        const host = parsed ? siteLabel(parsed).toLowerCase() : "";
        return (
          p.name.toLowerCase().includes(q) ||
          host.includes(q) ||
          p.url.toLowerCase().includes(q) ||
          p.tags.toLowerCase().includes(q)
        );
      });
    }
    if (sortMode === "recent") {
      return [...list].sort(compareRecent);
    }
    return [...list].sort((a, b) => a.order - b.order);
  }, [webPlugins, filter, selectedGroup, sortMode]);

  const groupedPlugins = useMemo(() => {
    const map = new Map<string, WebPlugin[]>();
    for (const p of filteredPlugins) {
      const g = p.group || "";
      if (!map.has(g)) map.set(g, []);
      map.get(g)!.push(p);
    }
    return map;
  }, [filteredPlugins]);

  /** One entry point so every way of opening the editor resets what must be reset. */
  const openUsForm = (
    values: { name: string; description: string; matchPatterns: string[]; code: string; sourceUrl?: string },
    editingId: string | null
  ) => {
    setUsEditingId(editingId);
    setUsTplEditingId(null);
    setUsFormName(values.name);
    setUsDesc(values.description);
    setUsMatch(values.matchPatterns.length > 0 ? values.matchPatterns : ["<all_urls>"]);
    setUsCode(values.code);
    setUsSourceUrl(values.sourceUrl ?? null);
    // The match preview belongs to the script on screen, not to the last one edited.
    setUsTestUrl("");
    setUsSyntaxError(checkScriptSyntax(values.code));
    setUsFormOpen(true);
  };

  const openUsFormAdd = () => {
    // Only an abnormal close leaves a draft; restoring it is what makes the auto-save
    // worth having.
    setUsPendingPresetId(null);
    const draft = loadUsFormDraft();
    openUsForm(
      {
        name: draft?.name ?? "",
        description: draft?.description ?? "",
        matchPatterns: draft?.matchPatterns ?? [],
        code: draft?.code ?? "",
      },
      null
    );
  };

  /** 新建 / 编辑自定义模板：复用脚本表单，保存走向 script_templates */
  const openUsTplForm = (tpl?: ScriptTemplate) => {
    openUsForm(
      tpl
        ? { name: tpl.name, description: tpl.description, matchPatterns: tpl.matchPatterns, code: tpl.code }
        : { name: "", description: "", matchPatterns: [], code: "" },
      null
    );
    // openUsForm 会把模式重置回脚本表单，模板标记必须放在它之后
    setUsTplEditingId(tpl ? tpl.id : "new");
  };

  const openFormAdd = (prefill?: { name?: string; url?: string; group?: string }) => {
    setFormMode("add");
    setEditingId(null);
    // A draft only survives an abnormal close (Esc / backdrop), which is exactly when
    // restoring it matters. A prefill from 复制 / 保存地址 wins.
    const draft = prefill ? null : loadPluginFormDraft();
    setFormName(prefill?.name ?? draft?.name ?? "");
    setFormUrl(prefill?.url ?? draft?.url ?? "");
    setFormGroup(prefill?.group ?? draft?.group ?? "");
    setFormTags(draft?.tags ?? "");
    setFormHotkey(draft?.hotkey ?? "");
    setFormOpen(true);
  };

  const openFormEdit = (p: WebPlugin) => {    setFormMode("edit");
    setEditingId(p.id);
    setFormName(p.name);
    setFormUrl(p.url);
    setFormGroup(p.group);
    setFormTags(p.tags);
    setFormHotkey(p.hotkey);
    setFormOpen(true);
  };

  const closeForm = () => {
    setFormOpen(false);
    setEditingId(null);
    setFormName("");
    setFormUrl("");
    setFormGroup("");
    setFormTags("");
    setFormHotkey("");
    clearPluginFormDraft();
  };

  const savePlugin = async (andOpen: boolean) => {
    if (!formName.trim() || !formUrl.trim()) {
      showMsg("error", t("nameUrlRequired"));
      return;
    }
    const parsed = normalizeSiteUrl(formUrl);
    if (!parsed) {
      showMsg("error", t("invalidUrl"));
      return;
    }

    // Storage writes can fail (disk / db lock / duplicate row) — the form must stay
    // open with the draft intact when that happens, not silently vanish.
    try {
      if (formMode === "edit" && editingId) {
        await updateWebPlugin(editingId, {
          name: formName.trim(),
          url: parsed.href,
          group: formGroup.trim(),
          tags: formTags.trim(),
          hotkey: formHotkey.trim(),
        });
        const id = editingId;
        closeForm();
        showMsg("success", t("updated"));
        if (andOpen) await openPlugin(parsed.href, id);
        return;
      }

      const pluginId = newId();
      await addWebPlugin({
        id: pluginId,
        name: formName.trim(),
        url: parsed.href,
        group: formGroup.trim(),
        tags: formTags.trim(),
        hotkey: formHotkey.trim(),
        order: webPlugins.length,
        lastOpenedAt: "",
        openCount: 0,
        isPreset: false,
      });
      closeForm();
      if (andOpen) {
        await openPlugin(parsed.href, pluginId);
      } else {
        showMsg("success", t("added"));
      }
    } catch (e) {
      showMsg("error", t("saveFailed", { error: formatInvokeError(e) }));
    }
  };

  const handleDelete = async (p: WebPlugin) => {
    const ok = await confirm({
      title: t("deleteTitle"),
      message: t("deleteMessage", { name: p.name }),
      confirmText: tc("actions.delete"),
      icon: "danger",
    });
    if (!ok) return;
    try {
      await deleteWebPlugin(p.id);
      showMsg("success", t("deleted"));
    } catch (e) {
      showMsg("error", t("deleteFailed", { error: formatInvokeError(e) }));
    }
  };

  const handleSaveAddress = () => {
    if (!addressParsed) {
      showMsg("error", t("invalidUrlOpen"));
      return;
    }
    openFormAdd({
      name: siteDefaultName(addressParsed),
      url: addressParsed.href,
    });
  };

  const handleAddressKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Enter" && address.trim()) openPlugin(address);
    else if (e.key === "Escape" && address) setAddress("");
  };

  const handleFilterKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape" && filter) {
      e.stopPropagation();
      setFilter("");
    }
  };

  const handleItemKeyDown = (e: React.KeyboardEvent, p: WebPlugin, parsed: URL | null) => {
    if (e.target !== e.currentTarget) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      handleItemClick(p, parsed);
    }
  };

  const handleFormKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Enter") {
      e.preventDefault();
      savePlugin(formMode === "add");
    }
  };

  const saveUserScript = async () => {
    if (!usFormName.trim() || !usCode.trim()) return;
    // 过滤空模式，如果没有有效模式则默认 <all_urls>
    const patterns = usMatch.map((p) => p.trim()).filter(Boolean);
    const finalPatterns = patterns.length > 0 ? patterns : ["<all_urls>"];
    try {
      if (usTplEditingId) {
        // 模板表单：写入 script_templates，不产生脚本实例
        const payload = {
          name: usFormName.trim(),
          description: usDesc.trim(),
          matchPatterns: finalPatterns,
          code: usCode,
        };
        if (usTplEditingId === "new") {
          await addScriptTemplate({ id: newId("tpl"), ...payload });
          showMsg("success", t("usTemplateAdded"));
        } else {
          await updateScriptTemplate(usTplEditingId, payload);
          showMsg("success", t("usTemplateUpdated"));
        }
      } else if (usEditingId) {
        await updateUserScript(usEditingId, {
          name: usFormName.trim(),
          description: usDesc.trim(),
          matchPatterns: finalPatterns,
          code: usCode,
        });
        showMsg("success", t("usSaved"));
      } else {
        await addUserScript({
          id: newId(),
          name: usFormName.trim(),
          description: usDesc.trim(),
          matchPatterns: finalPatterns,
          code: usCode,
          enabled: true,
          ...(usPendingPresetId ? { presetId: usPendingPresetId } : {}),
        });
        showMsg("success", t("usAdded"));
      }
      setUsFormOpen(false);
      setUsEditingId(null);
      setUsPendingPresetId(null);
      setUsTplEditingId(null);
      setUsFormName("");
      setUsDesc("");
      setUsMatch(["<all_urls>"]);
      setUsCode("");
      setUsSourceUrl(null);
      setUsTestUrl("");
      setUsSyntaxError(null);
      clearUsFormDraft();
    } catch (e) {
      showMsg("error", String(e));
    }
  };

  const handleUsFormKeyDown = (e: React.KeyboardEvent) => {
    if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
      e.preventDefault();
      void saveUserScript();
      return;
    }
    // Esc 关闭（挡输入法组合键，避免拼音选词回车/ESC 误触）
    if (e.key === "Escape" && !e.nativeEvent.isComposing && e.keyCode !== 229) {
      e.preventDefault();
      setUsFormOpen(false);
      setUsEditingId(null);
      setUsPendingPresetId(null);
      setUsTplEditingId(null);
      setUsTestUrl("");
    }
  };

  /** 脚本表单里一键「存为模板」：保留表单继续编辑脚本 */
  const saveAsTemplateFromForm = async () => {
    if (!usFormName.trim() || !usCode.trim()) return;
    try {
      const patterns = usMatch.map((p) => p.trim()).filter(Boolean);
      await addScriptTemplate({
        id: newId("tpl"),
        name: usFormName.trim(),
        description: usDesc.trim(),
        matchPatterns: patterns.length > 0 ? patterns : ["<all_urls>"],
        code: usCode,
      });
      showMsg("success", t("usSavedAsTemplate"));
    } catch (e) {
      showMsg("error", String(e));
    }
  };

  const handleDeleteTemplate = async (tpl: ScriptTemplate) => {
    const ok = await confirm({
      title: t("usDeleteTemplateTitle"),
      message: t("usDeleteTemplateMessage", { name: tpl.name }),
      confirmText: tc("actions.delete"),
      icon: "danger",
    });
    if (!ok) return;
    try {
      await deleteScriptTemplate(tpl.id);
      showMsg("success", t("usTemplateDeleted"));
    } catch (e) {
      showMsg("error", String(e));
    }
  };

  /** 脚本卡一键「存为模板」：不打开编辑器直接快照 */
  const saveScriptAsTemplate = async (s: UserScript) => {
    if (scriptTemplates.some((tpl) => tpl.name === s.name && tpl.code === s.code)) {
      showMsg("error", t("usTemplateExists"));
      return;
    }
    try {
      await addScriptTemplate({
        id: newId("tpl"),
        name: s.name,
        description: s.description,
        matchPatterns: [...s.matchPatterns],
        code: s.code,
      });
      showMsg("success", t("usSavedAsTemplate"));
    } catch (e) {
      showMsg("error", String(e));
    }
  };

  /** 点自定义模板卡片 = 以模板内容新建脚本（面板保持展开，方便继续套用其它模板） */
  const useTemplate = (tpl: ScriptTemplate) => {
    openUsForm(
      { name: tpl.name, description: tpl.description, matchPatterns: tpl.matchPatterns, code: tpl.code },
      null
    );
  };

  const copyToClipboard = useCallback(async (text: string, msg: string) => {
    try {
      await navigator.clipboard.writeText(text);
      showMsg("success", msg);
    } catch {
      showMsg("error", "Failed to copy");
    }
  }, [showMsg]);

  const bulkToggleScripts = useCallback(
    async (enable: boolean) => {
      const targets = userScripts.filter((s) => s.enabled !== enable);
      if (targets.length === 0) return;
      let failed = 0;
      for (const s of targets) {
        try {
          await toggleUserScript(s.id);
        } catch {
          failed++;
        }
      }
      // Reporting "已启用" after a half-applied batch is how you end up believing a
      // script is live when it is not.
      if (failed > 0) showMsg("error", t("usBulkToggleFailed", { n: failed }));
      else showMsg("success", enable ? t("usEnableAll") : t("usDisableAll"));
    },
    [userScripts, toggleUserScript, showMsg, t]
  );

  const handleUsExport = async () => {
    const data = {
      version: 2,
      userscripts: userScripts.map((s) => ({
        name: s.name,
        description: s.description,
        matchPatterns: s.matchPatterns,
        code: s.code,
        enabled: s.enabled,
      })),
    };
    try {
      const path = await useGlobalStore.getState().invokeSaveTextFile(
        JSON.stringify(data, null, 2),
        "userscripts-backup.json",
        t("usExport")
      );
      showMsg("success", t("exportedTo", { path }));
    } catch (e) {
      const msg = String(e);
      if (!msg.includes("取消")) showMsg("error", msg);
    }
  };

  const handleUsImport = async () => {
    try {
      const text = await useGlobalStore.getState().invokePickTextFile(t("usImport"));
      const data = JSON.parse(text);
      const scripts = data.userscripts || data.scripts || data;
      if (!Array.isArray(scripts)) {
        showMsg("error", t("importInvalid"));
        return;
      }
      let imported = 0;
      let skipped = 0;
      for (const s of scripts) {
        if (!s.name || !s.code) continue;
        // 同名同码视为同一脚本，跳过避免重复导入出卡片
        if (userScripts.some((u) => u.name === s.name && u.code === s.code)) {
          skipped++;
          continue;
        }
        let patterns: string[];
        if (Array.isArray(s.matchPatterns) && s.matchPatterns.length > 0) {
          patterns = s.matchPatterns;
        } else if (s.matchPattern) {
          patterns = [s.matchPattern];
        } else {
          patterns = ["<all_urls>"];
        }
        await addUserScript({
          id: newId("import"),
          name: s.name,
          description: s.description || "",
          matchPatterns: patterns,
          code: s.code,
          enabled: s.enabled !== false,
        });
        imported++;
      }
      if (imported + skipped === 0) {
        showMsg("error", t("importInvalid"));
      } else {
        showMsg("success", t("usScriptsImported", { count: imported, skip: skipped }));
      }
    } catch (e) {
      const msg = String(e);
      if (msg.includes("取消")) return;
      showMsg("error", t("importFailed"));
    }
  };

  /** 模板分享：导出为 JSON（单个或全部），收到的人可从「导入模板」合并进来 */
  const handleTemplatesExport = async (tpl?: ScriptTemplate) => {
    const list = tpl ? [tpl] : scriptTemplates;
    if (list.length === 0) return;
    try {
      const data = {
        version: 1,
        kind: "ai-workbench-script-templates",
        templates: list.map((item) => ({
          name: item.name,
          description: item.description,
          matchPatterns: item.matchPatterns,
          code: item.code,
        })),
      };
      const fileName = tpl
        ? `script-template-${tpl.name.replace(/[\\/:*?"<>|]/g, "_")}.json`
        : "script-templates.json";
      const path = await useGlobalStore.getState().invokeSaveTextFile(
        JSON.stringify(data, null, 2),
        fileName,
        t("usExportTemplates")
      );
      showMsg("success", t("exportedTo", { path }));
    } catch (e) {
      const msg = String(e);
      if (!msg.includes("取消")) showMsg("error", msg);
    }
  };

  const handleTemplatesImport = async () => {
    try {
      const text = await useGlobalStore.getState().invokePickTextFile(t("usImportTemplates"));
      const data = JSON.parse(text);
      const list = data.templates || data;
      if (!Array.isArray(list)) {
        showMsg("error", t("importInvalid"));
        return;
      }
      let imported = 0;
      let skipped = 0;
      for (const item of list) {
        if (!item || !item.name || !item.code) continue;
        const name = String(item.name);
        const code = String(item.code);
        // 同名同码视为同一模板，跳过避免重复卡片
        if (scriptTemplates.some((tpl) => tpl.name === name && tpl.code === code)) {
          skipped++;
          continue;
        }
        let patterns: string[];
        if (Array.isArray(item.matchPatterns) && item.matchPatterns.length > 0) {
          patterns = item.matchPatterns.map(String);
        } else {
          patterns = ["<all_urls>"];
        }
        await addScriptTemplate({
          id: newId("tpl-import"),
          name,
          description: String(item.description || ""),
          matchPatterns: patterns,
          code,
        });
        imported++;
      }
      if (imported + skipped === 0) {
        showMsg("error", t("importInvalid"));
      } else {
        // 自动展开模板面板，让导入结果立刻可见
        setUsShowPresets(true);
        showMsg("success", t("usTemplatesImported", { count: imported, skip: skipped }));
      }
    } catch (e) {
      const msg = String(e);
      if (msg.includes("取消")) return;
      showMsg("error", t("importFailed"));
    }
  };

  const importScriptFromUrl = useCallback(async (url: string) => {
    setUsImporting(true);
    try {
      const fetchUrl = normalizeUserscriptFetchUrl(url);
      // Rust does the request: script hosts do not send CORS headers, so a webview
      // `fetch()` fails for exactly the sites this feature is meant for.
      const code = await invoke<string>("fetch_userscript_source", { url: fetchUrl });
      const meta = parseUserscriptMeta(code);
      let name = meta.name;
      if (!name) {
        const urlObj = new URL(fetchUrl);
        const parts = urlObj.pathname.split("/");
        name = parts[parts.length - 1].replace(/\.user\.js$|\.js$/, "") || "Imported Script";
      }
      const description = meta.description;
      const matchPatterns = meta.matchPatterns.length > 0 ? meta.matchPatterns : ["<all_urls>"];

      const existing = userScripts.find(
        (s) => s.sourceUrl === fetchUrl || s.name.toLowerCase() === name.toLowerCase()
      );

      if (existing) {
        await updateUserScript(existing.id, {
          description,
          matchPatterns,
          code,
          sourceUrl: fetchUrl,
        });
      } else {
        await addUserScript({
          id: newId("import-url"),
          name,
          description,
          matchPatterns,
          code,
          enabled: true,
          sourceUrl: fetchUrl,
        });
      }

      setUsImportUrlOpen(false);
      setUsImportUrl("");
      showMsg("success", existing ? t("usImportUpdated") : t("usImportSuccess"));
    } catch (e) {
      showMsg("error", t("usImportUrlFailed", { error: formatInvokeError(e) }));
    } finally {
      setUsImporting(false);
    }
  }, [addUserScript, updateUserScript, userScripts, showMsg, t]);

  const updateFromPreset = useCallback(
    async (script: UserScript, preset: ScriptPreset) => {
      const nextDesc = t(preset.descKey);
      if (script.code === preset.code && script.description === nextDesc && script.presetId === preset.id) {
        showMsg("success", t("usUpdateLatest"));
        return;
      }
      const ok = await confirm({
        title: t("usUpdate"),
        message: t("usUpdateConfirm", { name: script.name }),
        confirmText: t("usUpdate"),
        icon: "warning",
      });
      if (!ok) return;
      setUsUpdatingId(script.id);
      try {
        await updateUserScript(script.id, {
          code: preset.code,
          description: nextDesc,
          presetId: preset.id,
        });
        showMsg("success", t("usUpdateDone"));
      } catch (e) {
        showMsg("error", t("usUpdateFailed", { error: formatInvokeError(e) }));
      } finally {
        setUsUpdatingId(null);
      }
    },
    [confirm, updateUserScript, showMsg, t]
  );

  const updateFromUrl = useCallback(
    async (script: UserScript) => {
      if (!script.sourceUrl?.trim()) return;
      const ok = await confirm({
        title: t("usUpdate"),
        message: t("usUpdateConfirm", { name: script.name }),
        confirmText: t("usUpdate"),
        icon: "warning",
      });
      if (!ok) return;
      setUsUpdatingId(script.id);
      try {
        const fetchUrl = normalizeUserscriptFetchUrl(script.sourceUrl);
        const code = await invoke<string>("fetch_userscript_source", { url: fetchUrl });
        const meta = parseUserscriptMeta(code);
        if (script.code === code) {
          showMsg("success", t("usUpdateLatest"));
          if (script.sourceUrl !== fetchUrl) {
            await updateUserScript(script.id, { sourceUrl: fetchUrl });
          }
          return;
        }
        await updateUserScript(script.id, {
          code,
          description: meta.description || script.description,
          matchPatterns: meta.matchPatterns.length > 0 ? meta.matchPatterns : script.matchPatterns,
          sourceUrl: fetchUrl,
        });
        showMsg("success", t("usUpdateDone"));
      } catch (e) {
        showMsg("error", t("usUpdateFailed", { error: formatInvokeError(e) }));
      } finally {
        setUsUpdatingId(null);
      }
    },
    [confirm, updateUserScript, showMsg, t]
  );

  const handleScriptUpdate = useCallback(
    async (script: UserScript) => {
      const preset = findPresetForScript(script, (key) => t(key));
      if (preset) {
        await updateFromPreset(script, preset);
        return;
      }
      if (script.sourceUrl) {
        await updateFromUrl(script);
      }
    },
    [t, updateFromPreset, updateFromUrl]
  );

  const clearDragClasses = () => {
    document
      .querySelectorAll(".plugin-item-drag-over, .is-dragging")
      .forEach((el) => {
        el.classList.remove("plugin-item-drag-over");
        el.classList.remove("is-dragging");
      });
  };

  const handleDragStart = (e: React.DragEvent, id: string) => {
    if (!canDrag) {
      e.preventDefault();
      return;
    }
    didDragRef.current = false;
    reorderedRef.current = false;
    dragIdRef.current = id;
    dragOverIdRef.current = null;
    clearDragClasses();
    if (e.currentTarget instanceof HTMLElement) {
      e.currentTarget.classList.add("is-dragging");
    }
    e.dataTransfer.effectAllowed = "move";
    e.dataTransfer.setData("text/plain", id);
    if (e.dataTransfer.setDragImage && e.currentTarget instanceof HTMLElement) {
      e.dataTransfer.setDragImage(e.currentTarget, 16, 16);
    }
  };

  const handleDragOver = (e: React.DragEvent, id: string) => {
    if (!canDrag || !dragIdRef.current) return;
    e.preventDefault();
    e.stopPropagation();
    e.dataTransfer.dropEffect = "move";
    if (dragOverIdRef.current === id) return;
    didDragRef.current = true;
    dragOverIdRef.current = id;
    // DOM class only — avoid React re-render mid-drag (breaks WebView2 DnD)
    document
      .querySelectorAll(".plugin-item-drag-over")
      .forEach((el) => el.classList.remove("plugin-item-drag-over"));
    if (e.currentTarget instanceof HTMLElement) {
      e.currentTarget.classList.add("plugin-item-drag-over");
    }
  };

  const applyReorder = (fromId: string, toId: string) => {
    if (fromId === toId) return;
    const allIds = filteredPlugins.map((p) => p.id);
    const fromIdx = allIds.indexOf(fromId);
    const toIdx = allIds.indexOf(toId);
    if (fromIdx === -1 || toIdx === -1) return;
    // Cross-group drop: adopt the target's group so the card visibly moves
    // into that group (an order-only reorder would snap it back to its old
    // group). `withTable` serialises same-table writes, so the group update
    // lands before the reorder reads state.
    const fromPlugin = webPlugins.find((p) => p.id === fromId);
    const toPlugin = webPlugins.find((p) => p.id === toId);
    if (fromPlugin && toPlugin && fromPlugin.group !== toPlugin.group) {
      void updateWebPlugin(fromId, { group: toPlugin.group });
    }
    const newIds = [...allIds];
    newIds.splice(fromIdx, 1);
    newIds.splice(toIdx, 0, fromId);
    const fullIds = webPlugins.map((p) => p.id);
    const filteredSet = new Set(newIds);
    const result: string[] = [];
    let fi = 0;
    for (const id of fullIds) {
      if (filteredSet.has(id)) {
        result.push(newIds[fi++]);
      } else {
        result.push(id);
      }
    }
    void reorderWebPlugins(result);
  };

  const finishDrag = (fromId: string | null, toId: string | null) => {
    if (!reorderedRef.current && fromId && toId && fromId !== toId) {
      reorderedRef.current = true;
      didDragRef.current = true;
      applyReorder(fromId, toId);
    }
    dragIdRef.current = null;
    dragOverIdRef.current = null;
    clearDragClasses();
  };

  const handleDrop = (e: React.DragEvent, id: string) => {
    if (!canDrag) return;
    e.preventDefault();
    e.stopPropagation();
    const fromId = dragIdRef.current || e.dataTransfer.getData("text/plain") || null;
    finishDrag(fromId, id);
  };

  const handleDragEnd = () => {
    finishDrag(dragIdRef.current, dragOverIdRef.current);
  };

  const handleItemClick = (p: WebPlugin, parsed: URL | null) => {
    if (didDragRef.current) {
      didDragRef.current = false;
      return;
    }
    if (!parsed) {
      showMsg("error", t("invalidPluginUrl", { name: p.name }));
      return;
    }
    void openPlugin(parsed.href, p.id);
  };

  const toggleGroup = (g: string) => {
    setExpandedGroups((prev) => {
      const next = new Set(prev);
      if (next.has(g)) next.delete(g);
      else next.add(g);
      return next;
    });
  };

  const toggleGroupFilter = (g: string) => {
    setSelectedGroup((prev) => (prev === g ? "all" : g));
  };

  const startRenameGroup = (g: string) => {
    setRenamingGroup(g);
    setRenameValue(g);
  };

  const commitRenameGroup = async () => {
    // Enter 提交后输入框卸载可能再触发一次 blur，用 ref 防重入
    if (commitRenameRef.current) return;
    const oldName = renamingGroup;
    if (!oldName) return;
    commitRenameRef.current = true;
    try {
      const newName = renameValue.trim();
      setRenamingGroup(null);
      setRenameValue("");
      if (!newName || newName === oldName) return;
      if (groups.includes(newName)) {
        setMessage({ type: "error", text: t("groupRenameConflict", { name: newName }) });
        return;
      }
      const affected = webPlugins.filter((p) => p.group === oldName);
      try {
        for (const p of affected) {
          await updateWebPlugin(p.id, { group: newName });
        }
      } catch (e) {
        setMessage({ type: "error", text: t("saveFailed", { error: String(e) }) });
        return;
      }
      setExpandedGroups((prev) => {
        if (!prev.has(oldName)) return prev;
        const next = new Set(prev);
        next.delete(oldName);
        next.add(newName);
        return next;
      });
      setSelectedGroup((prev) => (prev === oldName ? newName : prev));
      setMessage({ type: "success", text: t("groupRenamed") });
    } finally {
      commitRenameRef.current = false;
    }
  };

  const handleExport = async () => {
    const data = {
      version: 1,
      sites: webPlugins.map((p) => ({
        name: p.name,
        url: p.url,
        group: p.group,
        tags: p.tags,
        hotkey: p.hotkey,
      })),
    };
    try {
      const path = await useGlobalStore.getState().invokeSaveTextFile(
        JSON.stringify(data, null, 2),
        "web-tools-backup.json",
        t("export")
      );
      showMsg("success", t("exportedTo", { path }));
    } catch (e) {
      const msg = String(e);
      if (!msg.includes("取消")) showMsg("error", msg);
    }
  };

  const handleImport = async () => {
    try {
      const text = await useGlobalStore.getState().invokePickTextFile(t("import"));
      const data = JSON.parse(text);
      const sites = data.sites || data;
      if (!Array.isArray(sites)) {
        showMsg("error", t("importInvalid"));
        return;
      }
      let imported = 0;
      const existingUrls = new Set(
        webPlugins
          .map((p) => normalizeSiteUrl(p.url))
          .filter((u): u is URL => !!u)
          .map((u) => u.href)
      );
      for (const s of sites) {
        if (!s.url || !s.name) continue;
        const parsed = normalizeSiteUrl(s.url);
        if (!parsed) continue;
        if (existingUrls.has(parsed.href)) continue;
        existingUrls.add(parsed.href);
        await addWebPlugin({
          id: newId("import"),
          name: s.name,
          url: parsed.href,
          group: s.group || "",
          tags: s.tags || "",
          hotkey: s.hotkey || "",
          order: webPlugins.length + imported,
          lastOpenedAt: "",
          openCount: 0,
          isPreset: false,
        });
        imported++;
      }
      showMsg("success", t("imported", { count: imported }));
    } catch (e) {
      const msg = String(e);
      if (msg.includes("取消")) return;
      if (msg.includes("JSON") || e instanceof SyntaxError) {
        showMsg("error", t("importInvalid"));
      } else {
        showMsg("error", t("importFailed"));
      }
    }
  };

  const renderTags = (tags: string) => {
    const list = parseTags(tags);
    if (list.length === 0) return null;
    return (
      <div className="plugin-tag-list">
        {list.map((tag) => (
          <button
            key={tag}
            type="button"
            className="plugin-tag-chip"
            title={tag}
            onClick={(e) => {
              e.stopPropagation();
              setFilter(tag);
              filterInputRef.current?.focus();
            }}
          >
            {tag}
          </button>
        ))}
      </div>
    );
  };

  const renderPluginItem = (p: WebPlugin) => {
    const parsed = normalizeSiteUrl(p.url);
    const host = parsed ? siteLabel(parsed) : "—";
    const key = parsed ? urlKey(parsed) : p.id;
    const isActive = activeKeys.has(key);
    return (
      <div
        key={p.id}
        className={`plugin-item ${!parsed ? "plugin-item-invalid" : ""} ${
          isActive ? "plugin-item-active" : ""
        } ${canDrag ? "is-draggable" : ""}`}
        draggable={canDrag}
        onDragStart={(e) => handleDragStart(e, p.id)}
        onDragOver={(e) => handleDragOver(e, p.id)}
        onDrop={(e) => handleDrop(e, p.id)}
        onDragEnd={handleDragEnd}
        onClick={() => handleItemClick(p, parsed)}
        onKeyDown={(e) => handleItemKeyDown(e, p, parsed)}
        role="button"
        tabIndex={0}
        title={parsed?.href || p.url}
      >
        {canDrag && (
          <div
            className="plugin-item-drag"
            title={t("sortManual")}
            onClick={(e) => e.stopPropagation()}
          >
            <GripVertical size={12} />
          </div>
        )}
        <div className="plugin-item-icon">
          {parsed ? (
            <SiteIcon url={parsed.href} name={p.name} host={host} size={14} />
          ) : (
            <span className="plugin-fallback-wrapper">
              <Globe size={14} />
            </span>
          )}
        </div>
        <div className="plugin-item-content">
          <div className="plugin-item-name">
            <span className="plugin-item-title">{p.name}</span>
            {isActive && <span className="plugin-item-badge">{t("active")}</span>}
            {p.hotkey && (
              <span className="plugin-item-hotkey" title={t("hotkeyLabel")}>
                <Keyboard size={10} /> {p.hotkey}
              </span>
            )}
          </div>
          <div className="plugin-item-meta">
            <span className="plugin-item-url">{host}</span>
            {p.openCount > 0 && (
              <span className="plugin-item-count" title={t("openCountLabel")}>
                <MousePointerClick size={10} />
                {p.openCount}
              </span>
            )}
            {renderTags(p.tags)}
          </div>
        </div>
        <div
          className="plugin-item-actions"
          onClick={(e) => e.stopPropagation()}
        >
          <button
            className="plugin-item-btn"
            onClick={() => copyToClipboard(parsed?.href || p.url, t("urlCopied"))}
            title={t("copyUrl")}
            type="button"
          >
            <ClipboardCopy size={11} />
          </button>
          <button
            className="plugin-item-btn"
            onClick={() => openFormAdd({ name: p.name + t("duplicateSuffix"), url: p.url, group: p.group })}
            title={t("duplicate")}
            type="button"
          >
            <Copy size={11} />
          </button>
          <button
            className="plugin-item-btn"
            onClick={() => openFormEdit(p)}
            title={t("edit")}
            type="button"
          >
            <Edit2 size={11} />
          </button>
          <button
            className="plugin-item-btn plugin-item-btn-danger"
            onClick={() => handleDelete(p)}
            title={tc("actions.delete")}
            type="button"
          >
            <Trash2 size={11} />
          </button>
        </div>
      </div>
    );
  };

  const renderCardItem = (p: WebPlugin) => {
    const parsed = normalizeSiteUrl(p.url);
    const host = parsed ? siteLabel(parsed) : "—";
    const key = parsed ? urlKey(parsed) : p.id;
    const isActive = activeKeys.has(key);
    return (
      <div
        key={p.id}
        className={`plugin-card ${isActive ? "plugin-card-active" : ""} ${
          canDrag ? "is-draggable" : ""
        }`}
        draggable={canDrag}
        onDragStart={(e) => handleDragStart(e, p.id)}
        onDragOver={(e) => handleDragOver(e, p.id)}
        onDrop={(e) => handleDrop(e, p.id)}
        onDragEnd={handleDragEnd}
        onClick={() => handleItemClick(p, parsed)}
        onKeyDown={(e) => handleItemKeyDown(e, p, parsed)}
        role="button"
        tabIndex={0}
        title={parsed?.href || p.url}
      >
        <div className="plugin-card-header">
          <div className="plugin-card-icon">
            {parsed ? (
              <SiteIcon url={parsed.href} name={p.name} host={host} size={20} />
            ) : (
              <span className="plugin-fallback-wrapper">
                <Globe size={20} />
              </span>
            )}
          </div>
          <div className="plugin-card-actions">
            <button
              className="plugin-item-btn"
              onClick={(e) => { e.stopPropagation(); copyToClipboard(parsed?.href || p.url, t("urlCopied")); }}
              title={t("copyUrl")}
              type="button"
            >
              <ClipboardCopy size={11} />
            </button>
            <button
              className="plugin-item-btn"
              onClick={(e) => { e.stopPropagation(); openFormEdit(p); }}
              title={t("edit")}
              type="button"
            >
              <Edit2 size={11} />
            </button>
            <button
              className="plugin-item-btn plugin-item-btn-danger"
              onClick={(e) => { e.stopPropagation(); handleDelete(p); }}
              title={tc("actions.delete")}
              type="button"
            >
              <Trash2 size={11} />
            </button>
          </div>
        </div>
        <div className="plugin-card-body">
          <div className="plugin-card-name">{p.name}</div>
          <div className="plugin-card-url">{host}</div>
          {renderTags(p.tags)}
        </div>
        <div className="plugin-card-footer">
          {p.hotkey && (
            <span className="plugin-card-hotkey">
              <Keyboard size={10} /> {p.hotkey}
            </span>
          )}
          {p.openCount > 0 && (
            <span className="plugin-card-count">{p.openCount}x</span>
          )}
          {isActive && <span className="plugin-item-badge">{t("active")}</span>}
        </div>
      </div>
    );
  };

  const renderGroupHeader = (group: string, items: WebPlugin[]) => {
    const isUngrouped = group === "";
    // Searching must never hide a hit behind a collapsed group.
    const isExpanded =
      isUngrouped || expandedGroups.has(group) || selectedGroup !== "all" || !!filter.trim();
    return (
      <div
        key={isUngrouped ? "group-ungrouped" : `group-${group}`}
        className="plugin-group"
      >
        {isUngrouped ? (
          // Static header: ungrouped sites always show, never collapsed
          <div className="plugin-group-header plugin-group-header-static">
            <Inbox size={14} />
            <span>{t("ungrouped")}</span>
            <span className="plugin-group-count">{items.length}</span>
          </div>
        ) : renamingGroup === group ? (
          <input
            className="plugin-group-rename-input"
            value={renameValue}
            autoFocus
            onFocus={(e) => e.target.select()}
            onChange={(e) => setRenameValue(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") void commitRenameGroup();
              else if (e.key === "Escape") {
                setRenamingGroup(null);
                setRenameValue("");
              }
            }}
            onBlur={() => void commitRenameGroup()}
            aria-label={t("renameGroup")}
            type="text"
          />
        ) : (
          <button
            className="plugin-group-header"
            onClick={() => toggleGroup(group)}
            aria-expanded={isExpanded}
            type="button"
          >
            {isExpanded ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
            <FolderOpen size={14} />
            <span>{group}</span>
            <span className="plugin-group-count">{items.length}</span>
          </button>
        )}
        {isExpanded && (
          <div className="plugin-group-items">
            {viewMode === "list"
              ? items.map(renderPluginItem)
              : <div className="plugin-card-grid">{items.map(renderCardItem)}</div>}
          </div>
        )}
      </div>
    );
  };

  return (
    <div className="plugin-browser">
      <div className="plugin-command-bar">
        <div className="plugin-tabs">
          <div className="plugin-tab-group">
            <button
              type="button"
              className={`plugin-tab ${activeTab === "plugins" ? "active" : ""}`}
              aria-pressed={activeTab === "plugins"}
              onClick={() => setActiveTab("plugins")}
            >
              <Globe size={14} />
              <span>{t("tabPlugins")}</span>
            </button>
            <button
              type="button"
              className={`plugin-tab ${activeTab === "userscripts" ? "active" : ""}`}
              aria-pressed={activeTab === "userscripts"}
              onClick={() => setActiveTab("userscripts")}
            >
              <Code size={14} />
              <span>{t("tabUserscripts")}</span>
              <span className="plugin-tab-count">{userScripts.length}</span>
            </button>
          </div>
          {activeTab === "plugins" && (
            <div className="plugin-toolbar-url">
              <div className="plugin-url-input-wrapper plugin-url-grow plugin-address-input">
                <Link2 size={13} className="plugin-url-icon" />
                <input
                  className="plugin-url-input"
                  value={address}
                  onChange={(e) => setAddress(e.target.value)}
                  onKeyDown={handleAddressKeyDown}
                  placeholder={t("urlPlaceholder")}
                  aria-label={t("openUrlLabel")}
                />
              </div>
              <div className="plugin-toolbar-actions">
                <button
                  className="btn btn-secondary btn-small plugin-open-btn"
                  onClick={() => address.trim() && openPlugin(address)}
                  disabled={loading || !address.trim()}
                  title={t("networkOpenTip")}
                >
                  <ExternalLink size={12} /> {t("open")}
                </button>
                {addressParsed && !addressAlreadySaved ? (
                  <button
                    className="btn btn-secondary btn-small"
                    onClick={handleSaveAddress}
                    disabled={loading}
                    title={t("saveAsPlugin")}
                  >
                    <BookmarkPlus size={12} /> {t("saveAsPlugin")}
                  </button>
                ) : null}
                {activeKeys.size > 0 ? (
                  <button
                    className="btn btn-secondary btn-small"
                    onClick={async () => {
                      const ok = await confirm({
                        title: t("closeAllWindows"),
                        message: t("closeAllConfirm", { count: activeKeys.size }),
                        confirmText: t("closeAllWindows"),
                        icon: "warning",
                      });
                      if (!ok) return;
                      await closeBrowser();
                      setActiveKeys(new Set());
                    }}
                    disabled={loading}
                    title={t("closeAllWindows")}
                  >
                    <X size={12} /> {t("closeAllWindows")}
                  </button>
                ) : null}
              </div>
            </div>
          )}
        </div>
        {activeTab === "plugins" && (
          <p className="plugin-network-tip" role="note">
            {t("networkOpenTip")}
          </p>
        )}
      </div>

      {activeTab === "plugins" && (
      <div className="plugin-shell">
        <div className="plugin-main">
          <div className="plugin-header">
            <div className="plugin-header-title">
              <Globe size={16} />
              <h2>{t("myPlugins")}</h2>
              <span className="plugin-count">{webPlugins.length}</span>
            </div>
            <div className="plugin-header-actions">
              <div className="plugin-view-toggle">
                <button
                  className={`plugin-view-btn ${viewMode === "list" ? "active" : ""}`}
                  onClick={() => changeViewMode("list")}
                  aria-pressed={viewMode === "list"}
                  title={t("listView")}
                  type="button"
                >
                  <List size={14} />
                </button>
                <button
                  className={`plugin-view-btn ${viewMode === "card" ? "active" : ""}`}
                  onClick={() => changeViewMode("card")}
                  aria-pressed={viewMode === "card"}
                  title={t("cardView")}
                  type="button"
                >
                  <LayoutGrid size={14} />
                </button>
              </div>
              <button
                className="btn btn-secondary btn-small"
                onClick={handleImport}
                title={t("import")}
              >
                <Upload size={12} />
              </button>
              <button
                className="btn btn-secondary btn-small"
                onClick={handleExport}
                title={t("export")}
              >
                <Download size={12} />
              </button>
              {webPlugins.length === 0 && (
                <button
                  className="btn btn-secondary btn-small"
                  onClick={addPresetPlugins}
                  title={t("addPresets")}
                >
                  {t("addPresets")}
                </button>
              )}
              <button
                className="btn btn-primary btn-small"
                onClick={() => openFormAdd()}
                type="button"
              >
                <Plus size={12} /> {t("add")}
              </button>
            </div>
          </div>

          {webPlugins.length > 0 && (
            <div className="plugin-filter-row">
              <div className="plugin-url-input-wrapper plugin-filter-input">
                <Search size={13} className="plugin-url-icon" />
                <input
                  ref={filterInputRef}
                  className="plugin-url-input"
                  value={filter}
                  onChange={(e) => setFilter(e.target.value)}
                  onKeyDown={handleFilterKeyDown}
                  placeholder={t("searchPlaceholder")}
                  aria-label={t("searchPlaceholder")}
                />
                {filter && (
                  <>
                    <span className="plugin-filter-hits">
                      {filteredPlugins.length}/{webPlugins.length}
                    </span>
                    <button
                      type="button"
                      className="plugin-filter-clear"
                      onClick={() => {
                        setFilter("");
                        filterInputRef.current?.focus();
                      }}
                      title={t("clearSearch")}
                      aria-label={t("clearSearch")}
                    >
                      <X size={12} />
                    </button>
                  </>
                )}
              </div>
              <div className="plugin-sort-toggle" role="group" aria-label={t("sortManual")}>
                <button
                  type="button"
                  className={`plugin-sort-btn ${sortMode === "manual" ? "active" : ""}`}
                  onClick={() => setSortMode("manual")}
                  title={t("sortManualHint")}
                >
                  <ArrowUpDown size={12} />
                  <span>{t("sortManual")}</span>
                </button>
                <button
                  type="button"
                  className={`plugin-sort-btn ${sortMode === "recent" ? "active" : ""}`}
                  onClick={() => setSortMode("recent")}
                  title={t("sortRecentHint")}
                >
                  <span>{t("sortRecent")}</span>
                </button>
              </div>
              {sortMode === "recent" && (
                <span className="plugin-sort-hint runtime-muted">{t("sortRecentHint")}</span>
              )}
              <div className="plugin-group-filters">
                <button
                  className={`plugin-group-filter-btn ${selectedGroup === "all" ? "active" : ""}`}
                  onClick={() => setSelectedGroup("all")}
                  type="button"
                >
                  {t("allGroups")}
                </button>
                {groups.map((g) => (
                  renamingGroup === g ? (
                    <input
                      key={g}
                      className="plugin-group-filter-rename-input"
                      value={renameValue}
                      autoFocus
                      onFocus={(e) => e.target.select()}
                      onChange={(e) => setRenameValue(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") void commitRenameGroup();
                        else if (e.key === "Escape") {
                          setRenamingGroup(null);
                          setRenameValue("");
                        }
                      }}
                      onBlur={() => void commitRenameGroup()}
                      aria-label={t("renameGroup")}
                      type="text"
                    />
                  ) : (
                    <button
                      key={g}
                      className={`plugin-group-filter-btn ${selectedGroup === g ? "active" : ""}`}
                      onClick={() => toggleGroupFilter(g)}
                      type="button"
                    >
                      <span>{g}</span>
                      {selectedGroup === g && (
                        <span
                          className="plugin-group-filter-edit"
                          role="button"
                          tabIndex={0}
                          onClick={(e) => {
                            e.stopPropagation();
                            startRenameGroup(g);
                          }}
                          onKeyDown={(e) => {
                            if (e.key === "Enter" || e.key === " ") {
                              e.preventDefault();
                              startRenameGroup(g);
                            }
                          }}
                          title={t("renameGroup")}
                          aria-label={t("renameGroup")}
                        >
                          <Edit2 size={10} />
                        </span>
                      )}
                    </button>
                  )
                ))}
              </div>
            </div>
          )}

          <div className="plugin-list">
            {webPlugins.length === 0 ? (
              <div className="plugin-empty">
                <div className="plugin-empty-icon">
                  <Globe size={32} strokeWidth={1.5} />
                </div>
                <p className="plugin-empty-title">{t("noPlugins")}</p>
                <p className="plugin-hint-text">{t("hint")}</p>
                <div className="plugin-empty-actions">
                  <button
                    className="btn btn-primary btn-small"
                    onClick={() => openFormAdd()}
                    type="button"
                  >
                    <Plus size={12} /> {t("emptyCta")}
                  </button>
                  <button
                    className="btn btn-secondary btn-small"
                    onClick={addPresetPlugins}
                    type="button"
                  >
                    {t("addPresets")}
                  </button>
                </div>
              </div>
            ) : filteredPlugins.length === 0 ? (
              <div className="plugin-empty plugin-empty-compact">
                <p className="plugin-empty-title">{t("noFilterResults")}</p>
                <button
                  type="button"
                  className="btn btn-secondary btn-small"
                  onClick={() => {
                    setFilter("");
                    setSelectedGroup("all");
                  }}
                >
                  {t("clearFilters")}
                </button>
              </div>
            ) : selectedGroup !== "all" ? (
              viewMode === "list" ? (
                filteredPlugins.map(renderPluginItem)
              ) : (
                <div className="plugin-card-grid">
                  {filteredPlugins.map(renderCardItem)}
                </div>
              )
            ) : (
              <>
                {groups
                  .filter((g) => groupedPlugins.has(g))
                  .map((g) => renderGroupHeader(g, groupedPlugins.get(g)!))}
                {/* Ungrouped sites render as their own section, always last,
                    so they never look like stray cards of the group above */}
                {groupedPlugins.has("") &&
                  renderGroupHeader("", groupedPlugins.get("")!)}
              </>
            )}
          </div>
        </div>
      </div>
      )}

      {activeTab === "userscripts" && (
      <div className="plugin-shell">
        <div className="plugin-main">
          <div className="plugin-header">
            <div className="plugin-header-title">
              <Code size={16} />
              <h2>{t("tabUserscripts")}</h2>
              <span className="plugin-count">{userScripts.length}</span>
            </div>
            <div className="plugin-header-actions">
              {/* 渐进式收纳：宽度足够时平铺，不够时由 CSS 容器查询逐步藏进 ···（预设模板/新建脚本常驻）。
                  顺序按操作对象分组：创建入口 → 脚本数据 → 模板分享 → 批量管理 */}
              <button
                className="btn btn-secondary btn-small"
                onClick={() => setUsShowPresets(!usShowPresets)}
                title={t("usPresets")}
              >
                <FileText size={12} /> {t("usPresets")}
              </button>
              <button
                className="btn btn-secondary btn-small header-flat-btn"
                data-flat="importUrl"
                onClick={() => setUsImportUrlOpen(true)}
                title={t("usImportUrl")}
              >
                <Link2 size={12} /> {t("usImportUrl")}
              </button>
              <button
                className="btn btn-secondary btn-small header-flat-btn"
                data-flat="import"
                onClick={() => void handleUsImport()}
                title={t("usImportScripts")}
              >
                <Upload size={12} /> {t("usImportScripts")}
              </button>
              <button
                className="btn btn-secondary btn-small header-flat-btn"
                data-flat="export"
                disabled={userScripts.length === 0}
                onClick={() => void handleUsExport()}
                title={t("usExportScripts")}
              >
                <Download size={12} /> {t("usExportScripts")}
              </button>
              <span className="header-flat-sep" aria-hidden="true" />
              <button
                className="btn btn-secondary btn-small header-flat-btn"
                data-flat="tplImport"
                onClick={() => void handleTemplatesImport()}
                title={t("usImportTemplates")}
              >
                <Upload size={12} /> {t("usImportTemplates")}
              </button>
              <button
                className="btn btn-secondary btn-small header-flat-btn"
                data-flat="tplExport"
                disabled={scriptTemplates.length === 0}
                onClick={() => void handleTemplatesExport()}
                title={t("usExportTemplates")}
              >
                <Share2 size={12} /> {t("usExportTemplates")}
              </button>
              <button
                className="btn btn-secondary btn-small header-flat-btn"
                data-flat="enableAll"
                disabled={userScripts.length === 0 || userScriptStats.enabled === userScriptStats.total}
                onClick={() => void bulkToggleScripts(true)}
                title={t("usEnableAll")}
              >
                <ToggleRight size={12} /> {t("usEnableAll")}
              </button>
              <button
                className="btn btn-secondary btn-small header-flat-btn"
                data-flat="disableAll"
                disabled={userScriptStats.enabled === 0}
                onClick={() => void bulkToggleScripts(false)}
                title={t("usDisableAll")}
              >
                <ToggleLeft size={12} /> {t("usDisableAll")}
              </button>
              <DropdownMenu
                label={t("more")}
                triggerClassName="btn btn-secondary btn-small plugin-more-btn"
                items={[
                  { label: t("usImportUrl"), icon: <Link2 size={13} />, onClick: () => setUsImportUrlOpen(true) },
                  { label: t("usImportScripts"), icon: <Upload size={13} />, onClick: () => void handleUsImport() },
                  {
                    label: t("usExportScripts"),
                    icon: <Download size={13} />,
                    disabled: userScripts.length === 0,
                    onClick: () => void handleUsExport(),
                  },
                  { divider: true },
                  {
                    label: t("usImportTemplates"),
                    icon: <Upload size={13} />,
                    onClick: () => void handleTemplatesImport(),
                  },
                  {
                    label: t("usExportTemplates"),
                    icon: <Share2 size={13} />,
                    disabled: scriptTemplates.length === 0,
                    onClick: () => void handleTemplatesExport(),
                  },
                  { divider: true },
                  {
                    label: t("usEnableAll"),
                    icon: <ToggleRight size={13} />,
                    disabled: userScripts.length === 0 || userScriptStats.enabled === userScriptStats.total,
                    onClick: () => void bulkToggleScripts(true),
                  },
                  {
                    label: t("usDisableAll"),
                    icon: <ToggleLeft size={13} />,
                    disabled: userScriptStats.enabled === 0,
                    onClick: () => void bulkToggleScripts(false),
                  },
                ]}
              >
                <MoreHorizontal size={14} />
              </DropdownMenu>
              <button
                className="btn btn-primary btn-small"
                onClick={openUsFormAdd}
                type="button"
              >
                <Plus size={12} /> {t("add")}
              </button>
            </div>
          </div>
          {usShowPresets && (
            <div className="us-presets-bar">
              <div className="us-presets-header">
                <Zap size={14} />
                <span>{t("usPresets")}</span>
                <button
                  className="us-presets-close"
                  onClick={() => setUsShowPresets(false)}
                  aria-label={tc("actions.close")}
                >
                  <X size={14} />
                </button>
              </div>
              <p className="us-presets-desc">{t("usPresetsDesc")}</p>
              <div className="us-presets-section-label">{t("usPresetBuiltin")}</div>
              <div className="us-presets-grid">
                {SCRIPT_PRESETS.map((preset) => {
                  const installed = findInstalledForPreset(preset, userScripts, (key) => t(key));
                  const outdated = !!installed && installed.code !== preset.code;
                  return (
                    <button
                      key={preset.id}
                      className={`us-preset-card${outdated ? " has-update" : ""}`}
                      onClick={() => {
                        if (installed) {
                          void updateFromPreset(installed, preset);
                          return;
                        }
                        setUsPendingPresetId(preset.id);
                        openUsForm(
                          {
                            name: t(preset.nameKey),
                            description: t(preset.descKey),
                            matchPatterns: preset.matchPatterns,
                            code: preset.code,
                          },
                          null
                        );
                        setUsShowPresets(false);
                      }}
                      type="button"
                      disabled={!!installed && usUpdatingId === installed.id}
                    >
                      <Code size={16} />
                      <span className="us-preset-name">
                        {t(preset.nameKey)}
                        {outdated ? <span className="us-update-badge">{t("usUpdateAvailable")}</span> : null}
                      </span>
                      <span className="us-preset-desc" title={t(preset.descKey)}>
                        {t(preset.descKey)}
                      </span>
                      <span className="us-preset-match" title={preset.matchPatterns.join("\n")}>
                        {installed
                          ? outdated
                            ? t("usPresetUpdate")
                            : t("usUpdate")
                          : preset.matchPatterns.join(", ")}
                      </span>
                    </button>
                  );
                })}
              </div>

              <div className="us-presets-section-label us-presets-section-mine">
                {t("usPresetMine")}
                <span className="us-presets-count">{scriptTemplates.length}</span>
              </div>
              {scriptTemplates.length === 0 ? (
                <div className="us-presets-empty">
                  <span>{t("usMineEmpty")}</span>
                </div>
              ) : (
                <div className="us-presets-grid">
                  {scriptTemplates.map((tpl) => (
                    <div
                      key={tpl.id}
                      className="us-preset-card us-preset-custom"
                      role="button"
                      tabIndex={0}
                      onClick={() => useTemplate(tpl)}
                      onKeyDown={(e) => {
                        if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) {
                          e.preventDefault();
                          useTemplate(tpl);
                        }
                      }}
                      title={t("usUseTemplate")}
                    >
                      <div className="us-preset-actions">
                        <button
                          type="button"
                          title={t("usShareTemplate")}
                          aria-label={t("usShareTemplate")}
                          onClick={(e) => { e.stopPropagation(); void handleTemplatesExport(tpl); }}
                        >
                          <Share2 size={12} />
                        </button>
                        <button
                          type="button"
                          title={t("usEditTemplate")}
                          aria-label={t("usEditTemplate")}
                          onClick={(e) => { e.stopPropagation(); openUsTplForm(tpl); }}
                        >
                          <Edit2 size={12} />
                        </button>
                        <button
                          type="button"
                          className="is-danger"
                          title={tc("actions.delete")}
                          aria-label={tc("actions.delete")}
                          onClick={(e) => { e.stopPropagation(); void handleDeleteTemplate(tpl); }}
                        >
                          <Trash2 size={12} />
                        </button>
                      </div>
                      <Code size={16} />
                      <span className="us-preset-name">
                        {tpl.name}
                        <span className="us-preset-badge">{t("usTplBadge")}</span>
                      </span>
                      {tpl.description ? (
                        <span className="us-preset-desc" title={tpl.description}>{tpl.description}</span>
                      ) : null}
                      <span className="us-preset-match" title={tpl.matchPatterns.join("\n")}>
                        {tpl.matchPatterns.join(", ")}
                      </span>
                      <div className="us-preset-apply-row">
                        <button
                          type="button"
                          className="us-preset-apply"
                          title={t("usUseTemplate")}
                          onClick={(e) => { e.stopPropagation(); useTemplate(tpl); }}
                        >
                          <Check size={12} /> {t("usApplyTemplate")}
                        </button>
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}

          {userScripts.length > 0 && (
            <div className="plugin-filter-row">
              <div className="plugin-url-input-wrapper plugin-filter-input">
                <Search size={13} className="plugin-url-icon" />
                <input
                  className="plugin-url-input"
                  value={usSearch}
                  onChange={(e) => setUsSearch(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Escape" && usSearch) setUsSearch("");
                  }}
                  placeholder={t("usSearchPlaceholder")}
                  aria-label={t("usSearchPlaceholder")}
                />
                {usSearch && (
                  <button
                    type="button"
                    className="plugin-filter-clear"
                    onClick={() => setUsSearch("")}
                    title={t("clearSearch")}
                    aria-label={t("clearSearch")}
                  >
                    <X size={12} />
                  </button>
                )}
              </div>
              <div className="us-toolbar">
                <div className="us-sort-group">
                  <button
                    className={`us-sort-btn ${usSortMode === "name" ? "active" : ""}`}
                    onClick={() => setUsSortMode("name")}
                    type="button"
                    title={t("usSortName")}
                  >
                    <ArrowDownAZ size={12} />
                    <span>{t("usSortName")}</span>
                  </button>
                  <button
                    className={`us-sort-btn ${usSortMode === "date" ? "active" : ""}`}
                    onClick={() => setUsSortMode("date")}
                    type="button"
                    title={t("usSortDate")}
                  >
                    <Clock size={12} />
                    <span>{t("usSortDate")}</span>
                  </button>
                  <button
                    className={`us-sort-btn ${usSortMode === "status" ? "active" : ""}`}
                    onClick={() => setUsSortMode("status")}
                    type="button"
                    title={t("usSortStatus")}
                  >
                    <ToggleLeft size={12} />
                    <span>{t("usSortStatus")}</span>
                  </button>
                </div>
                <div className="us-filter-group">
                  <button
                    className={`us-filter-btn ${usFilterMode === "all" ? "active" : ""}`}
                    onClick={() => setUsFilterMode("all")}
                    type="button"
                  >
                    {t("usFilterAll")}
                    <span className="us-filter-count">{userScriptStats.total}</span>
                  </button>
                  <button
                    className={`us-filter-btn ${usFilterMode === "enabled" ? "active" : ""}`}
                    onClick={() => setUsFilterMode("enabled")}
                    type="button"
                  >
                    {t("usFilterEnabled")}
                    <span className="us-filter-count">{userScriptStats.enabled}</span>
                  </button>
                  <button
                    className={`us-filter-btn ${usFilterMode === "disabled" ? "active" : ""}`}
                    onClick={() => setUsFilterMode("disabled")}
                    type="button"
                  >
                    {t("usFilterDisabled")}
                    <span className="us-filter-count">{userScriptStats.disabled}</span>
                  </button>
                </div>
              </div>
            </div>
          )}

          <div className="plugin-list">
            {userScripts.length === 0 ? (
              <div className="plugin-empty">
                <div className="plugin-empty-icon">
                  <Code size={32} strokeWidth={1.5} />
                </div>
                <p className="plugin-empty-title">{t("usNoScripts")}</p>
                <p className="plugin-hint-text">{t("usHint")}</p>
                <div className="plugin-empty-actions">
                  <button
                    className="btn btn-primary btn-small"
                    onClick={openUsFormAdd}
                    type="button"
                  >
                    <Plus size={12} /> {t("usAddFirst")}
                  </button>
                  <button
                    className="btn btn-secondary btn-small"
                    onClick={() => setUsShowPresets(true)}
                    type="button"
                  >
                    <FileText size={12} /> {t("usPresets")}
                  </button>
                </div>
              </div>
            ) : filteredUserScripts.length === 0 ? (
              <div className="plugin-empty plugin-empty-compact">
                <p className="plugin-empty-title">{t("noFilterResults")}</p>
              </div>
            ) : (
              <div className="userscript-list">
                {filteredUserScripts.map((s) => {
                  const linkedPreset = findPresetForScript(s, (key) => t(key));
                  const canUpdate = !!linkedPreset || !!s.sourceUrl?.trim();
                  const updateAvailable = !!linkedPreset && s.code !== linkedPreset.code;
                  return (
                  <UserscriptCard
                    key={s.id}
                    script={s}
                    t={t}
                    tc={tc}
                    canUpdate={canUpdate}
                    updateAvailable={updateAvailable}
                    updating={usUpdatingId === s.id}
                    onUpdate={() => void handleScriptUpdate(s)}
                    onToggle={() => toggleUserScript(s.id)}
                    onEdit={() => {
                      setUsPendingPresetId(null);
                      openUsForm(
                        { name: s.name, description: s.description, matchPatterns: s.matchPatterns, code: s.code, sourceUrl: s.sourceUrl },
                        s.id
                      );
                    }}
                    onDelete={async () => {
                      const ok = await confirm({
                        title: t("deleteTitle"),
                        message: t("deleteMessage", { name: s.name }),
                        confirmText: tc("actions.delete"),
                        icon: "danger",
                      });
                      if (ok) deleteUserScript(s.id);
                    }}
                    onDuplicate={async () => {
                      await addUserScript({
                        id: newId(),
                        name: s.name + " (copy)",
                        description: s.description,
                        matchPatterns: [...s.matchPatterns],
                        code: s.code,
                        enabled: false,
                      });
                      showMsg("success", t("usAdded"));
                    }}
                    onSaveAsTemplate={() => void saveScriptAsTemplate(s)}
                    onCopyCode={() => copyToClipboard(s.code, t("usCodeCopied"))}
                    onExportSingle={async () => {
                      const data = {
                        version: 2,
                        userscripts: [{
                          name: s.name,
                          description: s.description,
                          matchPatterns: s.matchPatterns,
                          code: s.code,
                          enabled: s.enabled,
                        }],
                      };
                      try {
                        const path = await useGlobalStore.getState().invokeSaveTextFile(
                          JSON.stringify(data, null, 2),
                          `${s.name.replace(/[^a-zA-Z0-9_-]/g, "_")}.userscript.json`,
                          t("usExport")
                        );
                        showMsg("success", t("exportedTo", { path }));
                      } catch (e) {
                        const msg = String(e);
                        if (!msg.includes("取消")) showMsg("error", msg);
                      }
                    }}
                    expanded={usExpandedCode.has(s.id)}
                    onToggleExpand={() => {
                      setUsExpandedCode((prev) => {
                        const next = new Set(prev);
                        if (next.has(s.id)) next.delete(s.id);
                        else next.add(s.id);
                        return next;
                      });
                    }}
                  />
                  );
                })}
              </div>
            )}
          </div>
        </div>
      </div>
      )}

      {formOpen && (
        <div className="modal-overlay">
          <div className="modal plugin-edit-modal">
            <div className="plugin-edit-modal-header">
              {formMode === "edit" ? <Edit2 size={16} /> : <Plus size={16} />}
              {formMode === "edit" ? t("editPlugin") : t("addPlugin")}
              <button
                type="button"
                className="modal-close"
                onClick={closeForm}
                aria-label={tc("actions.close")}
                title={tc("actions.close")}
              >
                <X size={16} />
              </button>
            </div>
            <div className="plugin-edit-modal-body">
              <div className="input-group">
                <label className="input-label">{t("name")}</label>
                <input
                  className="input-field"
                  value={formName}
                  onChange={(e) => setFormName(e.target.value)}
                  onKeyDown={handleFormKeyDown}
                  placeholder={t("name")}
                  autoFocus
                />
              </div>
              <div className="input-group">
                <label className="input-label">{t("url")}</label>
                <input
                  className="input-field"
                  value={formUrl}
                  onChange={(e) => setFormUrl(e.target.value)}
                  onKeyDown={handleFormKeyDown}
                  placeholder="example.com 或 file:///D:/app/index.html"
                />
              </div>
              <div className="input-group">
                <label className="input-label">{t("group")}</label>
                <input
                  className="input-field"
                  value={formGroup}
                  onChange={(e) => setFormGroup(e.target.value)}
                  placeholder={t("groupPlaceholder")}
                  list="group-options"
                />
                <datalist id="group-options">
                  {groups.map((g) => (
                    <option key={g} value={g} />
                  ))}
                </datalist>
              </div>
              <div className="input-group">
                <label className="input-label">{t("tags")}</label>
                <input
                  className="input-field"
                  value={formTags}
                  onChange={(e) => setFormTags(e.target.value)}
                  placeholder={t("tagsPlaceholder")}
                />
              </div>
              <div className="input-group">
                <label className="input-label">{t("hotkey")}</label>
                <input
                  className="input-field"
                  value={formHotkey}
                  onChange={(e) => setFormHotkey(e.target.value)}
                  placeholder={t("hotkeyPlaceholder")}
                />
                {hotkeyHint && (
                  <span className="input-hint input-hint-error">{hotkeyHint}</span>
                )}
              </div>
            </div>
            <div className="modal-actions">
              <button className="btn btn-secondary" onClick={closeForm} type="button">
                {tc("actions.cancel")}
              </button>
              {formMode === "add" ? (
                <>
                  <button
                    className="btn btn-secondary"
                    onClick={() => savePlugin(false)}
                    type="button"
                  >
                    {t("addOnly")}
                  </button>
                  <button
                    className="btn btn-primary"
                    onClick={() => savePlugin(true)}
                    type="button"
                    disabled={loading}
                  >
                    <ExternalLink size={14} /> {t("addAndOpen")}
                  </button>
                </>
              ) : (
                <button
                  className="btn btn-primary"
                  onClick={() => savePlugin(false)}
                  type="button"
                >
                  <Check size={14} /> {t("save")}
                </button>
              )}
            </div>
          </div>
        </div>
      )}

      {usFormOpen && (
        <div className="modal-overlay">
          <div className="modal plugin-edit-modal us-edit-modal" onKeyDown={handleUsFormKeyDown}>
            <div className="plugin-edit-modal-header">
              {usTplEditingId ? <BookmarkPlus size={16} /> : usEditingId ? <Edit2 size={16} /> : <Plus size={16} />}
              {usTplEditingId
                ? (usTplEditingId === "new" ? t("usAddTemplate") : t("usEditTemplate"))
                : usEditingId ? t("usEditScript") : t("usAddScript")}
              <button
                type="button"
                className="modal-close"
                onClick={() => { setUsFormOpen(false); setUsPendingPresetId(null); setUsTplEditingId(null); }}
                aria-label={tc("actions.close")}
                title={tc("actions.close")}
              >
                <X size={16} />
              </button>
            </div>
            <p className={`us-form-mode-hint ${usTplEditingId ? "is-tpl" : "is-script"}`}>
              <Info size={12} />
              <span>{usTplEditingId ? t("usFormTplHint") : t("usFormScriptHint")}</span>
            </p>
            <div className="plugin-edit-modal-body">
              <div className="us-form-top">
                <div className="input-group">
                  <label className="input-label">{t("name")}</label>
                  <input
                    className="input-field"
                    value={usFormName}
                    onChange={(e) => setUsFormName(e.target.value)}
                    placeholder={t("name")}
                    autoFocus
                  />
                </div>
                <div className="input-group">
                  <label className="input-label">{t("usDescription")}</label>
                  <input
                    className="input-field"
                    value={usDesc}
                    onChange={(e) => setUsDesc(e.target.value)}
                    placeholder={t("usDescriptionPlaceholder")}
                  />
                </div>
              </div>
              {usSourceUrl && (
                <div className="input-group">
                  <label className="input-label">{t("usSourceUrl")}</label>
                  <div className="us-source-url">
                    <Link2 size={13} />
                    <button
                      type="button"
                      className="us-source-url-link"
                      onClick={() => void invoke("open_in_browser", { url: usSourceUrl })}
                      title={usSourceUrl}
                    >
                      {usSourceUrl}
                    </button>
                  </div>
                  <span className="input-hint">{t("usSourceUrlHint")}</span>
                </div>
              )}
              <div className="input-group">
                <label className="input-label">{t("usMatchPattern")}</label>
                <div className="us-match-patterns">
                  {usMatch.map((pattern, idx) => {
                    const isAllSites = pattern === "<all_urls>";
                    return (
                      <div key={idx} className="us-match-row">
                        {isAllSites && usMatch.length === 1 ? (
                          <div className="us-match-all-sites">
                            <Globe size={14} />
                            <span>{t("usAllSites")}</span>
                            <button
                              type="button"
                              className="us-match-clear"
                              onClick={() => setUsMatch([""])}
                              title={t("usAddPattern")}
                            >
                              <Edit2 size={12} />
                            </button>
                          </div>
                        ) : (
                          <>
                            <input
                              className="input-field us-match-input"
                              value={pattern}
                              onChange={(e) => {
                                const next = [...usMatch];
                                next[idx] = e.target.value;
                                setUsMatch(next);
                              }}
                              placeholder="*://example.com/*"
                            />
                            <button
                              type="button"
                              className="us-match-remove"
                              onClick={() => setUsMatch(usMatch.filter((_, i) => i !== idx))}
                              title={tc("actions.delete")}
                            >
                              <X size={14} />
                            </button>
                          </>
                        )}
                      </div>
                    );
                  })}
                  {!(usMatch.length === 1 && usMatch[0] === "<all_urls>") && (
                    <button
                      type="button"
                      className="us-match-add"
                      onClick={() => setUsMatch([...usMatch, ""])}
                    >
                      <Plus size={14} /> {t("usAddPattern")}
                    </button>
                  )}
                </div>
                <span className="input-hint">{t("usMatchHint")}</span>
                {/* Test pattern area */}
                <div className="us-test-row">
                  <div className="us-test-input-wrapper">
                    <Search size={12} className="us-test-icon" />
                    <input
                      className="input-field us-test-input"
                      value={usTestUrl}
                      onChange={(e) => setUsTestUrl(e.target.value)}
                      placeholder={t("usTestUrlPlaceholder")}
                    />
                  </div>
                  {usTestUrl.trim() && (
                    <span className={`us-test-result ${usMatch.some((p) => matchUrlPattern(p, usTestUrl.trim())) ? "is-match" : "is-no-match"}`}>
                      {usMatch.some((p) => matchUrlPattern(p, usTestUrl.trim()))
                        ? t("usPatternMatches")
                        : t("usPatternNoMatch")}
                    </span>
                  )}
                </div>
              </div>
              <div className="input-group">
                <label className="input-label">
                  {t("usCode")}
                  <span className="input-label-extra">
                    {usCode.split("\n").length} {t("usLineCountSplit")}
                  </span>
                </label>
                <textarea
                  ref={usCodeRef}
                  className="input-field us-code-editor"
                  value={usCode}
                  onChange={(e) => {
                    setUsCode(e.target.value);
                    setUsSyntaxError(checkScriptSyntax(e.target.value));
                  }}
                  onKeyDown={(e) => {
                    // Two-space indent on Tab: writing code in a bare textarea needs it.
                    if (e.key === "Tab") {
                      e.preventDefault();
                      const el = e.currentTarget;
                      const { selectionStart: s, selectionEnd: en, value } = el;
                      el.value = `${value.slice(0, s)}  ${value.slice(en)}`;
                      el.selectionStart = el.selectionEnd = s + 2;
                      setUsCode(el.value);
                    }
                  }}
                  placeholder={t("usCodePlaceholder")}
                  rows={12}
                  spellCheck={false}
                />
                {usSyntaxError ? (
                  <span className="input-hint input-hint-error">
                    SyntaxError: {usSyntaxError}
                  </span>
                ) : usCode.trim() ? (
                  <span className="input-hint">{t("usSyntaxOk")}</span>
                ) : null}
              </div>
            </div>
            <div className="modal-actions">
              {!usTplEditingId && (
                <button
                  className="btn btn-secondary"
                  type="button"
                  disabled={!usFormName.trim() || !usCode.trim()}
                  title={t("usSaveAsTemplateHint")}
                  onClick={() => void saveAsTemplateFromForm()}
                >
                  <BookmarkPlus size={14} /> {t("usSaveAsTemplate")}
                </button>
              )}
              <button className="btn btn-secondary" onClick={() => { setUsFormOpen(false); setUsPendingPresetId(null); setUsTplEditingId(null); setUsTestUrl(""); }} type="button">
                {tc("actions.cancel")}
              </button>
              <button
                className="btn btn-primary"
                type="button"
                disabled={!usFormName.trim() || !usCode.trim()}
                onClick={() => void saveUserScript()}
              >
                <Check size={14} /> {usTplEditingId ? t("usSaveTemplate") : t("save")}
              </button>
            </div>
          </div>
        </div>
      )}

      {usImportUrlOpen && (
        <div className="modal-overlay">
          <div className="modal us-import-modal">
            <div className="plugin-edit-modal-header">
              <Link2 size={16} />
              {t("usImportUrlTitle")}
              <button
                type="button"
                className="modal-close"
                onClick={() => { if (!usImporting) setUsImportUrlOpen(false); }}
                aria-label={tc("actions.close")}
                disabled={usImporting}
              >
                <X size={16} />
              </button>
            </div>
            <div className="us-import-body">
              <div className="input-group">
                <label className="input-label">{t("usImportUrl")}</label>
                <input
                  className="input-field"
                  value={usImportUrl}
                  onChange={(e) => setUsImportUrl(e.target.value)}
                  placeholder={t("usImportUrlPlaceholder")}
                  disabled={usImporting}
                  autoFocus
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && !usImporting) importScriptFromUrl(usImportUrl);
                    if (e.key === "Escape" && !usImporting) setUsImportUrlOpen(false);
                  }}
                />
                <p className="us-import-hint">{t("usImportUrlHint")}</p>
              </div>
            </div>
            <div className="modal-actions">
              <button
                className="btn btn-secondary"
                onClick={() => setUsImportUrlOpen(false)}
                type="button"
                disabled={usImporting}
              >
                {tc("actions.cancel")}
              </button>
              <button
                className="btn btn-primary"
                type="button"
                disabled={!usImportUrl.trim() || usImporting}
                onClick={() => importScriptFromUrl(usImportUrl)}
              >
                {usImporting ? (
                  <>
                    <Loader2 size={14} className="spin" /> {t("usImporting")}
                  </>
                ) : (
                  <>
                    <Download size={14} /> {t("usImportUrl")}
                  </>
                )}
              </button>
            </div>
          </div>
        </div>
      )}

      {message && <div className={`toast toast-${message.type}`}>{message.text}</div>}
    </div>
  );
}

export default PluginBrowser;

/** Individual userscript card with expand/collapse code preview */
function UserscriptCard({
  script,
  t,
  tc,
  canUpdate,
  updateAvailable,
  updating,
  onUpdate,
  onToggle,
  onEdit,
  onDelete,
  onDuplicate,
  onCopyCode,
  onExportSingle,
  onSaveAsTemplate,
  expanded,
  onToggleExpand,
}: {
  script: UserScript;
  t: (key: string) => string;
  tc: (key: string) => string;
  canUpdate: boolean;
  updateAvailable: boolean;
  updating: boolean;
  onUpdate: () => void;
  onToggle: () => void;
  onEdit: () => void;
  onDelete: () => void;
  onDuplicate: () => void;
  onCopyCode: () => void;
  onExportSingle: () => void;
  onSaveAsTemplate: () => void;
  expanded: boolean;
  onToggleExpand: () => void;
}) {
  const lineCount = script.code.split("\n").length;
  const charCount = script.code.length;
  const lineLabel = t("usLineCount").replace("{{count}}", String(lineCount));
  const charLabel = t("usCharCount").replace("{{count}}", String(charCount));
  const timeAgo = useMemo(() => {
    const ts = script.updatedAt || script.createdAt;
    if (!ts) return "";
    const diff = Date.now() - Date.parse(ts);
    const mins = Math.floor(diff / 60000);
    if (mins < 1) return t("justNow");
    if (mins < 60) return `${mins}m`;
    const hours = Math.floor(mins / 60);
    if (hours < 24) return `${hours}h`;
    const days = Math.floor(hours / 24);
    return `${days}d`;
  }, [script.updatedAt, script.createdAt, t]);

  const initial = (script.name || "?").trim().charAt(0).toUpperCase() || "?";

  return (
    <div className={`userscript-item ${script.enabled ? "" : "userscript-disabled"}`}>
      <div className="userscript-main">
        <div className="userscript-icon" aria-hidden="true">
          <span>{initial}</span>
        </div>
        <div className="userscript-body">
          <div className="userscript-header">
            <div className="userscript-info">
              <div className="userscript-name-row">
                <span className="userscript-name" title={script.name}>{script.name}</span>
                <span className={`userscript-status ${script.enabled ? "is-enabled" : "is-disabled"}`}>
                  {script.enabled ? t("usEnabled") : t("usDisabled")}
                </span>
                {updateAvailable ? (
                  <span className="us-update-badge">{t("usUpdateAvailable")}</span>
                ) : null}
              </div>
              {script.description ? (
                <div className="userscript-desc" title={script.description}>{script.description}</div>
              ) : null}
              {script.sourceUrl ? (
                <div className="userscript-source" title={script.sourceUrl}>
                  <Link2 size={11} />
                  <button
                    type="button"
                    className="userscript-source-link"
                    onClick={() => void invoke("open_in_browser", { url: script.sourceUrl })}
                  >
                    {script.sourceUrl}
                  </button>
                </div>
              ) : null}
            </div>
            <div className="userscript-controls">
              <div className="userscript-actions">
                {canUpdate ? (
                  <button
                    className={`plugin-item-btn${updateAvailable ? " is-accent" : ""}`}
                    onClick={onUpdate}
                    title={updateAvailable ? t("usPresetUpdate") : t("usUpdate")}
                    type="button"
                    disabled={updating}
                  >
                    <RefreshCw size={11} className={updating ? "spin" : undefined} />
                  </button>
                ) : null}
                <button
                  className="plugin-item-btn"
                  onClick={onEdit}
                  title={t("edit")}
                  type="button"
                >
                  <Edit2 size={11} />
                </button>
                <button
                  className="plugin-item-btn"
                  onClick={onCopyCode}
                  title={t("usCopyCode")}
                  type="button"
                >
                  <ClipboardCopy size={11} />
                </button>
                <button
                  className="plugin-item-btn"
                  onClick={onDuplicate}
                  title={t("usDuplicate")}
                  type="button"
                >
                  <Copy size={11} />
                </button>
                <button
                  className="plugin-item-btn"
                  onClick={onSaveAsTemplate}
                  title={t("usSaveAsTemplate")}
                  type="button"
                >
                  <BookmarkPlus size={11} />
                </button>
                <button
                  className="plugin-item-btn"
                  onClick={onExportSingle}
                  title={t("usExport")}
                  type="button"
                >
                  <Download size={11} />
                </button>
                <button
                  className="plugin-item-btn plugin-item-btn-danger"
                  onClick={onDelete}
                  title={tc("actions.delete")}
                  type="button"
                >
                  <Trash2 size={11} />
                </button>
              </div>
              <label className="userscript-toggle" title={script.enabled ? t("usEnabled") : t("usDisabled")}>
                <input
                  type="checkbox"
                  checked={script.enabled}
                  onChange={onToggle}
                />
                <span className="userscript-toggle-slider" />
              </label>
            </div>
          </div>
          <div className="userscript-meta-row">
            <div className="userscript-match" title={script.matchPatterns.join("\n")}>
              <Link2 size={11} />
              {script.matchPatterns.length === 1 && script.matchPatterns[0] === "<all_urls>" ? (
                <span className="us-pattern-tag">{t("usMatchesAll")}</span>
              ) : (
                <>
                  {script.matchPatterns.slice(0, 2).map((p, i) => (
                    <span key={i} className="us-pattern-tag">{p}</span>
                  ))}
                  {script.matchPatterns.length > 2 ? (
                    <span className="us-pattern-more">+{script.matchPatterns.length - 2}</span>
                  ) : null}
                </>
              )}
            </div>
          </div>
        </div>
      </div>
      <div
        className={`userscript-code-section ${expanded ? "is-expanded" : ""}`}
      >
        <button
          className="userscript-code-toggle"
          onClick={onToggleExpand}
          type="button"
        >
          {expanded ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
          <Code size={12} />
          <span>{t("usViewCode")}</span>
          <span className="userscript-code-meta">
            <span>{lineLabel}</span>
            {timeAgo ? <span>· {timeAgo}</span> : null}
            <span className="userscript-code-size">{charLabel}</span>
          </span>
        </button>
        {expanded && (
          <pre className="userscript-code">{script.code}</pre>
        )}
      </div>
    </div>
  );
}
