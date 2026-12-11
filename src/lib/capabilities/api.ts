import { tauriInvoke } from "../../core/store/helpers";
import type { CapabilityCheck, CapabilityKind, CapabilityMutation, CapabilityMutationResult, CapabilitySnapshot } from "./types";
export const capabilityApi = {
  snapshot: (workspacePath?: string) => tauriInvoke<CapabilitySnapshot>("capability_snapshot", { workspacePath: workspacePath || null }),
  save: (req: CapabilityMutation) => tauriInvoke<CapabilityMutationResult>("capability_save", { req }),
  remove: (req: CapabilityMutation) => tauriInvoke<CapabilityMutationResult>("capability_delete", { req }),
  check: (kind: CapabilityKind, id: string, workspacePath?: string) => tauriInvoke<CapabilityCheck>("capability_check", { kind, id, workspacePath: workspacePath || null }),
};
