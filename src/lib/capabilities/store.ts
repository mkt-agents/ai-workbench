import { create } from "zustand";
import { useGlobalStore } from "../../core/store";
import { useImStore } from "../im/store";
import { capabilityApi } from "./api";
import { buildCapabilityCatalog } from "./catalog";
import type { CapabilityApplyResult, CapabilityKind, CapabilityMutation, CapabilityMutationResult, CapabilityResourceSummary, CapabilitySnapshot } from "./types";

interface CapabilityState {
  snapshot: CapabilitySnapshot | null; resources: CapabilityResourceSummary[];
  loading: boolean; busy: boolean; error: string; application: CapabilityApplyResult | null;
  load: (workspacePath?: string) => Promise<void>;
  save: (req: CapabilityMutation) => Promise<CapabilityMutationResult>;
  remove: (req: CapabilityMutation) => Promise<CapabilityMutationResult>;
  check: (kind: CapabilityKind, id: string, workspacePath?: string) => Promise<void>;
}
let currentScope: string | undefined;
let generation = 0;
function adopt(snapshot: CapabilitySnapshot) {
  // Both consumers read the same authoritative data; adopting never starts a channel.
  useGlobalStore.setState({ mcpServers: snapshot.mcpServers });
  if (snapshot.workspace.revision >= (useImStore.getState().workspace?.revision ?? 0)) useImStore.setState({ workspace: snapshot.workspace });
  return { snapshot, resources: buildCapabilityCatalog(snapshot) };
}
export const useCapabilityStore = create<CapabilityState>((set, get) => ({
  snapshot: null, resources: [], loading: false, busy: false, error: "", application: null,
  load: async workspacePath => {
    const version = ++generation; currentScope = workspacePath;
    set({ loading: true, error: "" });
    try {
      await useImStore.getState().initialize();
      const snapshot = await capabilityApi.snapshot(workspacePath);
      if (version === generation && snapshot.workspace.revision >= Math.max(get().snapshot?.workspace.revision ?? 0, useImStore.getState().workspace?.revision ?? 0)) set(adopt(snapshot));
    } catch (error) { if (version === generation) set({ error: String(error) }); throw error; }
    finally { if (version === generation) set({ loading: false }); }
  },
  save: async req => {
    ++generation;
    set({ busy: true, loading: false, error: "", application: null });
    try {
      const result = await capabilityApi.save({ ...req, workspacePath: req.workspacePath || currentScope });
      const refreshed = await capabilityApi.snapshot(currentScope).catch(() => result.snapshot);
      ++generation;
      set({ ...adopt(refreshed), loading: false, application: result.application }); return { ...result, snapshot: refreshed };
    } catch (error) { set({ error: String(error) }); throw error; }
    finally { set({ busy: false }); }
  },
  remove: async req => {
    ++generation;
    set({ busy: true, loading: false, error: "", application: null });
    try {
      const result = await capabilityApi.remove({ ...req, workspacePath: req.workspacePath || currentScope });
      const refreshed = await capabilityApi.snapshot(currentScope).catch(() => result.snapshot);
      ++generation;
      set({ ...adopt(refreshed), loading: false, application: result.application }); return { ...result, snapshot: refreshed };
    } catch (error) { set({ error: String(error) }); throw error; }
    finally { set({ busy: false }); }
  },
  check: async (kind, id, workspacePath) => {
    set({ busy: true, error: "" });
    try {
      const check = await capabilityApi.check(kind, id, workspacePath || currentScope);
      const snapshot = get().snapshot;
      if (snapshot) set(adopt({ ...snapshot, checks: [...snapshot.checks.filter(item => item.kind !== kind || item.id !== id), check] }));
    } catch (error) { set({ error: String(error) }); throw error; }
    finally { set({ busy: false }); }
  },
}));
