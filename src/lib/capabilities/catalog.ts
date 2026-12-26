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
  for (const skill of snapshot.skillPackages || []) {
    const key = `skill:${skill.id}`;
    rows.push({ key, id: skill.id, kind: "skill", name: skill.name, description: skill.description,
      source: "package", status: !skill.enabled ? "disabled" : skill.missing ? "missing" : "available",
      usage: snapshot.usages[key] || [], capabilities: skill.entries.map(entry => entry.label || entry.id), packageSkill: skill });
  }
  for (const connector of snapshot.workspace.connectors) {
    const c = connector.config;
    let complete: boolean;
    let capabilities: string[];
    let environment: string | undefined = c.env;
    switch (connector.kind) {
      case "skywalking":
        environment = c.env || "legacy";
        complete = Boolean(c.addr?.trim()); capabilities = ["logs", "trace", "metrics"]; break;
      case "wecom-business":
        complete = Boolean(c.corpId?.trim() && c.corpSecret?.trim()); capabilities = ["documents", "calendar", "sheets"]; break;
      case "b1-test": {
        const evidenceMode = c.evidenceMode || "auto";
        const evidenceConfigured = evidenceMode === "local"
          ? c.preflightUrl?.trim() && c.taskUrl?.trim()
          : evidenceMode === "auto"
            ? (c.evidenceUrl?.trim() || c.preflightUrl?.trim() && c.taskUrl?.trim())
            : c.evidenceUrl?.trim();
        complete = Boolean(c.addr?.trim() && c.resourceHost?.trim() && evidenceConfigured && c.operators?.length);
        environment = "test"; capabilities = ["b1-test"]; break;
      }
      case "b1-production": {
        const evidenceMode = c.evidenceMode || "auto";
        const evidenceConfigured = evidenceMode === "local"
          ? c.productionEvidenceUrl?.trim() && c.verificationUrl?.trim()
          : evidenceMode === "auto"
            ? (c.evidenceUrl?.trim() || c.productionEvidenceUrl?.trim() && c.verificationUrl?.trim())
            : c.evidenceUrl?.trim();
        complete = Boolean(c.addr?.trim() && evidenceConfigured && c.operators?.length);
        environment = "prod"; capabilities = c.sendEnabled ? ["b1-preview", "b1-send"] : ["b1-preview"]; break;
      }
      default:
        complete = Boolean(c.url?.trim()); capabilities = [c.service || "wecom"];
    }
    rows.push({ key: `connector:${connector.id}`, id: connector.id, kind: "connector", name: connector.name, description: connector.kind,
      source: connector.kind, environment, status: connector.enabled === false || c.enabled === false ? "disabled" : complete ? "configured" : "incomplete", usage: snapshot.usages[`connector:${connector.id}`] || [], capabilities, connector });
  }
  for (const mcp of snapshot.mcpServers) rows.push({ key: `mcp:${mcp.id}`, id: mcp.id, kind: "mcp", name: mcp.name, description: mcp.command,
    source: "stdio", status: mcp.enabled ? "unverified" : "disabled", usage: snapshot.usages[`mcp:${mcp.id}`] || [], capabilities: [], mcp });
  for (const row of rows) {
    const resource = row.skill || row.connector || row.mcp;
    const fingerprint = row.packageSkill?.version || resourceFingerprint(resource);
    const check = snapshot.checks.find(check => check.kind === row.kind && check.id === row.id && check.fingerprint === fingerprint);
    if (check) {
      row.check = check;
      if (row.status !== "disabled" && row.status !== "missing") {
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
