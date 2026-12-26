import type { CapabilityKind } from "./types";
export type NewWorkflowConnectorKind = "skywalking" | "b1-test" | "b1-production";
export interface CapabilityLocation { kind?: CapabilityKind; id?: string; guide?: "reverse-doc"; tool?: string; workspacePath?: string; view?: "resources" | "grants" | "b1-binding"; action?: "skill" | "import-skill" | "import-package" | "connector" | "mcp"; connectorKind?: NewWorkflowConnectorKind; returnTo?: string }
let leaveGuard: (() => Promise<boolean>) | null = null;
export function registerCapabilityLeaveGuard(guard: () => Promise<boolean>) { leaveGuard = guard; return () => { if (leaveGuard === guard) leaveGuard = null; }; }
export async function allowCapabilityNavigation() { return !leaveGuard || await leaveGuard(); }
export function canonicalCapabilityRoute(route: string): string {
  const normalized=route.replace(/^#?\/?/, "");
  const [path, raw=""]=normalized.split("?");
  const query=new URLSearchParams(raw);
  if (path === "capability-center" && query.get("kind") === "builtin" && (!query.has("id") || query.get("id") === "reverse-doc")) {
    query.delete("kind"); query.delete("id"); query.set("guide", "reverse-doc");
    return `capability-center?${query}`;
  }
  if(path==="im-bots"){
    const view=query.get("view") || query.get("tab");
    if(["skills","connectors","mcp"].includes(view || "")) {
      const next=new URLSearchParams();
      if(view==="mcp")next.set("view","grants");else next.set("kind",view==="skills"?"skill":"connector");
      next.set("returnTo","im-bots");return `capability-center?${next}`;
    }
  }
  if(path==="settings/tianji" && query.get("section")==="mcp")return "capability-center?kind=mcp&returnTo=settings%2Ftianji";
  return normalized;
}
export function navigateCapabilityRoute(route: string) { window.location.hash = route.replace(/^#?\/?/, ""); }
export function openCapabilityCenter(location: CapabilityLocation = {}) {
  const returnTo = location.returnTo || window.location.hash.replace(/^#\/?/, "");
  const query = new URLSearchParams();
  for (const [key, value] of Object.entries({ ...location, returnTo })) if (value) query.set(key, value);
  navigateCapabilityRoute(`capability-center${query.size ? `?${query}` : ""}`);
}
export function readCapabilityLocation(): CapabilityLocation {
  const query = new URLSearchParams(canonicalCapabilityRoute(window.location.hash).split("?")[1] || "");
  const location = Object.fromEntries([...query].filter(([key]) => ["kind", "id", "guide", "tool", "workspacePath", "view", "action", "returnTo"].includes(key))) as CapabilityLocation;
  const connectorKind = query.get("connectorKind");
  if (location.action === "connector" && (connectorKind === "skywalking" || connectorKind === "b1-test" || connectorKind === "b1-production")) location.connectorKind = connectorKind;
  return location;
}
