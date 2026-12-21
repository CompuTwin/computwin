import type * as VSCode from "vscode";
import { fileURLToPath } from "node:url";
import type { WorkspaceTargets, SelectedTarget } from "../configuration.js";
import {viewerFolder,viewerLaunch,prepareViewerTarget} from "./inputs.js";
import { openViewer, type OpenViewer, type ViewerSession } from "./session.js";

interface Entry { session?: ViewerSession; generation: number; tail: Promise<void>; lastTarget?: SelectedTarget; lastState?: string }

/** Protocol entry point and the small open/update/close use case. Target events
 * also drive the existing MCP owner; no viewer handle is reused as an MCP handle.
 */
export class MachineViewers implements VSCode.Disposable {
  readonly #entries = new Map<string, Entry>();
  readonly #subscriptions: VSCode.Disposable[] = [];
  readonly #closing = new Set<Promise<void>>();
  #disposed = false;
  constructor(private readonly vscode: typeof VSCode, private readonly targets: WorkspaceTargets,
    private readonly launch: OpenViewer = openViewer) {
    this.#subscriptions.push(
      vscode.commands.registerCommand("memdev.openDetachedMachineViewer", async (request?: {workspaceUri: string}) => {
        try { return await this.open(request); }
        catch (error) { this.#report(error); throw error; }
      }),
      targets.onDidChangeTarget(event => {
        if (event.kind === "removed") this.#remove(event.folderUri);
      }),
      targets.onDidChangeState(state => { void this.#update(state.folderUri); }),
    );
  }
  #report(error: unknown): void {
    if (!this.#disposed) void this.vscode.window.showErrorMessage(`CompuTwin viewer: ${error instanceof Error ? error.message : String(error)}`);
  }
  async open(request?: {workspaceUri: string}): Promise<void> {
    if (this.#disposed) return;
    const folder = await viewerFolder(this.vscode, request);
    if (!folder || this.#disposed) return;
    const uri = folder.uri.toString();
    if (this.#entries.has(uri)) return this.#entries.get(uri)!.tail;
    const target = await prepareViewerTarget(this.vscode, this.targets, folder);
    if (this.#disposed) return;
    if (this.#entries.has(uri)) return this.#entries.get(uri)!.tail;
    const launch = viewerLaunch(this.vscode, folder, target);
    const entry: Entry = {generation: 0, tail: Promise.resolve()};
    this.#entries.set(uri, entry);
    entry.tail = (async () => {
      const session = await this.launch(launch);
      entry.session = session;
      void session.exited.then(() => {
        if (this.#entries.get(uri) === entry) this.#entries.delete(uri);
      }, error => { if (this.#entries.get(uri) === entry) this.#entries.delete(uri); this.#report(error); });
    })();
    try { await entry.tail; }
    catch (error) { if (this.#entries.get(uri) === entry) this.#entries.delete(uri); throw error; }
    await this.#update(uri);
  }
  #update(uri: string): Promise<void> {
    const entry = this.#entries.get(uri);
    if (!entry || this.#disposed) return Promise.resolve();
    entry.tail = entry.tail.then(async () => {
      if (this.#disposed || this.#entries.get(uri) !== entry) return;
      const target = this.targets.selected(uri);
      const state = this.targets.states().find(state => state.folderUri === uri);
      const status = target ? "ready" : state?.status === "error" ? "error" : "waiting";
      const stateKey = target ? "ready" : `${status}:${state?.message}`;
      if (entry.lastState === stateKey && (!target || target === entry.lastTarget)) return;
      entry.lastState = stateKey;
      if (target) entry.lastTarget = target;
      await entry.session?.publish({version: 1, generation: ++entry.generation,
        status,
        source: target ? fileURLToPath(target.machineUri) : "",
        message: target ? "Saved definition selected in VS Code." : state?.message ?? "Waiting for saved machine inputs."});
    }).catch(error => this.#report(error));
    return entry.tail;
  }
  #remove(uri: string): void {
    const entry = this.#entries.get(uri); if (!entry) return;
    this.#entries.delete(uri);
    const work = entry.tail.then(() => entry.session?.close());
    this.#closing.add(work);
    void work.then(() => { this.#closing.delete(work); }, error => { this.#closing.delete(work); this.#report(error); });
  }
  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    for (const subscription of this.#subscriptions) subscription.dispose();
    for (const uri of this.#entries.keys()) this.#remove(uri);
  }
  async close(): Promise<void> { this.dispose(); await Promise.all(this.#closing); }
}
