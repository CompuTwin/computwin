import { readMachine } from "../requests/nativeRead.js";
import type * as VSCode from "vscode";
import { developmentContractBase, developmentContractVersion, compareMachinePageKeys, encodeJson, machineEntityKey, machinePageItemKey, validateContract,
  type MachinePageKey, type RtCommonEntityKind, type RtEntityRef, type RtListComponentsResponse } from "@memdev/contracts";
import { recheckMachineDependencies } from "@memdev/core";
import type { WorkspaceTargets } from "../configuration.js";
import type { ResolvedMachineLease, WorkspaceMachines } from "../machines.js";

/** Opaque view identity. Native handles and cursors stay private to the provider. */
export interface HardwareNode { readonly view: "hardware" }
interface Root {
  folder: VSCode.WorkspaceFolder; node: HardwareNode; epoch: number;
  lease: ResolvedMachineLease | undefined; groups: HardwareNode[] | undefined; error: string | undefined;
  pages: number; items: number; bytes: number;
}
interface Page {
  root: Root; lease: ResolvedMachineLease; epoch: number; kind: RtCommonEntityKind;
  number: number; count: number; cursor?: string; previous?: MachinePageKey;
  cursors: Set<string>; total?: number; children?: HardwareNode[]; pending?: Promise<HardwareNode[]>;
}
export interface HardwareSelection { readonly folderUri: string; readonly lease: ResolvedMachineLease; readonly entity: RtEntityRef }
interface NodeRecord { item: VSCode.TreeItem; root?: Root; epoch?: number; isRoot?: boolean; page?: Page; entityKey?: string; direct?: HardwareSelection }
interface Job { root: Root; controller: AbortController; finished: Promise<HardwareNode[]> }
export interface MachineTreeLimits { pageSize: number; maxPages: number; maxItems: number; maxBytes: number; maxPending: number; maxRoots: number }
const ceilings: MachineTreeLimits = { pageSize: 50, maxPages: 64, maxItems: 4096, maxBytes: 4 * 1024 * 1024, maxPending: 8, maxRoots: 32 };
const groups: ReadonlyArray<readonly [RtCommonEntityKind, string]> = [
  ["device", "Devices"], ["fabric_port", "Fabric ports"], ["internal_component", "Internal components"],
  ["panel", "Passive panels"], ["panel_port", "Panel ports"],
  ["internal_port", "Internal ports"], ["cable", "Physical cables"], ["service_resource", "Service resources"],
];
type Reply = Extract<RtListComponentsResponse, { status: "ok" }>;
const plain = (value: unknown): string => String(value instanceof Error ? value.message : value).replace(/[\u0000-\u001f\u007f]/g, " ").slice(0, 2048);
const metadata = (value: ResolvedMachineLease["machine"] | Reply): string => JSON.stringify([
  value.snapshot.session_id, value.snapshot.snapshot_id, value.snapshot.fingerprint,
  value.source.uri, value.source.sha256, value.source.kind, value.source.version,
  value.authority.policy, value.authority.evidence_level, value.authority.policy_satisfied ?? true,
  value.coverage.internal_topology, value.coverage.runtime,
]);
const evidence = (lease: ResolvedMachineLease): string => {
  const m = lease.machine;
  return `Evidence: ${m.authority.evidence_level}; policy ${m.authority.policy}; satisfied ${m.authority.policy_satisfied ?? true}\nInternal topology: ${m.coverage.internal_topology}; runtime: ${m.coverage.runtime}\nSource: ${m.source.uri}\nSource revision: ${m.source.sha256}\nSnapshot: ${m.snapshot.fingerprint}`;
};

/** Lazy native entity catalog. Kind groups and page nodes are UI organization,
 * not inferred hardware containment or connectivity. This consumer never resolves
 * or owns a machine connection; WorkspaceMachines owns its complete lifetime.
 */
export class MachineTree implements VSCode.TreeDataProvider<HardwareNode>, VSCode.Disposable {
  #roots = new Map<string, Root>();
  #nodes = new WeakMap<HardwareNode, NodeRecord>();
  #jobs = new Set<Job>();
  #closed = false;
  readonly #limits: MachineTreeLimits;
  readonly #events: VSCode.EventEmitter<HardwareNode | undefined>;
  readonly #subscriptions: VSCode.Disposable[] = [];
  constructor(private readonly vscode: typeof VSCode, private readonly targets: WorkspaceTargets,
    private readonly machines: WorkspaceMachines, limits: Partial<MachineTreeLimits> = {}) {
    for (const [name, value] of Object.entries(limits)) if (!Object.hasOwn(ceilings, name)
      || !Number.isSafeInteger(value) || value < 1) throw new Error("Invalid hardware browsing limit.");
    this.#limits = Object.freeze({ ...ceilings, ...limits });
    this.#events = new vscode.EventEmitter<HardwareNode | undefined>(); this.#subscriptions.push(this.#events);
    try {
      const changed = (folderUri: string): void => {
        const root = this.#roots.get(folderUri); if (root) { this.#sync(root); this.#events.fire(root.node); }
      };
      this.#subscriptions.push(machines.onDidChangeMachine(state => changed(state.folderUri)));
      this.#subscriptions.push(targets.onDidChangeTarget(event => changed(event.folderUri)));
      this.#subscriptions.push(vscode.workspace.onDidChangeWorkspaceFolders(() => { this.#folders(); this.#events.fire(undefined); }));
      this.#subscriptions.push(vscode.workspace.onDidGrantWorkspaceTrust(() => this.#events.fire(undefined)));
      this.#subscriptions.push(vscode.window.registerTreeDataProvider("memdev.hardware", this));
    } catch (error) { this.dispose(); throw error; }
  }
  get onDidChangeTreeData(): VSCode.Event<HardwareNode | undefined> { return this.#events.event; }
  #node(record: NodeRecord): HardwareNode {
    const node = Object.freeze({ view: "hardware" as const }); this.#nodes.set(node, record); return node;
  }
  #message(label: string, root?: Root): HardwareNode {
    return this.#node({ item: { label, collapsibleState: this.vscode.TreeItemCollapsibleState.None }, ...(root ? { root, epoch: root.epoch } : {}) });
  }
  #clear(root: Root): void {
    root.epoch++; root.groups = undefined; root.pages = root.items = root.bytes = 0;
    for (const job of [...this.#jobs]) if (job.root === root) job.controller.abort(new Error("Hardware request superseded."));
  }
  #sync(root: Root): void {
    const lease = this.machines.current(root.folder.uri.toString());
    if (lease !== root.lease) { root.lease = lease; root.error = undefined; this.#clear(root); }
  }
  #folders(): Root[] {
    const folders = (this.vscode.workspace.workspaceFolders ?? []).filter(folder => folder.uri.scheme === "file");
    const keys = new Set(folders.map(folder => folder.uri.toString()));
    for (const [key, root] of this.#roots) if (!keys.has(key)) { this.#roots.delete(key); this.#clear(root); }
    return folders.map(folder => {
      const key = folder.uri.toString(); let root = this.#roots.get(key);
      if (!root) {
        root = { folder, node: undefined!, epoch: 0, lease: undefined, groups: undefined, error: undefined, pages: 0, items: 0, bytes: 0 };
        root.node = this.#node({ root, isRoot: true, item: { id: JSON.stringify([key, "workspace"]), label: plain(folder.name), collapsibleState: this.vscode.TreeItemCollapsibleState.Collapsed } });
        this.#roots.set(key, root);
      }
      this.#sync(root); return root;
    });
  }
  #current(record: NodeRecord): boolean {
    if (this.#closed) return false;
    if (!record.root) return true;
    if (!this.vscode.workspace.isTrusted) return false;
    this.#sync(record.root);
    return this.#roots.get(record.root.folder.uri.toString()) === record.root
      && (record.isRoot || record.epoch === record.root.epoch);
  }
  getTreeItem(node: HardwareNode): VSCode.TreeItem {
    const record = this.#nodes.get(node);
    if (!record || !this.#current(record)) return { label: "Hardware unavailable; expand the current workspace.", collapsibleState: this.vscode.TreeItemCollapsibleState.None };
    if (record.isRoot) {
      const root = record.root!, lease = root.lease;
      return { ...record.item, description: root.error ? "unavailable" : lease ? lease.target.selection.profile : "unresolved",
        tooltip: root.error ?? (lease ? evidence(lease) : this.machines.state(root.folder.uri.toString())?.message ?? "Select a target and run CompuTwin: Resolve Machine.") };
    }
    return { ...record.item, ...(record.entityKey ? { command: {
      command: "memdev.openMachineDetails", title: "Open CompuTwin entity details", arguments: [node],
    } } : {}) };
  }
  /** Only currently retained native entity nodes can authorize a detail query.
   * Project v1 identity fields; neither copied nodes nor displayed labels carry
   * authority. A fresh entity value cannot mutate the retained tree record.
   */
  selection(node: unknown): HardwareSelection | undefined {
    if (!node || typeof node !== "object") return;
    const record = this.#nodes.get(node as HardwareNode);
    if (record?.direct) return !this.#closed && this.vscode.workspace.isTrusted && this.machines.current(record.direct.folderUri) === record.direct.lease ? record.direct : undefined;
    if (!record?.entityKey || !this.#current(record) || !record.root?.lease || record.root.error) return;
    return Object.freeze({ folderUri: record.root.folder.uri.toString(), lease: record.root.lease,
      entity: validateContract(`${developmentContractBase}entity-ref.schema.json`, JSON.parse(record.entityKey)) });
  }
  /** Internal reference from verified code context; no tree page needs to be loaded. */
  reference(selection: HardwareSelection): HardwareNode {
    if (this.#closed || !this.vscode.workspace.isTrusted || this.machines.current(selection.folderUri) !== selection.lease) throw new Error("Hardware selection changed");
    const entity = validateContract(`${developmentContractBase}entity-ref.schema.json`, selection.entity);
    return this.#node({ item: new this.vscode.TreeItem(machineEntityKey(entity)), direct: Object.freeze({...selection,entity}) });
  }
  async getChildren(node?: HardwareNode): Promise<HardwareNode[]> {
    if (this.#closed) return [];
    if (!this.vscode.workspace.isTrusted) return node ? [] : [this.#message("Trust this workspace to browse CompuTwin hardware.")];
    if (!node) {
      const roots = this.#folders(), items = roots.map(root => root.node);
      if (!items.length) return [this.#message("Open a filesystem workspace to browse CompuTwin hardware.")];
      return items;
    }
    const record = this.#nodes.get(node); if (!record || !this.#current(record)) return [];
    if (record.isRoot) {
      const root = record.root!, lease = root.lease;
      if (root.error) return [this.#message(`Hardware unavailable: ${root.error} Resolve the machine again.`, root)];
      if (!lease) return [this.#message(this.machines.state(root.folder.uri.toString())?.message ?? "Select a target and run CompuTwin: Resolve Machine.", root)];
      root.groups ??= groups.map(([kind, label]) => {
        if (!lease.client.capabilities.entity_kinds.includes(kind)) return this.#message(`${label}: unsupported by this server`, root);
        if (kind.startsWith("internal_") && lease.machine.coverage.internal_topology === "not_modeled") return this.#message(`${label}: topology not modeled`, root);
        return this.#pageNode({ root, lease, epoch: root.epoch, kind, number: 1, count: 0, cursors: new Set() }, label);
      });
      return [...root.groups];
    }
    return record.page ? this.#read(record.page) : [];
  }
  #pageNode(page: Page, label: string): HardwareNode {
    return this.#node({ root: page.root, epoch: page.epoch, page, item: {
      id: JSON.stringify([page.root.folder.uri.toString(), page.lease.target.selection.profile, page.kind, "page", page.number]),
      label, collapsibleState: this.vscode.TreeItemCollapsibleState.Collapsed,
      tooltip: `${page.kind}; page ${page.number}\n${evidence(page.lease)}`,
    } });
  }
  #guard(page: Page, signal: AbortSignal): void {
    signal.throwIfAborted();
    if (!this.#current({ item: {}, root: page.root, epoch: page.epoch }) || page.root.lease !== page.lease || page.root.error) throw new Error("Hardware request is no longer current.");
  }
  #read(page: Page): Promise<HardwareNode[]> {
    if (page.pending) return page.pending;
    const job: Job = { root: page.root, controller: new AbortController(), finished: undefined! };
    const { root, lease } = page, signal = job.controller.signal;
    this.#jobs.add(job);
    job.finished = Promise.resolve().then(async () => {
      this.#guard(page, signal);
      await this.targets.verifySelected(root.folder.uri.toString(), lease.target); this.#guard(page, signal);
      let reply: Reply | undefined;
      if (!page.children) {
        const snapshot = lease.machine.snapshot;
        const request = { contract_version: developmentContractVersion, snapshot: { session_id: snapshot.session_id, snapshot_id: snapshot.snapshot_id, fingerprint: snapshot.fingerprint },
          kinds: [page.kind] as [RtCommonEntityKind], page_size: Math.min(this.#limits.pageSize, lease.client.capabilities.limits.max_page_size), ...(page.cursor ? { cursor: page.cursor } : {}) };
        const raw = await readMachine(lease.client, "computwin_list_components", { ...request, snapshot }, { signal }); this.#guard(page, signal);
        const checked = validateContract(`${developmentContractBase}list-components.response.schema.json`, raw, { request, limits: lease.client.capabilities.limits });
        if (checked.status !== "ok") throw new Error(`${checked.error.code}: ${checked.error.message}`);
        if (metadata(checked) !== metadata(lease.machine)) throw new Error("Hardware page changed native identity or evidence.");
        const total = page.total ?? checked.total_count, count = page.count + checked.items.length;
        if ((page.total !== undefined && checked.total_count !== undefined && page.total !== checked.total_count)
          || (total !== undefined && (count > total || (checked.next_cursor === null ? count !== total : count >= total)))) throw new Error("Hardware page count changed or ended before completion.");
        let previous = page.previous;
        for (const item of checked.items) {
          const key = machinePageItemKey("components", item);
          if (previous !== undefined && compareMachinePageKeys(previous, key) >= 0) throw new Error("Hardware entities repeated or moved backwards across pages.");
          previous = key;
        }
        if (checked.next_cursor !== null && (page.cursors.has(checked.next_cursor) || checked.items.length === 0)) throw new Error("Hardware pagination repeated a cursor or made no progress.");
        reply = checked;
      }
      await recheckMachineDependencies({ machine: lease.machine, nativeLimits: lease.client.capabilities.limits, signal,
        queries: { listDependencies: (request, options) => readMachine(lease.client, "computwin_list_dependencies", request, options) } }, lease.dependencies);
      this.#guard(page, signal);
      await this.targets.verifySelected(root.folder.uri.toString(), lease.target); this.#guard(page, signal);
      if (reply) {
        const bytes = Buffer.byteLength(encodeJson(reply));
        const children = reply.items.map(item => this.#node({ root, epoch: page.epoch, entityKey: machineEntityKey(item.entity), item: {
          id: JSON.stringify([root.folder.uri.toString(), lease.target.selection.profile, "entity", machineEntityKey(item.entity)]),
          label: plain(item.label), description: machineEntityKey(item.entity), collapsibleState: this.vscode.TreeItemCollapsibleState.None,
          tooltip: `${plain(item.label)}\nEntity: ${machineEntityKey(item.entity)}\n${evidence(lease)}\nSource references: ${encodeJson(item.source_refs)}`,
        } }));
        if (reply.next_cursor !== null) children.push(this.#pageNode({ root, lease, epoch: page.epoch, kind: page.kind, number: page.number + 1,
          count: page.count + reply.items.length, cursor: reply.next_cursor, previous: machinePageItemKey("components", reply.items.at(-1)!),
          cursors: new Set([...page.cursors, reply.next_cursor]), ...((page.total ?? reply.total_count) !== undefined ? { total: page.total ?? reply.total_count } : {}),
        }, `Next page (${page.number + 1})`));
        if (!children.length) children.push(this.#message("No entities of this kind in this snapshot.", root));
        root.pages++; root.items += reply.items.length; root.bytes += bytes; page.children = children;
      }
      return [...page.children!];
    }).catch(error => {
      if (signal.aborted || !this.#current({ item: {}, root, epoch: page.epoch })) return [];
      const message = plain(error), epoch = root.epoch + 1;
      root.error = message; this.#clear(root);
      // Cancelling a sibling call can close the shared native session. Events
      // may also synchronously start newer work. Neither can publish this error
      // under the identity of the new session or workspace state.
      if (!this.#current({ item: {}, root, epoch }) || root.lease !== lease) return [];
      this.#events.fire(root.node);
      if (!this.#current({ item: {}, root, epoch }) || root.lease !== lease) return [];
      return [this.#message(`Hardware unavailable: ${message} Resolve the machine again.`, root)];
    }).finally(() => { this.#jobs.delete(job); delete page.pending; });
    page.pending = job.finished; return job.finished;
  }
  async settled(): Promise<void> { while (this.#jobs.size) await Promise.allSettled([...this.#jobs].map(job => job.finished)); }
  dispose(): void {
    if (this.#closed) return;
    this.#closed = true;
    for (const root of this.#roots.values()) this.#clear(root);
    this.#roots.clear(); this.#nodes = new WeakMap();
    for (const subscription of [...this.#subscriptions].reverse()) subscription.dispose();
  }
}
