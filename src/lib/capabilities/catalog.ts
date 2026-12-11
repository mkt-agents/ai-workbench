import type { ImSkill } from "../im/types";
import type { CapabilityResourceSummary, CapabilitySnapshot } from "./types";

/** Shared with the backend check record: exclude mutable verification metadata. */
export function resourceFingerprint(value: unknown): string {
  const sort = (input: unknown): unknown => Array.isArray(input) ? input.map(sort) : input && typeof input === "object"
    ? Object.fromEntries(Object.entries(input).filter(([key]) => !["createdAt", "updatedAt"].includes(key)).sort(([a], [b]) => a.localeCompare(b)).map(([key, item]) => [key, sort(item)])) : input;
  return JSON.stringify(sort(value));
}
function projectRoot(skill: ImSkill): string | undefined {
  if (skill.source !== "project" || !skill.path) return undefined;
  const path = skill.path.replace(/\\/g, "/");
  const end = path.toLowerCase().indexOf("/.ai-workbench/skills/");
  return end >= 0 ? path.slice(0, end) : undefined;
}
const normalized = (path: string) => path.replace(/\\/g, "/").replace(/\/$/, "").toLowerCase();

export function buildCapabilityCatalog(snapshot: CapabilitySnapshot): CapabilityResourceSummary[] {
  const rows: CapabilityResourceSummary[] = [];
  const skills = new Map(snapshot.workspace.skills.map(skill => [skill.name, skill]));
  snapshot.skills.forEach(skill => skills.set(skill.name, { ...skill, enabled: skills.get(skill.name)?.enabled ?? skill.enabled }));
  for (const skill of skills.values()) rows.push({ key: `skill:${skill.name}`, id: skill.name, kind: "skill", name: skill.name, description: skill.description,
    source: skill.source, workspacePath: projectRoot(skill), status: !skill.enabled ? "disabled" : skill.path && snapshot.missingSkillPaths?.includes(skill.path) ? "missing" : "available",
    usage: snapshot.usages[`skill:${skill.name}`] || [], capabilities: skill.allowedTools || [], skill });
  for (const connector of snapshot.workspace.connectors) {
    const c = connector.config;
    const complete = connector.kind === "skywalking" ? Boolean(c.addr?.trim()) : connector.kind === "wecom-business" ? Boolean(c.corpId?.trim() && c.corpSecret?.trim()) : Boolean(c.url?.trim());
    rows.push({ key: `connector:${connector.id}`, id: connector.id, kind: "connector", name: connector.name, description: connector.kind,
      source: connector.kind, environment: c.env, status: complete ? "configured" : "incomplete", usage: snapshot.usages[`connector:${connector.id}`] || [],
      capabilities: connector.kind === "skywalking" ? ["logs", "trace", "metrics"] : connector.kind === "wecom-business" ? ["documents", "calendar", "sheets"] : [c.service || "wecom"], connector });
  }
  for (const mcp of snapshot.mcpServers) rows.push({ key: `mcp:${mcp.id}`, id: mcp.id, kind: "mcp", name: mcp.name, description: mcp.command,
    source: "stdio", status: mcp.enabled ? "unverified" : "disabled", usage: snapshot.usages[`mcp:${mcp.id}`] || [], capabilities: [], mcp });
  for (const row of rows) {
    const resource = row.skill || row.connector || row.mcp;
    const check = snapshot.checks.find(check => check.kind === row.kind && check.id === row.id && check.fingerprint === resourceFingerprint(resource));
    if (check) {
      row.check = check;
      if (row.status !== "disabled") {
        if (!check.ok) row.status = "failed";
        else if (row.kind === "mcp") row.status = "verified";
      }
      row.capabilities = [...new Set([...row.capabilities, ...check.tools.map(tool => tool.name)])];
    }
  }
  return rows;
}

export interface CapabilityFilters { query?: string; kind?: string; source?: string; status?: string; workspacePath?: string }
export function filterCapabilityResources(resources: CapabilityResourceSummary[], filters: CapabilityFilters): CapabilityResourceSummary[] {
  const terms = filters.query?.trim().toLowerCase().split(/\s+/).filter(Boolean) || [];
  return resources.filter(row => (!filters.kind || filters.kind === "all" || row.kind === filters.kind)
    && (!filters.source || filters.source === "all" || row.source === filters.source)
    && (!filters.status || filters.status === "all" || row.status === filters.status)
    && (!filters.workspacePath || filters.workspacePath === "all" || row.kind !== "skill" || row.source !== "project" || row.workspacePath && normalized(row.workspacePath) === normalized(filters.workspacePath))
    && terms.every(term => `${row.name} ${row.description} ${row.capabilities.join(" ")} ${row.environment || ""}`.toLowerCase().includes(term)));
}
