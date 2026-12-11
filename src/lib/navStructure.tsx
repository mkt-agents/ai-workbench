/**
 * 主窗侧栏导航的唯一事实（AGENTS.md：侧栏顺序来源）。
 *
 * - `Tab` 是页签 id 联合类型；`NAV_NODES` 是默认分组与默认顺序。
 * - 用户自定义（改名 / 排序 / 换组）见 `navCustomize.ts`，只覆盖显示层，
 *   不改这里的结构。
 * - 页面文案走 `navigation.json`（labelKey）。
 */
import type { ReactNode } from "react";
import {
  AppWindow,
  Bot,
  Cloud,
  Cpu,
  Blocks,
  FileText,
  Gauge,
  GitBranch,
  KeyRound,
  Layers,
  Network,
  Puzzle,
  ListTodo,
  Sparkles,
  Terminal,
} from "lucide-react";

export type Tab =
  | "git"
  | "hosts"
  | "settings"
  | "plugins"
  | "cursor-accounts"
  | "account-quota"
  | "ai-chat"
  | "ai-models"
  | "capability-center"
  | "runtime"
  | "cloudflared"
  /** 智能互联 → IM 机器人（企业微信 / 后续微信等通道） */
  | "im-bots"
  /** AI 工作台 → 模型广场下方的提示词库。沿用 snippets id 与本机提示词数据。 */
  | "snippets"
  | "drafts"
  | "devtools"
  | "desktop-apps"
  /** 智能互联 → 逆向工程（原「IM 机器人 → 文档自动更新与推送」，已独立成页） */
  | "reverse-docs";

export interface NavLeaf {
  id: Tab;
  labelKey: string;
  icon: ReactNode;
}

export interface NavGroup {
  group: string;
  labelKey: string;
  defaultOpen?: boolean;
  children: NavLeaf[];
}

export type NavNode = NavLeaf | NavGroup;

export const TIANJI_SETTINGS_ROUTE = "settings/tianji";

export const NAV_NODES: NavNode[] = [
  {
    group: "ai",
    labelKey: "aiWorkbench",
    defaultOpen: true,
    children: [
      {
        id: "ai-chat",
        labelKey: "harness",
        icon: (
          <img
            src="/deepseek-logo.svg"
            alt=""
            width={16}
            height={16}
            className="nav-brand-icon"
            draggable={false}
          />
        ),
      },
      { id: "ai-models", labelKey: "modelConfig", icon: <Cpu size={16} /> },
      { id: "snippets", labelKey: "snippets", icon: <Sparkles size={16} /> },
      { id: "capability-center", labelKey: "capabilityCenter", icon: <Blocks size={16} /> },
    ],
  },
  {
    group: "collaboration",
    labelKey: "collaboration",
    defaultOpen: true,
    children: [
      { id: "desktop-apps", labelKey: "desktopApps", icon: <AppWindow size={16} /> },
      { id: "drafts", labelKey: "drafts", icon: <ListTodo size={16} /> },
    ],
  },
  {
    group: "account",
    labelKey: "accountManagement",
    defaultOpen: true,
    children: [
      { id: "account-quota", labelKey: "accountQuota", icon: <Gauge size={16} /> },
      { id: "cursor-accounts", labelKey: "cursorAccounts", icon: <KeyRound size={16} /> },
    ],
  },
  {
    group: "version",
    labelKey: "versionManagement",
    defaultOpen: true,
    children: [
      { id: "runtime", labelKey: "runtimeVersion", icon: <Layers size={16} /> },
      { id: "git", labelKey: "gitManagement", icon: <GitBranch size={16} /> },
    ],
  },
  {
    group: "smart",
    labelKey: "smartConnect",
    defaultOpen: true,
    children: [
      { id: "reverse-docs", labelKey: "reverseDocs", icon: <FileText size={16} /> },
      { id: "im-bots", labelKey: "imBots", icon: <Bot size={16} /> },
    ],
  },
  {
    group: "network",
    labelKey: "networkManagement",
    defaultOpen: true,
    children: [
      { id: "plugins", labelKey: "plugins", icon: <Puzzle size={16} /> },
      { id: "cloudflared", labelKey: "cloudflared", icon: <Cloud size={16} /> },
    ],
  },
  {
    group: "system",
    labelKey: "systemUtils",
    defaultOpen: true,
    children: [
      { id: "devtools", labelKey: "devtools", icon: <Terminal size={16} /> },
      { id: "hosts", labelKey: "hosts", icon: <Network size={16} /> },
    ],
  },
];
