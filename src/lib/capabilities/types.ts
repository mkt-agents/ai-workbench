import type { McpServer } from "../../core/types";
import type { ImConnector, ImSkill, ImWorkspace } from "../im/types";

export type CapabilityKind = "skill" | "connector" | "mcp";
export interface ReverseDocBuiltinTool {
  name: string;
  description: string;
  group: "evidence" | "research" | "documents" | "quality";
  roles: ("writer" | "reader" | "reviewer")[];
  condition: string;
}
export type CapabilityStatus = "available" | "disabled" | "missing" | "configured" | "incomplete" | "failed" | "unverified" | "verified";
export interface CapabilityUsage {
  kind: "profile" | "bot" | "tianji" | "reverseDoc" | "grant";
  id: string; name: string; route: string; detail?: string;
}
export interface CapabilityCheck {
  kind: CapabilityKind; id: string; fingerprint: string; checkedAt: string; ok: boolean;
  message: string; tools: { name: string; description: string }[];
  reverseDocTools?: string[];
}
export interface CapabilityResourceSummary {
  key: string; id: string; kind: CapabilityKind; name: string; description: string;
  source: string; workspacePath?: string; environment?: string; status: CapabilityStatus;
  usage: CapabilityUsage[]; capabilities: string[]; check?: CapabilityCheck;
  skill?: ImSkill; connector?: ImConnector; mcp?: McpServer;
}
export interface CapabilitySnapshot {
  workspace: ImWorkspace;
  skills: ImSkill[];
  reverseDocBuiltinTools?: ReverseDocBuiltinTool[];
  mcpServers: McpServer[];
  checks: CapabilityCheck[];
  usages: Record<string, CapabilityUsage[]>;
  missingSkillPaths?: string[];
}
export interface CapabilityApplyResult { applied: string[]; failed: { id: string; message: string }[]; notRunning: string[] }
export interface CapabilityMutationResult { snapshot: CapabilitySnapshot; application: CapabilityApplyResult }
export interface CapabilityMutation {
  kind: CapabilityKind; id: string; expectedRevision: number; resource?: ImSkill | ImConnector | McpServer;
  expectedUpdatedAt?: string; detach?: boolean; workspacePath?: string;
  expectedFingerprint?: string;
}
