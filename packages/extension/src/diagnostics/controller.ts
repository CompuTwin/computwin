import { readMachine } from "../requests/nativeRead.js";
import type * as VSCode from "vscode";
import { realpathSync } from "node:fs";
import { realpath } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { encodeJson, parseJson } from "@memdev/contracts";
import { recheckMachineDependencies } from "@memdev/core";
import type { WorkspaceTargets } from "../configuration.js";
import type { ResolvedMachineLease, WorkspaceMachines } from "../machines.js";
import { captureMachineSource } from "../machineDetails/sources.js";
import type { CurrentSourcePublication, SourcePublicationRequest, SourcePublications } from "../requests/sourcePublication.js";
import { InputWatchSet, sameInputPath } from "../watchers/inputs.js";
import { DiagnosticCollections, type DiagnosticOwner, type DiagnosticTicket } from "./collections.js";
import { bindingDiagnosticFindings, nativeDiagnosticFindings, projectDiagnostics, DiagnosticProjectionError, type DiagnosticDocument, type DiagnosticFinding } from "./projection.js";
import { collectValidation, ValidationWalkError, type ValidationWalkLimits } from "./validation.js";

export type DiagnosticRefresh = { readonly status: "published"; readonly reportUri: string }
  | { readonly status: "superseded" | "unavailable" }
  | { readonly status: "failed"; readonly error: unknown };
interface Root {
  folderUri: string; sources: Map<string, SourcePublicationRequest>; latest: Map<string, Job>;
  timer?: ReturnType<typeof setTimeout>; watcher: InputWatchSet; referencePaths: string[];
}
interface Job {
  root: Root; owner: DiagnosticOwner; key: string; lease: ResolvedMachineLease; request?: SourcePublicationRequest;
  controller: AbortController; ticket?: DiagnosticTicket; delivered?: string;
  finished: Promise<DiagnosticRefresh>; finish: (result: DiagnosticRefresh) => void;
}
const message = (error: unknown): string => String(error instanceof Error ? error.message : error).replace(/[\u0000-\u001f\u007f]/g, " ").slice(0, 2048);
const canonical = (path: string): string | undefined => { try { return realpathSync(path); } catch { return undefined; } };

/** Owns current Problems only. Native sessions belong to WorkspaceMachines;
 * automatic diagnostics never resolves a machine or launches a child process.
 */
export class DiagnosticController implements VSCode.Disposable {
  readonly #collections: DiagnosticCollections;
  readonly #output: VSCode.OutputChannel;
  readonly #subscriptions: VSCode.Disposable[] = [];
  readonly #roots = new Map<string, Root>();
  readonly #queued = new Set<Job>();
  readonly #running = new Set<Job>();
  #closed = false;
  constructor(private readonly vscode: typeof VSCode, private readonly targets: WorkspaceTargets,
    private readonly machines: WorkspaceMachines, private readonly sources: SourcePublications,
    private readonly validationLimits: Partial<ValidationWalkLimits> = {}) {
    this.#collections = new DiagnosticCollections(vscode);
    try { this.#output = vscode.window.createOutputChannel("CompuTwin diagnostics"); }
    catch (error) { this.#collections.dispose(); throw error; }
    try {
      this.#subscriptions.push(targets.onDidChangeTarget(event => this.#event(() => {
        const root = this.#roots.get(event.folderUri);
        if (root && event.kind !== "ready") {
          if (event.kind === "removed") this.#roots.delete(root.folderUri);
          this.#clear(root);
          if (event.kind === "removed") root.watcher.dispose();
        }
        if (event.kind === "ready") this.#schedule(event.folderUri);
      })));
      this.#subscriptions.push(machines.onDidChangeMachine(event => this.#event(() => {
        const root = this.#roots.get(event.folderUri); if (root) this.#clear(root);
        if (event.status === "resolved") this.#schedule(event.folderUri);
      })));
      this.#subscriptions.push(sources.onDidInvalidate(event => this.#event(() => {
        const root = this.#roots.get(event.folderUri); if (!root) return;
        if (event.reason === "parse_error" && event.sourceUri) {
          // This event clears the source cache conservatively, but the only
          // changed finding is this preserved source-local parse result.
          const job = root.latest.get(event.sourceUri); if (job) delete job.ticket;
          this.#collections.clearOwner({ folderUri: root.folderUri, channel: "source", sourceUri: event.sourceUri });
        } else if (event.reason === "source") {
          this.#clear(root); this.#schedule(root.folderUri);
        } else this.#clear(root);
      })));
      this.#subscriptions.push(vscode.workspace.onDidOpenTextDocument(doc => this.#document(doc)));
      this.#subscriptions.push(vscode.workspace.onDidChangeTextDocument(event => this.#document(event.document)));
      this.#subscriptions.push(vscode.workspace.onDidSaveTextDocument(doc => this.#document(doc)));
      this.#subscriptions.push(vscode.workspace.onDidCloseTextDocument(doc => this.#document(doc)));
      for (const folder of vscode.workspace.workspaceFolders ?? []) if (folder.uri.scheme === "file") this.#schedule(folder.uri.toString());
    } catch (error) { this.dispose(); throw error; }
  }
  get pending(): number { return this.#queued.size + this.#running.size; }
  #event(action: () => void): void {
    if (this.#closed) return;
    try { action(); } catch (error) { this.#output.appendLine(message(error)); }
  }
  #root(folderUri: string): Root {
    let root = this.#roots.get(folderUri);
    if (!root) {
      if (this.#closed || !this.vscode.workspace.workspaceFolders?.some(folder => folder.uri.toString() === folderUri)) throw new Error("Diagnostics require an open workspace.");
      root = { folderUri, sources: new Map(), latest: new Map(), referencePaths: [], watcher: undefined! };
      const owned = root;
      root.watcher = new InputWatchSet(this.vscode, () => this.#event(() => { this.#clear(owned, "machine"); this.#schedule(folderUri); }));
      this.#roots.set(folderUri, root);
    }
    return root;
  }
  #remember(root: Root, request: SourcePublicationRequest): void {
    root.sources.set(request.sourceUri, request);
  }
  #document(document: VSCode.TextDocument): void {
    this.#event(() => {
      if (document.uri.scheme !== "file") return;
      const folderUri = this.vscode.workspace.getWorkspaceFolder(document.uri)?.uri.toString();
      if (folderUri && this.machines.current(folderUri)) {
        const root = this.#root(folderUri);
        this.#remember(root, { folderUri, sourceUri: document.uri.toString(), language: document.languageId });
        this.#clear(root); this.#schedule(folderUri);
      }
      for (const root of this.#roots.values()) if (root.referencePaths.some(path => sameInputPath(path, document.uri.fsPath))) {
        this.#clear(root, "machine"); this.#schedule(root.folderUri);
      }
    });
  }
  #schedule(folderUri: string): void {
    if (this.#closed || !this.machines.current(folderUri)) return;
    const root = this.#root(folderUri);
    if (root.timer) clearTimeout(root.timer);
    root.timer = setTimeout(() => { delete root.timer; this.#event(() => this.#refresh(root)); }, 30);
  }
  #refresh(root: Root): void {
    if (this.#closed || this.#roots.get(root.folderUri) !== root || !this.machines.current(root.folderUri)) return;
    for (const document of this.vscode.workspace.textDocuments) if (!document.isClosed && document.uri.scheme === "file"
      && this.vscode.workspace.getWorkspaceFolder(document.uri)?.uri.toString() === root.folderUri) {
      this.#remember(root, { folderUri: root.folderUri, sourceUri: document.uri.toString(), language: document.languageId });
    }
    void this.refreshMachine(root.folderUri);
    for (const request of root.sources.values()) void this.refreshSource(request);
  }
  #clear(root: Root, channel?: "machine"): void {
    if (channel === undefined && root.timer) { clearTimeout(root.timer); delete root.timer; }
    const obsolete = [...root.latest.values()].filter(job => channel === undefined || job.owner.channel === channel);
    for (const job of obsolete) { root.latest.delete(job.key); this.#queued.delete(job); }
    try {
      if (channel === undefined) this.#collections.clearRoot(root.folderUri);
      else this.#collections.clearOwner({ folderUri: root.folderUri, channel });
      root.watcher.replace([]); root.referencePaths = [];
    } finally {
      for (const job of obsolete) { job.controller.abort("Diagnostic context changed."); if (!this.#running.has(job)) job.finish({ status: "superseded" }); }
    }
  }
  refreshSource(input: SourcePublicationRequest): Promise<DiagnosticRefresh> {
    try {
      const request = parseJson(encodeJson(input)).value as unknown as SourcePublicationRequest;
      const root = this.#root(request.folderUri); this.#remember(root, request);
      return this.#request(root, { folderUri: root.folderUri, channel: "source", sourceUri: request.sourceUri }, request);
    } catch (error) { return Promise.resolve({ status: "failed", error }); }
  }
  refreshMachine(folderUri: string): Promise<DiagnosticRefresh> {
    try { return this.#request(this.#root(folderUri), { folderUri, channel: "machine" }); }
    catch (error) { return Promise.resolve({ status: "failed", error }); }
  }
  #request(root: Root, owner: DiagnosticOwner, request?: SourcePublicationRequest): Promise<DiagnosticRefresh> {
    const key = owner.channel === "machine" ? "machine" : owner.sourceUri, previous = root.latest.get(key);
    const lease = this.machines.current(root.folderUri);
    if (this.#closed || !lease) { this.#clear(root); return Promise.resolve({ status: "unavailable" }); }
    let finish!: Job["finish"];
    const job: Job = { root, key, owner, lease, controller: new AbortController(),
      finished: new Promise(resolve => { finish = resolve; }), finish, ...(request ? { request } : {}) };
    root.latest.set(key, job);
    this.#queued.delete(previous!);
    if (previous && !this.#running.has(previous)) previous.finish({ status: "superseded" });
    previous?.controller.abort("Diagnostic refresh superseded.");
    try { this.#guard(job); job.ticket = this.#collections.begin(owner); this.#guard(job); }
    catch (error) {
      const current = this.#current(job); if (root.latest.get(key) === job) root.latest.delete(key);
      job.finish(current ? { status: "failed", error } : { status: "superseded" }); return job.finished;
    }
    this.#queued.add(job); queueMicrotask(() => this.#pump()); return job.finished;
  }
  #current(job: Job): boolean {
    return !this.#closed && !job.controller.signal.aborted && this.#roots.get(job.root.folderUri) === job.root
      && job.root.latest.get(job.key) === job && this.machines.current(job.root.folderUri) === job.lease;
  }
  #guard(job: Job): void { if (!this.#current(job)) throw new Error("Diagnostic request is no longer current."); }
  #pump(): void {
    if (this.#closed) return;
    for (const job of this.#queued) {
      if (this.#running.size >= 4) break;
      // Source extraction invalidates conservatively per root. Serialize each
      // root while allowing independent workspaces to make progress.
      if ([...this.#running].some(active => active.root === job.root)) continue;
      this.#queued.delete(job); this.#running.add(job);
      void this.#run(job).then(job.finish, error => job.finish({ status: "failed", error })).finally(() => {
        this.#running.delete(job); if (job.root.latest.get(job.key) === job) job.root.latest.delete(job.key); this.#pump();
      });
    }
  }
  #publishSource(job: Job, current: CurrentSourcePublication): void {
    this.#guard(job);
    const declarations = current.bindings.declarations;
    const diagnostics = [...current.bindings.diagnostics, ...(current.kind === "published" ? current.publication.result.context.diagnostics : [])];
    const unique = new Map(diagnostics.map(item => [encodeJson(item), item]));
    const ticket = job.ticket ?? this.#collections.begin(job.owner); job.ticket = ticket; this.#guard(job);
    const projection = projectDiagnostics({ reportUri: ticket.reportUri,
      caption: current.kind === "parse_error" ? "Current source could not be parsed." : "Current source architecture diagnostics.",
      findings: bindingDiagnosticFindings([...unique.values()], declarations), documents: [{ uri: current.capture.source.uri, text: current.capture.text }] });
    this.#guard(job);
    if (this.#collections.publish(ticket, projection)) job.delivered = ticket.reportUri;
  }
  async #verify(job: Job): Promise<void> {
    this.#guard(job); const { lease } = job;
    await recheckMachineDependencies({ machine: lease.machine, nativeLimits: lease.client.capabilities.limits, signal: job.controller.signal,
      queries: { listDependencies: (request, options) => readMachine(lease.client, "computwin_list_dependencies", request, options) } }, lease.dependencies);
    this.#guard(job); await this.targets.verifySelected(job.root.folderUri, lease.target); this.#guard(job);
  }
  async #machine(job: Job): Promise<void> {
    let caption: string, findings: readonly DiagnosticFinding[];
    try { ({ caption, findings } = await collectValidation(job.lease, job.controller.signal, this.validationLimits)); }
    catch (error) {
      this.#guard(job);
      caption = "Native validation is unavailable; no successful validation result is implied.";
      findings = [...(error instanceof ValidationWalkError && error.native ? nativeDiagnosticFindings(error.native.error.diagnostics) : []), {
        id: "native-validation-unavailable", code: "VALIDATION_UNAVAILABLE", severity: "warning", message: message(error), locations: [],
      }];
    }
    this.#guard(job);
    const references = new Map<string, { uri: string; sha256: string } | null>();
    for (const finding of findings) for (const location of finding.locations) if (location.span) {
      const previous = references.get(location.uri);
      references.set(location.uri, previous === null || (previous && previous.sha256 !== location.sha256) ? null : location);
    }
    const inventory = this.vscode.workspace.textDocuments.filter(doc => !doc.isClosed && doc.uri.scheme === "file");
    const buffers = inventory.map(doc => ({ doc, path: canonical(doc.uri.fsPath), version: doc.version, dirty: doc.isDirty }));
    const documents: DiagnosticDocument[] = [], captures: { current: () => boolean }[] = [], paths = new Set<string>();
    let bytes = 0;
    for (const ref of references.values()) if (ref) {
      try {
        const capture = await captureMachineSource(ref, job.lease.target.configuration.allowed_root_uris, job.controller.signal);
        this.#guard(job); captures.push(capture);
        const path = fileURLToPath(ref.uri), aliases = buffers.filter(item => item.path === path);
        paths.add(path); for (const alias of aliases) paths.add(alias.doc.uri.fsPath);
        // A BOM stripped on open or any differing/ambiguous buffer prevents
        // exact offsets. The original location remains inert report evidence.
        if (aliases.length > 1 || aliases.some(item => item.dirty || item.doc.getText() !== capture.text)
          || (aliases.length === 0 && capture.text.startsWith("\uFEFF"))) continue;
        bytes += Buffer.byteLength(capture.text);
        documents.push({ uri: ref.uri, text: capture.text });
      } catch (error) { this.#guard(job); /* Unavailable or unauthorized ranges stay in the report. */ }
    }
    await this.#verify(job);
    const currentInventory = this.vscode.workspace.textDocuments.filter(doc => !doc.isClosed && doc.uri.scheme === "file");
    if (inventory.length !== currentInventory.length || buffers.some(({ doc, path, version, dirty }) => !currentInventory.includes(doc)
      || doc.version !== version || doc.isDirty !== dirty || canonical(doc.uri.fsPath) !== path) || captures.some(capture => !capture.current())) {
      throw new Error("Native diagnostic source text changed before publication.");
    }
    // Check actual text even if an editor event/version update was missed.
    for (const document of documents) for (const { doc, path } of buffers) if (path === fileURLToPath(document.uri)
      && doc.getText() !== document.text) throw new Error("Native diagnostic editor text changed before publication.");
    this.#guard(job);
    job.root.watcher.replace([...paths].map(path => ({ uri: this.vscode.Uri.file(path).toString(), kind: "file" })));
    job.root.referencePaths = [...paths];
    const ticket = job.ticket!;
    const projection = projectDiagnostics({ reportUri: ticket.reportUri, caption, findings, documents });
    this.#guard(job);
    if (this.#collections.publish(ticket, projection)) job.delivered = ticket.reportUri;
  }
  async #run(job: Job): Promise<DiagnosticRefresh> {
    try {
      this.#guard(job);
      if (job.request) {
        // Open provenance documents can outlive the native worker that owned
        // them. Retiring that source's diagnostics must not invalidate the
        // current application documents in the same workspace. This preflight
        // is scheduling only; SourcePublications still verifies all input bytes.
        try {
          const source = await realpath(fileURLToPath(job.request.sourceUri));
          this.#guard(job);
          // A manifest is a configuration input, never its own application
          // source. Include aliases in this scheduling exclusion.
          if (sameInputPath(source, fileURLToPath(job.lease.target.configuration.manifest.revision.uri))) {
            this.#collections.clearOwner(job.owner);
            return { status: "unavailable" };
          }
        }
        catch (error) {
          this.#guard(job);
          if (!["ENOENT", "ENOTDIR"].includes((error as NodeJS.ErrnoException).code ?? "")) throw error;
          this.#collections.clearOwner(job.owner);
          return { status: "unavailable" };
        }
        this.#guard(job);
        await this.sources.publish(job.request, { signal: job.controller.signal, consume: current => this.#publishSource(job, current) });
      }
      else await this.#machine(job);
      if (!this.#current(job)) return { status: "superseded" };
      if (job.delivered) return { status: "published", reportUri: job.delivered };
      this.#collections.clearOwner(job.owner); return { status: "unavailable" };
    } catch (error) {
      if (!this.#current(job)) return { status: "superseded" };
      this.#collections.clearOwner(job.owner); this.#output.appendLine(message(error)); return { status: "failed", error };
    }
  }
  async settled(): Promise<void> {
    do {
      for (const root of this.#roots.values()) if (root.timer) { clearTimeout(root.timer); delete root.timer; this.#event(() => this.#refresh(root)); }
      this.#pump(); await Promise.all([...this.#queued, ...this.#running].map(job => job.finished));
      // Let completion cleanup release the per-root slot before observing idle.
      await Promise.resolve();
    } while (this.pending || [...this.#roots.values()].some(root => root.timer));
  }
  dispose(): void {
    if (this.#closed) return; this.#closed = true;
    for (const subscription of this.#subscriptions.splice(0).reverse()) subscription.dispose();
    for (const root of this.#roots.values()) { this.#clear(root); root.watcher.dispose(); }
    this.#roots.clear(); this.#collections.dispose(); this.#output.dispose();
  }
  async close(): Promise<void> { this.dispose(); await this.settled(); }
}
