import type * as VSCode from "vscode";
import { encodeJson, parseJson, unsupportedFormat, validateContract, type MemdevCommonRevision } from "@memdev/contracts";
import { ObservationStore, type DeepReadonly, type ObservationSelection, type ObservationView, type StoredObservation } from "@memdev/core";

const common = "https://computwin.invalid/contracts/memdev/v1/common.schema.json#/$defs/";
const observationCommon = "https://computwin.invalid/contracts/memdev/observations/v1/common.schema.json#/$defs/";
const preference = (folderUri: string): string => `memdev.observationSelection:${folderUri}`;
export interface ObservationChoice {
  version: 1; fileUri: string; runId: string; sourceUri: string; sequence: string; recordSha256: string;
}
type Choice = Readonly<ObservationChoice>;
type Storage = Pick<VSCode.Memento, "get" | "update">;
interface Imported { fileUri: string; store: ObservationStore }
interface Root { choice?: Choice; imported?: Imported; epoch: number }
export type ObservationSelectionState = DeepReadonly<
  | { state: "unselected" }
  | { state: "unavailable"; choice: Choice; reason: "not_imported" | "different_file" | "run_missing" | "record_missing" | "record_changed" }
  | { state: "selected"; choice: Choice; observation: StoredObservation }
>;
export interface CurrentObservationInputs {
  source: DeepReadonly<MemdevCommonRevision>;
  /** Independently verified current build, never copied from the selected record. */
  buildFingerprint: string | null;
  machineFingerprint: string | null;
}

function choice(input: unknown): Choice {
  const value = parseJson(encodeJson(input), { maxBytes: 8192 }).value as Record<string, unknown>;
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new TypeError("Invalid persisted observation selection.");
  if (value.version !== 1) throw new TypeError(unsupportedFormat("persisted observation selection", String(value.version), 1));
  if (Object.keys(value).sort().join() !== "fileUri,recordSha256,runId,sequence,sourceUri,version") throw new TypeError("Invalid persisted observation selection.");
  return Object.freeze({ version: 1, fileUri: validateContract(`${common}FileUri`, value.fileUri),
    runId: validateContract(`${common}Identifier`, value.runId), sourceUri: validateContract(`${common}FileUri`, value.sourceUri),
    sequence: validateContract(`${observationCommon}Unsigned64`, value.sequence), recordSha256: validateContract(`${common}Sha256`, value.recordSha256) });
}

/** One explicit imported store and exact sample choice per workspace. No file
 * reads, source execution or native handles. Restored bookmarks are unavailable
 * until the caller explicitly imports their file and verifies the record hash.
 */
export class ObservationSelections implements VSCode.Disposable {
  readonly #roots = new Map<string, Root>();
  readonly #pending = new Set<Promise<void>>();
  readonly #removed = new Map<string, object>();
  #tail = Promise.resolve();
  #closed = false;
  constructor(private readonly storage?: Storage) {}
  get pending(): number { return this.#pending.size; }
  get stats(): Readonly<{ roots: number; stores: number; records: number; retainedBytes: number }> {
    const imports = [...this.#roots.values()].flatMap(root => root.imported ? [root.imported] : []);
    return Object.freeze({ roots: this.#roots.size, stores: imports.length,
      records: imports.reduce((sum, item) => sum + item.store.stats.records, 0),
      retainedBytes: imports.reduce((sum, item) => sum + item.store.stats.retainedBytes, 0) });
  }
  #open(): void { if (this.#closed) throw new Error("Observation selection is closed."); }
  #root(folderUri: string): Root {
    this.#open(); const root = this.#roots.get(folderUri);
    if (!root) throw new Error("Observation workspace is unavailable.");
    return root;
  }
  addWorkspace(input: string): void {
    this.#open(); const folderUri = validateContract(`${common}FileUri`, input);
    if (this.#roots.has(folderUri)) return;
    const retained = new Set([...this.#roots.keys(), ...this.#removed.keys()]);
    let restored: Choice | undefined;
    if (!this.#removed.has(folderUri)) {
      try { const value = this.storage?.get<unknown>(preference(folderUri)); if (value !== undefined) restored = choice(value); }
      catch { /* Invalid stored state is inert; never read a path from it. */ }
    }
    this.#roots.set(folderUri, { ...(restored ? { choice: restored } : {}), epoch: 0 });
  }
  #persist(folderUri: string, value: Choice | undefined): Promise<void> {
    const task = this.#tail.then(async () => { await this.storage?.update(preference(folderUri), value); });
    this.#tail = task.catch(() => {});
    this.#pending.add(task); void task.then(() => this.#pending.delete(task), () => this.#pending.delete(task));
    return task;
  }
  removeWorkspace(folderUri: string): void {
    if (!this.#roots.delete(folderUri)) return;
    // Removal can add at most 32 clears after the 64 admitted pending writes.
    // New root admission is stopped while that queue drains.
    const removal = {}; this.#removed.set(folderUri, removal);
    void this.#persist(folderUri, undefined).then(() => {
      if (this.#removed.get(folderUri) === removal) this.#removed.delete(folderUri);
    }, () => {});
  }
  remembered(folderUri: string): Choice | undefined { return this.#root(folderUri).choice; }
  /** Attach only a fully accepted explicit import. The caller transfers mutation
   * ownership: append/tailing is a separate integration and cannot mutate it here.
   */
  attach(folderUri: string, file: string, store: ObservationStore): ObservationSelectionState {
    const root = this.#root(folderUri), fileUri = validateContract(`${common}FileUri`, file);
    if (!(store instanceof ObservationStore)) throw new TypeError("An accepted observation store is required.");
    const others = [...this.#roots.values()].filter(item => item !== root).flatMap(item => item.imported ? [item.imported.store] : []);
    const stores = [...others, store];
    root.imported = { fileUri, store }; root.epoch++;
    return this.state(folderUri);
  }
  #record(root: Root, selected: Pick<Choice, "runId" | "sourceUri" | "sequence">): StoredObservation | undefined {
    const run = root.imported?.store.listRuns(selected.sourceUri).find(item => item.runId === selected.runId);
    const source = run?.subjects.find(item => item.uri === selected.sourceUri);
    return source ? root.imported!.store.select({ source, runId: selected.runId, buildFingerprint: null, machineFingerprint: null,
      includeHistorical: true }).records.find(item => item.observation.record.sequence === selected.sequence)?.observation : undefined;
  }
  state(folderUri: string): ObservationSelectionState {
    const root = this.#root(folderUri), selected = root.choice;
    if (!selected) return Object.freeze({ state: "unselected" });
    let reason: Extract<ObservationSelectionState, { state: "unavailable" }>["reason"] | undefined;
    if (!root.imported) reason = "not_imported";
    else if (root.imported.fileUri !== selected.fileUri) reason = "different_file";
    else if (!root.imported.store.listRuns(selected.sourceUri).some(item => item.runId === selected.runId)) reason = "run_missing";
    else {
      const record = this.#record(root, selected);
      if (!record) reason = "record_missing";
      else if (record.jsonSha256 !== selected.recordSha256) reason = "record_changed";
      else return Object.freeze({ state: "selected", choice: selected, observation: record });
    }
    return Object.freeze({ state: "unavailable", choice: selected, reason });
  }
  async select(folderUri: string, input: { runId: string; sourceUri: string; sequence: string }): Promise<Choice> {
    const root = this.#root(folderUri);
    if (!root.imported) throw new Error("Explicitly import an observation file before selecting a record.");
    const selected = { runId: validateContract(`${common}Identifier`, input.runId), sourceUri: validateContract(`${common}FileUri`, input.sourceUri),
      sequence: validateContract(`${observationCommon}Unsigned64`, input.sequence) };
    const record = this.#record(root, selected);
    if (!record) throw new Error("The requested recorded source/run/sequence is unavailable.");
    const next = choice({ version: 1, fileUri: root.imported.fileUri, ...selected, recordSha256: record.jsonSha256 });
    const epoch = ++root.epoch; root.choice = next;
    await this.#persist(folderUri, next);
    if (this.#closed || this.#roots.get(folderUri) !== root || root.epoch !== epoch) throw new Error("Observation selection was superseded.");
    return next;
  }
  /** Explicit current inputs are supplied by the caller's verified publication
   * boundary. The returned view is a revision receipt, never cached freshness.
   */
  classify(folderUri: string, current: CurrentObservationInputs): DeepReadonly<{ selection: ObservationSelection; selected: ObservationView }> {
    const root = this.#root(folderUri), state = this.state(folderUri);
    if (state.state !== "selected") throw new Error("The selected observation is unavailable; choose an available record explicitly.");
    if (current.source.uri !== state.choice.sourceUri) throw new Error("Current source does not match the selected observation source.");
    const selection = root.imported!.store.select({ source: current.source, buildFingerprint: current.buildFingerprint,
      machineFingerprint: current.machineFingerprint, runId: state.choice.runId, includeHistorical: true });
    const selected = selection.records.find(item => item.observation.record.sequence === state.choice.sequence);
    if (!selected || selected.observation.jsonSha256 !== state.choice.recordSha256) throw new Error("The selected observation revision is unavailable.");
    return Object.freeze({ selection, selected });
  }
  async settled(): Promise<void> { while (this.#pending.size) await Promise.allSettled([...this.#pending]); }
  dispose(): void { if (!this.#closed) { this.#closed = true; this.#roots.clear(); this.#removed.clear(); } }
  async close(): Promise<void> { this.dispose(); await this.settled(); }
}
