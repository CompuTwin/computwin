import type * as VSCode from "vscode";
import { lstat, realpath } from "node:fs/promises";
import { isAbsolute, join, relative, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { encodeJson, parseJson } from "@memdev/contracts";
import { collectMachineDependencies, recheckMachineDependencies, loadManifest, resolveProfileMachine, selectProfile, verifyManifest,
  type CollectDependenciesInput, type MachineDependencies, type WorkspaceManifest, type ProfileSelection } from "@memdev/core";
import { ScopePublicationCoordinator, type InvalidationReason } from "./requests/publication.js";
import { InputWatchSet, sameInputPath, type WatchedInput } from "./watchers/inputs.js";

export interface SelectTargetRequest { workspaceUri: string; profile: string }
export interface SelectedTarget {
  readonly configuration: WorkspaceManifest; readonly selection: ProfileSelection; readonly machineUri: string;
}
export interface TargetState {
  readonly folderUri: string; readonly workspaceUri: string | null; readonly profile: string | null;
  readonly machineUri: string | null; readonly status: "unselected" | "loading" | "selected" | "unapplied" | "error";
  readonly message: string;
}
export interface TargetEvent { readonly folderUri: string; readonly kind: "invalidated" | "ready" | "removed" }
interface Root {
  folder: VSCode.WorkspaceFolder; epoch: number; profile: string | undefined;
  workspaceUri: string | undefined; target: SelectedTarget | undefined;
  state: TargetState; basePaths: string[]; paths: string[]; watcher: InputWatchSet;
  dependencies: DependencyKnowledge | undefined; pendingPaths: string[] | undefined;
  dependencyController: AbortController | undefined;
  timer: ReturnType<typeof setTimeout> | undefined;
  running: Promise<void> | undefined; queuedEpoch: number | undefined;
}
interface DependencyKnowledge { key: string; files: readonly string[]; directories: readonly string[] }
const preference = (uri: string): string => `memdev.profile:${uri}`;
const message = (error: unknown): string => error instanceof Error ? error.message : String(error);
const copy = <T>(value: T): T => parseJson(encodeJson(value)).value as T;
const dependencyScope = (target: SelectedTarget): string => JSON.stringify([target.configuration.workspace_uri,
  target.selection.profile, target.selection.manifest.uri, target.selection.manifest.sha256, target.machineUri]);
const watched = (paths: readonly string[], directories: readonly string[] = []): WatchedInput[] => [
  ...paths.map(path => ({ kind: "file" as const, uri: pathToFileURL(path).href })),
  ...directories.map(path => ({ kind: "directory" as const, uri: pathToFileURL(path).href })),
];
const inputPaths = (root: Root): readonly string[] => root.pendingPaths ? [...root.paths, ...root.pendingPaths] : root.paths;

/** Per-workspace target choices and prompt editor invalidation. Selecting a
 * target establishes its saved configuration/path, not native model validity.
 */
export class WorkspaceTargets implements VSCode.Disposable {
  #roots = new Map<string, Root>();
  #subscriptions: VSCode.Disposable[] = [];
  #closed = false;
  #command = 0;
  #persistence: Promise<void> = Promise.resolve();
  #loads = new Set<Promise<void>>();
  #aliases = new Map<string, Promise<void>>();
  #loading = 0;
  #selecting = 0;
  #dependencyPending = 0;
  #status: VSCode.StatusBarItem;
  readonly #publications: ScopePublicationCoordinator;
  readonly #events: VSCode.EventEmitter<TargetEvent>;
  readonly #stateEvents: VSCode.EventEmitter<TargetState>;
  constructor(private readonly vscode: typeof VSCode, private readonly context: VSCode.ExtensionContext,
    publications = new ScopePublicationCoordinator()) {
    this.#publications = publications;
    this.#events = new vscode.EventEmitter<TargetEvent>();
    this.#stateEvents = new vscode.EventEmitter<TargetState>();
    this.#status = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 10);
    this.#status.command = "memdev.selectTarget";
    this.#subscriptions.push(this.#events, this.#stateEvents, this.#status,
      vscode.commands.registerCommand("memdev.selectTarget", async (request?: SelectTargetRequest) => {
        try { return await this.select(request); }
        catch (error) { if (!this.#closed) void vscode.window.showErrorMessage(`Cannot select CompuTwin target: ${message(error)}`); throw error; }
      }),
      vscode.workspace.onDidChangeWorkspaceFolders(event => {
        for (const folder of event.removed) this.#remove(folder.uri.toString());
        for (const folder of event.added) this.#add(folder);
        this.#render();
      }),
      vscode.workspace.onDidOpenTextDocument(document => this.#document(document, !document.isDirty)),
      vscode.workspace.onDidChangeTextDocument(event => this.#document(event.document)),
      vscode.workspace.onDidSaveTextDocument(document => this.#document(document)),
      vscode.workspace.onDidCloseTextDocument(document => this.#document(document)),
      vscode.window.onDidChangeActiveTextEditor(() => this.#render()),
    );
    for (const folder of vscode.workspace.workspaceFolders ?? []) this.#add(folder);
    this.#render();
  }
  get publications(): ScopePublicationCoordinator { return this.#publications; }
  get onDidChangeState(): VSCode.Event<TargetState> { return this.#stateEvents.event; }
  get onDidChangeTarget(): VSCode.Event<TargetEvent> { return this.#events.event; }
  states(): readonly TargetState[] { return Object.freeze([...this.#roots.values()].map(root => root.state)); }
  selected(folderUri: string): SelectedTarget | undefined {
    const root = this.#roots.get(folderUri);
    return root?.state.status === "selected" ? root.target : undefined;
  }
  /** Recheck saved selection and dirty machine inputs before using a cached target. */
  async verifySelected(folderUri: string, target: SelectedTarget): Promise<void> {
    const root = this.#roots.get(folderUri);
    const guard = (): void => {
      if (!root || !this.#alive(root) || this.selected(folderUri) !== target) throw new Error("Machine resolution requires the current selected target.");
    };
    guard();
    const paths = [...root!.paths];
    try {
      const machine = await resolveProfileMachine(target.configuration, target.selection); guard();
      if (machine.source_uri !== target.machineUri) throw new Error("Selected machine path changed; reload the target.");
      const dirty = await this.#dirty(paths); guard();
      if (dirty) {
        root!.paths = paths;
        this.#schedule(root!, "unapplied_machine_changes");
        throw new Error("Machine inputs have unsaved changes. Save them before resolving this target.");
      }
    } catch (error) {
      if (root && this.#alive(root) && this.selected(folderUri) === target) this.#schedule(root, "revision_changed");
      throw error;
    }
  }
  /** Retry saved inputs for the explicitly chosen profile after a failed or
   * cancelled resolution. Never selects a default profile implicitly.
   */
  async refreshSelected(folderUri: string): Promise<SelectedTarget | undefined> {
    const root = this.#roots.get(folderUri);
    if (!root || !this.#alive(root) || root.profile === undefined) throw new Error("Select a CompuTwin target before resolving its machine.");
    await this.#load(root, this.#begin(root, "machine", false));
    return this.selected(folderUri);
  }
  /** Presentation of the owned session's state, never a native freshness proof. */
  describeMachine(folderUri: string, target: SelectedTarget, text: string): void {
    const root = this.#roots.get(folderUri);
    if (root && this.#alive(root) && this.selected(folderUri) === target) this.#set(root, "selected", text.slice(0, 2048));
  }
  /** Wait for currently scheduled loads in tests/host composition; no timers are forced. */
  async settled(): Promise<void> { while (this.#loads.size) await Promise.all([...this.#loads]); }
  #alive(root: Root, epoch = root.epoch): boolean {
    return !this.#closed && this.vscode.workspace.isTrusted && this.#roots.get(root.folder.uri.toString()) === root && root.epoch === epoch;
  }
  #set(root: Root, status: TargetState["status"], text: string): void {
    root.state = Object.freeze({ folderUri: root.folder.uri.toString(), workspaceUri: root.workspaceUri ?? null,
      profile: root.profile ?? null, machineUri: root.target?.machineUri ?? null, status, message: text });
    this.#render();
    this.#stateEvents.fire(root.state);
  }
  #render(): void {
    if (this.#closed) return;
    const document = this.vscode.window.activeTextEditor?.document;
    const folder = document ? this.vscode.workspace.getWorkspaceFolder(document.uri) : undefined;
    const root = folder ? this.#roots.get(folder.uri.toString()) : this.#roots.size === 1 ? [...this.#roots.values()][0] : undefined;
    this.#status.text = root?.profile ? `CompuTwin: ${root.profile}${root.state.status === "selected" ? "" : ` (${root.state.status})`}` : "CompuTwin: Select Target";
    this.#status.tooltip = root ? `${root.folder.name}: ${root.state.message}` : "Select a CompuTwin target for a workspace folder.";
    this.#roots.size ? this.#status.show() : this.#status.hide();
  }
  #invalidate(root: Root, reason: InvalidationReason): void {
    if (root.workspaceUri) this.#publications.invalidate(root.workspaceUri, reason);
  }
  #begin(root: Root, reason: InvalidationReason, notify = true): number {
    const epoch = ++root.epoch, controller = root.dependencyController;
    root.dependencyController = undefined; root.pendingPaths = undefined;
    if (root.timer) { clearTimeout(root.timer); root.timer = undefined; }
    // Gate selection access before abort callbacks can synchronously re-enter.
    root.target = undefined;
    this.#set(root, "loading", "Loading saved target configuration.");
    if (notify) this.#events.fire({ folderUri: root.folder.uri.toString(), kind: "invalidated" });
    this.#invalidate(root, reason);
    controller?.abort(new Error("Dependency installation superseded by changed target inputs."));
    return epoch;
  }
  #add(folder: VSCode.WorkspaceFolder): void {
    if (this.#closed || !this.vscode.workspace.isTrusted || folder.uri.scheme !== "file" || this.#roots.has(folder.uri.toString())) return;
    const saved = this.context.workspaceState.get<unknown>(preference(folder.uri.toString()));
    const root: Root = { folder, epoch: 0, profile: typeof saved === "string" ? saved : undefined,
      workspaceUri: undefined, target: undefined, state: undefined!, basePaths: [join(folder.uri.fsPath, "memdev.json")], paths: [join(folder.uri.fsPath, "memdev.json")], timer: undefined,
      dependencies: undefined, pendingPaths: undefined, dependencyController: undefined,
      running: undefined, queuedEpoch: undefined,
      watcher: new InputWatchSet(this.vscode, () => this.#schedule(root, "machine")) };
    this.#roots.set(folder.uri.toString(), root);
    this.#set(root, "unselected", "Select a profile from memdev.json.");
    try { root.watcher.replace(root.paths.map(path => ({ kind: "file", uri: pathToFileURL(path).href }))); }
    catch (error) { this.#set(root, "error", message(error)); return; }
    if (root.profile !== undefined) this.#load(root, this.#begin(root, "workspace"));
  }
  #remove(uri: string): void {
    const root = this.#roots.get(uri); if (!root) return;
    this.#roots.delete(uri); root.epoch++;
    root.queuedEpoch = undefined;
    if (root.timer) clearTimeout(root.timer);
    root.watcher.dispose();
    if (root.workspaceUri) this.#publications.removeRoot(root.workspaceUri);
    this.#events.fire({ folderUri: uri, kind: "removed" });
    root.dependencyController?.abort(new Error("Dependency installation superseded by workspace removal."));
    root.dependencyController = undefined; root.pendingPaths = undefined;
  }
  #schedule(root: Root, reason: InvalidationReason): void {
    if (!this.#alive(root)) return;
    const epoch = this.#begin(root, reason);
    if (this.#dirtyDirect(root)) this.#set(root, "unapplied", "Machine inputs have unsaved changes. Save them before resolving this target.");
    if (root.profile === undefined) { this.#set(root, "unselected", "Select a profile from memdev.json."); return; }
    root.timer = setTimeout(() => { root.timer = undefined; if (this.#alive(root, epoch)) this.#load(root, epoch); }, 100);
  }
  #dirtyDirect(root: Root): boolean {
    return this.vscode.workspace.textDocuments.some(document => document.uri.scheme === "file" && !document.isClosed && document.isDirty
      && inputPaths(root).some(path => sameInputPath(path, document.uri.fsPath)));
  }
  #document(document: VSCode.TextDocument, cleanOpen = false): void {
    if (this.#closed || document.uri.scheme !== "file") return;
    const folder = this.vscode.workspace.getWorkspaceFolder(document.uri);
    for (const root of this.#roots.values()) {
      if (inputPaths(root).some(path => sameInputPath(path, document.uri.fsPath))) {
        // Merely opening an unchanged saved input does not replace its machine.
        // Native consumers still recheck disk freshness before publication.
        if (!cleanOpen) this.#schedule(root, "unapplied_machine_changes");
      }
      else if (folder?.uri.toString() === root.folder.uri.toString()) this.#invalidate(root, "source");
    }
    this.#probeAlias(document);
  }
  #probeAlias(document: VSCode.TextDocument): void {
    const path = document.uri.fsPath;
    if (this.#aliases.has(path)) return;
    const work = realpath(path).catch(() => undefined).then(canonical => {
      if (!canonical || this.#closed) return;
      for (const root of this.#roots.values()) {
        if (!inputPaths(root).some(input => sameInputPath(input, path)) && inputPaths(root).some(input => sameInputPath(input, canonical))) {
          // Retain the alias until reload so close/save still invalidates even
          // if the alias is deleted before its next event.
          root.paths.push(path); this.#schedule(root, "unapplied_machine_changes");
        }
      }
    });
    this.#aliases.set(path, work); this.#loads.add(work);
    void work.finally(() => { this.#aliases.delete(path); this.#loads.delete(work); });
  }
  async #dirty(paths: string[]): Promise<boolean> {
    const dirty = this.vscode.workspace.textDocuments.filter(document => document.uri.scheme === "file" && !document.isClosed && document.isDirty);
    for (const document of dirty) {
      if (paths.some(path => sameInputPath(path, document.uri.fsPath))) return true;
      // A new source buffer may have no file. Do not swallow verification or
      // capacity errors after a canonical identity has been found.
      const canonical = await realpath(document.uri.fsPath).catch(() => undefined);
      if (canonical && paths.some(path => sameInputPath(path, canonical))) {
        paths.push(document.uri.fsPath); return true;
      }
    }
    return false;
  }
  #load(root: Root, epoch: number): Promise<void> {
    if (!this.#alive(root, epoch)) return Promise.resolve();
    root.queuedEpoch = epoch;
    if (root.running) return root.running;
    this.#loading++;
    const work = (async () => {
      try {
        while (root.queuedEpoch !== undefined) {
          const current = root.queuedEpoch; root.queuedEpoch = undefined;
          try { await this.#reload(root, current); }
          catch (error) {
            if (this.#alive(root, current)) { root.target = undefined; this.#set(root, "error", message(error)); this.#invalidate(root, "parse_error"); }
          }
        }
      } finally { root.running = undefined; this.#loading--; }
    })();
    root.running = work;
    this.#loads.add(work); void work.finally(() => this.#loads.delete(work)); return work;
  }
  async #reload(root: Root, epoch: number): Promise<void> {
    if (!this.#alive(root, epoch)) return;
    const configuration = await loadManifest({ workspaceRoot: root.folder.uri.fsPath });
    const selection = selectProfile(configuration.workspace_uri, configuration.manifest, root.profile);
    if (!this.#alive(root, epoch)) return;
    const requestedMachine = `${fileURLToPath(configuration.base_directory_uri)}${sep}${selection.machine_path.split("/").join(sep)}`;
    // Watch the requested input before resolving it: a missing file has no
    // canonical URI yet, but creating it must recover this selected profile.
    // Keep old input knowledge until the replacement succeeds, and never add a
    // requested path outside the configured roots merely to recover an error.
    const withinRoots = configuration.allowed_root_uris.some(uri => {
      const part = relative(fileURLToPath(uri), requestedMachine);
      return part === "" || (!isAbsolute(part) && part !== ".." && !part.startsWith(`..${sep}`));
    });
    if (withinRoots && !root.paths.includes(requestedMachine)) {
      const paths = [...new Set([...root.paths, fileURLToPath(configuration.manifest.revision.uri), requestedMachine])];
      root.watcher.replace(watched(paths, root.dependencies?.directories));
      if (!this.#alive(root, epoch)) return;
      root.paths = paths;
    }
    const machine = await resolveProfileMachine(configuration, selection);
    const basePaths = [...new Set([join(root.folder.uri.fsPath, "memdev.json"), fileURLToPath(configuration.manifest.revision.uri),
      requestedMachine, fileURLToPath(machine.source_uri)])];
    const target = Object.freeze({ configuration, selection, machineUri: machine.source_uri });
    // Old dependency paths remain useful invalidation knowledge after an input
    // changes. They never turn an old native snapshot into a current one.
    const dependencies = root.dependencies?.key === dependencyScope(target) ? root.dependencies : undefined;
    const paths = [...new Set([...basePaths, ...(dependencies?.files ?? [])])];
    const dirty = await this.#dirty(paths);
    await verifyManifest(configuration);
    if (!this.#alive(root, epoch)) return;
    root.watcher.replace(watched(paths, dependencies?.directories));
    if (!this.#alive(root, epoch)) return;
    root.workspaceUri = configuration.workspace_uri; root.profile = selection.profile; root.basePaths = basePaths; root.paths = paths;
    root.dependencies = dependencies; root.target = target;
    this.#set(root, dirty ? "unapplied" : "selected", dirty
      ? "Machine inputs have unsaved changes. Save them before resolving this target."
      : `Selected ${selection.profile}. Native machine resolution has not been performed.`);
    if (!dirty) this.#events.fire({ folderUri: root.folder.uri.toString(), kind: "ready" });
  }

  /** Collect and install a complete native watch set for this exact selection.
   * Returns detached dependency evidence, never a client-owned native handle.
   * A dirty consumed input keeps selection gated even when installation succeeds.
   */
  async trackMachineDependencies(folderUri: string, target: SelectedTarget, input: CollectDependenciesInput): Promise<MachineDependencies> {
    const root = this.#roots.get(folderUri);
    if (!root || !this.#alive(root) || !target || this.selected(folderUri) !== target) throw new Error("Dependency installation requires the current selected target.");
    const signal = input.signal; signal?.throwIfAborted();
    // Capture caller data/callbacks synchronously, retaining the original handle
    // needed by the real MCP client's ownership checks on every query.
    const request: CollectDependenciesInput = {
      machine: { ...copy(input.machine), snapshot: input.machine.snapshot }, nativeLimits: copy(input.nativeLimits),
      queries: { listDependencies: input.queries.listDependencies.bind(input.queries) },
      ...(input.limits ? { limits: copy(input.limits) } : {}),
    };
    if (request.machine.source.uri !== target.machineUri) throw new Error("Native dependency source differs from the selected machine source.");
    this.#dependencyPending++;
    // Installation is part of the caller's resolution. External target changes
    // still notify and cancel it; beginning its own transaction must not do so.
    const epoch = this.#begin(root, "machine", false), controller = new AbortController();
    const cancel = (): void => controller.abort(signal?.reason);
    root.dependencyController = controller; request.signal = controller.signal;
    signal?.addEventListener("abort", cancel, { once: true });
    if (signal?.aborted) cancel();
    const guard = (): void => {
      controller.signal.throwIfAborted();
      if (!this.#alive(root, epoch) || root.dependencyController !== controller) throw new Error("Dependency installation superseded by changed target inputs.");
    };
    const work = (async () => {
      let candidate: InputWatchSet | undefined;
      const cancelCandidate = (): void => candidate?.dispose();
      controller.signal.addEventListener("abort", cancelCandidate, { once: true });
      try {
        guard();
        const collection = await collectMachineDependencies(request); guard();
        const files = collection.files.map(uri => fileURLToPath(uri)), directories = collection.directories.map(uri => fileURLToPath(uri));
        const paths = [...new Set([...root.basePaths, ...files])];
        const roots = target.configuration.allowed_root_uris.map(uri => fileURLToPath(uri));
        for (const item of [...collection.files.map(uri => ({ uri, kind: "file" })), ...collection.directories.map(uri => ({ uri, kind: "directory" }))]) {
          const path = fileURLToPath(item.uri), canonical = await realpath(path); guard();
          if (pathToFileURL(canonical).href !== item.uri) throw new Error("Native dependency URI must identify its canonical path.");
          if (!roots.some(parent => { const part = relative(parent, canonical); return part === "" || (!isAbsolute(part) && part !== ".." && !part.startsWith(`..${sep}`)); })) {
            throw new Error("Native dependency path is outside the selected allowed roots.");
          }
          const info = await lstat(path); guard();
          if (!(item.kind === "file" ? info.isFile() : info.isDirectory())) throw new Error("Native dependency kind differs from its filesystem path.");
        }
        if ((await resolveProfileMachine(target.configuration, target.selection)).source_uri !== target.machineUri) throw new Error("Selected machine source changed during dependency installation.");
        guard();
        // Candidate watches are live during the final native query, while old
        // watches remain installed until the whole operation succeeds.
        candidate = new InputWatchSet(this.vscode, () => this.#schedule(root, "machine"));
        candidate.replace(watched(paths, directories)); guard(); root.pendingPaths = paths;
        const watchedPathCount = paths.length;
        await recheckMachineDependencies(request, collection); guard();
        // The configured machine path may itself be an alias. A query against
        // the old canonical source cannot detect that this alias was retargeted.
        if ((await resolveProfileMachine(target.configuration, target.selection)).source_uri !== target.machineUri) throw new Error("Selected machine source changed during dependency installation.");
        guard();
        const dirty = await this.#dirty(paths); guard();
        // Alias discovery may add a path; include it before committing.
        if (paths.length !== watchedPathCount) candidate.replace(watched(paths, directories));
        guard();
        const previous = root.watcher; root.watcher = candidate; candidate = undefined;
        root.dependencies = { key: dependencyScope(target), files: [...files], directories: [...directories] };
        root.paths = paths; root.target = target; previous.dispose();
        this.#set(root, dirty ? "unapplied" : "selected", dirty
          ? "Machine inputs have unsaved changes. Save them before resolving this target."
          : `Selected ${target.selection.profile}. Native dependency watches are installed; queries still require freshness checks.`);
        return collection;
      } catch (error) {
        if (this.#alive(root, epoch) && root.dependencyController === controller) { root.target = undefined; this.#set(root, "error", message(error)); this.#invalidate(root, "revision_changed"); }
        throw error;
      } finally {
        candidate?.dispose(); controller.signal.removeEventListener("abort", cancelCandidate); signal?.removeEventListener("abort", cancel);
        if (root.dependencyController === controller) { root.dependencyController = undefined; root.pendingPaths = undefined; }
        this.#dependencyPending--;
      }
    })();
    const finished = work.then(() => {}, () => {});
    this.#loads.add(finished); void finished.finally(() => this.#loads.delete(finished));
    return work;
  }

  async select(request?: SelectTargetRequest): Promise<TargetState | undefined> {
    this.#selecting++;
    try { return await this.#select(request); }
    finally { this.#selecting--; }
  }
  async #select(request?: SelectTargetRequest): Promise<TargetState | undefined> {
    if (this.#closed) return;
    if (!this.vscode.workspace.isTrusted) throw new Error("Target selection requires a trusted workspace.");
    if (request !== undefined && (request === null || typeof request !== "object" || typeof request.workspaceUri !== "string" || typeof request.profile !== "string")) {
      throw new Error("Select-target arguments must name a workspace URI and profile.");
    }
    const ticket = ++this.#command;
    const roots = [...this.#roots.values()];
    if (!roots.length) throw new Error("Open a filesystem workspace folder to select a target.");
    const picked = request ? roots.find(root => root.folder.uri.toString() === request.workspaceUri)
      : roots.length === 1 ? roots[0] : (await this.vscode.window.showQuickPick(roots.map(root => ({ label: root.folder.name, description: root.folder.uri.fsPath, root })), { title: "Select workspace for CompuTwin target" }))?.root;
    if (!picked) { if (request) throw new Error("Requested workspace is not open."); return; }
    const root = picked;
    if (ticket !== this.#command || !this.#alive(root)) return;
    let configuration: WorkspaceManifest;
    try { configuration = await loadManifest({ workspaceRoot: root.folder.uri.fsPath }); }
    catch (error) { if (ticket === this.#command && this.#alive(root)) { this.#begin(root, "manifest"); this.#set(root, "error", message(error)); } throw error; }
    if (ticket !== this.#command || !this.#alive(root)) return;
    const chosen = request ? { label: request.profile } : await this.vscode.window.showQuickPick(
      Object.entries(configuration.manifest.value.profiles).map(([label, profile]) => ({ label, description: profile.machine,
        picked: label === (root.profile ?? configuration.manifest.value.default_profile) })), { title: `Select CompuTwin target for ${root.folder.name}` });
    if (!chosen || ticket !== this.#command || !this.#alive(root)) return;
    selectProfile(configuration.workspace_uri, configuration.manifest, chosen.label);
    try { await verifyManifest(configuration); }
    catch (error) {
      if (ticket === this.#command && this.#alive(root)) { this.#begin(root, "manifest"); this.#set(root, "error", message(error)); }
      throw error;
    }
    if (ticket !== this.#command || !this.#alive(root)) return;
    root.profile = chosen.label;
    const epoch = this.#begin(root, "profile");
    // Serialize writes so an older delayed persistence operation cannot land
    // after the latest choice. Recheck lifetime before starting each write.
    const persist = this.#persistence.catch(() => {}).then(async () => {
      if (this.#alive(root, epoch)) await this.context.workspaceState.update(preference(root.folder.uri.toString()), chosen.label);
    });
    this.#persistence = persist;
    try { await persist; }
    catch (error) { if (this.#alive(root, epoch)) this.#set(root, "error", message(error)); throw error; }
    if (!this.#alive(root, epoch)) return;
    await this.#load(root, epoch);
    return this.#alive(root, epoch) ? root.state : undefined;
  }
  dispose(): void {
    if (this.#closed) return;
    this.#closed = true; this.#command++;
    for (const uri of [...this.#roots.keys()]) this.#remove(uri);
    for (const item of [...this.#subscriptions].reverse()) item.dispose();
    this.#subscriptions = [];
    void this.#publications.close();
  }
}
