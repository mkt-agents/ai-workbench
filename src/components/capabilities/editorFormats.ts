import type { ImSkill } from "../../lib/im/types";

export type CapabilityImportError = "skillFrontmatter" | "mcpJson" | "mcpEntries" | "mcpEnvironment" | "mcpTransport" | "mcpArguments" | "mcpFields";
export class CapabilityFormatError extends Error {
  constructor(public readonly code: CapabilityImportError) { super(code); }
}

/** Read the portable SKILL.md fields supported by this application's skill model. */
export function parseSkillMarkdown(markdown: string): ImSkill {
  const text = markdown.replace(/^\uFEFF/, "");
  const match = /^---\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)/.exec(text);
  if (!match) throw new CapabilityFormatError("skillFrontmatter");
  const lines = match[1].split(/\r?\n/);
  const scalar = (raw: string) => {
    const value = raw.trim();
    if (value.startsWith('"')) {
      try { return String(JSON.parse(value)); } catch { throw new CapabilityFormatError("skillFrontmatter"); }
    }
    if (value.startsWith("'")) {
      if (!value.endsWith("'")) throw new CapabilityFormatError("skillFrontmatter");
      return value.slice(1, -1).replace(/''/g, "'");
    }
    return value.replace(/\s+#.*$/, "");
  };
  const read = (key: string) => {
    const index = lines.findIndex(line => line.startsWith(`${key}:`));
    if (index < 0) return "";
    const raw = lines[index].slice(key.length + 1).trim();
    if (/^[>|][-+]?$/.test(raw)) {
      const body: string[] = [];
      for (let n = index + 1; n < lines.length && (/^\s/.test(lines[n]) || !lines[n]); n += 1) body.push(lines[n].replace(/^\s{1,2}/, ""));
      return body.join(raw.startsWith(">") ? " " : "\n").trim();
    }
    return scalar(raw);
  };
  const name = read("name"), description = read("description");
  if (!name || !description) throw new CapabilityFormatError("skillFrontmatter");
  const allowedIndex = lines.findIndex(line => line.startsWith("allowed-tools:"));
  let allowed = read("allowed-tools");
  if (!allowed && allowedIndex >= 0) {
    const list: string[] = [];
    for (let n = allowedIndex + 1; n < lines.length && /^\s/.test(lines[n]); n += 1) {
      const item = /^\s+-\s+(.*)$/.exec(lines[n]);
      if (item) list.push(scalar(item[1]));
    }
    allowed = list.join(", ");
  }
  const allowedTools = allowed.replace(/^\[|\]$/g, "").split(/[,\s]+/).map(tool => tool.replace(/^['"]|['"]$/g, "")).filter(Boolean);
  return { name, description, body: text.slice(match[0].length).replace(/^\r?\n/, ""), source: "custom", enabled: true, allowedTools };
}

export function formatSkillMarkdown(skill: ImSkill): string {
  return `---\nname: ${JSON.stringify(skill.name)}\ndescription: ${JSON.stringify(skill.description)}\n${skill.allowedTools?.length ? `allowed-tools: ${JSON.stringify(skill.allowedTools)}\n` : ""}---\n\n${skill.body}`;
}

export interface ImportedMcpServer { name: string; command: string; args: string }
const objectValue = (value: unknown): value is Record<string, unknown> => !!value && typeof value === "object" && !Array.isArray(value);

/** The backend's split_args understands adjacent single/double quoted fragments; backslashes stay literal. */
export function formatMcpArguments(args: string[]): string {
  return args.map(arg => `'${arg.replace(/'/g, "'\"'\"'")}'`).join(" ");
}

export function parseMcpServersJson(text: string): ImportedMcpServer[] {
  let parsed: unknown;
  try { parsed = JSON.parse(text.replace(/^\uFEFF/, "")); } catch { throw new CapabilityFormatError("mcpJson"); }
  if (!objectValue(parsed) || !objectValue(parsed.mcpServers) || !Object.keys(parsed.mcpServers).length) throw new CapabilityFormatError("mcpEntries");
  return Object.entries(parsed.mcpServers).map(([name, value]) => {
    if (!objectValue(value)) throw new CapabilityFormatError("mcpEntries");
    if ("env" in value || "envFile" in value) throw new CapabilityFormatError("mcpEnvironment");
    if ((value.type !== undefined && value.type !== "stdio") || (value.transport !== undefined && value.transport !== "stdio") || "url" in value) throw new CapabilityFormatError("mcpTransport");
    if (Object.keys(value).some(key => !["command", "args", "type", "transport"].includes(key))) throw new CapabilityFormatError("mcpFields");
    if (!name.trim() || typeof value.command !== "string" || !value.command.trim()) throw new CapabilityFormatError("mcpEntries");
    if (value.args !== undefined && (!Array.isArray(value.args) || value.args.some(arg => typeof arg !== "string"))) throw new CapabilityFormatError("mcpArguments");
    return { name, command: value.command, args: formatMcpArguments((value.args || []) as string[]) };
  });
}

export function uniqueSkillName(name: string, names: string[]): string {
  const base = `${name.slice(0, 65)}-custom`;
  let candidate = base;
  for (let suffix = 2; names.includes(candidate); suffix += 1) candidate = `${base}-${suffix}`;
  return candidate;
}
