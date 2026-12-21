import { readMachine } from "../requests/nativeRead.js";
import type * as VSCode from "vscode";
import { randomUUID } from "node:crypto";
import { developmentContractBase, developmentContractVersion, compareMachinePageKeys, encodeJson, machineEntityKey, machinePageItemKey, validateContract, type MachinePageKey, type RtEntityRef } from "@memdev/contracts";
import { recheckMachineDependencies } from "@memdev/core";
import type { WorkspaceTargets } from "../configuration.js";
import type { HardwareSelection } from "../machineTree/tree.js";
import { machineMetadata, NativeMachineQueryError } from "./identity.js";
import { relatedEntities, renderRelationPage, type RelationPage } from "./relationReport.js";
import { sourceReferences, type MachineSourceContext } from "./sources.js";

export interface RelationSubject {
  readonly selection: HardwareSelection; readonly count: number;
  current(): boolean;
  openEntity(entity: RtEntityRef, signal: AbortSignal): Promise<VSCode.Uri>;
}
export interface MachineRelationLimits { pageSize: number; maxPages: number; maxItems: number; maxBytes: number; maxDocuments: number; maxDocumentBytes: number; maxPending: number; maxRelatedEntities: number }
const ceilings: MachineRelationLimits = { pageSize: 50, maxPages: 64, maxItems: 4096, maxBytes: 4 * 1024 * 1024, maxDocuments: 20, maxDocumentBytes: 512 * 1024, maxPending: 8, maxRelatedEntities: 256 };
const loading = "CompuTwin relations are loading. No relation records are published until the final native input checks finish.\n";
const unavailable = "Unavailable: the machine, relation page or query changed. Reopen relations from current entity details.\n";
const scheme = "memdev-relations";
const message = (error: unknown): string => String(error instanceof Error ? error.message : error).replace(/[\u0000-\u001f\u007f]/g, " ").slice(0, 2048);
interface PageState { reply: RelationPage; number: number; count: number; bytes: number; cursors: ReadonlySet<string>; last: MachinePageKey | undefined; sources: MachineSourceContext }
interface Entry { uri: VSCode.Uri; subject: RelationSubject; text: string; state?: PageState; expired: boolean; pending?: Job }
interface Job { entry: Entry; controller: AbortController; finished: Promise<VSCode.Uri | undefined> }

export class MachineRelations implements VSCode.Disposable {
  #entries = new Map<string, Entry>();
  #jobs = new Set<Job>();
  #closed = false;
  readonly #limits: MachineRelationLimits;
  readonly #events: VSCode.EventEmitter<VSCode.Uri>;
  readonly #subscriptions: VSCode.Disposable[] = [];
  constructor(private readonly vscode: typeof VSCode, private readonly targets: WorkspaceTargets,
    private readonly subject: (uri: VSCode.Uri) => RelationSubject | undefined, private readonly changed: () => void,
    limits: Partial<MachineRelationLimits> = {}) {
    for (const [name, value] of Object.entries(limits)) if (!Object.hasOwn(ceilings, name) || !Number.isSafeInteger(value) || value < 1) throw new Error("Invalid relation browsing limit.");
    this.#limits = Object.freeze({ ...ceilings, ...limits });
    this.#events = new vscode.EventEmitter<VSCode.Uri>(); this.#subscriptions.push(this.#events);
    try {
      this.#subscriptions.push(vscode.workspace.registerTextDocumentContentProvider(scheme, { onDidChange: this.#events.event, provideTextDocumentContent: uri => {
        const entry = this.#entries.get(uri.toString()); if (!entry) return unavailable;
        if (!this.#current(entry)) this.#expire(entry); return entry.text;
      } }));
      this.#subscriptions.push(vscode.workspace.onDidCloseTextDocument(document => {
        const entry = this.#entries.get(document.uri.toString());
        if (entry) { this.#expire(entry); this.#entries.delete(entry.uri.toString()); }
      }));
      for (const [name, operation] of [["memdev.openMachineRelations", "open"], ["memdev.nextMachineRelations", "next"], ["memdev.openRelatedMachineEntity", "related"]] as const) {
        this.#subscriptions.push(vscode.commands.registerCommand(name, (uri?: unknown) => this.#command(operation, uri)));
      }
    } catch (error) { this.dispose(); throw error; }
  }
  #current(entry: Entry): boolean { return !this.#closed && this.vscode.workspace.isTrusted && !entry.expired && this.#entries.get(entry.uri.toString()) === entry && entry.subject.current(); }
  #expire(entry: Entry): void {
    if (entry.expired) return;
    entry.expired = true; delete entry.state; entry.text = unavailable;
    entry.pending?.controller.abort(new Error("Relation request superseded."));
    this.changed(); this.#events.fire(entry.uri);
  }
  invalidate(): void { for (const entry of [...this.#entries.values()]) if (!this.#current(entry)) this.#expire(entry); }
  sources(uri: VSCode.Uri): MachineSourceContext | undefined {
    const entry = this.#entries.get(uri.toString());
    return entry && this.#current(entry) && !entry.pending ? entry.state?.sources : undefined;
  }
  #guard(job: Job): void {
    job.controller.signal.throwIfAborted();
    if (!this.#current(job.entry) || job.entry.pending !== job) throw new Error("Relation request is no longer current.");
  }
  async #fresh(job: Job): Promise<void> {
    this.#guard(job); const { lease, folderUri } = job.entry.subject.selection;
    await recheckMachineDependencies({ machine: lease.machine, nativeLimits: lease.client.capabilities.limits, signal: job.controller.signal,
      queries: { listDependencies: (request, options) => readMachine(lease.client, "computwin_list_dependencies", request, options) } }, lease.dependencies);
    this.#guard(job); await this.targets.verifySelected(folderUri, lease.target); this.#guard(job);
  }
  async #command(operation: "open" | "next" | "related", input?: unknown): Promise<VSCode.Uri | undefined> {
    try {
      const uri = input === undefined ? this.vscode.window.activeTextEditor?.document.uri : input;
      if (this.#closed || !this.vscode.workspace.isTrusted || !(uri instanceof this.vscode.Uri)) throw new Error("Open current CompuTwin details or a relation report first.");
      let entry: Entry | undefined;
      if (operation === "open") {
        const subject = this.subject(uri);
        if (!subject?.current()) throw new Error("Open current CompuTwin entity details to browse relations.");
        entry = { uri: this.vscode.Uri.from({ scheme, path: "/" + randomUUID() + "/relations.txt" }), subject, text: loading, expired: false };
      } else {
        entry = this.#entries.get(uri.toString());
        if (!entry || !this.#current(entry) || !entry.state) throw new Error("Open a current relation page first.");
        if (entry.pending) throw new Error("A request for this relation page is already pending.");
        if (operation === "next" && entry.state.reply.next_cursor === null) {
          void this.vscode.window.showInformationMessage("All explicit incident relations have been loaded."); return undefined;
        }
      }
      this.#entries.set(entry.uri.toString(), entry);
      const job: Job = { entry, controller: new AbortController(), finished: undefined! };
      entry.pending = job; this.#jobs.add(job); this.changed();
      job.finished = Promise.resolve().then(async () => {
        this.#guard(job); const { folderUri, lease } = job.entry.subject.selection;
        await this.targets.verifySelected(folderUri, lease.target); this.#guard(job);
        return operation === "related" ? this.#related(job) : this.#page(job);
      }).catch(async error => {
        if (operation === "related" && error instanceof NativeMachineQueryError && error.code === "ENTITY_NOT_FOUND") {
          // Native segment provenance can name a cable that is not materialized.
          // Its absence does not invalidate the relation that named it.
          try { await this.#fresh(job); } catch (failure) { this.#expire(job.entry); throw failure; }
        } else this.#expire(job.entry);
        if (operation === "open") this.#entries.delete(job.entry.uri.toString());
        throw error;
      }).finally(() => { if (job.entry.pending === job) delete job.entry.pending; this.#jobs.delete(job); });
      return await job.finished;
    } catch (error) {
      if (!this.#closed) void this.vscode.window.showErrorMessage(`Cannot browse CompuTwin relations: ${message(error)}`);
      throw error;
    }
  }
  async #page(job: Job): Promise<VSCode.Uri> {
    const entry = job.entry, previous = entry.state, subject = entry.subject, { lease, entity } = subject.selection;
    const number = (previous?.number ?? 0) + 1, count = previous?.count ?? 0;
    entry.text = loading; delete entry.state; this.#events.fire(entry.uri); this.#guard(job);
    const snapshot = lease.machine.snapshot;
    const request = { contract_version: developmentContractVersion, snapshot: { session_id: snapshot.session_id, snapshot_id: snapshot.snapshot_id, fingerprint: snapshot.fingerprint },
      // The inspected count includes every incident relation, including a
      // device's internal ports. Use that same scope for the paged view.
      entity, direction: "both" as const, ...(entity.kind === "device" ? { include_internal_ports: true } : {}),
      page_size: Math.min(this.#limits.pageSize, lease.client.capabilities.limits.max_page_size),
      ...(previous?.reply.next_cursor ? { cursor: previous.reply.next_cursor } : {}) };
    const raw = await readMachine(lease.client, "computwin_query_connections", { ...request, snapshot }, { signal: job.controller.signal }); this.#guard(job);
    const reply = validateContract(`${developmentContractBase}connections.response.schema.json`, raw, { request, limits: lease.client.capabilities.limits });
    if (reply.status !== "ok") throw new Error(`${reply.error.code}: ${reply.error.message}`);
    if (machineMetadata(reply) !== machineMetadata(lease.machine)) throw new Error("Native relations changed machine identity or evidence.");
    const accepted = count + reply.items.length, bytes = (previous?.bytes ?? 0) + Buffer.byteLength(encodeJson(reply));
    if ((reply.total_count !== undefined && reply.total_count !== subject.count) || accepted > subject.count
      || (reply.next_cursor === null ? accepted !== subject.count : accepted >= subject.count)) throw new Error("Relation pages differ from the inspected incident count.");
    let last = previous?.last; const cursors = new Set(previous?.cursors);
    for (const item of reply.items) {
      const key = machinePageItemKey("connections", item);
      if (last !== undefined && compareMachinePageKeys(last, key) >= 0) throw new Error("Relation identities repeat or move backwards across pages.");
      last = key;
    }
    if (reply.next_cursor !== null) {
      if (cursors.has(reply.next_cursor)) throw new Error("Relation continuation cursor repeats.");
      cursors.add(reply.next_cursor);
    }
    const text = renderRelationPage(reply, number, count, subject.count), textBytes = Buffer.byteLength(text);
    const document = await this.vscode.workspace.openTextDocument(entry.uri); this.#guard(job);
    await this.#fresh(job);
    // Other reports can finish while the editor open/native recheck is pending.
    entry.state = { reply, number, count: accepted, bytes, cursors, last,
      sources: Object.freeze({ selection: subject.selection, references: sourceReferences(reply.items.flatMap(item => item.evidence.source_refs)) }) };
    entry.text = text; this.#events.fire(entry.uri); this.#guard(job);
    await this.vscode.window.showTextDocument(document, { preview: false }); this.#guard(job);
    return entry.uri;
  }
  async #related(job: Job): Promise<VSCode.Uri | undefined> {
    const state = job.entry.state!;
    const entities = relatedEntities(state.reply);
    await this.#fresh(job);
    if (!entities.length) { void this.vscode.window.showInformationMessage("This page has no other explicitly referenced entities."); return undefined; }
    const items = entities.map(entity => ({ label: entity.kind, detail: machineEntityKey(entity) }));
    const byItem = new Map(items.map((item, index) => [item, machineEntityKey(entities[index]!)]));
    const cancellation = new this.vscode.CancellationTokenSource(), cancel = (): void => cancellation.cancel();
    job.controller.signal.addEventListener("abort", cancel, { once: true });
    let chosen: typeof items[number] | undefined;
    try { chosen = await this.vscode.window.showQuickPick(items, { title: "Open related CompuTwin entity", matchOnDetail: true }, cancellation.token); }
    finally { job.controller.signal.removeEventListener("abort", cancel); cancellation.dispose(); }
    this.#guard(job);
    if (!chosen) return undefined;
    const chosenKey = byItem.get(chosen);
    if (!chosenKey) throw new Error("Related entity picker returned an unknown identity.");
    await this.#fresh(job);
    const entity = validateContract(`${developmentContractBase}entity-ref.schema.json`, JSON.parse(chosenKey));
    const uri = await job.entry.subject.openEntity(entity, job.controller.signal); this.#guard(job);
    return uri;
  }
  async settled(): Promise<void> { while (this.#jobs.size) await Promise.allSettled([...this.#jobs].map(job => job.finished)); }
  dispose(): void {
    if (this.#closed) return;
    this.#closed = true;
    for (const entry of [...this.#entries.values()]) this.#expire(entry);
    for (const subscription of [...this.#subscriptions].reverse()) subscription.dispose();
    this.#entries.clear();
  }
}
