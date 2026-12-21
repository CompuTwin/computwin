import type { RtEntityEntityRefOutput, RtListComponentsResponse, RtListDependenciesResponse, RtConnectionsResponse, RtValidateResponse } from "./generated.js";
import { canonical, identity, utf8Compare, type RecordValue } from "./semantic_helpers.js";

export interface MachinePageItems {
  components: Extract<RtListComponentsResponse, { status: "ok" }>["items"][number];
  dependencies: Extract<RtListDependenciesResponse, { status: "ok" }>["items"][number];
  connections: Extract<RtConnectionsResponse, { status: "ok" }>["items"][number];
  validate: Extract<RtValidateResponse, { status: "ok" }>["items"][number];
}
export type MachinePageKind = keyof MachinePageItems;
export type MachinePageKey = string | number;

/** Canonical v1 identity of a schema-validated entity, excluding output additions. */
export function machineEntityKey(entity: RtEntityEntityRefOutput): string {
  return canonical(identity(entity));
}

/** Stable ordering key for a schema-validated page item; findings use numeric sequence. */
export function machinePageItemKey<K extends MachinePageKind>(kind: K, item: MachinePageItems[K]): MachinePageKey {
  const value = item as RecordValue;
  if (kind === "components") return canonical(identity(value.entity));
  if (kind === "dependencies") return canonical(value.kind === "directory_entry"
    ? { kind: value.kind, directory_uri: value.directory_uri, name: value.name }
    : { kind: value.kind, uri: value.uri });
  if (kind === "connections") return canonical(value.kind === "fabric_binding"
    ? { kind: value.kind, owner_path: value.owner_path, internal: identity(value.internal), fabric_port: identity(value.fabric_port) }
    : { kind: value.kind, id: value.id, ...(value.kind === "internal_link" ? { owner_path: value.owner_path } : {}) });
  return value.sequence as number;
}

const entityFields: Record<string, string[]> = {
  panel_port: ["panel_path", "bank", "path"], fabric_port: ["device_path", "bank", "path"],
  internal_component: ["owner_path", "component_id"], internal_port: ["owner_path", "component_id", "port"],
  cable: ["id"], service_resource: ["id"], reachability_domain: ["name"],
};
const entityKinds = new Set(["device", "panel", "rack_equipment", "rack", ...Object.keys(entityFields)]);

function byteCompare(a: Uint8Array, b: Uint8Array): number {
  for (let i = 0; i < Math.min(a.length, b.length); i += 1) if (a[i] !== b[i]) return a[i]! - b[i]!;
  return a.length - b.length;
}

function splitIndices(segment: string): [string, string[]] {
  let base = segment;
  const indices: string[] = [];
  while (base.endsWith("]")) {
    const at = base.slice(0, -1).lastIndexOf("[");
    const digits = at >= 0 ? base.slice(at + 1, -1) : "";
    if (at < 0 || !/^[0-9]+$/.test(digits)) break;
    indices.push(digits);
    base = base.slice(0, at);
  }
  return [base, indices.reverse()];
}

function decodedBase(base: string): Uint8Array {
  const data = new TextEncoder().encode(base);
  const out: number[] = [];
  const hex = (b: number) => (b >= 48 && b <= 57) || (b >= 65 && b <= 70) || (b >= 97 && b <= 102);
  for (let at = 0; at < data.length;) {
    if (data[at] === 0x25 && at + 2 < data.length && hex(data[at + 1]!) && hex(data[at + 2]!)) {
      out.push(parseInt(String.fromCharCode(data[at + 1]!, data[at + 2]!), 16));
      at += 3;
    } else { out.push(data[at]!); at += 1; }
  }
  return Uint8Array.from(out);
}

function compareDigits(a: string, b: string): number {
  const x = a.replace(/^0+/, ""), y = b.replace(/^0+/, "");
  return x.length !== y.length ? x.length - y.length : x < y ? -1 : x > y ? 1 : 0;
}

/** Natural path order of one segment (fabric_model::path_order::compare_segments). */
export function compareSegments(a: string, b: string): number {
  const [baseA, indicesA] = splitIndices(a), [baseB, indicesB] = splitIndices(b);
  const base = byteCompare(decodedBase(baseA), decodedBase(baseB));
  if (base !== 0) return base;
  for (let i = 0; i < Math.min(indicesA.length, indicesB.length); i += 1) {
    const order = compareDigits(indicesA[i]!, indicesB[i]!);
    if (order !== 0) return order;
  }
  if (indicesA.length !== indicesB.length) return indicesA.length - indicesB.length;
  return utf8Compare(a, b);
}

/** Natural path order of a hierarchy path (fabric_model::path_order::compare_paths). */
export function comparePaths(a: string, b: string): number {
  const left = a.split("/"), right = b.split("/");
  for (let i = 0; i < Math.min(left.length, right.length); i += 1) {
    const order = compareSegments(left[i]!, right[i]!);
    if (order !== 0) return order;
  }
  return left.length - right.length;
}

/** List order of two canonical entity identities: kind, address fields in natural path order, canonical bytes. */
function compareEntityKeys(left: string, right: string): number {
  const a = JSON.parse(left) as RecordValue, b = JSON.parse(right) as RecordValue;
  const kind = utf8Compare(a.kind, b.kind);
  if (kind !== 0) return kind;
  const text = (v: RecordValue, name: string): string => (typeof v?.[name] === "string" ? v[name] : "");
  if (a.kind === "service_resource") {
    const scope = utf8Compare(text(a.scope, "kind"), text(b.scope, "kind"));
    if (scope !== 0) return scope;
    const owner = comparePaths(text(a.scope, "owner_path"), text(b.scope, "owner_path"));
    if (owner !== 0) return owner;
  }
  for (const field of entityFields[a.kind] ?? ["path"]) {
    const order = comparePaths(text(a, field), text(b, field));
    if (order !== 0) return order;
  }
  return utf8Compare(left, right);
}

function compareRelationValues(a: unknown, b: unknown): number {
  if (typeof a === "string" && typeof b === "string") return comparePaths(a, b);
  if (a !== null && b !== null && typeof a === "object" && typeof b === "object" && !Array.isArray(a) && !Array.isArray(b)) {
    const left = Object.keys(a).sort(utf8Compare), right = Object.keys(b).sort(utf8Compare);
    for (let i = 0; i < Math.min(left.length, right.length); i += 1) {
      const name = utf8Compare(left[i]!, right[i]!);
      if (name !== 0) return name;
      const order = compareRelationValues((a as RecordValue)[left[i]!], (b as RecordValue)[right[i]!]);
      if (order !== 0) return order;
    }
    return left.length - right.length;
  }
  return utf8Compare(JSON.stringify(a), JSON.stringify(b));
}

/** List order of two canonical relation identities: fields in sorted order, strings in natural path order, canonical bytes. */
function compareRelationKeys(left: string, right: string): number {
  const order = compareRelationValues(JSON.parse(left), JSON.parse(right));
  return order !== 0 ? order : utf8Compare(left, right);
}

const relationKinds = new Set(["internal_link", "fabric_binding", "fabric_link", "fabric_transit", "physical_cable", "logical_internal_link", "cable_assembly"]);

function isRelationKey(key: string): boolean {
  if (!key.startsWith("{")) return false;
  try { return relationKinds.has((JSON.parse(key) as RecordValue).kind); } catch { return false; }
}

function isEntityKey(key: string): boolean {
  if (!key.startsWith("{")) return false;
  try { return entityKinds.has((JSON.parse(key) as RecordValue).kind); } catch { return false; }
}

/** Compare keys from the same operation: entities in natural path order, the rest by UTF-8 bytes, findings by sequence. */
export function compareMachinePageKeys(left: MachinePageKey, right: MachinePageKey): number {
  if (typeof left === "number" && typeof right === "number") return left - right;
  const a = String(left), b = String(right);
  if (isEntityKey(a) && isEntityKey(b)) return compareEntityKeys(a, b);
  return isRelationKey(a) && isRelationKey(b) ? compareRelationKeys(a, b) : utf8Compare(a, b);
}
