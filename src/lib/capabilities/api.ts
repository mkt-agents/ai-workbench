import { tauriInvoke } from "../../core/store/helpers";
import type { B1DesktopBinding, CapabilityCheck, CapabilityKind, CapabilityMutation, CapabilityMutationResult, CapabilitySnapshot, InstallSkillPackage, SkillPackagePreview, UpdateSkillPackage } from "./types";
export const capabilityApi = {
  snapshot: (workspacePath?: string) => tauriInvoke<CapabilitySnapshot>("capability_snapshot", { workspacePath: workspacePath || null }),
  save: (req: CapabilityMutation) => tauriInvoke<CapabilityMutationResult>("capability_save", { req }),
  remove: (req: CapabilityMutation) => tauriInvoke<CapabilityMutationResult>("capability_delete", { req }),
  check: (kind: CapabilityKind, id: string, workspacePath?: string) => tauriInvoke<CapabilityCheck>("capability_check", { kind, id, workspacePath: workspacePath || null }),
  previewSkillPackage: (sourcePath: string) => tauriInvoke<SkillPackagePreview>("capability_skill_package_preview", { sourcePath }),
  installSkillPackage: (req: InstallSkillPackage) => tauriInvoke<CapabilityMutationResult>("capability_skill_package_install", { req }),
  updateSkillPackage: (req: UpdateSkillPackage) => tauriInvoke<CapabilityMutationResult>("capability_skill_package_update", { req }),
  readSkillPackageFile: (id: string, version: string, path: string) => tauriInvoke<string>("capability_skill_package_read", { id, version, path }),
  b1DesktopBindingGet: () => tauriInvoke<B1DesktopBinding>("b1_desktop_binding_get"),
  b1DesktopBindingSave: (binding: B1DesktopBinding) => tauriInvoke<B1DesktopBinding>("b1_desktop_binding_save", { binding }),
};
