import { readMachine } from "./nativeRead.js";
import type * as VSCode from "vscode";
import { createHash } from "node:crypto";
import { constants, type BigIntStats } from "node:fs";
import { lstat, open, realpath } from "node:fs/promises";
import { isAbsolute, relative, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { encodeJson, parseJson, validateContract, type MemdevCommonDocument, type MemdevCommonScope } from "@memdev/contracts";
import { normalizeBindings, recheckMachineDependencies, type DeepReadonly, type NormalizedBindings, type SourceExtraction } from "@memdev/core";
import type { WorkspaceTargets } from "../configuration.js";
import type { ResolvedMachineLease, WorkspaceMachines } from "../machines.js";
import { InputWatchSet, sameInputPath } from "../watchers/inputs.js";
import { capturePublicationIdentity, publishScopeRoles, type InvalidationReason, type PublicationIdentity, type PublicationOutcome, type ScopePublication } from "./publication.js";

export interface CapturedSource {
  readonly source: DeepReadonly<MemdevCommonDocument>;
  readonly text: string;
}
/** An adapter consumes inert text. It must settle cancellation, including cleanup. */
export type SourceExtractor = (capture: CapturedSource, signal: AbortSignal) => Promise<SourceExtraction> | SourceExtraction;
export interface SourcePublicationRequest {
  readonly folderUri: string;
  readonly sourceUri: string;
  /** Explicit language for a closed disk file; an open document supplies its actual language. */
  readonly language: string;
  readonly scope?: DeepReadonly<MemdevCommonScope>;
  /** Internal consumer identity; source changes still invalidate all consumers. */
  readonly owner?: string;
}
export type SourcePublicationOutcome = Exclude<PublicationOutcome, { status: "published" }>
  | (Extract<PublicationOutcome, { status: "published" }> & { readonly bindings: NormalizedBindings });
export type CurrentSourcePublication = { readonly capture: CapturedSource; readonly bindings: NormalizedBindings } & (
  { readonly kind: "published"; readonly publication: ScopePublication }
  | { readonly kind: "parse_error"; readonly identity: PublicationIdentity });
/** Consume during the final verified turn. Retained events are historical after invalidation. */
export type SourcePublicationConsumer = (current: CurrentSourcePublication) => void;
export interface SourceInvalidation {
  readonly folderUri: string; readonly workspaceUri: string; readonly reason: InvalidationReason;
  /** Only a preserved, source-local parse failure carries this origin. */
  readonly sourceUri?: string;
}
export interface SourcePublicationLimits { maxPending: number; maxSourceBytes: number; maxWatchedFiles: number }
export class SourcePublicationError extends Error {
  constructor(public readonly code: "CLOSED" | "CAPACITY" | "UNAVAILABLE" | "SOURCE_CHANGED" | "INVALID_SOURCE" | "PARSE_ERROR" | "SCOPE_UNAVAILABLE",
    message: string, public readonly bindings?: NormalizedBindings) { super(message); this.name = "SourcePublicationError"; }
}

interface Capture extends CapturedSource { readonly canonicalUri: string; readonly editorUri: string | null }
interface Root { folderUri: string; workspaceUri: string; watcher: InputWatchSet; paths: Set<string>; latest: Map<string, Job>; parseFailures: Map<string, string> }
interface Job {
  root: Root; key: string; request: SourcePublicationRequest; scope: DeepReadonly<MemdevCommonScope>;
  lease: ResolvedMachineLease; controller: AbortController; finished: Promise<SourcePublicationOutcome>;
}
const common = "https://computwin.invalid/contracts/memdev/v1/common.schema.json#/$defs/";
const scopeKey = (scope: DeepReadonly<MemdevCommonScope>): string => JSON.stringify(scope.kind === "file" ? ["file"]
  : [scope.kind, scope.symbol, scope.kind === "parameter" ? scope.parameter : null, scope.span.start, scope.span.end]);
const sourceKey = (capture: Capture): string => JSON.stringify([capture.canonicalUri, capture.editorUri,
  capture.source.uri, capture.source.sha256, capture.source.buffer_origin, capture.source.document_version,
  capture.source.language, capture.source.utf16_length]);
const unavailable: SourceExtractor = ({ source }) => ({ source, extraction: { state: "unavailable", reason: "language_adapter_unavailable" },
  scopes: [], declarations: [], diagnostics: [] });
const sameFile = (a: BigIntStats, b: BigIntStats): boolean => a.isFile() && b.isFile() && a.dev === b.dev && a.ino === b.ino
  && a.size === b.size && a.mtimeNs === b.mtimeNs && a.ctimeNs === b.ctimeNs;

/** Bounded, lossless disk capture. A file URI never authorizes reading beyond the selected roots. */
async function diskText(path: string, canonical: string, maxBytes: number, signal: AbortSignal): Promise<string> {
  signal.throwIfAborted();
  const file = await open(canonical, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    const before = await file.stat({ bigint: true });
    if (!before.isFile()) throw new SourcePublicationError("INVALID_SOURCE", "Source must be a regular file.");
    const parts: Buffer[] = [], buffer = Buffer.alloc(65536); let size = 0;
    while (true) {
      signal.throwIfAborted();
      const { bytesRead } = await file.read(buffer, 0, buffer.length, null);
      if (!bytesRead) break;
      size += bytesRead;
      parts.push(Buffer.from(buffer.subarray(0, bytesRead)));
    }
    const after = await file.stat({ bigint: true });
    if (!sameFile(before, after) || BigInt(size) !== after.size || await realpath(path) !== canonical
      || !sameFile(after, await lstat(canonical, { bigint: true }))) throw new SourcePublicationError("SOURCE_CHANGED", "Source changed during capture.");
    signal.throwIfAborted();
    return new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(Buffer.concat(parts, size));
  } finally { await file.close(); }
}

/** Current-source composition only. It owns no native session and never starts a process.
 * Returned values are immutable historical evidence after an edit; publish again to establish current context.
 */
export class SourcePublications implements VSCode.Disposable {
  readonly #limits: Readonly<SourcePublicationLimits>;
  readonly #extract: SourceExtractor;
  readonly #subscriptions: VSCode.Disposable[] = [];
  readonly #invalidations: VSCode.EventEmitter<SourceInvalidation>;
  #roots = new Map<string, Root>();
  #jobs = new Set<Job>();
  #closed = false;
  #closing: Promise<void> | undefined;
  constructor(private readonly vscode: typeof VSCode, private readonly targets: WorkspaceTargets, private readonly machines: WorkspaceMachines,
    options: { extract?: SourceExtractor; limits?: Partial<SourcePublicationLimits> } = {}) {
    const defaults: SourcePublicationLimits = { maxPending: 8, maxSourceBytes: 1048576, maxWatchedFiles: 128 };
    const limits = parseJson(encodeJson(options.limits ?? {})).value as Partial<SourcePublicationLimits>;
    if (!limits || typeof limits !== "object" || Array.isArray(limits)) throw new TypeError("Source publication limits must be an object.");
    for (const [key, value] of Object.entries(limits)) if (!Object.hasOwn(defaults, key) || !Number.isSafeInteger(value)
      || value < 1) throw new TypeError("Invalid source publication limit.");
    this.#limits = Object.freeze({ ...defaults, ...limits }); this.#extract = options.extract ?? unavailable;
    if (typeof this.#extract !== "function") throw new TypeError("Source extraction must be a function.");
    this.#invalidations = new vscode.EventEmitter<SourceInvalidation>(); this.#subscriptions.push(this.#invalidations);
    try {
      this.#subscriptions.push(targets.onDidChangeTarget(event => {
        const root = this.#roots.get(event.folderUri); if (!root) return;
        if (event.kind === "removed") { this.#roots.delete(event.folderUri); root.watcher.dispose(); this.#invalidate(root, "workspace"); }
        else if (event.kind === "invalidated") this.#invalidate(root, "machine");
      }));
      this.#subscriptions.push(machines.onDidChangeMachine(event => {
        const root = this.#roots.get(event.folderUri);
        if (root && event.status !== "resolved") this.#invalidate(root, "machine");
      }));
      this.#subscriptions.push(vscode.workspace.onDidOpenTextDocument(document => this.#document(document)));
      this.#subscriptions.push(vscode.workspace.onDidChangeTextDocument(event => this.#document(event.document)));
      this.#subscriptions.push(vscode.workspace.onDidSaveTextDocument(document => this.#document(document)));
      this.#subscriptions.push(vscode.workspace.onDidCloseTextDocument(document => this.#document(document)));
    } catch (error) { this.dispose(); throw error; }
  }
  get limits(): Readonly<SourcePublicationLimits> { return this.#limits; }
  get pending(): number { return this.#jobs.size; }
  get onDidInvalidate(): VSCode.Event<SourceInvalidation> { return this.#invalidations.event; }
  #document(document: VSCode.TextDocument): void {
    if (this.#closed || document.uri.scheme !== "file") return;
    const folderUri = this.vscode.workspace.getWorkspaceFolder(document.uri)?.uri.toString();
    for (const root of this.#roots.values()) if (!this.vscode.workspace.isTrusted || root.folderUri === folderUri
      || [...root.paths].some(uri => sameInputPath(fileURLToPath(uri), document.uri.fsPath))) this.#invalidate(root, "source");
  }
  #invalidate(root: Root, reason: InvalidationReason, preserve?: Job): void {
    if (reason !== "parse_error") root.parseFailures.clear();
    const obsolete = [...this.#jobs].filter(job => job.root === root && job !== preserve);
    root.latest.clear();
    if (preserve) root.latest.set(preserve.key, preserve);
    try {
      this.targets.publications.invalidate(root.workspaceUri, reason, () => this.#invalidations.fire(Object.freeze({
        folderUri: root.folderUri, workspaceUri: root.workspaceUri, reason,
        ...(reason === "parse_error" && preserve ? { sourceUri: preserve.request.sourceUri } : {}),
      })));
    } finally { for (const job of obsolete) job.controller.abort(reason); }
  }
  #current(job: Job): boolean {
    if (!this.vscode.workspace.isTrusted) {
      for (const root of this.#roots.values()) this.#invalidate(root, "workspace");
      return false;
    }
    return !this.#closed && !job.controller.signal.aborted
      && this.#roots.get(job.root.folderUri) === job.root && job.root.latest.get(job.key) === job
      && this.targets.selected(job.root.folderUri) === job.lease.target && this.machines.current(job.root.folderUri) === job.lease;
  }
  #guard(job: Job): void {
    job.controller.signal.throwIfAborted();
    if (!this.#current(job)) throw new SourcePublicationError("UNAVAILABLE", "Source publication is no longer current.");
  }
  #watch(job: Job, capture: Capture): void {
    const paths = new Set([...job.root.paths, job.request.sourceUri, capture.canonicalUri, ...(capture.editorUri ? [capture.editorUri] : [])]);
    if (paths.size === job.root.paths.size) return;
    const count = [...this.#roots.values()].reduce((total, root) => total + (root === job.root ? paths.size : root.paths.size), 0);
    job.root.watcher.replace([...paths].map(uri => ({ uri, kind: "file" })));
    job.root.paths = paths;
  }
  async #capture(job: Job, retry = true): Promise<Capture> {
    this.#guard(job);
    const path = fileURLToPath(job.request.sourceUri), canonical = await realpath(path); this.#guard(job);
    if (!job.lease.target.configuration.allowed_root_uris.some(uri => {
      const part = relative(fileURLToPath(uri), canonical);
      return part === "" || (!isAbsolute(part) && part !== ".." && !part.startsWith(`..${sep}`));
    })) throw new SourcePublicationError("INVALID_SOURCE", "Source is outside the selected allowed roots.");
    const documents = this.vscode.workspace.textDocuments.filter(doc => !doc.isClosed && doc.uri.scheme === "file");
    const matches: VSCode.TextDocument[] = [];
    for (const doc of documents) {
      const resolved = doc.uri.toString() === job.request.sourceUri ? canonical : await realpath(doc.uri.fsPath).catch(() => undefined);
      this.#guard(job);
      if (!doc.isClosed && resolved === canonical) matches.push(doc);
    }
    if (matches.length > 1) throw new SourcePublicationError("INVALID_SOURCE", "Multiple open source aliases require an explicit single buffer.");
    const editor = matches[0];
    const text = editor ? editor.getText() : await diskText(path, canonical, this.limits.maxSourceBytes, job.controller.signal);
    this.#guard(job);
    // Opening/closing a buffer can race any of the filesystem awaits above,
    // including file.close(). Retry once using the actual current inventory;
    // unrelated document activity must not force this root to use stale text.
    const currentDocuments = this.vscode.workspace.textDocuments.filter(doc => !doc.isClosed && doc.uri.scheme === "file");
    if (documents.length !== currentDocuments.length || documents.some(doc => !currentDocuments.includes(doc))) {
      if (retry) return this.#capture(job, false);
      throw new SourcePublicationError("SOURCE_CHANGED", "Open source buffers changed repeatedly during capture.");
    }
    // Buffer would silently replace unpaired surrogates, losing exact source identity.
    if (Buffer.from(text, "utf8").toString("utf8") !== text) throw new SourcePublicationError("INVALID_SOURCE", "Source contains an unpaired Unicode surrogate.");
    const source = Object.freeze(validateContract(`${common}Document`, { uri: job.request.sourceUri,
      sha256: `sha256:${createHash("sha256").update(text, "utf8").digest("hex")}`, utf16_length: text.length,
      buffer_origin: editor ? "editor" : "disk", document_version: editor ? editor.version : null, language: editor ? editor.languageId : job.request.language }));
    return Object.freeze({ source, text, canonicalUri: pathToFileURL(canonical).href, editorUri: editor?.uri.toString() ?? null });
  }
  async #verify(job: Job, captured: Capture, bindings: NormalizedBindings, extraction: SourceExtraction) {
    this.#guard(job);
    const { lease } = job;
    await recheckMachineDependencies({ machine: lease.machine, nativeLimits: lease.client.capabilities.limits, signal: job.controller.signal,
      queries: { listDependencies: (request, options) => readMachine(lease.client, "computwin_list_dependencies", request, options) } }, lease.dependencies);
    this.#guard(job);
    await this.targets.verifySelected(job.root.folderUri, lease.target); this.#guard(job);
    // A manifest binding can change file identity through a symlink without
    // changing the manifest bytes or the requested source's contents.
    const matched = await normalizeBindings({ configuration: lease.target.configuration, source: captured.source, extraction }); this.#guard(job);
    if (encodeJson(matched) !== encodeJson(bindings)) throw new SourcePublicationError("SOURCE_CHANGED", "Source binding matches changed during publication.");
    const current = await this.#capture(job); this.#guard(job);
    if (sourceKey(current) !== sourceKey(captured)) throw new SourcePublicationError("SOURCE_CHANGED", "Source revision or buffer changed during publication.");
    return capturePublicationIdentity({ workspace_uri: lease.target.selection.workspace_uri, profile: lease.target.selection.profile,
      manifest: lease.target.selection.manifest, source: current.source, machine: { source: lease.machine.source, snapshot: lease.machine.snapshot } });
  }
  publish(input: SourcePublicationRequest, options: { signal?: AbortSignal; consume?: SourcePublicationConsumer } = {}): Promise<SourcePublicationOutcome> {
    if (this.#closed) throw new SourcePublicationError("CLOSED", "Source publication is closed.");
    const consume = options.consume;
    if (consume !== undefined && typeof consume !== "function") throw new TypeError("Source publication consumer must be a function.");
    if (!this.vscode.workspace.isTrusted) {
      for (const root of this.#roots.values()) this.#invalidate(root, "workspace");
      throw new SourcePublicationError("UNAVAILABLE", "Source publication requires a trusted workspace.");
    }
    const request = Object.freeze({ folderUri: validateContract(`${common}FileUri`, input.folderUri),
      sourceUri: validateContract(`${common}FileUri`, input.sourceUri), language: validateContract(`${common}Identifier`, input.language),
      owner: validateContract(`${common}Identifier`, input.owner ?? "default") });
    const scope = validateContract(`${common}Scope`, input.scope ?? { kind: "file" });
    const folder = this.vscode.workspace.getWorkspaceFolder(this.vscode.Uri.parse(request.sourceUri));
    const lease = this.machines.current(request.folderUri);
    if (!folder || folder.uri.toString() !== request.folderUri || !lease) throw new SourcePublicationError("UNAVAILABLE", "Select and resolve the source workspace's machine before requesting context.");
    let root = this.#roots.get(request.folderUri);
    if (!root) {
      const created: Root = { folderUri: request.folderUri, workspaceUri: lease.target.selection.workspace_uri, paths: new Set(), latest: new Map(), parseFailures: new Map(),
        watcher: new InputWatchSet(this.vscode, () => this.#invalidate(created, "source")) };
      root = created; this.#roots.set(request.folderUri, root);
    }
    if (root.workspaceUri !== lease.target.selection.workspace_uri) {
      this.#invalidate(root, "workspace"); root.workspaceUri = lease.target.selection.workspace_uri;
    }
    const key = JSON.stringify([request.sourceUri, scopeKey(scope), request.owner]), previous = root.latest.get(key), external = options.signal;
    const job: Job = { root, key, request, scope, lease, controller: new AbortController(), finished: undefined! };
    const abort = (): void => job.controller.abort(external?.reason);
    root.latest.set(key, job); this.#jobs.add(job);
    job.finished = Promise.resolve().then(async (): Promise<SourcePublicationOutcome> => {
      try {
        this.#guard(job);
        await this.targets.verifySelected(root.folderUri, lease.target); this.#guard(job);
        const captured = await this.#capture(job); this.#guard(job); this.#watch(job, captured);
        const extraction = await this.#extract(captured, job.controller.signal); this.#guard(job);
        // Bound and detach producer data before normalization, including additive fields.
        const owned = parseJson(encodeJson(extraction)).value as unknown as SourceExtraction;
        const bindings = await normalizeBindings({ configuration: lease.target.configuration, source: captured.source, extraction: owned }); this.#guard(job);
        const capture: CapturedSource = Object.freeze({ source: captured.source, text: captured.text });
        const deliver = (current: CurrentSourcePublication): void => {
          this.#guard(job);
          if (consume && consume(Object.freeze(current)) !== undefined) throw new TypeError("Source publication consumers must be synchronous and return undefined.");
          this.#guard(job);
        };
        if (bindings.extraction.state === "parse_error") {
          // Emit the transition once per captured revision. Repeated consumers
          // still receive the verified failure without cancelling one another.
          const failedRevision = sourceKey(captured);
          if (root.parseFailures.get(request.sourceUri) !== failedRevision) {
            root.parseFailures.set(request.sourceUri, failedRevision);
            this.#invalidate(root, "parse_error", job);
          }
          this.#guard(job);
          const identity = await this.#verify(job, captured, bindings, owned); this.#guard(job);
          deliver({ kind: "parse_error", capture, bindings, identity });
          return { status: "failed", error: new SourcePublicationError("PARSE_ERROR", "Current source extraction failed.", bindings) };
        }
        root.parseFailures.delete(request.sourceUri);
        if (scope.kind !== "file" && !bindings.scopes.some(item => scopeKey(item) === scopeKey(scope))) throw new SourcePublicationError("SCOPE_UNAVAILABLE", "Requested scope is absent from the current source extraction.");
        const outcome = await publishScopeRoles(this.targets.publications, { configuration: lease.target.configuration, selection: lease.target.selection,
          intent: { source: bindings.source, manifest: bindings.manifest, declarations: bindings.declarations, scope }, machine: lease.machine,
          queries: { inspect: (request, options) => readMachine(lease.client, "computwin_inspect_component", request, options),
            listComponents: (request, options) => readMachine(lease.client, "computwin_list_components", request, options) }, signal: job.controller.signal,
        }, () => this.#verify(job, captured, bindings, owned), publication => deliver({ kind: "published", capture, bindings, publication }), request.owner);
        this.#guard(job);
        if (outcome.status === "failed") this.#invalidate(root, "revision_changed");
        return outcome.status === "published" ? { ...outcome, bindings } : outcome;
      } catch (error) {
        if (!this.#current(job)) return { status: "superseded" };
        this.#invalidate(root, error instanceof SourcePublicationError && error.code === "PARSE_ERROR" ? "parse_error" : "revision_changed");
        return { status: "failed", error };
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
    this.#closing = new Promise(resolve => { finish = resolve; });
    const jobs = [...this.#jobs];
    for (const root of this.#roots.values()) { root.watcher.dispose(); this.#invalidate(root, "workspace"); }
    this.#roots.clear();
    for (const subscription of this.#subscriptions.splice(0).reverse()) subscription.dispose();
    void Promise.allSettled(jobs.map(job => job.finished)).then(() => finish());
    return this.#closing;
  }
  dispose(): void { void this.close(); }
}
