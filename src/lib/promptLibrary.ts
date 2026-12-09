import type { Snippet } from "../core/types";
import { parseParamNames, splitTags } from "./snippets";

export type PromptInput = Omit<Snippet, "id" | "createdAt" | "updatedAt" | "useCount"> & { useCount?: number };
export type PromptSort = "manual" | "updated" | "recent" | "useCount";
export type PromptScope = "all" | "favorites";
export interface PromptFilters { query: string; tag: string; scope: PromptScope }

/** Old scenarios are ordinary tags now. Keep user spelling and avoid equivalent duplicates. */
const LEGACY_TAG_ALIASES: Record<string, string[]> = {
  translate: ["translate", "translation", "翻译", "翻译/润色", "translation/polish"],
  product: ["product", "产品", "需求", "产品/需求", "product/requirements"],
  code: ["code", "开发", "代码", "代码/开发", "code/development"],
  agent: ["agent", "agent系统提示", "agent system prompt"],
  copywriting: ["copywriting", "文案", "文案/内容", "copywriting/content"],
};

export function mergePromptTags(tags: string, legacyScenario?: string): string {
  const seen = new Set<string>();
  const normalized = splitTags(tags).filter(tag => {
    const key = tag.toLocaleLowerCase();
    if (seen.has(key)) return false;
    seen.add(key); return true;
  });
  const scenario = legacyScenario?.trim();
  if (scenario && scenario !== "general") {
    const aliases = Object.prototype.hasOwnProperty.call(LEGACY_TAG_ALIASES, scenario) ? LEGACY_TAG_ALIASES[scenario] : [scenario];
    const equivalent = new Set(aliases.map(alias => alias.toLocaleLowerCase().replace(/\s+/g, "")));
    if (!normalized.some(tag => equivalent.has(tag.toLocaleLowerCase().replace(/\s+/g, "")))) normalized.push(scenario);
  }
  return normalized.join(", ");
}

/** All words must match; a title match is more useful than a match deep in a template. */
export function filterPrompts(list: Snippet[], filters: PromptFilters): Snippet[] {
  const words = filters.query.trim().toLocaleLowerCase().split(/\s+/).filter(Boolean);
  const scored = list.flatMap(prompt => {
    if (filters.scope === "favorites" && !prompt.favorite) return [];
    if (filters.tag && !splitTags(prompt.tags).some(tag => tag.toLocaleLowerCase() === filters.tag.toLocaleLowerCase())) return [];
    const name = prompt.name.toLocaleLowerCase(), tags = prompt.tags.toLocaleLowerCase(), content = prompt.content.toLocaleLowerCase();
    if (!words.every(word => name.includes(word) || tags.includes(word) || content.includes(word))) return [];
    return [{ prompt, score: words.reduce((sum, word) => sum + (name.includes(word) ? 3 : tags.includes(word) ? 2 : 1), 0) }];
  });
  return scored.sort((a, b) => b.score - a.score).map(item => item.prompt);
}

export function sortPrompts(list: Snippet[], mode: PromptSort, order: string[]): Snippet[] {
  const ranks = new Map(order.map((id, index) => [id, index]));
  return [...list].sort((a, b) => {
    if (mode === "manual") {
      const ra = ranks.get(a.id), rb = ranks.get(b.id);
      if (ra !== undefined || rb !== undefined) return (ra ?? -1) - (rb ?? -1);
    }
    if (mode === "recent") {
      const recent = (b.lastUsedAt || "").localeCompare(a.lastUsedAt || "");
      if (recent) return recent;
    }
    if (mode === "useCount" && a.useCount !== b.useCount) return b.useCount - a.useCount;
    return b.updatedAt.localeCompare(a.updatedAt) || a.name.localeCompare(b.name);
  });
}

export function recordPromptUse(prompt: Snippet, at = new Date().toISOString()): Snippet {
  return { ...prompt, useCount: (prompt.useCount || 0) + 1, lastUsedAt: at };
}

export function uniquePromptName(name: string, names: Set<string>): string {
  let next = name, number = 2;
  while (names.has(next.toLocaleLowerCase())) next = `${name} (${number++})`;
  names.add(next.toLocaleLowerCase());
  return next;
}

export interface PromptImportPlan { additions: PromptInput[]; conflicts: PromptInput[]; duplicates: number; invalid: number }
const fingerprint = (prompt: Pick<Snippet, "name" | "content">) => JSON.stringify([prompt.name.trim().toLocaleLowerCase(), prompt.content]);

export function preparePromptImport(raw: string, existing: Snippet[]): PromptImportPlan {
  const parsed: unknown = JSON.parse(raw);
  const list = Array.isArray(parsed) ? parsed : parsed && typeof parsed === "object" ? (parsed as Record<string, unknown>).snippets : null;
  if (!Array.isArray(list) || !list.length) throw new Error("INVALID_PROMPTS");
  const seen = new Set(existing.map(fingerprint));
  const names = new Set(existing.map(prompt => prompt.name.toLocaleLowerCase()));
  const plan: PromptImportPlan = { additions: [], conflicts: [], duplicates: 0, invalid: 0 };
  for (const value of list) {
    if (!value || typeof value !== "object" || typeof value.name !== "string" || !value.name.trim() || typeof value.content !== "string" || !value.content.trim()) {
      plan.invalid++; continue;
    }
    const prompt: PromptInput = {
      name: value.name.trim(), content: value.content, tags: mergePromptTags(typeof value.tags === "string" ? value.tags : "", typeof value.scenario === "string" ? value.scenario : undefined),
      params: parseParamNames("", value.content).join(", "), kind: "prompt",
      scenario: "general",
      favorite: value.favorite === true,
      lastUsedAt: typeof value.lastUsedAt === "string" && Number.isFinite(Date.parse(value.lastUsedAt)) ? value.lastUsedAt : undefined,
      useCount: typeof value.useCount === "number" && Number.isSafeInteger(value.useCount) && value.useCount >= 0 ? value.useCount : 0,
    };
    if (seen.has(fingerprint(prompt))) { plan.duplicates++; continue; }
    seen.add(fingerprint(prompt));
    if (names.has(prompt.name.toLocaleLowerCase())) plan.conflicts.push(prompt);
    else { names.add(prompt.name.toLocaleLowerCase()); plan.additions.push(prompt); }
  }
  return plan;
}

export function resolvePromptImport(plan: PromptImportPlan, conflictMode: "rename" | "skip", existing: Snippet[]): PromptInput[] {
  const names = new Set([...existing, ...plan.additions].map(prompt => prompt.name.toLocaleLowerCase()));
  return [...plan.additions, ...(conflictMode === "skip" ? [] : plan.conflicts.map(prompt => ({ ...prompt, name: uniquePromptName(prompt.name, names) })))];
}

/** Additive export keeps v3 consumers working and contains only explicitly saved templates. */
export function exportPrompts(prompts: Snippet[], appVersion: string) {
  return JSON.stringify({ app: "ai-workbench", kind: "snippets", version: 3, appVersion, exportedAt: new Date().toISOString(),
    snippets: prompts.map(({ name, content, tags, params, scenario, favorite, lastUsedAt, useCount }) =>
      ({ name, content, tags: mergePromptTags(tags, scenario), params, scenario: "general", favorite: !!favorite, lastUsedAt, useCount, kind: "prompt" })) }, null, 2);
}
