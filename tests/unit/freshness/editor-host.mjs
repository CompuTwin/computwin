import { dirname, relative, isAbsolute } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { readFile } from "node:fs/promises";

export class Uri {
  constructor(value) { this.value = new URL(value); this.scheme = this.value.protocol.slice(0, -1); this.fsPath = this.scheme === "file" ? fileURLToPath(value) : this.value.pathname; }
  static file(path) { return new Uri(pathToFileURL(path).href); }
  static parse(value) { return new Uri(value); }
  static from({ scheme, path }) { return new Uri(scheme + ":" + path); }
  toString() { return this.value.href; }
}
export function event() {
  const listeners = new Set(), registered = [];
  return { listeners, registered, register(callback) { listeners.add(callback); registered.push(callback); return { dispose: () => listeners.delete(callback) }; },
    fire(value) { for (const callback of [...listeners]) callback(value); } };
}
export class EventEmitter {
  constructor() { this.source = event(); this.event = this.source.register; }
  fire(value) { this.source.fire(value); }
  dispose() { this.source.listeners.clear(); }
}
export class McpStdioServerDefinition {
  constructor(label, command, args = [], env = {}, version) { Object.assign(this, { label, command, args, env, version }); }
}
export class CancellationTokenSource {
  constructor() {
    this.source = event();
    this.token = { isCancellationRequested: false, onCancellationRequested: this.source.register };
  }
  cancel() { this.token.isCancellationRequested = true; this.source.fire(); }
  dispose() { this.source.listeners.clear(); }
}
export class Range { constructor(start, end) { Object.assign(this, { start, end }); } }
export class Position { constructor(line, character) { Object.assign(this, { line, character }); } }
export const DiagnosticSeverity = { Error: 0, Warning: 1, Information: 2, Hint: 3 };
export class Diagnostic { constructor(range, message, severity = DiagnosticSeverity.Error) { Object.assign(this, { range, message, severity }); } }
export class Location { constructor(uri, range) { Object.assign(this, { uri, range }); } }
export class DiagnosticRelatedInformation { constructor(location, message) { Object.assign(this, { location, message }); } }
export function diagnosticSupport(options = {}) {
  const diagnosticCollections = [];
  const languages = { createDiagnosticCollection(name) {
    if (options.failDiagnosticCollection) throw new Error("deliberate diagnostic collection failure");
    const data = new Map();
    const collection = { name, disposed: false, disposeCount: 0, batches: [],
      get size() { return data.size; },
      get(uri) { return data.get(uri.toString())?.[1]; },
      has(uri) { return data.has(uri.toString()); },
      set(uriOrEntries, diagnostics) {
        if (this.disposed) throw new Error("Diagnostic collection is disposed");
        if (options.failDiagnosticSet?.(this)) throw new Error("deliberate diagnostic set failure");
        const entries = Array.isArray(uriOrEntries) ? uriOrEntries : [[uriOrEntries, diagnostics]], updates = new Map();
        for (const [uri, values] of entries) {
          const key = uri.toString(), prior = updates.get(key)?.[1] ?? [];
          updates.set(key, [uri, values === undefined ? undefined : [...prior, ...values]]);
        }
        for (const [key, [uri, values]] of updates) {
          if (values === undefined) data.delete(key); else data.set(key, [uri, Object.freeze(values)]);
        }
        this.batches.push(entries);
        options.diagnosticSet?.(this);
      },
      delete(uri) { data.delete(uri.toString()); }, clear() { data.clear(); },
      forEach(callback, thisArg) { for (const [uri, values] of data.values()) callback.call(thisArg, uri, values, collection); },
      [Symbol.iterator]() { return data.values(); },
      dispose() { if (!this.disposed) { this.disposed = true; this.disposeCount++; data.clear(); } },
    };
    diagnosticCollections.push(collection); return collection;
  } };
  return { diagnosticCollections, api: { Position, Range, DiagnosticSeverity, Diagnostic, Location, DiagnosticRelatedInformation, languages } };
}
function fileDocument(uri, text) {
  const document = { uri, text, isDirty: false, isClosed: false, version: 1, languageId: "yaml",
    getText() { return this.text; },
    positionAt(offset) {
      offset = Math.max(0, Math.min(offset, this.text.length));
      let line = 0, start = 0;
      for (const match of this.text.matchAll(/\r\n|\r|\n/g)) {
        if (offset < match.index + match[0].length) return { line, character: Math.min(offset, match.index) - start };
        line++; start = match.index + match[0].length;
      }
      return { line, character: offset - start };
    },
    offsetAt(position) {
      const lines = this.text.split(/\r\n|\r|\n/), breaks = [...this.text.matchAll(/\r\n|\r|\n/g)];
      const line = Math.max(0, Math.min(position.line, lines.length - 1));
      const start = line === 0 ? 0 : breaks[line - 1].index + breaks[line - 1][0].length;
      return start + Math.max(0, Math.min(position.character, lines[line].length));
    },
  };
  return document;
}
export function host(folders = [], options = {}) {
  const diagnostics = diagnosticSupport(options);
  const events = Object.fromEntries(["folders", "open", "change", "save", "close", "active", "configuration", "trust"].map(name => [name, event()]));
  const watchers = [], commands = new Map(), executedCommands = [], errors = [], information = [], picks = [], writes = [];
  const tools = new Map(), providers = new Map(), trees = new Map(), contentProviders = new Map(), opened = [], shown = [], contentChanges = [], channels = [], configuration = options.configuration ?? new Map();
  const storage = options.storage ?? new Map(), status = { visible: false, disposed: false,
    show() { this.visible = true; }, hide() { this.visible = false; }, dispose() { this.disposed = true; this.visible = false; } };
  let watcherCount = 0;
  const context = { subscriptions: [], workspaceState: {
    get: key => storage.get(key),
    async update(key, value) { writes.push([key, value]); if (options.persist) await options.persist(key, value); storage.set(key, value); },
  } };
  const vscode = { ...diagnostics.api, Uri, EventEmitter, McpStdioServerDefinition, CancellationTokenSource, TreeItemCollapsibleState: { None: 0, Collapsed: 1, Expanded: 2 }, StatusBarAlignment: { Left: 1 }, ProgressLocation: { Notification: 15 }, RelativePattern: class { constructor(base, pattern) { this.baseUri = base; this.pattern = pattern; } },
    workspace: { isTrusted: options.trusted ?? true, workspaceFolders: folders, textDocuments: [],
      getConfiguration(section, uri) { return { get: (key, fallback) => configuration.get(uri.toString())?.[key] ?? fallback }; },
      onDidChangeConfiguration: events.configuration.register, onDidGrantWorkspaceTrust: events.trust.register,
      getWorkspaceFolder(uri) {
        if (uri.scheme !== "file") return undefined;
        return this.workspaceFolders.filter(folder => { const part = relative(folder.uri.fsPath, uri.fsPath); return !part.startsWith("..") && !isAbsolute(part); })
          .sort((a, b) => b.uri.fsPath.length - a.uri.fsPath.length)[0];
      },
      onDidChangeWorkspaceFolders: events.folders.register, onDidOpenTextDocument: events.open.register,
      onDidChangeTextDocument: events.change.register, onDidSaveTextDocument: events.save.register, onDidCloseTextDocument: events.close.register,
      createFileSystemWatcher(pattern) {
        if (++watcherCount === options.failWatcherAt) throw new Error("deliberate watcher failure");
        const create = event(), change = event(), remove = event();
        const watcher = { pattern, disposed: false, create, change, remove,
          onDidCreate: create.register, onDidChange: change.register, onDidDelete: remove.register,
          dispose() { this.disposed = true; } };
        watchers.push(watcher); return watcher;
      },
      registerTextDocumentContentProvider(scheme, provider) {
        if (options.failContentProvider === scheme) throw new Error("deliberate content provider failure");
        contentProviders.set(scheme, provider);
        const change = provider.onDidChange?.(uri => { contentChanges.push(uri); options.contentChanged?.(uri); });
        return { dispose() { contentProviders.delete(scheme); change?.dispose(); } };
      },
      async openTextDocument(uri) {
        const provider = contentProviders.get(uri.scheme);
        if (!provider && uri.scheme !== "file") throw new Error("No content provider for " + uri.scheme);
        const existing = this.textDocuments.find(document => !document.isClosed && document.uri.toString() === uri.toString());
        const document = existing ?? (provider ? { uri, isDirty: false, isClosed: false, version: 1, languageId: "plaintext", getText: () => provider.provideTextDocumentContent(uri) }
          : fileDocument(uri, (await readFile(uri.fsPath, "utf8")).replace(/^\uFEFF/, "")));
        opened.push(document);
        if (!existing) { this.textDocuments.push(document); events.open.fire(document); }
        await options.openDocument?.(document); return document;
      },
    },
    window: { activeTextEditor: undefined, createStatusBarItem: () => status, onDidChangeActiveTextEditor: events.active.register,
      registerTreeDataProvider(id, provider) { if (options.failTree) throw new Error("deliberate tree registration failure"); trees.set(id, provider); return { dispose() { trees.delete(id); } }; },
      createOutputChannel(name) { const channel = { name, lines: [], disposed: false, appendLine(line) { this.lines.push(line); }, dispose() { this.disposed = true; } }; channels.push(channel); return channel; },
      async showQuickPick(items, pickOptions, token) { picks.push({ items, options: pickOptions, token }); return options.pick ? options.pick(items, pickOptions, token) : items[0]; },
      async showErrorMessage(text) { errors.push(text); },
      async showInformationMessage(text) { information.push(text); },
      async showTextDocument(document, showOptions) { shown.push({ document, options: showOptions }); await options.showDocument?.(document); const editor = { document }; this.activeTextEditor = editor; return editor; },
      async withProgress(progressOptions, callback) {
        const cancellation = event(), token = { isCancellationRequested: false, onCancellationRequested: cancellation.register };
        options.progress?.({ options: progressOptions, token, cancel() { token.isCancellationRequested = true; cancellation.fire(); } });
        return callback({ report() {} }, token);
      },
    }, commands: {
      registerCommand(name, callback) { commands.set(name, callback); return { dispose: () => commands.delete(name) }; },
      async executeCommand(name, ...args) {
        executedCommands.push({ name, args });
        if (options.executeCommand) return options.executeCommand(name, ...args);
        if (commands.has(name)) return commands.get(name)(...args);
      },
    },
    lm: {
      registerTool(name, tool) { tools.set(name, tool); return { dispose: () => tools.delete(name) }; },
      registerMcpServerDefinitionProvider(id, provider) { providers.set(id, provider); return { dispose: () => providers.delete(id) }; },
    },
  };
  return { vscode, context, events, watchers, commands, executedCommands, errors, information, picks, writes, storage, status, providers, tools, trees, contentProviders, opened, shown, contentChanges, channels, configuration, diagnosticCollections: diagnostics.diagnosticCollections,
    settings(folder, values, fire = true) { configuration.set(folder.uri.toString(), values); if (fire) events.configuration.fire({ affectsConfiguration: (section, resource) => section === "memdev.computwin" && (!resource || resource.toString() === folder.uri.toString()) }); },
    file(kind, path) {
      const uri = Uri.file(path);
      for (const watcher of [...watchers]) if (!watcher.disposed && (dirname(path) === watcher.pattern.baseUri.fsPath || path === watcher.pattern.baseUri.fsPath)) watcher[kind].fire(uri);
    },
    document(path, dirty = false, languageId = "c") {
      const document = { uri: Uri.file(path), isDirty: dirty, isClosed: false, version: 1, languageId };
      vscode.workspace.textDocuments.push(document); events.open.fire(document); return document;
    },
    change(document, dirty = document.isDirty) { document.isDirty = dirty; document.version++; events.change.fire({ document, contentChanges: [] }); },
    save(document) { document.isDirty = false; events.save.fire(document); },
    close(document) { document.isClosed = true; vscode.workspace.textDocuments = vscode.workspace.textDocuments.filter(item => item !== document); events.close.fire(document); },
    folders(added, removed) {
      vscode.workspace.workspaceFolders = [...vscode.workspace.workspaceFolders.filter(folder => !removed.includes(folder)), ...added];
      events.folders.fire({ added, removed });
    },
  };
}
