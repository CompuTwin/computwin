import { createHash } from "node:crypto";
import { decodeContract, validateContract, type MemdevCommonRevision, type MemdevObservationEnvelope } from "@memdev/contracts";
import type { DeepReadonly } from "../bindings/merge.js";
import { bounded, commonSchema, envelopeSchema, freeze, ObservationError, optionsRecord } from "./common.js";

export interface ObservationStoreLimits {
  maxRecordBytes: number;
  maxRecords: number;
  maxRuns: number;
  /** Sum of original record JSON byte lengths, not a measurement of JS heap size. */
  maxRetainedBytes: number;
}
export type StoredObservation = DeepReadonly<{
  record: MemdevObservationEnvelope;
  jsonBytes: number;
  jsonSha256: string;
}>;
export type ObservationRun = DeepReadonly<{
  runId: string;
  startedAt: string;
  lastSequence: string;
  recordCount: number;
  retainedBytes: number;
  buildFingerprint: string | null;
  machineFingerprint: string | null;
  subjects: MemdevCommonRevision[];
}>;
export type ObservationStaleReason = "source_changed" | "build_changed" | "build_unknown" | "machine_changed";
export type ObservationBinding = DeepReadonly<
  | { state: "unbound" }
  | { state: "declared"; bindingId: string }
  | { state: "unverified"; bindingId?: string; assertion: NonNullable<MemdevObservationEnvelope["runtime_binding"]> }
>;
export type ObservationView = DeepReadonly<{
  observation: StoredObservation;
  freshness: "current" | "historical";
  staleReasons: ObservationStaleReason[];
  binding: ObservationBinding;
}>;
export interface SelectObservationsInput {
  /** Current captured editor/source bytes; no source file is read here. */
  source: DeepReadonly<MemdevCommonRevision>;
  /** Null means the current build is unknown, so C records cannot be current. */
  buildFingerprint: string | null;
  machineFingerprint: string | null;
  runId?: string;
  includeHistorical?: boolean;
}
export type ObservationSelection = DeepReadonly<{
  current: { source: MemdevCommonRevision; buildFingerprint: string | null; machineFingerprint: string | null };
  run: ObservationRun | null;
  records: ObservationView[];
}>;
interface RunState {
  first: StoredObservation;
  ordinal: bigint;
  identity: string;
  records: StoredObservation[];
  lastSequence: bigint;
  bytes: number;
  layouts: Map<string, StoredObservation>;
  revisions: Map<string, string>;
  subjects: Map<string, string>;
}

const recordIdentity = (item: StoredObservation["record"]): string => JSON.stringify([
  item.adapter.name, item.adapter.version, item.process.pid, item.process.host_observation_id ?? null,
  item.build?.fingerprint ?? null, item.build?.compiler ?? null, item.build?.target_triple ?? null, item.machine_fingerprint,
]);
const layoutKey = (item: StoredObservation["record"]): string => JSON.stringify([
  item.subject.source_uri, item.subject.source_sha256, item.build?.fingerprint, item.payload.layout_id,
]);
const summary = (run: RunState): ObservationRun => freeze({
  runId: run.first.record.run_id, startedAt: run.first.record.timestamp,
  lastSequence: run.lastSequence.toString(), recordCount: run.records.length, retainedBytes: run.bytes,
  buildFingerprint: run.first.record.build?.fingerprint ?? null,
  machineFingerprint: run.first.record.machine_fingerprint,
  subjects: [...run.subjects].map(([uri, sha256]) => ({ uri, sha256 })),
});
const newestFirst = (left: RunState, right: RunState): number => {
  const a = left.first.record.timestamp, b = right.first.record.timestamp;
  return a === b ? (left.ordinal > right.ordinal ? -1 : 1) : a > b ? -1 : 1;
};

/** Bounded immutable record history. No file I/O, execution or hardware verification. */
export class ObservationStore {
  #limits: Readonly<ObservationStoreLimits>;
  #runs = new Map<string, RunState>();
  #records = 0;
  #bytes = 0;
  #ordinal = 0n;

  constructor(limits: Partial<ObservationStoreLimits> = {}) {
    optionsRecord(limits, ["maxRecordBytes", "maxRecords", "maxRuns", "maxRetainedBytes"]);
    this.#limits = Object.freeze({
      maxRecordBytes: bounded(limits.maxRecordBytes ?? 262144, 262144, "maxRecordBytes"),
      maxRecords: bounded(limits.maxRecords ?? 10000, 100000, "maxRecords"),
      maxRuns: bounded(limits.maxRuns ?? 100, 10000, "maxRuns"),
      maxRetainedBytes: bounded(limits.maxRetainedBytes ?? 67108864, 1073741824, "maxRetainedBytes"),
    });
  }

  get limits(): Readonly<ObservationStoreLimits> { return this.#limits; }

  get stats(): Readonly<{ runs: number; records: number; retainedBytes: number }> {
    return Object.freeze({ runs: this.#runs.size, records: this.#records, retainedBytes: this.#bytes });
  }

  /** Commit one complete record, or leave all store state unchanged on failure. */
  appendJson(json: string): StoredObservation {
    if (typeof json !== "string") throw new ObservationError("INVALID_RECORD", "Observation JSON must be text.");
    const bytes = Buffer.from(json, "utf8");
    if (bytes.toString("utf8") !== json) throw new ObservationError("INVALID_UTF8", "Observation text contains an unpaired Unicode surrogate.");
    if (bytes.length > this.#limits.maxRecordBytes) throw new ObservationError("RECORD_TOO_LARGE", "Observation record exceeds maxRecordBytes.");
    let record: MemdevObservationEnvelope;
    try { record = decodeContract(envelopeSchema, json, { maxBytes: bytes.length }); }
    catch (cause) { throw new ObservationError("INVALID_RECORD", "Observation record failed contract validation.", { cause }); }
    let run = this.#runs.get(record.run_id);
    const identity = recordIdentity(record), sequence = BigInt(record.sequence), key = layoutKey(record);
    if (run && run.identity !== identity) throw new ObservationError("RUN_IDENTITY_MISMATCH", "A run cannot change its adapter, process, build or machine context.");
    if (run && sequence <= run.lastSequence) throw new ObservationError("SEQUENCE_ORDER", "Run sequences must strictly increase without duplicates.");
    const revisions = new Map([[record.subject.source_uri, record.subject.source_sha256]]);
    if (record.payload.kind === "c_layout") {
      for (const field of record.payload.fields) if (field.source_ref) revisions.set(field.source_ref.uri, field.source_ref.sha256);
      if (run?.layouts.has(key)) throw new ObservationError("LAYOUT_REDEFINED", "A source/build/layout identity may be registered only once in a run.");
    } else {
      const layout = run?.layouts.get(key);
      if (!layout) throw new ObservationError("MISSING_LAYOUT", "A sample requires an earlier layout for this run, source revision and build.");
      try { record = decodeContract(envelopeSchema, json, { maxBytes: bytes.length, observationLayout: layout.record }); }
      catch (cause) { throw new ObservationError("INVALID_RECORD", "Observation sample does not match its registered layout.", { cause }); }
    }
    for (const [uri, hash] of revisions) {
      const prior = run?.revisions.get(uri);
      if (prior !== undefined && prior !== hash) throw new ObservationError("SOURCE_REVISION_MISMATCH", "One run cannot contain different revisions of the same source URI.");
    }
    if (this.#records >= this.#limits.maxRecords) throw new ObservationError("STORE_FULL", "Observation store record capacity is full.");
    if (this.#bytes + bytes.length > this.#limits.maxRetainedBytes) throw new ObservationError("STORE_FULL", "Observation store retained byte capacity is full.");
    if (!run && this.#runs.size >= this.#limits.maxRuns) throw new ObservationError("STORE_FULL", "Observation store run capacity is full.");
    const stored = freeze({ record, jsonBytes: bytes.length, jsonSha256: `sha256:${createHash("sha256").update(bytes).digest("hex")}` });
    if (!run) {
      run = { first: stored, ordinal: ++this.#ordinal, identity, records: [], lastSequence: sequence, bytes: 0, layouts: new Map(), revisions: new Map(), subjects: new Map() };
      this.#runs.set(record.run_id, run);
    }
    run.records.push(stored);
    run.lastSequence = sequence;
    run.bytes += bytes.length;
    for (const [uri, hash] of revisions) run.revisions.set(uri, hash);
    run.subjects.set(record.subject.source_uri, record.subject.source_sha256);
    if (record.payload.kind === "c_layout") run.layouts.set(key, stored);
    this.#records += 1;
    this.#bytes += bytes.length;
    return stored;
  }

  listRuns(sourceUri?: string): readonly ObservationRun[] {
    if (sourceUri !== undefined) validateContract(`${commonSchema}FileUri`, sourceUri);
    return Object.freeze([...this.#runs.values()].filter(run => sourceUri === undefined || run.subjects.has(sourceUri)).sort(newestFirst).map(summary));
  }

  /** Snapshot selection. Importing older files later does not make their runs newest. */
  select(input: SelectObservationsInput): ObservationSelection {
    const revision = validateContract("https://computwin.invalid/contracts/memdev/v1/common.schema.json#/$defs/Revision", input.source);
    const source = { uri: revision.uri, sha256: revision.sha256 };
    const buildFingerprint = input.buildFingerprint === null ? null : validateContract(`${commonSchema}Sha256`, input.buildFingerprint);
    const machineFingerprint = input.machineFingerprint === null ? null : validateContract(`${commonSchema}Sha256`, input.machineFingerprint);
    const runId = input.runId === undefined ? undefined : validateContract(`${commonSchema}Identifier`, input.runId);
    const includeHistorical = input.includeHistorical === undefined ? false : input.includeHistorical;
    if (typeof includeHistorical !== "boolean") throw new ObservationError("INVALID_OPTIONS", "includeHistorical must be a boolean.");
    const current = { source, buildFingerprint, machineFingerprint };
    const reasons = (item: StoredObservation["record"]): ObservationStaleReason[] => {
      const result: ObservationStaleReason[] = [];
      if (item.subject.source_sha256 !== source.sha256) result.push("source_changed");
      if (buildFingerprint === null) result.push("build_unknown");
      else if (item.build?.fingerprint !== buildFingerprint) result.push("build_changed");
      if (item.machine_fingerprint !== null && item.machine_fingerprint !== machineFingerprint) result.push("machine_changed");
      return result;
    };
    const candidates = [...this.#runs.values()].filter(run => run.subjects.has(source.uri) && (runId === undefined || run.first.record.run_id === runId)).sort(newestFirst);
    const forSource = (run: RunState): StoredObservation[] => run.records.filter(item => item.record.subject.source_uri === source.uri);
    const selected = candidates.find(run => reasons(forSource(run)[0]!.record).length === 0) ?? (includeHistorical ? candidates[0] : undefined);
    if (!selected) return freeze({ current, run: null, records: [] });
    const records = forSource(selected).map(observation => {
      const staleReasons = reasons(observation.record), item = observation.record;
      let binding: ObservationBinding = { state: "unbound" };
      if (item.runtime_binding) binding = { state: "unverified", assertion: item.runtime_binding, ...(item.subject.binding_id === undefined ? {} : { bindingId: item.subject.binding_id }) };
      else if (item.subject.binding_id !== undefined) binding = { state: "declared", bindingId: item.subject.binding_id };
      return { observation, freshness: staleReasons.length ? "historical" as const : "current" as const, staleReasons, binding };
    });
    return freeze({ current, run: summary(selected), records });
  }

  /** Explicit retention policy. Previously returned immutable snapshots stay intact. */
  deleteRun(runId: string): boolean {
    validateContract(`${commonSchema}Identifier`, runId);
    const run = this.#runs.get(runId);
    if (!run) return false;
    this.#records -= run.records.length;
    this.#bytes -= run.bytes;
    return this.#runs.delete(runId);
  }
}
