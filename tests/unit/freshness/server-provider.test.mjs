import assert from "node:assert/strict";
import childProcess from "node:child_process";
import fs from "node:fs/promises";
import { syncBuiltinESMExports } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { activate } from "../../../packages/extension/build/extension.js";
import { readServerLaunch } from "../../../packages/extension/build/serverLaunch.js";
import { host, Uri } from "./editor-host.mjs";

async function folder(t, name = "workspace") {
  const path = await fs.realpath(await fs.mkdtemp(join(tmpdir(), "memdev-provider-")));
  t.after(() => fs.rm(path, { recursive: true, force: true }));
  return { name, uri: Uri.file(path), index: 0 };
}
function configure(h, f, overrides = {}, fire = true) { h.settings(f, { executable: process.execPath, args: ["--version"], environment: {}, ...overrides }, fire); }
test("activation and launch configuration do not start a process", async t => {
  const f = await folder(t), h = host([f]), originals = new Map();
  for (const name of ["spawn", "spawnSync", "exec", "execSync", "execFile", "execFileSync", "fork"]) {
    originals.set(name, childProcess[name]); childProcess[name] = () => { throw new Error("unexpected process execution"); };
  }
  syncBuiltinESMExports();
  try {
    activate(h.vscode, h.context);
    assert.equal(h.providers.size, 0);
    assert.equal(await readServerLaunch(h.vscode, f), undefined);
    configure(h, f);
    assert.equal((await readServerLaunch(h.vscode, f)).command, await fs.realpath(process.execPath));
  } finally {
    h.context.subscriptions.toReversed().forEach(d => d.dispose());
    for (const [name, value] of originals) childProcess[name] = value;
    syncBuiltinESMExports();
  }
  assert.equal(h.providers.size, 0); assert.ok(h.channels.every(c => c.disposed));
});

test("per-root launch descriptors preserve direct arguments, immutable settings and stable unique labels", async t => {
  const a = await folder(t, "same name"), b = await folder(t, "same name"), h = host([a, b]);
  const args = ["spaced value", "$(touch never)", "`touch never`", "semi;colon", "*.yaml"];
  configure(h, a, { args, environment: { SECOND: "two", FIRST: "one" } }); configure(h, b, { args: ["--other"] });
  const pending = readServerLaunch(h.vscode, a); args.push("late mutation"); const launch = await pending;
  assert.equal(launch.args.length, 5); assert.ok(Object.isFrozen(launch.env)); assert.ok(Object.isFrozen(launch.roots));
  assert.deepEqual([...launch.roots], [a.uri.fsPath]); assert.equal(launch.cwd, a.uri.fsPath);
  const other = await readServerLaunch(h.vscode, b);
  assert.notEqual(launch.label, other.label);
  assert.deepEqual(other.args, ["--other"]);
  assert.notEqual((await readServerLaunch(h.vscode, a)).version, launch.version);
  configure(h, a, { args: launch.args, environment: { FIRST: "one", SECOND: "two" } });
  const same = await readServerLaunch(h.vscode, a);
  assert.equal(same.version, launch.version);
  await fs.writeFile(join(a.uri.fsPath, "source.c"), "int main(void) { return 0; }\n");
  assert.equal((await readServerLaunch(h.vscode, a)).version, same.version);
});

test("server launch reads only the CompuTwin namespace", async t => {
  const f = await folder(t), h = host([f]);
  const original = h.vscode.workspace.getConfiguration;
  const sections = [];
  h.vscode.workspace.getConfiguration = (section, uri) => {
    sections.push(section);
    return original(section, uri);
  };
  h.settings(f, { executable: process.execPath, args: [], environment: {} });
  const launch = await readServerLaunch(h.vscode, f);
  assert.equal(launch.command, await fs.realpath(process.execPath));
  assert.deepEqual(sections, ["memdev.computwin"]);
});

test("launch settings reject relative commands, interpolation, malformed values", async t => {
  const f = await folder(t), h = host([f]);
  for (const values of [{ executable: "node" }, { executable: "~/node" }, { executable: "/${workspaceFolder}/node" },
    { args: "--version" }, { args: [1] }, { args: ["${env:TOKEN}"] }, { args: ["bad\0arg"] },
    { environment: [] },
    { environment: { TOKEN: 123 } }, { environment: { "BAD=KEY": "value" } }, { environment: { KEY: "${input:secret}" } }]) {
    configure(h, f, values); await assert.rejects(readServerLaunch(h.vscode, f));
  }
  configure(h, f, { executable: f.uri.fsPath }); await assert.rejects(readServerLaunch(h.vscode, f), /regular file/);
  const file = join(f.uri.fsPath, "not-executable"); await fs.writeFile(file, "data", { mode: 0o600 });
  configure(h, f, { executable: file }); await assert.rejects(readServerLaunch(h.vscode, f), { code: "EACCES" });
});

test("manifest declares the editor tool and resource-scoped restricted CLI settings", async () => {
  const manifest = JSON.parse(await fs.readFile(new URL("../../../packages/extension/package.json", import.meta.url)));
  assert.equal(manifest.displayName, "CompuTwin Development");
  assert.equal(manifest.contributes.views.explorer[0].name, "CompuTwin Hardware");
  assert.ok(manifest.contributes.commands.every(command => command.title.startsWith("CompuTwin:")));
  assert.equal(manifest.contributes.mcpServerDefinitionProviders, undefined);
  for (const value of Object.values(manifest.contributes.configuration.properties)) { assert.equal(value.scope, "resource"); assert.equal(value.restricted, true); }
  assert.equal(manifest.contributes.configuration.properties["memdev.computwin.executable"].default, "");
  assert.equal(manifest.contributes.languageModelTools[0].toolReferenceName, "computwinCodeContext");
});

test("failed host registration removes listeners, outputs and target watchers from partial activation", async t => {
  const f = await folder(t), h = host([f]);
  h.vscode.lm.registerTool = () => { throw new Error("deliberate registration failure"); };
  assert.throws(() => activate(h.vscode, h.context), /deliberate registration failure/);
  assert.ok(Object.values(h.events).every(event => event.listeners.size === 0));
  assert.ok(h.watchers.every(w => w.disposed)); assert.ok(h.channels.every(c => c.disposed)); assert.equal(h.commands.size, 0);
});

test("restricted or virtual roots never read executable settings", async t => {
  const local = await folder(t), remote = { name: "remote", index: 0, uri: Uri.parse("vscode-remote:/project") };
  const h = host([local, remote], { trusted: false });
  h.vscode.workspace.getConfiguration = () => { throw new Error("should not read settings"); };
  assert.equal(await readServerLaunch(h.vscode, local), undefined);
  h.vscode.workspace.isTrusted = true;
  assert.equal(await readServerLaunch(h.vscode, remote), undefined);
});

test("a changed executable alias is recaptured without editor events", async t => {
  const f = await folder(t), h = host([f]), alias = join(f.uri.fsPath, "cli");
  await fs.symlink(process.execPath, alias); configure(h, f, { executable: alias });
  const first = await readServerLaunch(h.vscode, f);
  await fs.rm(alias); await fs.symlink("/bin/echo", alias);
  const next = await readServerLaunch(h.vscode, f);
  assert.equal(next.command, await fs.realpath("/bin/echo"));
  assert.notEqual(next.version, first.version);
});
