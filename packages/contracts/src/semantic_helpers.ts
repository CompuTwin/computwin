// Internal record view only: every caller first validates the complete schema.
// It keeps cross-schema invariants separate from generated structural unions.
export type RecordValue = Record<string, any>;
/** Trusted runtime resource policy; the advertised page ceiling binds only when enforced. */
export type ResourcePolicy = "enforced" | "report_only";
export interface SemanticContext { request?: RecordValue; limits?: RecordValue; resourcePolicy?: ResourcePolicy }
export const records = (value: unknown): RecordValue[] => value as RecordValue[];
export const own = (value: RecordValue, key: string): boolean => Object.hasOwn(value, key);

export function utf8Compare(a: string, b: string): number {
  const left = new TextEncoder().encode(a), right = new TextEncoder().encode(b);
  for (let i = 0; i < Math.min(left.length, right.length); i += 1) {
    if (left[i] !== right[i]) return left[i]! - right[i]!;
  }
  return left.length - right.length;
}

export function canonical(value: any): string {
  if (value === undefined) return "null";
  if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`;
  if (value !== null && typeof value === "object") {
    return `{${Object.keys(value).sort(utf8Compare).map(key => `${JSON.stringify(key)}:${canonical(value[key])}`).join(",")}}`;
  }
  return JSON.stringify(value);
}

export const equal = (a: unknown, b: unknown): boolean => canonical(a) === canonical(b);
export const unique = (items: readonly unknown[]): boolean => new Set(items.map(canonical)).size === items.length;
export const sameSet = (a: readonly unknown[], b: readonly unknown[]): boolean => equal([...new Set(a)].sort(), [...new Set(b)].sort());

export function identity(entity: RecordValue): RecordValue {
  const fields: Record<string, string[]> = {
    device: ["path"], panel: ["path"], rack_equipment: ["path"], rack: ["path"], panel_port: ["panel_path", "bank", "path"], fabric_port: ["device_path", "bank", "path"],
    internal_component: ["owner_path", "component_id"], internal_port: ["owner_path", "component_id", "port"],
    cable: ["id"], service_resource: ["id"], reachability_domain: ["name"],
  };
  const result: RecordValue = { kind: entity.kind };
  for (const field of fields[entity.kind]!) result[field] = entity[field];
  if (entity.kind === "service_resource") {
    result.scope = { kind: entity.scope.kind };
    if (entity.scope.kind === "internal") result.scope.owner_path = entity.scope.owner_path;
  }
  return result;
}
