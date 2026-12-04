import { invoke } from "@tauri-apps/api/core";
import type { AppSettings } from "../core/types";
import { sceneModelId } from "./aiSceneModels";

export async function configureReverseDoc(settings: AppSettings, importLegacy = false): Promise<void> {
  const explicitRepo = settings.wecomDocgenRepoPath?.trim() ?? "";
  const sources = (settings.wecomDocgenRepoAllowlist ?? []).filter((path) => path.trim());
  const repoPath = explicitRepo || settings.wecomRepoPath?.trim() || settings.currentGitRepo?.trim() || "";
  const hasLegacyConfig = Boolean(explicitRepo || sources.length || settings.wecomAutoUpdateEnabled
    || settings.wecomDocgenDocDir || settings.wecomDocgenSystemPrompt || settings.wecomDocgenQualityPrompt);
  const engine = settings.wecomDocgenEngine === "dsh" || settings.wecomDocgenEngine === "tianji"
    ? settings.wecomDocgenEngine : settings.wecomEngine === "dsh" ? "dsh" : "tianji";
  const legacy = importLegacy && hasLegacyConfig && repoPath ? {
    id: "",
    name: "",
    repoPath,
    docDir: settings.wecomDocgenDocDir?.trim() || settings.wecomDocDir?.trim() || "doc",
    sources: sources.map((path) => ({ path, branch: "" })),
    engine,
    modelId: settings.wecomDocgenTianjiModel ?? "",
    dshModel: settings.wecomDocgenDshModel?.trim() || settings.wecomDshModel?.trim() || "",
    dshEffort: settings.wecomDocgenDshEffort?.trim() || settings.wecomDshEffort?.trim() || "",
    systemPrompt: settings.wecomDocgenSystemPrompt ?? "",
    qualityPrompt: settings.wecomDocgenQualityPrompt ?? "",
    qualityCheck: settings.wecomDocgenQualityCheck ?? true,
    scheduleEnabled: Boolean(settings.wecomAutoUpdateEnabled),
    scheduleTime: settings.wecomAutoUpdateTime?.trim() || "23:00",
    cron: settings.wecomDocgenCron ?? "",
    webhooks: {
      wecom: settings.wecomWebhookUrl ?? "",
      feishu: settings.wecomWebhookFeishu ?? "",
      dingtalk: settings.wecomWebhookDingtalk ?? "",
    },
  } : null;
  await invoke("reverse_doc_context", { sceneModelId: sceneModelId("aiHub", settings.aiSceneModels), legacy });
}
