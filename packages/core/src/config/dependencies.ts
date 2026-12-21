import { developmentContractBase, developmentContractVersion,
  compareMachinePageKeys, encodeJson, machinePageItemKey, parseJson, validateContract,
  type MachinePageKey, type RtCommonErrorResult, type RtCommonLimits, type RtDependency,
  type RtCommonSnapshotRefOutput, type RtCommonSource, type RtCommonAuthority, type RtCommonCoverage,
  type RtListDependenciesRequest, type RtListDependenciesResponse,
} from "@memdev/contracts";
import type { DeepReadonly } from "../bindings/merge.js";
import type { ResolvedMachine } from "../bindings/roles.js";

const base = developmentContractBase;
type Page = Extract<RtListDependenciesResponse, { status: "ok" }>;
type Metadata = { snapshot: RtCommonSnapshotRefOutput; source: RtCommonSource; authority: RtCommonAuthority; coverage: RtCommonCoverage };
export interface NativeDependencyQueries {
  listDependencies(request: RtListDependenciesRequest, options: { signal?: AbortSignal }): Promise<DeepReadonly<RtListDependenciesResponse>>;
}
export interface DependencyWalkLimits { maxPages: number; maxRecords: number; maxBytes: number; pageSize: number }
export interface CollectDependenciesInput {
  machine: DeepReadonly<ResolvedMachine>; nativeLimits: DeepReadonly<RtCommonLimits>; queries: NativeDependencyQueries;
  limits?: Partial<DependencyWalkLimits>; signal?: AbortSignal;
}
export type MachineDependencies = DeepReadonly<{
  machine: Metadata; records: RtDependency[]; files: string[]; directories: string[]; pages: number; responseBytes: number;
}>;
export class DependencyError extends Error {
  constructor(public readonly code: "LIMIT" | "METADATA_MISMATCH" | "INCOMPLETE" | "ORDER" | "CURSOR" | "ENTRY_MISMATCH" | "DIRECTORY_LEDGER" | "NATIVE_QUERY_FAILED" | "UNOWNED_COLLECTION",
    message: string, public readonly native?: DeepReadonly<RtCommonErrorResult>) { super(message); this.name = "DependencyError"; }
}
const freeze = <T>(value: T): DeepReadonly<T> => {
  if (value !== null && typeof value === "object") { for (const item of Object.values(value)) freeze(item); Object.freeze(value); }
  return value as DeepReadonly<T>;
};
const metadata = (value: DeepReadonly<Metadata>): Metadata => ({
  snapshot: { session_id: value.snapshot.session_id, snapshot_id: value.snapshot.snapshot_id, fingerprint: value.snapshot.fingerprint },
  source: validateContract(`${base}common.schema.json#/$defs/Source`, { uri: value.source.uri, sha256: value.source.sha256, kind: value.source.kind, version: value.source.version }),
  authority: validateContract(`${base}common.schema.json#/$defs/Authority`, { policy: value.authority.policy, evidence_level: value.authority.evidence_level, policy_satisfied: value.authority.policy_satisfied ?? true }),
  coverage: { internal_topology: value.coverage.internal_topology, runtime: value.coverage.runtime },
});
const snapshotKey = (value: Metadata["snapshot"]): string => JSON.stringify([value.session_id, value.snapshot_id, value.fingerprint]);
// Compare contract fields only; additive output extensions can vary without
// changing the captured record. Roles describe a set, not a priority order.
const dependencyContents = (item: DeepReadonly<RtDependency>): string => JSON.stringify(item.kind === "file"
  ? [item.kind, item.uri, item.sha256, item.bytes, [...item.roles].sort()]
  : item.kind === "directory" ? [item.kind, item.uri, item.membership_sha256, item.entry_count]
  : [item.kind, item.directory_uri, item.membership_sha256, item.name, item.entry_kind]);
const collections = new WeakSet<object>();

function session(input: CollectDependenciesInput) {
  const handle = input.machine.snapshot, signal = input.signal;
  const machine = validateContract(`${base}resolve.response.schema.json`, input.machine);
  if (machine.status !== "ok") throw new DependencyError("NATIVE_QUERY_FAILED", "A successful resolution is required.", freeze(machine));
  const expected = freeze(metadata(machine)), expectedKey = JSON.stringify(expected), count = machine.dependencies.count;
  const nativeLimits = validateContract(`${base}common.schema.json#/$defs/Limits`, input.nativeLimits);
  const ceilings: DependencyWalkLimits = { maxPages: 64, maxRecords: 8192, maxBytes: 8 * 1024 * 1024, pageSize: Math.min(500, nativeLimits.max_page_size) };
  const requested = parseJson(encodeJson(input.limits ?? {})).value as Partial<DependencyWalkLimits>;
  if (requested === null || typeof requested !== "object" || Array.isArray(requested)) throw new DependencyError("LIMIT", "Dependency limits must be an object.");
  for (const [name, value] of Object.entries(requested)) {
    if (!Object.hasOwn(ceilings, name) || !Number.isSafeInteger(value) || value < 1) {
      throw new DependencyError("LIMIT", "Invalid dependency traversal limit.");
    }
  }
  const limits = Object.freeze({ ...ceilings, pageSize: Math.min(nativeLimits.default_page_size, ceilings.pageSize), ...requested });
  const list = input.queries.listDependencies.bind(input.queries);
  const check = (): void => {
    signal?.throwIfAborted();
    if (snapshotKey(handle) !== snapshotKey(machine.snapshot)) throw new DependencyError("METADATA_MISMATCH", "Native snapshot handle changed during dependency collection.");
  };
  const page = async (pageSize: number, cursor?: string): Promise<Page> => {
    check();
    const request = freeze(validateContract(`${base}list-dependencies.request.schema.json`, {
      contract_version: developmentContractVersion, snapshot: expected.snapshot, page_size: pageSize, ...(cursor === undefined ? {} : { cursor }),
    }, { limits: nativeLimits }));
    const raw = await list({ ...request, snapshot: handle }, signal ? { signal } : {});
    check();
    const reply = validateContract(`${base}list-dependencies.response.schema.json`, raw, { request, limits: nativeLimits });
    if (reply.status === "error") throw new DependencyError("NATIVE_QUERY_FAILED", `Native dependency query failed: ${reply.error.code}.`, freeze(reply));
    if (JSON.stringify(metadata(reply)) !== expectedKey) throw new DependencyError("METADATA_MISMATCH", "Dependency page identifies a different native snapshot or authority.");
    if (reply.total_count !== undefined && reply.total_count !== count) throw new DependencyError("INCOMPLETE", "Dependency page total differs from the resolve count.");
    return reply;
  };
  return { expected, count, limits, page };
}

/** Collect the complete immutable dependency ledger under local and advertised
 * bounds. The native service remains authoritative for capture and freshness.
 */
export async function collectMachineDependencies(input: CollectDependenciesInput): Promise<MachineDependencies> {
  const query = session(input), records: RtDependency[] = [], cursors = new Set<string>();
  let cursor: string | undefined, previous: MachinePageKey | undefined, responseBytes = 0, pages = 0;
  while (true) {
    if (pages >= query.limits.maxPages) throw new DependencyError("LIMIT", "Dependency traversal exceeded maxPages limit.");
    pages++;
    const page = await query.page(query.limits.pageSize, cursor);
    responseBytes += Buffer.byteLength(encodeJson(page));
    if (responseBytes > query.limits.maxBytes) throw new DependencyError("LIMIT", "Dependency traversal exceeded maxBytes limit.");
    for (const item of page.items) {
      if (records.length >= query.limits.maxRecords) throw new DependencyError("LIMIT", "Dependency traversal exceeded maxRecords limit.");
      const key = machinePageItemKey("dependencies", item);
      if (previous !== undefined && compareMachinePageKeys(previous, key) >= 0) throw new DependencyError("ORDER", "Dependency records repeat or move backwards across pages.");
      previous = key; records.push(item);
    }
    if (records.length > query.count || (page.next_cursor !== null && records.length >= query.count)) throw new DependencyError("INCOMPLETE", "Dependency continuation exceeds the resolve count.");
    if (page.next_cursor === null) {
      if (records.length !== query.count) throw new DependencyError("INCOMPLETE", "Terminal dependency page omits resolved records.");
      const files = records.filter((item): item is Extract<RtDependency, { kind: "file" }> => item.kind === "file");
      const directories = new Map(records.filter((item): item is Extract<RtDependency, { kind: "directory" }> => item.kind === "directory").map(item => [item.uri, item]));
      const entries = new Map<string, number>();
      for (const item of records) if (item.kind === "directory_entry") {
        const directory = directories.get(item.directory_uri);
        if (!directory || directory.membership_sha256 !== item.membership_sha256) throw new DependencyError("DIRECTORY_LEDGER", "Directory entry lacks its matching captured membership summary.");
        entries.set(item.directory_uri, (entries.get(item.directory_uri) ?? 0) + 1);
      }
      for (const [uri, directory] of directories) if ((entries.get(uri) ?? 0) !== directory.entry_count || files.some(file => file.uri === uri)) {
        throw new DependencyError("DIRECTORY_LEDGER", "Directory membership is incomplete or conflicts with a file identity.");
      }
      const entry = files.find(file => file.uri === query.expected.source.uri);
      if (!entry?.roles.includes("entry") || entry.sha256 !== query.expected.source.sha256) throw new DependencyError("ENTRY_MISMATCH", "Dependency ledger omits the resolved entry revision.");
      const result = freeze({ machine: query.expected, records, files: files.map(file => file.uri), directories: [...directories.keys()], pages, responseBytes });
      collections.add(result); return result;
    }
    if (cursors.has(page.next_cursor)) throw new DependencyError("CURSOR", "Dependency traversal repeated a continuation cursor.");
    cursors.add(page.next_cursor); cursor = page.next_cursor;
  }
}

/** One bounded native query immediately before using a collected watch set.
 * No metadata copy is ever substituted for the original client-owned handle.
 */
export async function recheckMachineDependencies(input: CollectDependenciesInput, collection: MachineDependencies): Promise<void> {
  if (!collections.has(collection)) throw new DependencyError("UNOWNED_COLLECTION", "Use the original collected dependency result.");
  const query = session(input);
  if (JSON.stringify(query.expected) !== JSON.stringify(collection.machine) || query.count !== collection.records.length) {
    throw new DependencyError("METADATA_MISMATCH", "Recheck identifies a different dependency collection.");
  }
  const page = await query.page(1);
  if (!page.items[0] || dependencyContents(page.items[0]) !== dependencyContents(collection.records[0]!)) {
    throw new DependencyError("ORDER", "Native dependency prefix changed for an immutable snapshot.");
  }
  if ((page.next_cursor === null) !== (query.count === 1)) throw new DependencyError("INCOMPLETE", "Native dependency prefix has an inconsistent continuation.");
}
