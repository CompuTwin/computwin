import assert from "node:assert/strict";
import childProcess from "node:child_process";
import { syncBuiltinESMExports } from "node:module";
import { mkdtemp, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { activate } from "../../../packages/extension/build/extension.js";
import { pair } from "../observations/helpers.mjs";
import { EventEmitter, McpStdioServerDefinition, diagnosticSupport } from "../freshness/editor-host.mjs";

class Uri {
  constructor(scheme, path) { this.scheme = scheme; this.path = this.fsPath = path; }
  static file(path) { return new Uri("file", path); }
  static from({ scheme, path }) { return new Uri(scheme, path); }
  toString() { return this.scheme + ":" + this.path; }
}
const disposable = callback => ({ dispose: callback ?? (() => {}) });
function host(input, options = {}) {
  let provider, close;
  const commands = new Map(), opened = [], errors = [], information = [], picks = [];
  const context = { subscriptions: [] };
  const vscode = { ...diagnosticSupport().api, Uri, EventEmitter, McpStdioServerDefinition, lm: { registerMcpServerDefinitionProvider: () => disposable(), registerTool: () => disposable() }, StatusBarAlignment: { Left: 1 }, workspace: {
    isTrusted: options.trusted ?? true,
    workspaceFolders: [], textDocuments: [], getWorkspaceFolder: () => undefined,
    onDidChangeWorkspaceFolders: () => disposable(), onDidOpenTextDocument: () => disposable(),
    onDidChangeTextDocument: () => disposable(), onDidSaveTextDocument: () => disposable(),
    onDidChangeConfiguration: () => disposable(), onDidGrantWorkspaceTrust: () => disposable(),
    registerTextDocumentContentProvider(scheme, value) { if (scheme === "memdev-observation") provider = value; else assert.ok(["memdev-machine", "memdev-relations", "memdev-diagnostics"].includes(scheme)); return disposable(); },
    onDidCloseTextDocument(callback) { close = callback; return disposable(); },
    async openTextDocument(uri) {
      if (options.failOpen) throw new Error("deliberate document failure");
      const text = provider.provideTextDocumentContent(uri);
      const document = { uri, getText: () => text }; opened.push(document); return document;
    },
  }, window: {
    registerTreeDataProvider: () => disposable(),
    createOutputChannel: () => ({ appendLine() {}, dispose() {} }),
    createStatusBarItem: () => ({ show() {}, hide() {}, dispose() {} }), onDidChangeActiveTextEditor: () => disposable(),
    showOpenDialog: options.dialog ?? (async () => [Uri.file(input)]),
    async showQuickPick(items) { picks.push(items); return options.cancelPick ? undefined : items.at(-1); },
    async showTextDocument(document) { return document; },
    async showErrorMessage(message) { errors.push(message); },
    async showInformationMessage(message) { information.push(message); },
  }, commands: { registerCommand(name, callback) { commands.set(name, callback); return disposable(() => commands.delete(name)); } } };
  activate(vscode, context);
  return { opened, errors, information, picks, provider: () => provider, close: document => close(document),
    command: (...args) => commands.get("memdev.openObservationHistory")(...args),
    dispose: () => context.subscriptions.toReversed().forEach(item => item.dispose()) };
}
async function input(t, suffix = "") {
  const directory = await mkdtemp(join(tmpdir(), "memdev-view-"));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const path = join(directory, "capture.jsonl"), records = pair();
  await writeFile(path, records.map(JSON.stringify).join("\n") + "\n" + suffix);
  return { path, request: { file: Uri.file(path), runId: records[0].run_id, sourceUri: records[0].subject.source_uri, sequence: "2" } };
}

test("explicit file/run/sample selection opens a historical readonly-provider report without process execution", async t => {
  const file = await input(t), api = host(file.path), originals = new Map(); t.after(api.dispose);
  for (const name of ["spawn", "spawnSync", "exec", "execSync", "execFile", "execFileSync", "fork"]) {
    originals.set(name, childProcess[name]); childProcess[name] = () => { throw new Error("Import tried to execute " + name); };
  }
  syncBuiltinESMExports();
  try {
    const uri = await api.command();
    assert.equal(uri.scheme, "memdev-observation"); assert.equal(api.opened.length, 1); assert.equal(api.picks.length, 2);
    const text = api.opened[0].getText();
    assert.ok(text.includes("count (u32) | 78 56 34 12 | 305419896"));
    assert.ok(text.includes("Historical capture")); assert.ok(text.includes("Hardware binding: unbound"));
    assert.deepEqual(api.errors, []);
  } finally {
    for (const [name, value] of originals) childProcess[name] = value;
    syncBuiltinESMExports();
  }
});

test("a malformed later record cannot publish the earlier valid prefix", async t => {
  const file = await input(t, "{bad}\n"), api = host(file.path); t.after(api.dispose);
  await assert.rejects(api.command(), /contract validation/);
  assert.equal(api.opened.length, 0); assert.equal(api.picks.length, 0); assert.equal(api.errors.length, 1);
});

test("cancellation and untrusted activation do not read an observation file", async () => {
  let dialogs = 0;
  const untrusted = host("/no-such-file", { trusted: false, dialog: async () => { dialogs++; return []; } });
  await assert.rejects(untrusted.command(), /trusted workspace/); assert.equal(dialogs, 0); untrusted.dispose();
  const cancelled = host("/no-such-file", { dialog: async () => undefined });
  assert.equal(await cancelled.command(), undefined); assert.equal(cancelled.opened.length, 0); cancelled.dispose();
});

test("explicit command arguments reject missing records and nonlocal URIs", async t => {
  const file = await input(t), api = host(file.path); t.after(api.dispose);
  await assert.rejects(api.command({ ...file.request, sequence: "99" }), /sequence is unavailable/);
  await assert.rejects(api.command({ ...file.request, sourceUri: "file:///missing.c" }), /source\/run is unavailable/);
  await assert.rejects(api.command({ ...file.request, file: Uri.from({ scheme: "https", path: "/example" }) }), /filesystem/);
  await assert.rejects(api.command(null), /arguments/);
  assert.equal(api.opened.length, 0);
});

test("one pending picker prevents concurrent imports and releases admission on cancellation", async () => {
  let complete;
  const api = host("/unused", { dialog: () => new Promise(resolve => { complete = resolve; }) });
  const pending = api.command();
  assert.equal(await api.command(), undefined); assert.equal(api.information.length, 1);
  complete(undefined); assert.equal(await pending, undefined); api.dispose();
});

test("more than twenty reports remain usable and closing releases their contents", async t => {
  const file = await input(t), api = host(file.path); t.after(api.dispose);
  for (let index = 0; index < 20; index++) await api.command(file.request);
  const first = api.opened[0], last = api.opened.at(-1), retained = last.getText();
  await api.command(file.request); assert.equal(api.opened.length, 21);
  api.close(first);
  assert.throws(() => api.provider().provideTextDocumentContent(first.uri), /no longer retained/);
  await api.command(file.request);
  assert.equal(last.getText(), retained); assert.equal(api.provider().provideTextDocumentContent(last.uri), retained);
});

test("failed document opens and disposed pickers do not retain or publish reports", async t => {
  const file = await input(t), failing = host(file.path, { failOpen: true }); t.after(failing.dispose);
  for (let index = 0; index < 21; index++) await assert.rejects(failing.command(file.request), /deliberate document failure/);
  let complete;
  const disposed = host(file.path, { dialog: () => new Promise(resolve => { complete = resolve; }) });
  const pending = disposed.command(); disposed.dispose(); complete([Uri.file("/no-such-file-after-disposal")]);
  assert.equal(await pending, undefined); assert.equal(disposed.opened.length, 0); assert.equal(disposed.picks.length, 0);
});
