import { readMachine } from "../requests/nativeRead.js";
import type * as VSCode from "vscode";
import { randomUUID } from "node:crypto";
import { developmentContractBase, developmentContractVersion, machineEntityKey, validateContract, type RtEntityRef } from "@memdev/contracts";
import { recheckMachineDependencies } from "@memdev/core";
import type { WorkspaceTargets } from "../configuration.js";
import type { WorkspaceMachines } from "../machines.js";
import type { HardwareSelection, MachineTree } from "../machineTree/tree.js";
import { renderMachineDetail } from "./report.js";
import { MachineSources, machineSourceReferences, type MachineSourceContext } from "./sources.js";
import { machineMetadata as metadata, NativeMachineQueryError } from "./identity.js";
import { MachineRelations, type MachineRelationLimits, type RelationSubject } from "./relations.js";

const scheme = "memdev-machine";
const loading = "CompuTwin entity details are loading. No hardware properties are published until the final native input checks finish.\n";
const unavailable = "Unavailable: the machine or entity selection changed. Reopen it from CompuTwin Hardware.\n";
const message = (error: unknown): string => String(error instanceof Error ? error.message : error).replace(/[\u0000-\u001f\u007f]/g, " ").slice(0, 2048);
interface Entry { uri: VSCode.Uri; text: string; node: unknown; origin: HardwareSelection; selection: HardwareSelection | undefined; source?: MachineSourceContext; relations?: RelationSubject }
interface Job { node: unknown; origin: HardwareSelection; selection: HardwareSelection; controller: AbortController; entry?: Entry; finished: Promise<VSCode.Uri> }
export interface MachineDetailLimits { maxDocuments: number; maxBytes: number; maxDocumentBytes: number; maxPending: number }
const ceilings: MachineDetailLimits = { maxDocuments: 20, maxBytes: 4 * 1024 * 1024, maxDocumentBytes: 512 * 1024, maxPending: 8 };

export class MachineDetails implements VSCode.Disposable {
  #documents = new Map<string, Entry>();
  #jobs = new Set<Job>();
  #closed = false;
  #bytes = 0;
  #sources: MachineSources | undefined;
  #relations: MachineRelations | undefined;
  readonly #limits: MachineDetailLimits;
  readonly #events: VSCode.EventEmitter<VSCode.Uri>;
  readonly #subscriptions: VSCode.Disposable[] = [];
  constructor(private readonly vscode: typeof VSCode, private readonly targets: WorkspaceTargets,
    private readonly machines: WorkspaceMachines, private readonly tree: MachineTree, limits: Partial<MachineDetailLimits> = {}, relationLimits: Partial<MachineRelationLimits> = {}) {
    for (const [name, value] of Object.entries(limits)) if (!Object.hasOwn(ceilings, name) || !Number.isSafeInteger(value)
      || value < 1) throw new Error("Invalid machine detail limit.");
    this.#limits = Object.freeze({ ...ceilings, ...limits });
    this.#events = new vscode.EventEmitter<VSCode.Uri>(); this.#subscriptions.push(this.#events);
    try {
      this.#subscriptions.push(vscode.workspace.registerTextDocumentContentProvider(scheme, {
        onDidChange: this.#events.event,
        provideTextDocumentContent: uri => {
          const entry = this.#documents.get(uri.toString());
          if (!entry) return unavailable;
          if (entry.selection && !this.#current(entry.node, entry.origin)) this.#expire(entry);
          return entry.text;
        },
      }));
      this.#subscriptions.push(tree.onDidChangeTreeData(() => this.#sweep()));
      this.#subscriptions.push(machines.onDidChangeMachine(() => this.#sweep()));
      this.#subscriptions.push(targets.onDidChangeTarget(() => this.#sweep()));
      this.#subscriptions.push(vscode.workspace.onDidChangeWorkspaceFolders(() => this.#sweep()));
      this.#subscriptions.push(vscode.workspace.onDidCloseTextDocument(document => {
        const entry = this.#documents.get(document.uri.toString());
        if (entry) {
          this.#drop(entry);
          for (const job of [...this.#jobs]) if (job.entry === entry) job.controller.abort(new Error("Detail document closed."));
        }
      }));
      // VS Code may keep a text model loaded after its last editor tab closes.
      // Release the view's context at tab closure instead of retaining ownership
      // until that delayed document-unload event. Another tab keeps it alive.
      if (vscode.window.tabGroups?.onDidChangeTabs) {
        this.#subscriptions.push(vscode.window.tabGroups.onDidChangeTabs(event => {
          const openUris = new Set(vscode.window.tabGroups.all.flatMap(group => group.tabs)
            .flatMap(tab => tab.input instanceof vscode.TabInputText ? [tab.input.uri.toString()] : []));
          for (const tab of event.closed) {
            if (!(tab.input instanceof vscode.TabInputText)) continue;
            const key = tab.input.uri.toString(), entry = this.#documents.get(key);
            if (!entry || openUris.has(key)) continue;
            this.#drop(entry);
            for (const job of [...this.#jobs]) if (job.entry === entry) job.controller.abort(new Error("Detail tab closed."));
          }
        }));
      }
      this.#subscriptions.push(vscode.commands.registerCommand("memdev.openMachineDetails", (node?: unknown) => this.open(node)));
      this.#relations = new MachineRelations(vscode, targets, uri => {
        const entry = this.#documents.get(uri.toString());
        return entry?.selection && this.#current(entry.node, entry.origin) ? entry.relations : undefined;
      }, () => this.#sources?.invalidate(), relationLimits);
      this.#sources = new MachineSources(vscode, targets, uri => {
        const entry = this.#documents.get(uri.toString());
        return entry?.selection && this.#current(entry.node, entry.origin) ? entry.source : this.#relations?.sources(uri);
      });
    } catch (error) { this.dispose(); throw error; }
  }
  #current(node: unknown, selection: HardwareSelection): boolean {
    if (this.#closed || !this.vscode.workspace.isTrusted || this.machines.current(selection.folderUri) !== selection.lease) return false;
    const current = this.tree.selection(node);
    return current?.lease === selection.lease && current.folderUri === selection.folderUri
      && machineEntityKey(current.entity) === machineEntityKey(selection.entity);
  }
  #expire(entry: Entry): void {
    if (!entry.selection) return;
    const retained = this.#documents.get(entry.uri.toString()) === entry;
    if (retained) this.#bytes += Buffer.byteLength(unavailable) - Buffer.byteLength(entry.text);
    entry.text = unavailable; entry.selection = undefined; entry.node = undefined; delete entry.source; delete entry.relations;
    this.#sources?.invalidate();
    if (retained) this.#events.fire(entry.uri);
  }
  #drop(entry: Entry): void {
    this.#expire(entry);
    if (this.#documents.get(entry.uri.toString()) === entry) {
      this.#documents.delete(entry.uri.toString()); this.#bytes -= Buffer.byteLength(entry.text);
    }
  }
  #sweep(): void {
    for (const entry of [...this.#documents.values()]) if (entry.selection && !this.#current(entry.node, entry.origin)) this.#expire(entry);
    for (const job of [...this.#jobs]) if (!this.#current(job.node, job.origin)) job.controller.abort(new Error("Machine detail request superseded."));
    this.#relations?.invalidate();
  }
  #guard(job: Job): void {
    job.controller.signal.throwIfAborted();
    if (!this.#current(job.node, job.origin) || (job.entry && this.#documents.get(job.entry.uri.toString()) !== job.entry)) throw new Error("Machine detail request is no longer current.");
  }
  selection(uri: VSCode.Uri): HardwareSelection | undefined {
    const entry = this.#documents.get(uri.toString());
    return entry?.selection && this.#current(entry.node, entry.origin) ? entry.selection : undefined;
  }
  async open(node: unknown, signal?: AbortSignal): Promise<VSCode.Uri> {
    const selection = this.tree.selection(node);
    return this.#open(node, selection, undefined, signal);
  }
  async #open(node: unknown, origin: HardwareSelection | undefined, related?: RtEntityRef, signal?: AbortSignal): Promise<VSCode.Uri> {
    try {
      if (!origin || !this.#current(node, origin)) throw new Error("Select a current entity in CompuTwin Hardware to open its details.");
      const selection = related ? { ...origin, entity: related } : origin;
      const job: Job = { node, origin, selection, controller: new AbortController(), finished: undefined! };
      this.#jobs.add(job);
      const cancel = (): void => job.controller.abort(signal?.reason);
      signal?.addEventListener("abort", cancel, { once: true }); if (signal?.aborted) cancel();
      job.finished = Promise.resolve().then(async () => {
        const { lease, folderUri, entity } = selection, signal = job.controller.signal;
        this.#guard(job); await this.targets.verifySelected(folderUri, lease.target); this.#guard(job);
        const snapshot = lease.machine.snapshot;
        const request = { contract_version: developmentContractVersion, snapshot: { session_id: snapshot.session_id, snapshot_id: snapshot.snapshot_id, fingerprint: snapshot.fingerprint }, entity };
        const raw = await readMachine(lease.client, "computwin_inspect_component", { ...request, snapshot }, { signal }); this.#guard(job);
        const reply = validateContract(`${developmentContractBase}inspect.response.schema.json`, raw, { request, limits: lease.client.capabilities.limits });
        if (reply.status !== "ok") throw new NativeMachineQueryError(reply.error.code, reply.error.message);
        if (metadata(reply) !== metadata(lease.machine)) throw new Error("Native detail changed machine identity or evidence.");
        const content = renderMachineDetail(reply), bytes = Buffer.byteLength(content);
        const uri = this.vscode.Uri.from({ scheme, path: "/" + randomUUID() + "/entity.txt" });
        const entry: Entry = { uri, text: loading, node, origin, selection }; job.entry = entry;
        this.#documents.set(uri.toString(), entry); this.#bytes += Buffer.byteLength(loading);
        const document = await this.vscode.workspace.openTextDocument(uri); this.#guard(job);
        // Opening the editor document is itself asynchronous. Keep its content
        // empty of model properties until the native and saved-input checks that
        // follow that await have succeeded.
        await recheckMachineDependencies({ machine: lease.machine, nativeLimits: lease.client.capabilities.limits, signal,
          queries: { listDependencies: (request, options) => readMachine(lease.client, "computwin_list_dependencies", request, options) } }, lease.dependencies);
        this.#guard(job); await this.targets.verifySelected(folderUri, lease.target); this.#guard(job);
        const total = this.#bytes - Buffer.byteLength(entry.text) + bytes;
        this.#bytes = total; entry.text = content;
        entry.source = Object.freeze({ selection, references: machineSourceReferences(reply) });
        entry.relations = Object.freeze({ selection, count: reply.detail.related_counts.relations,
          current: () => this.#current(node, origin),
          openEntity: (entity: RtEntityRef, signal: AbortSignal) => this.#open(node, origin, entity, signal),
        });
        this.#events.fire(uri); this.#guard(job);
        await this.vscode.window.showTextDocument(document, { preview: related === undefined }); this.#guard(job);
        return uri;
      }).catch(error => { if (job.entry) this.#drop(job.entry); throw error; }).finally(() => { signal?.removeEventListener("abort", cancel); this.#jobs.delete(job); });
      return await job.finished;
    } catch (error) {
      if (!this.#closed && related === undefined) void this.vscode.window.showErrorMessage(`Cannot open CompuTwin details: ${message(error)}`);
      throw error;
    }
  }
  async settled(): Promise<void> {
    while (this.#jobs.size) await Promise.allSettled([...this.#jobs].map(job => job.finished));
    await this.#sources?.settled();
    await this.#relations?.settled();
  }
  dispose(): void {
    if (this.#closed) return;
    this.#closed = true;
    this.#sources?.dispose();
    this.#relations?.dispose();
    for (const entry of [...this.#documents.values()]) this.#expire(entry);
    for (const job of [...this.#jobs]) job.controller.abort(new Error("Machine detail view closed."));
    for (const subscription of [...this.#subscriptions].reverse()) subscription.dispose();
    this.#documents.clear(); this.#bytes = 0;
  }
}
