import assert from "node:assert/strict";
import test from "node:test";
import { readFile, writeFile, symlink } from "node:fs/promises";
import fs from "node:fs/promises";
import { syncBuiltinESMExports } from "node:module";
import { join } from "node:path";
import { activate, deactivate } from "../../../packages/extension/build/extension.js";
import { host } from "./editor-host.mjs";
import { project, setup, sleep, until } from "./machine-fixture.mjs";

test("activation registers explicit machine resolution without starting a server", async () => {
  const h = host();
  activate(h.vscode, h.context);
  try { assert.equal(typeof h.commands.get("memdev.resolveMachine"), "function"); }
  finally { for (const item of h.context.subscriptions.toReversed()) item.dispose(); await deactivate(); }
});

test("command resolves the exact selected profile, owns its handle and returns a detached receipt", async t => {
  const p = await project(), h = setup(t, [p]); await h.select(p, "secondary");
  assert.equal(h.clients.length, 0);
  const receipt = await h.command(p), value = h.machines.current(p.uri);
  assert.equal(receipt.profile, "secondary"); assert.match(receipt.machine.source.uri, /other.yaml$/);
  assert.equal(value.client, h.clients[0]); assert.equal(value.machine, h.clients[0].machine);
  assert.equal(value.dependencies.records.length, 1); assert.equal(h.targets.selected(p.uri), value.target);
  assert.notEqual(receipt.machine.snapshot, value.machine.snapshot);
  receipt.machine.snapshot.snapshot_id = "changed-copy";
  assert.notEqual(value.machine.snapshot.snapshot_id, "changed-copy");
  assert.deepEqual(h.clients[0].calls.map(call => call.name), ["computwin_resolve_machine", "computwin_list_dependencies", "computwin_list_dependencies", "computwin_list_dependencies"]);
  assert.equal(h.machines.state(p.uri).status, "resolved");
  assert.match(h.machines.state(p.uri).message, /diagnostic_only/);
});

test("untrusted, missing selection, unset executable and invalid command requests never connect", async t => {
  const p = await project(), h = setup(t, [p]);
  await assert.rejects(h.resolve(p), /Select/); assert.equal(h.clients.length, 0);
  await h.select(p); h.settings(p.folder, { executable: "" }, false);
  await assert.rejects(h.resolve(p), /executable/);
  h.vscode.workspace.isTrusted = false;
  await assert.rejects(h.command(p), /trusted/);
  await assert.rejects(h.resolve(p), /trusted/); assert.equal(h.clients.length, 0);
  h.vscode.workspace.isTrusted = true;
  await assert.rejects(h.commands.get("memdev.resolveMachine")(null), /arguments/);
  await assert.rejects(h.commands.get("memdev.resolveMachine")({ workspaceUri: "file:///missing" }), /filesystem workspace/);
});

test("interactive resolution honors picker cancellation, chosen root and active editor root", async t => {
  const a = await project(), b = await project(); let cancel = true;
  const h = setup(t, [a, b], { host: { pick: items => cancel ? undefined : items.find(item => item.folder === a.folder) } });
  await h.select(a); await h.select(b);
  assert.equal(await h.command(), undefined); assert.equal(h.clients.length, 0);
  cancel = false;
  assert.equal((await h.command()).workspace_uri, a.uri); assert.equal(h.clients[0].cwd, a.path);
  h.vscode.window.activeTextEditor = { document: { uri: h.vscode.Uri.file(join(b.path, "program.py")) } };
  assert.equal((await h.command()).workspace_uri, b.uri); assert.equal(h.clients[1].cwd, b.path);
  assert.equal(h.picks.length, 2, "the active workspace does not open a third picker");
});

test("roots keep independent sessions; changing one root's settings retires only that root", async t => {
  const a = await project(), b = await project(), h = setup(t, [a, b]); await h.select(a); await h.select(b);
  const [first, second] = await Promise.all([h.resolve(a), h.resolve(b)]);
  assert.notEqual(first.machine.snapshot.session_id, second.machine.snapshot.session_id);
  h.settings(a.folder, { executable: process.execPath, args: ["literal $HOME; []"], environment: { RT_TEST: "one" } });
  assert.equal(h.machines.current(a.uri), undefined); assert.equal(h.machines.current(b.uri), second);
  await until(() => h.machines.current(a.uri));
  assert.equal(first.client.reaped, true); assert.equal(second.client.closed, false);
  assert.equal(h.clients.length, 3); assert.deepEqual(h.launches[2].args, ["literal $HOME; []"]);
});

test("replacement waits for a delayed child close and drops current context immediately", async t => {
  const p = await project(); let gate;
  const h = setup(t, [p], { close: client => client.id === 1 ? gate?.promise : undefined });
  await h.select(p); await h.resolve(p); gate = h.gate();
  const replacement = h.resolve(p);
  assert.equal(h.machines.current(p.uri), undefined);
  await until(() => h.clients[0].closed); assert.equal(h.clients[0].reaped, false);
  assert.equal(h.clients.length, 1); assert.equal(h.machines.pending, 1);
  gate.resolve(); const next = await replacement;
  assert.equal(next.client, h.clients[1]);
  assert.ok(h.timeline.findIndex(x => x[0] === "reaped" && x[1] === 1) < h.timeline.findIndex(x => x[0] === "connected" && x[1] === 2));
});

test("a delayed obsolete connect is closed before a newer resolution starts", async t => {
  const p = await project(); let gate;
  const h = setup(t, [p], { connect: client => client.id === 1 ? gate.promise : undefined });
  gate = h.gate(); await h.select(p);
  const old = h.resolve(p), rejected = assert.rejects(old, /Refreshing|superseded/); await until(() => h.clients.length === 1);
  const next = h.resolve(p); assert.equal(h.launches[0].signal.aborted, true); assert.equal(h.machines.pending, 2);
  gate.resolve(); await rejected; const value = await next;
  assert.equal(h.clients[0].reaped, true); assert.equal(h.clients[0].calls.length, 0); assert.equal(value.client, h.clients[1]);
});

test("dirty machine buffers gate native resolution, while ordinary source edits preserve the session", async t => {
  const p = await project(), h = setup(t, [p]); await h.select(p); const initial = await h.resolve(p);
  const source = h.document(join(p.path, "program.py"), true, "python");
  h.change(source); assert.equal(h.machines.current(p.uri), initial);
  const machine = h.document(join(p.path, "machine.yaml"), true, "yaml");
  assert.equal(h.machines.current(p.uri), undefined);
  await assert.rejects(h.resolve(p), /Save machine inputs/); assert.equal(h.clients.length, 1);
  h.save(machine); await until(() => h.machines.current(p.uri));
  assert.equal(initial.client.reaped, true); assert.equal(h.clients.length, 2);
});

test("late dirty aliases and saved manifest changes are rechecked without relying on events", async t => {
  const p = await project(), h = setup(t, [p]); await h.select(p);
  const alias = join(p.path, "alias.yaml"); await symlink(join(p.path, "machine.yaml"), alias);
  const doc = { uri: h.vscode.Uri.file(alias), isDirty: true, isClosed: false }; h.vscode.workspace.textDocuments.push(doc);
  await assert.rejects(h.resolve(p), /unsaved/); assert.equal(h.clients.length, 0);
  h.vscode.workspace.textDocuments = [];
  await h.select(p); await writeFile(join(p.path, "memdev.json"), JSON.stringify({ ...p.manifest, default_profile: "secondary" }));
  await assert.rejects(h.resolve(p), { code: "MANIFEST_CHANGED" }); assert.equal(h.clients.length, 0);
});

test("saved model edits refresh an armed root and preserve real source revision changes", async t => {
  const p = await project(), h = setup(t, [p]); await h.select(p); const before = await h.resolve(p);
  await writeFile(join(p.path, "machine.yaml"), "changed controlled machine\n"); h.file("change", join(p.path, "machine.yaml"));
  assert.equal(h.machines.current(p.uri), undefined);
  await until(() => h.machines.current(p.uri)); const after = h.machines.current(p.uri);
  assert.notEqual(after.machine.source.sha256, before.machine.source.sha256);
  assert.notEqual(after.machine.snapshot.session_id, before.machine.snapshot.session_id);
  assert.equal(before.client.reaped, true); assert.equal(h.clients.length, 2);
});

test("profile changes cancel a delayed resolve and refresh only the newly selected machine", async t => {
  const p = await project(); let gate;
  const h = setup(t, [p], { call: (client, name) => client.id === 1 && name === "computwin_resolve_machine" ? gate.promise : undefined });
  gate = h.gate(); await h.select(p);
  const old = h.resolve(p), rejected = assert.rejects(old, /Waiting|superseded/); await until(() => h.clients[0]?.calls.length);
  await h.select(p, "secondary"); assert.equal(h.launches[0].signal.aborted, true);
  gate.resolve(); await rejected; await until(() => h.machines.current(p.uri));
  assert.equal(h.machines.current(p.uri).target.selection.profile, "secondary");
  assert.match(h.machines.current(p.uri).machine.source.uri, /other.yaml$/);
});

test("cancelled dependency installation closes the client and a new explicit resolve can recover", async t => {
  const p = await project(); let gate;
  const h = setup(t, [p], { call: (client, name) => client.id === 1 && name === "computwin_list_dependencies" ? gate.promise : undefined });
  gate = h.gate(); await h.select(p); const controller = new AbortController();
  const old = h.resolve(p, { signal: controller.signal }), rejected = assert.rejects(old, /cancel/i);
  await until(() => h.clients[0]?.calls.length === 2); controller.abort();
  assert.equal(h.machines.current(p.uri), undefined); assert.equal(h.machines.pending, 1);
  gate.resolve(); await rejected; assert.equal(h.clients[0].reaped, true);
  const next = await h.resolve(p); assert.equal(next.client, h.clients[1]);
});

test("workspace removal and disposal await obsolete work and cannot resurrect a session", async t => {
  for (const removal of [true, false]) {
    const p = await project(); let gate;
    const h = setup(t, [p], { connect: () => gate.promise }); gate = h.gate(); await h.select(p);
    const work = h.resolve(p), rejected = assert.rejects(work); await until(() => h.clients.length === 1);
    let settled = false;
    const close = removal ? (h.folders([], [p.folder]), h.machines.settled()) : h.machines.close();
    void close.then(() => { settled = true; }); await sleep(5);
    assert.equal(settled, false); assert.equal(h.launches[0].signal.aborted, true);
    gate.resolve(); await rejected; await close;
    assert.equal(h.clients[0].reaped, true); assert.equal(h.machines.current(p.uri), undefined);
  }
});

test("a closed retained client is unavailable and the next request reconnects with a fresh handle", async t => {
  const p = await project(), h = setup(t, [p]); await h.select(p); const old = await h.resolve(p);
  await old.client.close(); assert.equal(h.machines.current(p.uri), undefined);
  const next = await h.resolve(p); assert.notEqual(next.machine.snapshot.session_id, old.machine.snapshot.session_id);
  assert.equal(next.client, h.clients[1]);
});

test("configuration changes without an event cannot publish a stale launch", async t => {
  const p = await project(); let changed = false;
  const h = setup(t, [p], { call(_client, name) {
    if (name === "computwin_list_dependencies" && !changed) {
      changed = true; h.settings(p.folder, { executable: process.execPath, args: ["changed"] }, false);
    }
  } });
  await h.select(p); await assert.rejects(h.resolve(p), /launch configuration/);
  assert.equal(h.clients[0].reaped, true); assert.equal(h.machines.current(p.uri), undefined);
  await h.resolve(p); assert.deepEqual(h.launches[1].args, ["changed"]);
});

test("pending capacity includes cancelled work until its cleanup completes", async t => {
  const p = await project(); let gate;
  const h = setup(t, [p], { connect: () => gate.promise }); gate = h.gate(); await h.select(p);
  const jobs = [h.resolve(p)]; const outcomes = jobs.map(p => p.then(() => "ok", () => "failed"));
  await until(() => h.clients.length === 1);
  for (let i = 1; i < 8; i++) { const work = h.resolve(p); jobs.push(work); outcomes.push(work.then(() => "ok", () => "failed")); }
  gate.resolve(); const results = await Promise.all(outcomes);
  assert.deepEqual(results, [...Array(7).fill("failed"), "ok"]); assert.equal(h.machines.pending, 0);
  assert.equal(h.clients.length, 2); assert.equal(h.clients[0].reaped, true);
});

test("the command contributes a cancellable progress operation and declared client dependency", async t => {
  const p = await project(); let progress, gate;
  const h = setup(t, [p], { host: { progress: value => { progress = value; } }, connect: () => gate.promise });
  gate = h.gate(); await h.select(p);
  const work = h.command(p), rejected = assert.rejects(work, /cancel/); await until(() => h.clients.length === 1);
  assert.equal(progress.options.cancellable, true); progress.cancel(); gate.resolve(); await rejected;
  assert.equal(h.clients[0].reaped, true);
  const manifest = JSON.parse(await readFile(new URL("../../../packages/extension/package.json", import.meta.url)));
  assert.ok(manifest.contributes.commands.some(command => command.command === "memdev.resolveMachine"));
  assert.equal(manifest.dependencies["@memdev/core"], "0.1.0");
});

test("dirty input introduced during final launch checks cannot become a retained resolution", async t => {
  const p = await project(), h = setup(t, [p]); await h.select(p);
  const document = { uri: h.vscode.Uri.file(join(p.path, "machine.yaml")), isDirty: false, isClosed: false };
  h.vscode.workspace.textDocuments.push(document);
  const original = fs.access, executable = await fs.realpath(process.execPath); let injected = false;
  fs.access = async (...args) => {
    if (!injected && args[0] === executable && h.clients[0]?.calls.filter(call => call.name === "computwin_list_dependencies").length === 2) {
      injected = true; document.isDirty = true;
    }
    return original(...args);
  };
  syncBuiltinESMExports();
  try {
    await assert.rejects(h.resolve(p), /unsaved|Waiting|Save/);
    assert.equal(injected, true); assert.equal(h.machines.current(p.uri), undefined); assert.equal(h.clients[0].reaped, true);
  } finally { fs.access = original; syncBuiltinESMExports(); }
});

test("reentrant waiting and resolving observers keep the newest request and preserve cleanup order", async t => {
  for (const phase of ["waiting", "resolving"]) {
    const p = await project(), h = setup(t, [p]); await h.select(p); await h.resolve(p);
    let replacement, replace = true;
    const subscription = h.machines.onDidChangeMachine(state => {
      if (state.status === phase && replace) { replace = false; replacement = h.resolve(p); }
    });
    await assert.rejects(h.resolve(p), /superseded|Refreshing/);
    const newest = await replacement; subscription.dispose();
    assert.equal(h.machines.current(p.uri), newest); assert.equal(h.clients[0].reaped, true);
    assert.equal(h.clients.length, 2);
  }
});

test("cleanup failure is surfaced and prevents another child from being launched", async t => {
  const p = await project(), h = setup(t, [p], { close() { throw new Error("deliberate cleanup failure"); } });
  await h.select(p); await h.resolve(p);
  await assert.rejects(h.resolve(p), /cleanup failed/);
  assert.equal(h.clients.length, 1); assert.equal(h.machines.current(p.uri), undefined);
  await assert.rejects(h.machines.close(), /cleanup failure/);
});

test("unexpected connection closure clears published ownership before any getter is called", async t => {
  const p = await project(), h = setup(t, [p]); await h.select(p); const value = await h.resolve(p);
  const states = [], listener = h.machines.onDidChangeMachine(state => states.push(state));
  await value.client.close(); listener.dispose();
  assert.equal(states.at(-1).status, "waiting"); assert.match(states.at(-1).message, /connection closed/);
  assert.match(h.targets.states()[0].message, /connection closed/);
  assert.equal(h.machines.current(p.uri), undefined);
});

test("a failed automatic refresh reports its cause in the selected target's status", async t => {
  const p = await project(), h = setup(t, [p]); await h.select(p); await h.resolve(p);
  h.settings(p.folder, { executable: join(p.path, "missing-server"), args: [], environment: {} });
  await until(() => h.machines.state(p.uri)?.status === "error");
  assert.match(h.targets.states()[0].message, /ENOENT|no such file/i);
  assert.match(h.status.tooltip, /missing-server/);
  assert.equal(h.clients[0].reaped, true); assert.equal(h.clients.length, 1);
});
