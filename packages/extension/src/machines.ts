import type * as VSCode from "vscode";
import { developmentContractVersion, encodeJson, parseJson } from "@memdev/contracts";
import { recheckMachineDependencies, type CollectDependenciesInput, type DeepReadonly, type MachineDependencies, type ResolvedMachine } from "@memdev/core";
import { TargetSessionClient, type ClientOptions, type CallOptions } from "./targetClient.js";
import { WorkspaceTargets, type SelectedTarget } from "./configuration.js";
import { readServerLaunch, serverSettings } from "./serverLaunch.js";

export type MachineConnection = Pick<TargetSessionClient, "call" | "close" | "closed" | "capabilities" | "serverInfo" | "onDidClose">;
export type ConnectMachine = (options: ClientOptions, callOptions: CallOptions) => Promise<MachineConnection>;
export interface ResolvedMachineLease {
  readonly target: SelectedTarget; readonly client: MachineConnection;
  readonly machine: DeepReadonly<ResolvedMachine>; readonly dependencies: MachineDependencies;
}
export interface MachineState {
  readonly folderUri: string; readonly status: "waiting" | "resolving" | "resolved" | "error";
  readonly message: string; readonly generation: number;
}
export interface ResolveMachineRequest { workspaceUri: string }
interface Root {
  folder: VSCode.WorkspaceFolder; generation: number; armed: boolean; state: MachineState;
  value: ResolvedMachineLease | undefined; latest: Job | undefined; tail: Promise<void>;
  timer: ReturnType<typeof setTimeout> | undefined; cleanupError: unknown;
  disconnect: (() => void) | undefined;
}
interface Job { root: Root; controller: AbortController; finished: Promise<ResolvedMachineLease> }
const text = (error: unknown): string => String(error instanceof Error ? error.message : error).replace(/[\r\n]/g, " ").slice(0, 2048);
const copy = <T>(value: T): T => parseJson(encodeJson(value)).value as T;

/** One extension-owned native session per explicitly activated workspace root.
 * Each replacement waits for the previous child to close. Independent CLI
 * sessions never enter this registry.
 */
export class WorkspaceMachines implements VSCode.Disposable {
  #roots = new Map<string, Root>();
  #jobs = new Set<Job>();
  #closingClients = new Set<Promise<void>>();
  #closed = false;
  #closing: Promise<void> | undefined;
  #cleanupError: unknown;
  readonly #events: VSCode.EventEmitter<MachineState>;
  readonly #subscriptions: VSCode.Disposable[] = [];
  constructor(private readonly vscode: typeof VSCode, private readonly targets: WorkspaceTargets,
    private readonly connect: ConnectMachine = TargetSessionClient.connect) {
    this.#events = new vscode.EventEmitter<MachineState>();
    this.#subscriptions.push(this.#events);
    try {
      this.#subscriptions.push(targets.onDidChangeTarget(event => {
        const root = this.#roots.get(event.folderUri); if (!root) return;
        if (event.kind === "removed") { this.#roots.delete(event.folderUri); this.#discard(root, "Workspace removed."); }
        else if (event.kind === "invalidated") this.#discard(root, "Waiting for saved target inputs.");
        else this.#schedule(root);
      }));
      this.#subscriptions.push(vscode.workspace.onDidChangeConfiguration(event => {
        for (const root of this.#roots.values()) if (event.affectsConfiguration(serverSettings, root.folder.uri)) {
          this.#discard(root, "CompuTwin launch settings changed."); this.#schedule(root);
        }
      }));
      this.#subscriptions.push(vscode.commands.registerCommand("memdev.resolveMachine", async (request?: ResolveMachineRequest) => {
        if (this.#closed) return;
        try {
          if (!vscode.workspace.isTrusted) throw new Error("Machine resolution requires a trusted workspace.");
          if (request !== undefined && (!request || typeof request !== "object" || typeof request.workspaceUri !== "string")) throw new Error("Resolve-machine arguments must name an open workspace URI.");
          const folders = (vscode.workspace.workspaceFolders ?? []).filter(folder => folder.uri.scheme === "file");
          const active = vscode.window.activeTextEditor?.document.uri;
          const folder = request ? folders.find(folder => folder.uri.toString() === request.workspaceUri)
            : (active && vscode.workspace.getWorkspaceFolder(active)) || (folders.length === 1 ? folders[0]
              : (await vscode.window.showQuickPick(folders.map(folder => ({ label: folder.name, description: folder.uri.fsPath, folder })), { title: "Select workspace to resolve" }))?.folder);
          if (!folder) { if (request || folders.length === 0) throw new Error("Open a filesystem workspace and select a CompuTwin target first."); return; }
          const receipt = await vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title: `Resolving CompuTwin: ${folder.name}`, cancellable: true }, async (_progress, token) => {
            const controller = new AbortController(), cancellation = token.onCancellationRequested(() => controller.abort(new Error("Machine resolution cancelled.")));
            if (token.isCancellationRequested) controller.abort(new Error("Machine resolution cancelled."));
            try {
              const result = await this.resolve(folder.uri.toString(), { signal: controller.signal });
              if (this.current(folder.uri.toString()) !== result) throw new Error("Machine resolution was superseded before its command receipt.");
              // Detached command receipt, not a handle that a separate client can use.
              return copy({ workspace_uri: result.target.selection.workspace_uri, profile: result.target.selection.profile,
                machine: result.machine, server: result.client.serverInfo, features: result.client.capabilities.features });
            } finally { cancellation.dispose(); }
          });
          return receipt;
        } catch (error) {
          if (!this.#closed) void vscode.window.showErrorMessage(`Cannot resolve CompuTwin machine: ${text(error)}`);
          throw error;
        }
      }));
    } catch (error) { this.dispose(); throw error; }
  }
  get onDidChangeMachine(): VSCode.Event<MachineState> { return this.#events.event; }
  get pending(): number { return this.#jobs.size; }
  state(folderUri: string): MachineState | undefined { this.current(folderUri); return this.#roots.get(folderUri)?.state; }
  /** Cached ownership only. Native queries and final publication still require
   * dependency/source checks; this getter cannot prove current disk contents.
   */
  current(folderUri: string): ResolvedMachineLease | undefined {
    const root = this.#roots.get(folderUri), value = root?.value;
    if (!root || !value) return;
    if (this.#closed || !this.vscode.workspace.isTrusted || value.client.closed || this.targets.selected(folderUri) !== value.target) {
      this.#discard(root, "Machine session is no longer current; resolve again."); return;
    }
    return value;
  }
  #set(root: Root, status: MachineState["status"], message: string): void {
    root.state = Object.freeze({ folderUri: root.folder.uri.toString(), status, message, generation: root.generation });
    if (!this.#closed && this.#roots.get(root.state.folderUri) === root) {
      const target = this.targets.selected(root.state.folderUri);
      if (target) this.targets.describeMachine(root.state.folderUri, target, message);
      this.#events.fire(root.state);
    }
  }
  #closeClient(root: Root, client: MachineConnection): Promise<void> {
    const closing = Promise.resolve().then(() => client.close()).catch(error => {
      root.cleanupError = error; this.#cleanupError ??= error;
      this.#set(root, "error", `Native process cleanup failed: ${text(error)}`); throw error;
    });
    this.#closingClients.add(closing);
    void closing.then(() => this.#closingClients.delete(closing), () => this.#closingClients.delete(closing));
    return closing;
  }
  #discard(root: Root, message: string): void {
    root.generation++;
    if (root.timer) { clearTimeout(root.timer); root.timer = undefined; }
    const previous = root.latest, value = root.value;
    root.latest = undefined; root.value = undefined;
    root.disconnect?.(); root.disconnect = undefined;
    if (value) root.tail = Promise.allSettled([root.tail, this.#closeClient(root, value.client)]).then(() => {});
    const workspaceUri = value?.target.selection.workspace_uri ?? this.targets.selected(root.folder.uri.toString())?.selection.workspace_uri;
    if (workspaceUri) this.targets.publications.invalidate(workspaceUri, "machine");
    previous?.controller.abort(new Error(message));
    if (value) this.targets.describeMachine(root.folder.uri.toString(), value.target, message);
    this.#set(root, "waiting", message);
  }
  #schedule(root: Root): void {
    if (this.#closed || !root.armed || root.latest || !this.vscode.workspace.isTrusted || !this.targets.selected(root.folder.uri.toString())) return;
    if (root.timer) clearTimeout(root.timer);
    root.timer = setTimeout(() => {
      root.timer = undefined;
      if (this.#roots.get(root.folder.uri.toString()) !== root) return;
      const work = this.resolve(root.folder.uri.toString()), generation = root.generation;
      void work.catch(error => {
        if (!this.#closed && root.generation === generation && root.state.status === "waiting") this.#set(root, "error", text(error));
      });
    }, 100);
  }
  #guard(job: Job): void {
    job.controller.signal.throwIfAborted();
    if (this.#closed || !this.vscode.workspace.isTrusted || this.#roots.get(job.root.folder.uri.toString()) !== job.root || job.root.latest !== job) throw new Error("Machine resolution superseded by a changed workspace.");
    if (job.root.cleanupError) throw new Error(`Previous native process cleanup failed: ${text(job.root.cleanupError)}`);
  }
  resolve(folderUri: string, options: { signal?: AbortSignal } = {}): Promise<ResolvedMachineLease> {
    const external = options.signal;
    if (this.#closed) return Promise.reject(new Error("Machine resolution is closed."));
    if (!this.vscode.workspace.isTrusted) return Promise.reject(new Error("Machine resolution requires a trusted workspace."));
    const folder = this.vscode.workspace.workspaceFolders?.find(folder => folder.uri.scheme === "file" && folder.uri.toString() === folderUri);
    if (!folder) return Promise.reject(new Error("Machine resolution requires an open filesystem workspace."));
    if (external?.aborted) return Promise.reject(external.reason);
    let root = this.#roots.get(folderUri);
    if (!root) {
      root = { folder, generation: 0, armed: false, value: undefined, latest: undefined, tail: Promise.resolve(), timer: undefined, cleanupError: undefined, disconnect: undefined, state: undefined! };
      this.#roots.set(folderUri, root);
    }
    root.armed = true;
    const generation = root.generation + 1;
    this.#discard(root, "Refreshing the selected machine.");
    if (root.generation !== generation || this.#closed || this.#roots.get(folderUri) !== root) return Promise.reject(new Error("Machine resolution superseded by another request."));
    const previous = root.tail, job: Job = { root, controller: new AbortController(), finished: undefined! };
    root.latest = job; this.#jobs.add(job);
    const cancel = (): void => {
      if (root.latest === job) this.#discard(root, "Machine resolution cancelled.");
      else job.controller.abort(external?.reason);
    };
    external?.addEventListener("abort", cancel, { once: true });
    job.finished = Promise.resolve().then(async () => {
      let client: MachineConnection | undefined;
      try {
        await previous; this.#guard(job);
        const target = this.targets.selected(folderUri) ?? await this.targets.refreshSelected(folderUri); this.#guard(job);
        if (!target) throw new Error("Save machine inputs and select a valid CompuTwin target before resolving.");
        await this.targets.verifySelected(folderUri, target); this.#guard(job);
        const launch = await readServerLaunch(this.vscode, folder); this.#guard(job);
        if (!launch) throw new Error("Set memdev.computwin.executable to an explicit computwin CLI executable before resolving.");
        await this.targets.verifySelected(folderUri, target); this.#guard(job);
        client = await this.connect({ command: launch.command, args: launch.args, cwd: launch.cwd, roots: launch.roots, env: launch.env }, { signal: job.controller.signal });
        this.#guard(job);
        const machine = await client.call("computwin_resolve_machine", { contract_version: developmentContractVersion, source_uri: target.machineUri }, { signal: job.controller.signal });
        this.#guard(job);
        if (machine.status !== "ok") throw new Error(`Native machine resolution failed: ${machine.error.code}: ${machine.error.message}`);
        const connection = client;
        const input: CollectDependenciesInput = {
          machine, nativeLimits: client.capabilities.limits, signal: job.controller.signal,
          queries: { listDependencies: (request, options) => connection.call("computwin_list_dependencies", request, options) },
        };
        const dependencies = await this.targets.trackMachineDependencies(folderUri, target, input);
        this.#guard(job);
        const currentLaunch = await readServerLaunch(this.vscode, folder); this.#guard(job);
        if (!currentLaunch || currentLaunch.version !== launch.version || client.closed) throw new Error("Native launch configuration or connection changed during resolution.");
        // Launch recapture itself awaits filesystem work. Inputs may change in
        // that interval without a delivered watcher/document event.
        await recheckMachineDependencies(input, dependencies); this.#guard(job);
        await this.targets.verifySelected(folderUri, target); this.#guard(job);
        const result = Object.freeze({ target, client, machine, dependencies });
        root.value = result; client = undefined;
        root.disconnect = connection.onDidClose(() => {
          if (root.value?.client === connection) this.#discard(root, "Native connection closed; resolve again.");
        });
        const description = `Resolved ${target.selection.profile}; ${machine.authority.evidence_level} evidence, runtime ${machine.coverage.runtime}.`;
        this.#set(root, "resolved", description);
        this.#guard(job);
        return result;
      } catch (error) {
        if (root.latest === job && !this.#closed) this.#set(root, "error", text(error));
        throw error;
      } finally {
        try { if (client) await this.#closeClient(root, client); }
        finally { external?.removeEventListener("abort", cancel); this.#jobs.delete(job); if (root.latest === job) root.latest = undefined; }
      }
    });
    root.tail = job.finished.then(() => {}, () => {});
    this.#set(root, "resolving", "Resolving saved machine inputs.");
    return job.finished;
  }
  async settled(): Promise<void> {
    while (this.#jobs.size || this.#closingClients.size) await Promise.allSettled([
      ...[...this.#jobs].map(job => job.finished), ...this.#closingClients,
    ]);
  }
  close(): Promise<void> {
    if (this.#closing) return this.#closing;
    this.#closed = true;
    for (const root of this.#roots.values()) this.#discard(root, "Extension machine sessions closed.");
    this.#roots.clear();
    for (const subscription of [...this.#subscriptions].reverse()) subscription.dispose();
    this.#closing = this.settled().then(() => { if (this.#cleanupError) throw this.#cleanupError; });
    return this.#closing;
  }
  dispose(): void { void this.close().catch(() => {}); }
}
