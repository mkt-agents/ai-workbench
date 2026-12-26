import type { ImConnector } from "../im/types";

const WORKFLOWS = {
  "pmys-skywalking-logs": { key: "logs", kind: "skywalking" },
  "steel-b1-e2e-test": { key: "test", kind: "b1-test" },
  "steel-b1-prod-compensation": { key: "production", kind: "b1-production" },
} as const;

export function packageConnectorRequirement(name: string) {
  if (Object.prototype.hasOwnProperty.call(WORKFLOWS, name)) return WORKFLOWS[name as keyof typeof WORKFLOWS];
}

export function matchesPackageConnector(kind: ImConnector["kind"], connector: ImConnector): boolean {
  return connector.kind === kind && (kind !== "skywalking" || connector.config.env === "test" || connector.config.env === "prod");
}
