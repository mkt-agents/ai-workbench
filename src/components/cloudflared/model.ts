import type { CloudflaredNamedProfile } from "../../core/types";

export type TunnelStatus = {
  id: string;
  running: boolean;
  pid?: number | null;
  localUrl?: string | null;
  publicUrl?: string | null;
  mode?: string | null;
  profileId?: string | null;
  logId?: string | null;
};

export type LogEntry = { id: string; tag: string; line: string; at: number };

export type TunnelFailure =
  | "rateLimited"
  | "quickProvisioning"
  | "invalidToken"
  | "missingIngress"
  | "missingCredentials";

export function classifyTunnelFailure(line: string): TunnelFailure | null {
  const lower = line.toLowerCase();
  if (
    /error code:\s*1015\b/.test(lower) ||
    lower.includes("429 too many requests") ||
    /http(?:\s+status)?\s+429\b/.test(lower)
  )
    return "rateLimited";
  if (lower.includes("failed to parse quick tunnel id")) return "quickProvisioning";
  if (lower.includes("invalid tunnel token") || lower.includes("token is not valid"))
    return "invalidToken";
  if (lower.includes("the last ingress rule must match all urls")) return "missingIngress";
  if (
    lower.includes("credentials file") &&
    (lower.includes("not found") || lower.includes("no such file"))
  )
    return "missingCredentials";
  return null;
}

export function normalizePublicHost(hostname: string): string {
  return hostname
    .trim()
    .replace(/^https?:\/\//i, "")
    .replace(/\/$/, "")
    .toLowerCase();
}

export function buildLocalUrl(input: string): string {
  const trimmed = input.trim();
  if (!trimmed) return "";
  if (/^https?:\/\//i.test(trimmed)) return trimmed;
  if (/^\d+$/.test(trimmed)) return `http://localhost:${trimmed}`;
  // Preserve explicit schemes so unsupported protocols fail validation.
  if (/^[a-z][a-z\d+.-]*:\/\//i.test(trimmed)) return trimmed;
  return `http://${trimmed}`;
}

export function validLocalUrl(input: string): boolean {
  try {
    const url = new URL(buildLocalUrl(input));
    return (
      ["http:", "https:"].includes(url.protocol) &&
      !!url.hostname &&
      url.port !== "0" &&
      !url.username &&
      !url.password
    );
  } catch {
    return false;
  }
}

export function findNamedTunnel(
  profile: CloudflaredNamedProfile,
  tunnels: TunnelStatus[],
): TunnelStatus | undefined {
  return tunnels.find(
    (tunnel) =>
      tunnel.running && tunnel.mode === "named" && (tunnel.profileId || tunnel.id) === profile.id,
  );
}

export function formatLogLine(entry: LogEntry): string {
  return entry.tag ? `[${entry.tag}] ${entry.line}` : entry.line;
}
