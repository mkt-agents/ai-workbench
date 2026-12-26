import type { AIModelConfig, AppSettings, McpServer, WecomBotProfile } from "../../core/types";
import { profileFromFlatSettings } from "../wecomBots";
import type { ImAccount, ImAnswerConfig, ImConnector, ImProfile, ImSkill, ImWorkspace } from "./types";

type ProfileWorkspace = ImWorkspace & {
  skillPackages?: { id: string; name: string }[];
};

const ACCOUNT_FIELDS = new Set([
  "id", "botId", "botSecret", "botDisplayName", "remark", "enabled", "corpId", "corpSecret",
  "dmPolicy", "groupPolicy", "requireMention", "allowUsers", "allowGroups", "pairedUsers", "createdAt",
  "skywalkingAddr", "skywalkingHeader", "skywalkingTimezoneOffsetMinutes", "skywalkingEnv", "skywalkingProfiles",
  "webhookUrl", "webhookFeishu", "webhookDingtalk",
]);

export function answerConfig(bot: WecomBotProfile): ImAnswerConfig {
  return Object.fromEntries(Object.entries(bot).filter(([key]) => !ACCOUNT_FIELDS.has(key)));
}

export function affectedAccounts(workspace: ImWorkspace, profileId: string): ImAccount[] {
  return workspace.accounts.filter(account => account.profileId === profileId);
}

export function accessAfterWeixinBinding(account: ImAccount, userId: string): ImAccount["access"] {
  if (account.access.dmPolicy !== "allowlist" || !userId.trim()) return account.access;
  return { ...account.access, allowUsers: [...new Set([...account.access.allowUsers.filter(id => id !== account.credentials.userId), userId])] };
}

export function mergeSkillCatalog(previous: ImSkill[], discovered: ImSkill[]): ImSkill[] {
  const byName = new Map(previous.map(skill => [skill.name, skill]));
  for (const skill of discovered) byName.set(skill.name, { ...skill, enabled: byName.get(skill.name)?.enabled ?? skill.enabled });
  return [...byName.values()];
}

export function effectiveProfileConfig(workspace: ProfileWorkspace, profile: ImProfile): ImAnswerConfig & { corpId?: string; corpSecret?: string } {
  const config = { ...profile.config } as ImAnswerConfig & { corpId?: string; corpSecret?: string };
  // Absence of a bound connector must never inherit stale flat credentials.
  for (const key of ["skywalkingAddr", "skywalkingHeader", "skywalkingTimezoneOffsetMinutes", "skywalkingEnv", "skywalkingProfiles", "webhookUrl", "webhookFeishu", "webhookDingtalk", "corpId", "corpSecret"] as const) delete config[key];
  const sources = workspace.connectors.filter(connector => profile.connectorIds.includes(connector.id));
  const enabled = (connector: ImConnector) => connector.enabled !== false && connector.config.enabled !== false;
  const logSources = sources.filter(connector => connector.kind === "skywalking");
  const sky = logSources.length === 1 ? logSources[0] : undefined;
  const managedLogs = workspace.skillPackages?.some(skill => skill.name === "pmys-skywalking-logs"
    && profile.skillPackageBindings?.some(binding => binding.skillId === skill.id));
  if (sky && enabled(sky) && !managedLogs) {
    config.skywalkingAddr = sky.config.addr;
    config.skywalkingHeader = sky.config.header;
    config.skywalkingTimezoneOffsetMinutes = sky.config.timezoneOffsetMinutes;
  }
  const business = sources.find(connector => connector.kind === "wecom-business" && enabled(connector));
  if (business) { config.corpId = business.config.corpId; config.corpSecret = business.config.corpSecret; }
  for (const source of sources.filter(connector => connector.kind === "notification" && enabled(connector))) {
    const key = source.config.service === "feishu" ? "webhookFeishu" : source.config.service === "dingtalk" ? "webhookDingtalk" : "webhookUrl";
    config[key] = source.config.url;
  }
  return config;
}

/** Deterministic one-time import. SQLite revision CAS makes simultaneous window imports idempotent. */
export function migrateImWorkspace(settings: Partial<AppSettings>, mcpServers: McpServer[] = [], models: AIModelConfig[] = []): ImWorkspace {
  const workspace: ImWorkspace = { schemaVersion: 1, revision: 0, accounts: [], profiles: [], connectors: [], skills: [] };
  const supplied = Array.isArray(settings.wecomBots) ? settings.wecomBots : [];
  const bots = supplied.length ? supplied : (settings.wecomBotId || settings.wecomBotSecret || settings.wecomEnabled)
    ? [{ ...profileFromFlatSettings(settings as AppSettings), id: "legacy-wecom", createdAt: 0 }] : [];
  const enabledMcp = mcpServers.filter(server => server.enabled).map(server => server.id);
  for (const bot of bots) {
    const name = bot.remark || bot.botDisplayName || bot.botId || "企微机器人";
    const connectorIds: string[] = [];
    const addConnector = (connector: ImConnector) => { workspace.connectors.push(connector); connectorIds.push(connector.id); };
    const selectedEnv = bot.skywalkingEnv || "prod";
    const envs = Object.entries({ ...bot.skywalkingProfiles, [selectedEnv]: bot.skywalkingProfiles?.[selectedEnv] ?? { addr: bot.skywalkingAddr, header: bot.skywalkingHeader, timezoneOffsetMinutes: bot.skywalkingTimezoneOffsetMinutes } });
    for (const [env, sky] of envs) {
      if (!sky?.addr && !sky?.header) continue;
      const connector: ImConnector = { id: `legacy:${bot.id}:skywalking:${env}`, name: `${name} · ${env === "test" ? "测试" : "生产"}`, kind: "skywalking", config: { ...sky, env: env === "test" ? "test" : "prod" } };
      workspace.connectors.push(connector);
      if (env === (bot.skywalkingEnv || "prod")) connectorIds.push(connector.id);
    }
    if (bot.corpId || bot.corpSecret) addConnector({ id: `legacy:${bot.id}:business`, name: `${name} · 企微业务`, kind: "wecom-business", config: { corpId: bot.corpId, corpSecret: bot.corpSecret } });
    for (const [service, url] of [["wecom", bot.webhookUrl], ["feishu", bot.webhookFeishu], ["dingtalk", bot.webhookDingtalk]] as const) {
      if (url) addConnector({ id: `legacy:${bot.id}:notify:${service}`, name: `${name} · ${service}`, kind: "notification", config: { service, url } });
    }
    const profileId = `legacy:${bot.id}:profile`;
    workspace.profiles.push({ id: profileId, name: `${name} · 能力方案`, revision: 1, config: { ...answerConfig(bot), repoPath: bot.repoPath || settings.currentGitRepo || "" }, skillNames: [], mcpServerIds: [...enabledMcp], connectorIds });
    workspace.accounts.push({ id: bot.id, channel: "wecom", name, enabled: Boolean(bot.enabled), profileId,
      credentials: { botId: bot.botId || "", botSecret: bot.botSecret },
      access: { dmPolicy: bot.dmPolicy || "pairing", groupPolicy: bot.groupPolicy || "allowlist", requireMention: bot.requireMention !== false, allowUsers: [...(bot.allowUsers || [])], allowGroups: [...(bot.allowGroups || [])], pairedUsers: [...(bot.pairedUsers || [])] }, createdAt: bot.createdAt || 0 });
  }
  if (settings.weixinBotToken || settings.weixinBotId) {
    const profileId = "legacy:weixin:profile";
    // Old Weixin always selected the scene/default Tianji model and used only these flat fields.
    const modelId = settings.aiSceneModels?.aiHub || models.find(model => model.isDefault)?.id || models[0]?.id;
    workspace.profiles.push({ id: profileId, name: "微信 · 能力方案", revision: 1,
      config: { engine: "tianji", tianjiModel: modelId, permission: settings.wecomPermission || "read", repoPath: settings.wecomRepoPath || settings.currentGitRepo || "", answerMode: settings.wecomAnswerMode || "auto", docDir: settings.wecomDocDir || "doc", maxJobs: 2 },
      skillNames: [], mcpServerIds: [...enabledMcp], connectorIds: [] });
    workspace.accounts.push({ id: "legacy-weixin", channel: "weixin", name: "微信", enabled: Boolean(settings.weixinEnabled), profileId,
      credentials: { botId: settings.weixinBotId || "", botToken: settings.weixinBotToken, userId: settings.weixinUserId, baseUrl: settings.weixinBaseUrl },
      access: { dmPolicy: "allowlist", groupPolicy: "disabled", requireMention: true, allowUsers: settings.weixinUserId ? [settings.weixinUserId] : [], allowGroups: [], pairedUsers: [] }, createdAt: 0 });
  }
  return workspace;
}
