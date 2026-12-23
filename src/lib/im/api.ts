import { tauriInvoke } from "../../core/store/helpers";
import type { CodexProbeResult, ImProfile, ImProfileResult, ImRuntimeStatus, ImSkill, ImTaskStatus, ImWorkspace } from "./types";
import type { WecomPairing } from "../wecomChannel";
import type { DshModelCapabilities, DshModelCatalog, DshMirrorReport } from "../../core/types";

export interface ImMcpGrant {
  id: string; name: string; profileIds: string[]; connectorIds: string[]; tools: string[];
  allowWrite: boolean; createdAt: number; revokedAt?: number | null;
}
export interface ImMcpStatus { running: boolean; transport?: string; grantCount?: number; clients?: number; detail?: string }

export const imApi = {
  load: () => tauriInvoke<ImWorkspace | null>("im_workspace_load"),
  save: (workspace: ImWorkspace & { legacySnapshot?: Record<string, unknown> }) => tauriInvoke<ImWorkspace>("im_workspace_save", { workspace }),
  saveProfile: (profile: ImProfile, expectedRevision: number) => tauriInvoke<ImProfileResult>("im_profile_save", { profile, expectedRevision }),
  deleteProfile: (profileId: string, expectedRevision: number) => tauriInvoke<ImWorkspace>("im_profile_delete", { profileId, expectedRevision }),
  applyProfile: (profileId: string, expectedRevision: number) => tauriInvoke<ImProfileResult>("im_profile_apply", { profileId, expectedRevision }),
  apply: (req: { bots: unknown[]; workspaceRevision: number }) => tauriInvoke<ImRuntimeStatus>("im_runtime_apply", { req }),
  status: () => tauriInvoke<ImRuntimeStatus>("im_runtime_status"),
  codexProbe: () => tauriInvoke<CodexProbeResult>("im_codex_probe"),
  restart: (accountId: string) => tauriInvoke<ImRuntimeStatus>("im_runtime_restart", { accountId }),
  dshModels: (profileId: string, refresh = true, workspacePath?: string) => tauriInvoke<DshModelCatalog>("im_dsh_models", { profileId, refresh, workspacePath: workspacePath || null }),
  dshCapabilities: (profileId: string, model: string, workspacePath?: string) => tauriInvoke<DshModelCapabilities>("im_dsh_model_capabilities", { profileId, model, workspacePath: workspacePath || null }),
  dshSync: () => tauriInvoke<DshMirrorReport>("im_dsh_sync"),
  pairings: (accountId: string) => tauriInvoke<WecomPairing[]>("im_pairings", { accountId }),
  approvePairing: (accountId: string, code: string) => tauriInvoke<string>("im_pairing_approve", { accountId, code }),
  revokeUser: (accountId: string, userid: string) => tauriInvoke<void>("im_pairing_revoke", { accountId, userid }),
  skills: (workspacePath?: string) => tauriInvoke<ImSkill[]>("im_skills_list", { workspacePath: workspacePath || null }),
  saveSkill: (skill: ImSkill) => tauriInvoke<ImSkill>("im_skill_save", { skill }),
  deleteSkill: (name: string) => tauriInvoke<void>("im_skill_delete", { name }),
  grants: () => tauriInvoke<ImMcpGrant[]>("im_mcp_grants"),
  createGrant: (req: { name: string; profileIds: string[]; connectorIds: string[]; tools: string[]; allowWrite: boolean }) =>
    tauriInvoke<{ grant: ImMcpGrant; clientConfig: unknown }>("im_mcp_create_grant", { req }),
  revokeGrant: (id: string) => tauriInvoke<void>("im_mcp_revoke_grant", { id }),
  deleteGrant: (id: string) => tauriInvoke<void>("im_mcp_delete_grant", { id }),
  clientConfig: (id: string) => tauriInvoke<unknown>("im_mcp_client_config", { id }),
  mcpStatus: () => tauriInvoke<ImMcpStatus>("im_mcp_status"),
  taskStart: (req: { profileId: string; text: string; sessionId?: string }) => tauriInvoke<ImTaskStatus>("im_task_start", { req }),
  taskStatus: (runId: string) => tauriInvoke<ImTaskStatus>("im_task_status", { runId }),
  taskCancel: (runId: string) => tauriInvoke<void>("im_task_cancel", { runId }),
  taskRespond: (runId: string, text: string) => tauriInvoke<void>("im_task_respond", { runId, text }),
};
