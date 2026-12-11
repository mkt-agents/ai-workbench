import type { DshModelCatalog, DshModelCapabilities, DshModelOption } from "../../core/types";

export function friendlyDshModel(value: string): string {
  try {
    const parsed: unknown = JSON.parse(value);
    if (Array.isArray(parsed) && parsed.length === 2 && parsed.every(part => typeof part === "string" && part.trim())) return `${parsed[1]} · ${parsed[0]}`;
  } catch { /* Opaque ACP identifiers are valid and are retained verbatim. */ }
  return value;
}
export function dshModelName(value: string, catalog: DshModelCatalog | null): string {
  return catalog?.groups.flatMap(group => group.options).find(option => option.value === value)?.name || friendlyDshModel(value);
}
export function selectedDshModel(catalog: DshModelCatalog | null, requested: string): string {
  if (requested) return requested;
  const available=catalog?.groups.flatMap(group=>group.options) || [];
  return available.some(option=>option.value===catalog?.current) ? catalog!.current : available[0]?.value || "";
}
export function dshModelAvailable(catalog: DshModelCatalog, requested: string): boolean {
  const value = selectedDshModel(catalog, requested);
  return !value || catalog.groups.some(group => group.options.some(option => option.value === value));
}
export function dshEffortOptions(model: string, capabilities: DshModelCapabilities | null): DshModelOption[] {
  return capabilities?.model === model && capabilities.status === "supported" ? capabilities.effort?.options || [] : [];
}
export function dshEffortValid(model: string, value: string, capabilities: DshModelCapabilities | null): boolean {
  if (!value || !capabilities || capabilities.model !== model || capabilities.status === "unknown") return true;
  return dshEffortOptions(model, capabilities).some(option => option.value === value);
}
