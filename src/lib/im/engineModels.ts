import type { DshModelCatalog, DshModelCapabilities, DshModelGroup, DshModelOption } from "../../core/types";

export function friendlyDshModel(value: string): string {
  try {
    const parsed: unknown = JSON.parse(value);
    if (Array.isArray(parsed) && parsed.length === 2 && parsed.every(part => typeof part === "string" && part.trim())) return `${parsed[1]} · ${parsed[0]}`;
  } catch { /* Opaque ACP identifiers are valid and are retained verbatim. */ }
  return value;
}

function parseModelTuple(value: string): [string, string] | null {
  try {
    const parsed: unknown = JSON.parse(value.trim());
    if (!Array.isArray(parsed) || parsed.length !== 2) return null;
    const [provider, model] = parsed;
    if (typeof provider !== "string" || typeof model !== "string") return null;
    const left = provider.trim();
    const right = model.trim();
    return left && right ? [left, right] : null;
  } catch {
    return null;
  }
}

function providerRelated(left: string, right: string): boolean {
  const a = left.toLowerCase();
  const b = right.toLowerCase();
  return !!a && !!b && (a === b || a.startsWith(b) || b.startsWith(a));
}

function providerMatches(requested: string, optionProvider: string, groupId: string, groupName: string): boolean {
  return providerRelated(requested, optionProvider)
    || providerRelated(requested, groupId)
    || groupName.toLowerCase().startsWith(requested.toLowerCase());
}

function catalogOptions(catalog: DshModelCatalog): Array<{ group: DshModelGroup; option: DshModelOption }> {
  return catalog.groups.flatMap(group => group.options.map(option => ({ group, option })));
}

/** Mirror Rust `resolve_catalog_model`: exact value, else unique provider/model alias. */
export function resolveCatalogModel(catalog: DshModelCatalog, requested: string): string | null {
  const value = requested.trim();
  if (!value) return null;
  if (catalogOptions(catalog).some(({ option }) => option.value === value)) return value;
  const tuple = parseModelTuple(value);
  if (!tuple) return null;
  const [provider, modelId] = tuple;
  const related: string[] = [];
  const sameModel: string[] = [];
  for (const { group, option } of catalogOptions(catalog)) {
    const parsed = parseModelTuple(option.value);
    if (!parsed || parsed[1] !== modelId) continue;
    if (!sameModel.includes(option.value)) sameModel.push(option.value);
    if (providerMatches(provider, parsed[0], group.group, group.name) && !related.includes(option.value)) {
      related.push(option.value);
    }
  }
  if (related.length === 1) return related[0];
  if (related.length > 1) return null;
  if (sameModel.length === 1) return sameModel[0];
  return null;
}

export function dshModelName(value: string, catalog: DshModelCatalog | null): string {
  const resolved = catalog ? resolveCatalogModel(catalog, value) || value : value;
  return catalog?.groups.flatMap(group => group.options).find(option => option.value === resolved)?.name || friendlyDshModel(value);
}
export function selectedDshModel(catalog: DshModelCatalog | null, requested: string): string {
  if (requested) return requested;
  const available=catalog?.groups.flatMap(group=>group.options) || [];
  return available.some(option=>option.value===catalog?.current) ? catalog!.current : available[0]?.value || "";
}
export function dshModelAvailable(catalog: DshModelCatalog, requested: string): boolean {
  const value = selectedDshModel(catalog, requested);
  if (!value) return true;
  return resolveCatalogModel(catalog, value) !== null;
}
export function dshEffortOptions(model: string, capabilities: DshModelCapabilities | null): DshModelOption[] {
  return capabilities?.model === model && capabilities.status === "supported" ? capabilities.effort?.options || [] : [];
}
export function dshEffortValid(model: string, value: string, capabilities: DshModelCapabilities | null): boolean {
  if (!value || !capabilities || capabilities.model !== model || capabilities.status === "unknown") return true;
  return dshEffortOptions(model, capabilities).some(option => option.value === value);
}
