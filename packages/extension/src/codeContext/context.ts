import { readMachine } from "../requests/nativeRead.js";
import { encodeJson, validateContract, type MemdevCodeContextRequest, type MemdevCodeContextResponse } from "@memdev/contracts";
import { resolveScopeRoles, type DeepReadonly, type ResolvedScopeRoles } from "@memdev/core";
import type { ResolvedMachineLease, WorkspaceMachines } from "../machines.js";
import { machineMetadata } from "../machineDetails/identity.js";
import { capturePublicationIdentity } from "../requests/publication.js";
import type { CurrentSourcePublication, SourceInvalidation, SourcePublications } from "../requests/sourcePublication.js";
import { CodeContextError, CodeContextPages, codeContextError, type CodeContextErrorCode, type CodeContextPageLimits, type CompleteCodeContext } from "./pages.js";

type Response = DeepReadonly<MemdevCodeContextResponse>;
export type CodeContextConsumer = (response: Response) => void;
interface Root { folderUri: string; workspaceUri: string; generation: number; latest: Map<string, Job> }
interface Job {
  root: Root; generation: number; request: DeepReadonly<MemdevCodeContextRequest>; language: string;
  lease: ResolvedMachineLease; controller: AbortController; inSource: boolean; finished: Promise<Response>;
}
const common = "https://computwin.invalid/contracts/memdev/v1/common.schema.json#/$defs/";
const identity = (current: CurrentSourcePublication): string => encodeJson(current.kind === "published" ? current.publication.identity : current.identity);
const errorCode = (error: unknown): string | undefined => typeof error === "object" && error !== null && "code" in error ? String(error.code) : undefined;
function failure(error: unknown): CodeContextError {
  if (error instanceof CodeContextError) return error;
  const native = (error as { native?: { error?: { code?: string } } } | undefined)?.native?.error?.code;
  const allowed: CodeContextErrorCode[] = ["STALE_SNAPSHOT", "SNAPSHOT_EXPIRED", "SOURCE_CHANGED", "CANCELLED", "TIMEOUT"];
  const code = native ?? errorCode(error);
  return new CodeContextError(allowed.includes(code as CodeContextErrorCode) ? code as CodeContextErrorCode
    : code === "CAPACITY" ? "RESULT_TOO_LARGE" : "MACHINE_UNAVAILABLE", error instanceof Error ? error.message : "Current code context is unavailable.");
}

/** Compose an explicitly supplied workspace/session route. Session acquisition,
 * including a request for a different profile, belongs to the tool routing layer.
 * This builder never selects a target, starts a process or executes source code.
 */
export class CodeContexts {
  readonly pages: CodeContextPages;
  readonly #subscription: { dispose(): void };
  readonly #roots = new Map<string, Root>();
  readonly #jobs = new Set<Job>();
  #generation = 0;
  #closed = false;
  constructor(private readonly sources: Pick<SourcePublications, "publish" | "onDidInvalidate">,
    private readonly machines: Pick<WorkspaceMachines, "current">, limits: Partial<CodeContextPageLimits> = {}) {
    this.pages = new CodeContextPages(limits);
    this.#subscription = sources.onDidInvalidate(event => {
      const root = this.#roots.get(event.folderUri); if (!root) return;
      if (event.reason === "workspace") this.#roots.delete(root.folderUri);
      this.#invalidate(root, event);
    });
  }
  get pending(): number { return this.#jobs.size; }
  #next(): number {
    if (this.#generation >= Number.MAX_SAFE_INTEGER) throw new CodeContextError("MACHINE_UNAVAILABLE", "Code-context generation capacity is exhausted.");
    return ++this.#generation;
  }
  #invalidate(root: Root, event?: SourceInvalidation): void {
    const preserve = new Set(event?.reason === "parse_error" && event.sourceUri
      ? [...root.latest.values()].filter(job => job.inSource && job.request.source_uri === event.sourceUri) : []);
    const obsolete = [...this.#jobs].filter(job => job.root === root && !preserve.has(job));
    root.generation = this.#next(); root.latest.clear(); this.pages.invalidate(root.workspaceUri);
    for (const job of preserve) { job.generation = root.generation; root.latest.set(job.request.source_uri, job); }
    const error = new CodeContextError(this.#closed ? "CANCELLED" : event?.reason === "workspace" ? "WORKSPACE_NOT_FOUND"
      : event?.reason === "source" || event?.reason === "parse_error" ? "SOURCE_CHANGED" : "STALE_SNAPSHOT", "Code-context inputs were invalidated.");
    for (const job of obsolete) job.controller.abort(error);
  }
  #guard(job: Job): void {
    job.controller.signal.throwIfAborted();
    if (this.#closed || this.#roots.get(job.root.folderUri) !== job.root || job.root.latest.get(job.request.source_uri) !== job
      || job.generation !== job.root.generation || this.machines.current(job.root.folderUri) !== job.lease) {
      throw new CodeContextError("STALE_SNAPSHOT", "Code context no longer belongs to the current source request and owned machine.");
    }
  }
  async #capture(job: Job, consume?: (current: CurrentSourcePublication) => void): Promise<CurrentSourcePublication> {
    this.#guard(job); let captured: CurrentSourcePublication | undefined, consumerError: unknown;
    job.inSource = true;
    try {
      const result = await this.sources.publish({ folderUri: job.root.folderUri, sourceUri: job.request.source_uri, language: job.language, owner: "code-context" }, {
        signal: job.controller.signal, consume: current => {
          this.#guard(job); captured = current;
          try { consume?.(current); } catch (error) { consumerError = error; throw error; }
        },
      });
      if (consumerError !== undefined) throw consumerError;
      if (result.status === "failed" && !(errorCode(result.error) === "PARSE_ERROR" && captured?.kind === "parse_error")) throw failure(result.error);
      this.#guard(job);
      if (!captured || result.status === "superseded") throw new CodeContextError("CANCELLED", "Current source publication was superseded.");
      return captured;
    } finally { job.inSource = false; }
  }
  async #build(job: Job, consume?: CodeContextConsumer): Promise<Response> {
    const initial = await this.#capture(job), key = identity(initial), bindings = initial.bindings, bindingKey = encodeJson(bindings);
    this.#guard(job);
    if (job.request.expected_source_sha256 !== undefined && bindings.source.sha256 !== job.request.expected_source_sha256) {
      this.pages.invalidate(job.root.workspaceUri, job.request.source_uri);
      throw new CodeContextError("SOURCE_CHANGED", "The source does not match the expected revision.");
    }
    if (job.request.range && job.request.range.end > bindings.source.utf16_length) throw new CodeContextError("INVALID_ARGUMENT", "The requested range exceeds the source length.");
    const { lease } = job;
    const resolve = async (scope: ResolvedScopeRoles["context"]["scope"]): Promise<ResolvedScopeRoles> => {
      this.#guard(job);
      const result = await resolveScopeRoles({ configuration: lease.target.configuration, selection: lease.target.selection,
        machine: lease.machine, intent: { source: bindings.source, manifest: bindings.manifest, declarations: bindings.declarations, scope },
        queries: { inspect: (request, options) => readMachine(lease.client, "computwin_inspect_component", request, options),
          listComponents: (request, options) => readMachine(lease.client, "computwin_list_components", request, options) }, signal: job.controller.signal });
      this.#guard(job);
      if (encodeJson(capturePublicationIdentity(result)) !== key || machineMetadata(result.machine) !== machineMetadata(lease.machine)) {
        throw new CodeContextError("STALE_SNAPSHOT", "A scope identifies a different source, profile or native machine.");
      }
      return result;
    };
    const file = initial.kind === "published" ? initial.publication.result : await resolve({ kind: "file" });
    const scopes: ResolvedScopeRoles["context"][] = []; let bytes = Buffer.byteLength(encodeJson(file));
    for (const scope of bindings.scopes) {
      const resolved = await resolve(scope); scopes.push(resolved.context); bytes += Buffer.byteLength(encodeJson(resolved.context));
    }
    let response: Response | undefined;
    await this.#capture(job, current => {
      this.#guard(job);
      if (identity(current) !== key || encodeJson(current.bindings) !== bindingKey) throw new CodeContextError("SOURCE_CHANGED", "Source extraction or bindings changed during context collection.");
      if (current.kind === "published" && encodeJson(current.publication.result) !== encodeJson(file)) {
        throw new CodeContextError("STALE_SNAPSHOT", "Native file context changed during an immutable snapshot request.");
      }
      const complete: DeepReadonly<CompleteCodeContext> = { workspace_uri: file.workspace_uri, manifest: file.manifest, profile: file.profile,
        snapshot: file.machine.snapshot, machine_source: file.machine.source, authority: file.machine.authority, coverage: file.machine.coverage,
        source: bindings.source, generation: job.generation, extraction: bindings.extraction, file_context: file.context, scopes, diagnostics: bindings.diagnostics };
      const page = this.pages.publish(complete, job.request);
      if (consume && consume(page) !== undefined) throw new CodeContextError("INVALID_ARGUMENT", "Code-context consumers must be synchronous and return undefined.");
      this.#guard(job); response = page;
    });
    this.#guard(job);
    if (!response) throw new CodeContextError("CANCELLED", "No verified code-context page was published.");
    return response;
  }
  /** consume runs during final source verification. Promise results are immutable
   * revision receipts, not reusable freshness authorization after an edit.
   */
  request(input: MemdevCodeContextRequest, route: { folderUri: string; language: string },
    options: { signal?: AbortSignal; consume?: CodeContextConsumer } = {}): Promise<Response> {
    try {
      if (this.#closed) throw new CodeContextError("CANCELLED", "Code context is closed.");
      const request = this.pages.request(input), folderUri = validateContract(`${common}FileUri`, route.folderUri),
        language = validateContract(`${common}Identifier`, route.language), external = options.signal, consume = options.consume;
      if (consume !== undefined && typeof consume !== "function") throw new CodeContextError("INVALID_ARGUMENT", "Code-context consumer must be a function.");
      if (external?.aborted) throw new CodeContextError("CANCELLED", "Code-context request was cancelled.");
      const lease = this.machines.current(folderUri);
      if (!lease || (request.profile !== undefined && request.profile !== lease.target.selection.profile)) {
        throw new CodeContextError("MACHINE_UNAVAILABLE", "The caller must supply an owned session for the requested workspace and profile.");
      }
      let root = this.#roots.get(folderUri);
      if (root && root.workspaceUri !== lease.target.selection.workspace_uri) { this.#invalidate(root); this.#roots.delete(folderUri); root = undefined; }
      if (!root) {
        root = { folderUri, workspaceUri: lease.target.selection.workspace_uri, generation: this.#next(), latest: new Map() }; this.#roots.set(folderUri, root);
      }
      const previous = root.latest.get(request.source_uri);
      const job: Job = { root, generation: root.generation, request, language, lease, controller: new AbortController(), inSource: false, finished: undefined! };
      const abort = (): void => job.controller.abort(new CodeContextError("CANCELLED", "Code-context request was cancelled."));
      root.latest.set(request.source_uri, job); this.#jobs.add(job);
      job.finished = Promise.resolve().then(() => this.#build(job, consume)).catch(error => codeContextError(failure(error))).finally(() => {
        external?.removeEventListener("abort", abort); this.#jobs.delete(job);
        if (root.latest.get(request.source_uri) === job) root.latest.delete(request.source_uri);
      });
      external?.addEventListener("abort", abort, { once: true }); if (external?.aborted) abort();
      previous?.controller.abort(new CodeContextError("CANCELLED", "A newer code-context request replaced this one."));
      return job.finished;
    } catch (error) { return Promise.resolve(codeContextError(error)); }
  }
  async settled(): Promise<void> { while (this.#jobs.size) await Promise.all([...this.#jobs].map(job => job.finished)); }
  dispose(): void {
    if (this.#closed) return; this.#closed = true; this.#subscription.dispose();
    for (const root of this.#roots.values()) this.#invalidate(root);
    this.#roots.clear(); this.pages.dispose();
  }
  async close(): Promise<void> { this.dispose(); await this.settled(); }
}
