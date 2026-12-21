import { developmentContractBase,
  encodeJson, parseJson, validateContract,
  type MemdevCommonDocument, type MemdevCommonRevision, type MemdevCommonScope,
  type RtCommonSnapshotRef, type RtCommonSource,
} from "@memdev/contracts";
import { resolveScopeRoles, type DeepReadonly, type ResolvedScopeRoles, type ResolveScopeRolesInput } from "@memdev/core";

const app = "https://computwin.invalid/contracts/memdev/v1/", native = developmentContractBase;
export type PublicationIdentity = DeepReadonly<{
  workspace_uri: string; profile: string; manifest: MemdevCommonRevision; source: MemdevCommonDocument;
  machine: { source: RtCommonSource; snapshot: RtCommonSnapshotRef };
}>;
export type ScopePublication = DeepReadonly<{ generation: number; identity: PublicationIdentity; result: ResolvedScopeRoles }>;
/** Trusted synchronous consumers must return undefined and perform no deferred writes. */
export type PublicationConsumer = (publication: ScopePublication) => void;
export type PublicationOutcome =
  | { status: "published"; publication: ScopePublication }
  | { status: "superseded" }
  | { status: "failed"; error: unknown };
export type InvalidationReason = "source" | "manifest" | "profile" | "machine" | "workspace" | "parse_error" | "unapplied_machine_changes" | "revision_changed";
export interface PublicationLimits { maxRoots: number; maxPending: number; maxEntries: number; maxEntryBytes: number; maxRetainedBytes: number }
export class PublicationError extends Error {
  constructor(public readonly code: "CLOSED" | "CAPACITY" | "IDENTITY_MISMATCH" | "GENERATION_EXHAUSTED", message: string) {
    super(message); this.name = "PublicationError";
  }
}
const freeze = <T>(value: T): DeepReadonly<T> => {
  if (value !== null && typeof value === "object") { for (const child of Object.values(value)) freeze(child); Object.freeze(value); }
  return value as DeepReadonly<T>;
};
const copy = <T>(value: T): T => parseJson(encodeJson(value)).value as T;
const scopeKey = (scope: DeepReadonly<MemdevCommonScope>): string => JSON.stringify(scope.kind === "file" ? ["file"]
  : [scope.kind, scope.symbol, scope.kind === "parameter" ? scope.parameter : null, scope.span.start, scope.span.end]);
const entryKey = (sourceUri: string, scope: DeepReadonly<MemdevCommonScope>, owner = "default"): string => JSON.stringify([sourceUri, scopeKey(scope), owner]);
const identityKey = (value: PublicationIdentity): string => JSON.stringify([
  value.workspace_uri, value.profile, value.manifest.uri, value.manifest.sha256,
  value.source.uri, value.source.sha256, value.source.buffer_origin, value.source.document_version, value.source.language, value.source.utf16_length,
  value.machine.source.uri, value.machine.source.sha256, value.machine.source.kind, value.machine.source.version,
  value.machine.snapshot.session_id, value.machine.snapshot.snapshot_id, value.machine.snapshot.fingerprint,
]);

/** Detached identity for publication only. Never use this copied snapshot as a client handle. */
export function capturePublicationIdentity(input: PublicationIdentity): PublicationIdentity {
  const value = copy(input);
  return freeze({
    workspace_uri: validateContract(`${app}common.schema.json#/$defs/FileUri`, value.workspace_uri),
    profile: validateContract(`${app}common.schema.json#/$defs/Identifier`, value.profile),
    manifest: validateContract(`${app}common.schema.json#/$defs/Revision`, value.manifest),
    source: validateContract(`${app}common.schema.json#/$defs/Document`, value.source),
    machine: { source: validateContract(`${native}common.schema.json#/$defs/Source`, value.machine.source),
      snapshot: validateContract(`${native}common.schema.json#/$defs/SnapshotRef`, {
        session_id: value.machine.snapshot.session_id, snapshot_id: value.machine.snapshot.snapshot_id, fingerprint: value.machine.snapshot.fingerprint,
      }) },
  });
}

interface Entry { publication: ScopePublication; bytes: number }
interface Root { uri: string; generation: number; entries: Map<string, Entry>; latest: Map<string, Job> }
interface Job { root: Root; key: string; generation: number; controller: AbortController; finished: Promise<PublicationOutcome> }

/** Publication state only. Query callbacks own connections, native handles and cleanup.
 * Work is not considered settled until its promise (including finally cleanup) settles.
 */
export class ScopePublicationCoordinator {
  readonly #limits: Readonly<PublicationLimits>;
  #roots = new Map<string, Root>();
  #jobs = new Set<Job>();
  #generation = 0;
  #entryCount = 0;
  #bytes = 0;
  #closed = false;
  #closing: Promise<void> | undefined;

  constructor(limits: Partial<PublicationLimits> = {}) {
    const defaults: PublicationLimits = { maxRoots: 32, maxPending: 8, maxEntries: 128, maxEntryBytes: 262144, maxRetainedBytes: 4194304 };
    const requested = copy(limits);
    if (requested === null || typeof requested !== "object" || Array.isArray(requested)) throw new TypeError("Publication limits must be an object.");
    for (const [key, value] of Object.entries(requested)) {
      if (!Object.hasOwn(defaults, key) || !Number.isSafeInteger(value) || value < 1) throw new TypeError("Invalid publication limit.");
    }
    this.#limits = Object.freeze({ ...defaults, ...requested });
  }
  get limits(): Readonly<PublicationLimits> { return this.#limits; }
  get stats(): Readonly<{ roots: number; pending: number; entries: number; retainedBytes: number; closed: boolean }> {
    return Object.freeze({ roots: this.#roots.size, pending: this.#jobs.size, entries: this.#entryCount, retainedBytes: this.#bytes, closed: this.#closed });
  }
  #nextGeneration(): number {
    if (this.#generation === Number.MAX_SAFE_INTEGER) { void this.close(); throw new PublicationError("GENERATION_EXHAUSTED", "Publication generations are exhausted."); }
    return ++this.#generation;
  }
  #drop(root: Root, key: string): void {
    const entry = root.entries.get(key);
    if (entry) { root.entries.delete(key); this.#entryCount--; this.#bytes -= entry.bytes; }
  }
  #clear(root: Root): void { for (const key of root.entries.keys()) this.#drop(root, key); }
  #current(job: Job): boolean {
    return !this.#closed && !job.controller.signal.aborted && this.#roots.get(job.root.uri) === job.root
      && job.root.generation === job.generation && job.root.latest.get(job.key) === job;
  }

  /** Clear every current scope in this root before notifying obsolete work. */
  invalidate(workspaceUri: string, reason: InvalidationReason, onCleared?: () => void): void {
    validateContract(`${app}common.schema.json#/$defs/FileUri`, workspaceUri);
    if (onCleared !== undefined && typeof onCleared !== "function") throw new TypeError("Invalidation observer must be a function.");
    const root = this.#roots.get(workspaceUri);
    if (!root) { onCleared?.(); return; }
    root.generation = this.#nextGeneration();
    this.#clear(root); root.latest.clear();
    // Abort handlers can synchronously start replacement work. Do not visit
    // those new jobs while notifying the jobs this invalidation made obsolete.
    const obsolete = [...this.#jobs].filter(job => job.root === root);
    try { onCleared?.(); }
    finally { for (const job of obsolete) job.controller.abort(reason); }
  }
  removeRoot(workspaceUri: string): void {
    validateContract(`${app}common.schema.json#/$defs/FileUri`, workspaceUri);
    const root = this.#roots.get(workspaceUri);
    if (!root) return;
    this.#clear(root); root.latest.clear();
    this.#roots.delete(workspaceUri);
    const obsolete = [...this.#jobs].filter(job => job.root === root);
    for (const job of obsolete) job.controller.abort("workspace");
  }
  /** A caller must supply its current captured identity; record identity is insufficient. */
  current(identityInput: PublicationIdentity, scopeInput: DeepReadonly<MemdevCommonScope>, owner = "default"): ScopePublication | undefined {
    const identity = capturePublicationIdentity(identityInput), scope = validateContract(`${app}common.schema.json#/$defs/Scope`, scopeInput);
    const root = this.#roots.get(identity.workspace_uri), entry = root?.entries.get(entryKey(identity.source.uri, scope, owner));
    return entry && root!.generation === entry.publication.generation && identityKey(identity) === identityKey(entry.publication.identity) ? entry.publication : undefined;
  }

  run(input: {
    identity: PublicationIdentity; scope: DeepReadonly<MemdevCommonScope>;
    resolve(signal: AbortSignal): Promise<ResolvedScopeRoles>;
    /** Re-capture editor/source/profile/model identity immediately before publication. */
    verify(signal: AbortSignal): Promise<PublicationIdentity>;
    consume?: PublicationConsumer;
    signal?: AbortSignal;
    /** Independent consumers share invalidation, but replace only their own requests. */
    owner?: string;
  }): Promise<PublicationOutcome> {
    if (this.#closed) throw new PublicationError("CLOSED", "Publication coordinator is closed.");
    const identity = capturePublicationIdentity(input.identity), scope = freeze(validateContract(`${app}common.schema.json#/$defs/Scope`, input.scope));
    const resolve = input.resolve, verify = input.verify, consume = input.consume, external = input.signal;
    if (typeof resolve !== "function" || typeof verify !== "function") throw new TypeError("Resolve and final identity verification callbacks are required.");
    if (consume !== undefined && typeof consume !== "function") throw new TypeError("Publication consumer must be a function.");
    let root = this.#roots.get(identity.workspace_uri);
    if (!root) {
      root = { uri: identity.workspace_uri, generation: this.#nextGeneration(), entries: new Map(), latest: new Map() };
      this.#roots.set(root.uri, root);
    }
    const owner = validateContract(`${app}common.schema.json#/$defs/Identifier`, input.owner ?? "default");
    const key = entryKey(identity.source.uri, scope, owner), previous = root.latest.get(key);
    this.#drop(root, key);
    const job: Job = { root, key, generation: root.generation, controller: new AbortController(), finished: undefined! };
    root.latest.set(key, job); this.#jobs.add(job);
    const abort = (): void => { job.controller.abort(external?.reason); };
    job.finished = Promise.resolve().then(async (): Promise<PublicationOutcome> => {
      try {
        if (!this.#current(job)) return { status: "superseded" };
        const result = await resolve(job.controller.signal);
        if (!this.#current(job)) return { status: "superseded" };
        const owned = copy(result);
        if (identityKey(capturePublicationIdentity(owned)) !== identityKey(identity)
          || scopeKey(validateContract(`${app}common.schema.json#/$defs/Scope`, owned.context.scope)) !== scopeKey(scope)) {
          throw new PublicationError("IDENTITY_MISMATCH", "Resolved scope does not match the captured publication request.");
        }
        validateContract(`${app}intent.schema.json#/$defs/ScopeContext`, owned.context);
        validateContract(`${native}common.schema.json#/$defs/Authority`, owned.machine.authority);
        validateContract(`${native}common.schema.json#/$defs/Coverage`, owned.machine.coverage);
        const verified = capturePublicationIdentity(await verify(job.controller.signal));
        if (!this.#current(job)) return { status: "superseded" };
        if (identityKey(verified) !== identityKey(identity)) {
          this.invalidate(identity.workspace_uri, "revision_changed");
          throw new PublicationError("IDENTITY_MISMATCH", "Current publication identity changed during the request.");
        }
        const publication = freeze({ generation: job.generation, identity, result: owned });
        const bytes = Buffer.byteLength(encodeJson(publication));
        root.entries.set(key, { publication, bytes }); this.#entryCount++; this.#bytes += bytes;
        try {
          if (consume && consume(publication) !== undefined) throw new TypeError("Publication consumers must be synchronous and return undefined.");
        } catch (error) {
          if (root.entries.get(key)?.publication === publication) this.#drop(root, key);
          throw error;
        }
        if (!this.#current(job) || root.entries.get(key)?.publication !== publication) return { status: "superseded" };
        return { status: "published", publication };
      } catch (error) {
        return this.#current(job) ? { status: "failed", error } : { status: "superseded" };
      } finally {
        external?.removeEventListener("abort", abort);
        if (root.latest.get(key) === job) root.latest.delete(key);
        this.#jobs.delete(job);
      }
    });
    external?.addEventListener("abort", abort, { once: true });
    if (external?.aborted) abort();
    previous?.controller.abort("superseded");
    return job.finished;
  }

  close(): Promise<void> {
    if (this.#closing) return this.#closing;
    this.#closed = true;
    let finish!: () => void;
    this.#closing = new Promise<void>(resolve => { finish = resolve; });
    for (const root of this.#roots.values()) this.#clear(root);
    this.#roots.clear();
    const jobs = [...this.#jobs];
    for (const job of jobs) job.controller.abort("closed");
    void Promise.allSettled(jobs.map(job => job.finished)).then(() => finish());
    return this.#closing;
  }
}

/** Use the real core resolver and retain its original client-owned snapshot handle. */
export function publishScopeRoles(coordinator: ScopePublicationCoordinator, input: ResolveScopeRolesInput,
  verify: (signal: AbortSignal) => Promise<PublicationIdentity>, consume?: PublicationConsumer, owner = "default"): Promise<PublicationOutcome> {
  // run() defers its resolver. Capture mutable values and callback references now,
  // retaining the owned configuration, selection and original native handle.
  const signal = input.signal;
  const request: ResolveScopeRolesInput = {
    configuration: input.configuration, selection: input.selection, intent: freeze(copy(input.intent)),
    machine: { ...copy(input.machine), snapshot: input.machine.snapshot },
    queries: { inspect: input.queries.inspect.bind(input.queries), listComponents: input.queries.listComponents.bind(input.queries) },
  };
  const identity = capturePublicationIdentity({ workspace_uri: request.selection.workspace_uri, profile: request.selection.profile,
    manifest: request.selection.manifest, source: request.intent.source,
    machine: { source: request.machine.source, snapshot: request.machine.snapshot } });
  return coordinator.run({ identity, scope: request.intent.scope, verify, owner, ...(consume ? { consume } : {}),
    resolve: cancellation => resolveScopeRoles({ ...request, signal: cancellation }), ...(signal ? { signal } : {}) });
}
