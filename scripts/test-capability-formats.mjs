import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { transformSync } from "esbuild";

const require = createRequire(import.meta.url);
const source = readFileSync(new URL("../src/components/capabilities/editorFormats.ts", import.meta.url), "utf8");
const { code } = transformSync(source, { loader: "ts", format: "cjs" });
const module = { exports: {} };
new Function("module", "exports", "require", code)(module, module.exports, require);
const { parseSkillMarkdown, formatSkillMarkdown, parseMcpServersJson, uniqueSkillName } = module.exports;

const skill = { name: "file-review", description: 'Review: "quoted"', body: "# Instructions\n\nRead everything.", source: "custom", enabled: true, allowedTools: ["read_file", "grep"] };
assert.deepEqual(parseSkillMarkdown(formatSkillMarkdown(skill)), skill);

const folded = "---\nname: folded\ndescription: >\n  Read files\n  carefully\nallowed-tools:\n  - read_file\n  - grep\n---\n\nbody";
assert.equal(parseSkillMarkdown(folded).description, "Read files carefully");
assert.deepEqual(parseSkillMarkdown(folded).allowedTools, ["read_file", "grep"]);
assert.equal(parseSkillMarkdown("\uFEFF---\r\nname: quoted\r\ndescription: 'It''s a review'\r\n---\r\nbody").description, "It's a review");
assert.throws(() => parseSkillMarkdown("body only"), error => error.code === "skillFrontmatter");
assert.throws(() => parseSkillMarkdown("---\nname: missing-description\n---\nbody"), error => error.code === "skillFrontmatter");
assert.equal(parseSkillMarkdown(formatSkillMarkdown({ ...skill, source: "builtin", path: "D:/protected/SKILL.md" })).source, "custom");
assert.equal(parseSkillMarkdown(formatSkillMarkdown({ ...skill, source: "project", path: "D:/repo/.ai-workbench/skills/a/SKILL.md" })).path, undefined);
assert.equal(uniqueSkillName("review", ["review-custom", "review-custom-2"]), "review-custom-3");
assert.ok(uniqueSkillName("a".repeat(80), []).length <= 80);

for (const [config, errorCode] of [
  [{ command: "node", env: {} }, "mcpEnvironment"],
  [{ command: "node", envFile: ".env" }, "mcpEnvironment"],
  [{ command: "node", type: "sse" }, "mcpTransport"],
  [{ command: "node", transport: "http" }, "mcpTransport"],
  [{ command: "node", url: "https://example.com" }, "mcpTransport"],
  [{ command: "node", args: "a b" }, "mcpArguments"],
  [{ command: "node", args: ["a", 2] }, "mcpArguments"],
  [{ command: "node", cwd: "x" }, "mcpFields"],
  [{ command: "" }, "mcpEntries"],
]) {
  assert.throws(() => parseMcpServersJson(JSON.stringify({ mcpServers: { test: config } })), error => error.code === errorCode);
}
assert.throws(() => parseMcpServersJson("{invalid"), error => error.code === "mcpJson");
assert.throws(() => parseMcpServersJson('{"mcpServers":{}}'), error => error.code === "mcpEntries");

// Mirrors Rust mcp::split_args: adjacent single/double fragments, with literal backslashes.
function splitArguments(raw) {
  const out = [];
  let current = "", quote = null, hasValue = false;
  for (const character of raw) {
    if (quote && character === quote) { quote = null; hasValue = true; }
    else if (quote) current += character;
    else if (character === '"' || character === "'") { quote = character; hasValue = true; }
    else if (/\s/.test(character)) {
      if (hasValue || current) { out.push(current); current = ""; hasValue = false; }
    } else current += character;
  }
  if (hasValue || current) out.push(current);
  return out;
}
const args = ["-y", "D:\\my work", "single'quote", 'double"quote', `both'"quotes`, "", "plain", "line\nbreak"];
const imported = parseMcpServersJson(JSON.stringify({ mcpServers: { first: { command: "node", args, type: "stdio" }, second: { command: "npx" } } }));
assert.deepEqual(imported.map(server => server.name), ["first", "second"]);
assert.deepEqual(splitArguments(imported[0].args), args);
assert.equal(imported[1].args, "");
assert.throws(() => parseMcpServersJson(JSON.stringify({ mcpServers: { valid: { command: "node" }, invalid: { command: "node", env: { TOKEN: "never-drop" } } } })), error => error.code === "mcpEnvironment");

console.log("Capability formats: SKILL.md roundtrip and source isolation, unique names, MCP field validation and Windows argument quoting passed");
