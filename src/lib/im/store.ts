import { create } from "zustand";
import { bootApp } from "../../core/boot";
import { useGlobalStore } from "../../core/store";
import { buildBotApplyPayload } from "../wecomChannel";
import { imApi } from "./api";
import { effectiveProfileConfig, migrateImWorkspace } from "./migration";
import type { ImRuntimeStatus, ImTaskStatus, ImWorkspace } from "./types";

function profileSkillBlock(workspace: ImWorkspace, profile: ImWorkspace["profiles"][number]): string {
  const selected = new Set(profile.skillNames);
  const sections: string[] = [];
  let used = 0;
  for (const skill of workspace.skills) {
    if (!skill.enabled || !selected.has(skill.name)) continue;
    const body = skill.body.slice(0, 8000);
    const section = `### 技能 ${skill.name} · ${skill.source}\n${body}`;
    const size = section.length + (sections.length ? 2 : 0);
    if (used + size > 24000) break;
    used += size;
    sections.push(section);
  }
  return sections.length ? `\n\n【本能力方案启用的技能】\n${sections.join("\n\n")}` : "";
}

interface ImState {
  workspace: ImWorkspace | null;
  status: ImRuntimeStatus | null;
  loading: boolean;
  busy: boolean;
  error: string;
  activeTask: ImTaskStatus | null;
  setActiveTask: (task: ImTaskStatus | null) => void;
  runTaskDraft: { profileId: string; text: string };
  setRunTaskDraft: (draft: { profileId: string; text: string }) => void;
  initialize: () => Promise<void>;
  refreshStatus: () => Promise<void>;
  saveWorkspace: (workspace: ImWorkspace) => Promise<void>;
  apply: () => Promise<void>;
}

let initialization: Promise<void> | null = null;

export const useImStore = create<ImState>((set, get) => ({
  workspace: null, status: null, loading: false, busy: false, error: "", activeTask: null,
  setActiveTask: activeTask => set({ activeTask }),
  runTaskDraft: { profileId: "", text: "" },
  setRunTaskDraft: runTaskDraft => set({ runTaskDraft }),
  initialize: () => {
    if (initialization) return initialization;
    initialization = (async () => {
      set({ loading: true, error: "" });
      try {
        await bootApp();
        if (!useGlobalStore.persist.hasHydrated()) {
          await new Promise<void>(resolve => {
            const unsubscribe = useGlobalStore.persist.onFinishHydration(() => { unsubscribe(); resolve(); });
          });
        }
        let workspace = await imApi.load();
        if (!workspace) {
          const { settings, mcpServers, aiModels } = useGlobalStore.getState();
          const imported = migrateImWorkspace(settings, mcpServers, aiModels);
          imported.skills = await imApi.skills();
          try { workspace = await imApi.save({ ...imported, legacySnapshot: settings as unknown as Record<string, unknown> }); }
          catch (error) {
            // A second window may have completed the same initial import.
            workspace = await imApi.load();
            if (!workspace) throw error;
          }
        }
        if (workspace.revision >= (get().workspace?.revision ?? 0)) set({ workspace });
      } catch (error) { set({ error: String(error) }); throw error; }
      finally { set({ loading: false }); initialization = null; }
    })();
    return initialization;
  },
  refreshStatus: async () => {
    try { set({ status: await imApi.status() }); }
    catch (error) { set({ error: String(error) }); }
  },
  saveWorkspace: async workspace => {
    set({ busy: true, error: "" });
    try { set({ workspace: await imApi.save(workspace) }); }
    catch (error) { set({ error: String(error) }); throw error; }
    finally { set({ busy: false }); }
  },
  apply: async () => {
    const { workspace } = get();
    if (!workspace) return;
    set({ busy: true, error: "" });
    try {
      const global = useGlobalStore.getState();
      const bots = await Promise.all(workspace.accounts.map(async account => {
        const profile = workspace.profiles.find(item => item.id === account.profileId);
        if (!profile) throw new Error(`能力方案不存在：${account.name}`);
        const config = await buildBotApplyPayload({
          bot: { id: account.id, ...effectiveProfileConfig(workspace, profile), ...account.access,
            botId: account.credentials.botId, botSecret: account.credentials.botSecret,
            botDisplayName: account.name, enabled: account.enabled },
          settings: global.settings, models: global.aiModels,
          mcpServers: global.mcpServers.filter(server => profile.mcpServerIds.includes(server.id) && !server.args.includes("--im-mcp")),
          skillBlock: profileSkillBlock(workspace, profile),
          codexMcpEnabled: profile.config.engine === "codex" && profile.mcpServerIds.length > 0,
        });
        config.codexProfileId = profile.id;
        config.codexProfileRevision = profile.revision;
        config.codexBindingRevision = account.bindingRevision ?? 0;
        return { accountId: account.id, channel: account.channel, profileId: profile.id,
          profileRevision: profile.revision, config,
          weixin: account.channel === "weixin" ? { botToken: account.credentials.botToken || "", botId: account.credentials.botId,
            userId: account.credentials.userId || "", baseUrl: account.credentials.baseUrl || "" } : undefined };
      }));
      set({ status: await imApi.apply({ bots, workspaceRevision: workspace.revision }) });
    } catch (error) { set({ error: String(error) }); throw error; }
    finally { set({ busy: false }); }
  },
}));
