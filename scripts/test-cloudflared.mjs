import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { transformSync } from "esbuild";

const { code } = transformSync(
  readFileSync(new URL("../src/components/cloudflared/model.ts", import.meta.url), "utf8"),
  { loader: "ts", format: "cjs" },
);
const module = { exports: {} };
new Function("module", "exports", code)(module, module.exports);
const { buildLocalUrl, validLocalUrl, normalizePublicHost, findNamedTunnel } = module.exports;

assert.equal(
  typeof module.exports.classifyTunnelFailure,
  "function",
  "Startup failures need a specific diagnosis before the generic process-exit hint",
);
const { classifyTunnelFailure } = module.exports;
for (const line of [
  "ERR Error unmarshaling QuickTunnel response: error code: 1015",
  'error="invalid character \'e\' looking for beginning of value" status_code="429 Too Many Requests"',
  "HTTP status 429: Too Many Requests",
])
  assert.equal(classifyTunnelFailure(line), "rateLimited", line);
assert.equal(classifyTunnelFailure("ERR Invalid Tunnel token provided"), "invalidToken");
assert.equal(classifyTunnelFailure("The last ingress rule must match all URLs"), "missingIngress");
assert.equal(classifyTunnelFailure("credentials file not found"), "missingCredentials");
assert.equal(
  classifyTunnelFailure("failed to parse quick Tunnel ID: invalid UUID length: 0"),
  "quickProvisioning",
);
assert.equal(classifyTunnelFailure("INF Registered tunnel connection connIndex=0"), null);
assert.equal(
  classifyTunnelFailure("INF local URL http://localhost:1015"),
  null,
  "Port 1015 is not an error code",
);
assert.equal(
  classifyTunnelFailure("INF local URL http://localhost:429"),
  null,
  "Port 429 is not an HTTP status",
);
assert.equal(
  classifyTunnelFailure("failed to unmarshal quick Tunnel: invalid character"),
  null,
  "JSON errors alone do not prove rate limiting",
);

assert.equal(buildLocalUrl(" 3000 "), "http://localhost:3000");
assert.equal(buildLocalUrl("127.0.0.1:8080"), "http://127.0.0.1:8080");
assert.equal(normalizePublicHost(" HTTPS://DEV.Example.com/ "), "dev.example.com");
for (const input of [
  "3000",
  "http://localhost:5173/path",
  "https://127.0.0.1:8443",
  "http://[::1]:8080",
])
  assert.equal(validLocalUrl(input), true, input);
for (const input of [
  "",
  "0",
  "65536",
  "http://localhost:70000",
  "ftp://localhost:3000",
  "https://user:password@localhost:3000",
])
  assert.equal(validLocalUrl(input), false, input);

const first = {
  id: "first",
  hostname: "one.example.com",
  authMode: "config",
  configPath: "C:\\Users\\demo\\config.yml",
};
const second = {
  id: "second",
  hostname: "two.example.com",
  authMode: "config",
  configPath: "c:/Users/demo/config.yml",
};
const token = { id: "token", hostname: "token.example.com", authMode: "token", token: "secret" };
const connector = {
  id: "first",
  profileId: "first",
  running: true,
  mode: "named",
  publicUrl: "https://one.example.com",
};
assert.equal(findNamedTunnel(first, [connector])?.id, "first");
assert.equal(
  findNamedTunnel(second, [connector]),
  undefined,
  "A shared file is not evidence that the hostname is enabled",
);
assert.equal(findNamedTunnel(token, [connector]), undefined);
assert.equal(findNamedTunnel(first, [{ ...connector, running: false }]), undefined);
assert.equal(findNamedTunnel(first, [{ ...connector, mode: "quick" }]), undefined);
const own = { ...connector, id: "second", profileId: "second", pid: 1200 };
assert.equal(
  findNamedTunnel(second, [connector, own])?.id,
  "second",
  "Two domains can be enabled on one process",
);
assert.equal(
  findNamedTunnel(first, [own]),
  undefined,
  "Disabling one host leaves the other enabled",
);
console.log(
  "cloudflared model: URL validation, startup diagnostics, and independent domain statuses passed",
);
