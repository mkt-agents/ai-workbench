import type { WecomBotProfile } from "../../core/types";

export type ImChannel = "wecom" | "weixin";
export interface CodexProbeResult {
  version: string;
  authenticated: boolean;
  isolatedTools: boolean;
  dynamicTools: boolean;
  nativeApprovals: boolean;
  userInputRequests: boolean;
  protocolCompatible: boolean;
  defaultModel?: string;
  models: { id: string; name: string; efforts: string[]; imageInput?: boolean; inputModalities?: string[] }[];
}
export type ImAnswerConfig = Omit<WecomBotProfile,
  "id" | "botId" | "botSecret" | "botDisplayName" | "remark" | "enabled" |
  "corpId" | "corpSecret" | "dmPolicy" | "groupPolicy" | "requireMention" |
  "allowUsers" | "allowGroups" | "pairedUsers" | "createdAt">;

export interface ImAccount {
  id: string;
  channel: ImChannel;
  name: string;
  enabled: boolean;
  profileId: string;
  /** Backend-owned epoch for scoped history across profile rebindings. */
  bindingRevision?: number;
  credentials: { botId: string; botSecret?: string; botToken?: string; userId?: string; baseUrl?: string };
  access: { dmPolicy: string; groupPolicy: string; requireMention: boolean; allowUsers: string[]; allowGroups: string[]; pairedUsers: string[] };
  createdAt: number;
}

export interface ImProfile {
  id: string;
  name: string;
  revision: number;
  config: ImAnswerConfig;
  skillNames: string[];
  skillPackageBindings?: ImSkillPackageBinding[];
  mcpServerIds: string[];
  connectorIds: string[];
}

export interface ImSkillPackageBinding {
  skillId: string;
  version: string;
  entryIds: string[];
}

export interface ImConnector {
  id: string;
  name: string;
  kind: "skywalking" | "wecom-business" | "notification" | "b1-test" | "b1-production";
  enabled?: boolean;
  config: {
    enabled?: boolean;
    addr?: string; header?: string; timezoneOffsetMinutes?: number; env?: "test" | "prod";
    corpId?: string; corpSecret?: string; url?: string; service?: "wecom" | "feishu" | "dingtalk";
    evidenceUrl?: string; resourceHost?: string; operators?: string[]; sendEnabled?: boolean; reportHeader?: string;
    evidenceMode?: "auto" | "local" | "external"; recognizePath?: string; preflightUrl?: string; taskUrl?: string;
    productionEvidenceUrl?: string; verificationUrl?: string;
    uploadAddr?: string; uploadHeader?: string; uploadTenant?: string;
  };
}

export interface ImSkill {
  name: string;
  description: string;
  body: string;
  source: "builtin" | "custom" | "project" | "global";
  enabled: boolean;
  path?: string;
  allowedTools?: string[];
}

export interface ImWorkspace {
  schemaVersion: 1;
  revision: number;
  accounts: ImAccount[];
  profiles: ImProfile[];
  connectors: ImConnector[];
  skills: ImSkill[];
}

export interface ImBotStatus {
  accountId: string;
  channel: ImChannel;
  profileId: string;
  state: string;
  detail: string;
  lastError: string;
  activeJobs: number;
  waitingJobs: number;
  maxJobs: number;
  sharedTasks: number;
  connectedMs: number;
  engine: string;
}

export interface ImRuntimeStatus { bots: ImBotStatus[] }
export interface ImProfileApplication { applied: string[]; failed: { id: string; message: string }[]; notRunning: string[] }
export interface ImProfileResult { workspace: ImWorkspace; application: ImProfileApplication }
export interface ImTaskStatus {
  runId: string;
  state: string;
  text: string;
  error?: string;
  profileId?: string;
  approval?: string;
}

export const EMPTY_IM_WORKSPACE: ImWorkspace = {
  schemaVersion: 1, revision: 0, accounts: [], profiles: [], connectors: [], skills: [],
};
