import assert from "node:assert/strict";
import { mkdtemp, realpath, writeFile, readFile, rm, symlink, mkdir } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import fs from "node:fs/promises";
import { syncBuiltinESMExports } from "node:module";
import { WorkspaceTargets } from "../../../packages/extension/build/configuration.js";
import { activate } from "../../../packages/extension/build/extension.js";
import { InputWatchSet } from "../../../packages/extension/build/watchers/inputs.js";
import { fixture, start, deferred } from "./helpers.mjs";
import { host, Uri } from "./editor-host.mjs";

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
async function until(predicate) { for (let i = 0; i < 200; i++) { if (predicate()) return; await sleep(5); } assert.fail("state did not settle"); }
async function project(t, name = "alpha") {
  const path = await realpath(await mkdtemp(join(tmpdir(), "memdev-targets-")));
  t.after(() => rm(path, { recursive: true, force: true }));
  const manifest = { version: 1, default_profile: "primary", profiles: {
    primary: { machine: "machine.yaml", roles: {} }, secondary: { machine: "other.yaml", roles: {} },
  } };
  // The target picker resolves files only; it must not claim native YAML validity.
  await writeFile(join(path, "memdev.json"), JSON.stringify(manifest));
  await writeFile(join(path, "machine.yaml"), "native parsing is a separate operation\n");
  await writeFile(join(path, "other.yaml"), "another saved machine input\n");
  return { path, manifest, folder: { uri: Uri.file(path), name, index: 0 } };
}
function using(t, projects, options) {
  const h = host(projects.map(p => p.folder), options), targets = new WorkspaceTargets(h.vscode, h.context);
  t.after(async () => { targets.dispose(); await targets.settled(); await targets.publications.close(); });
  return { ...h, targets, select: (project, profile = "primary") => h.commands.get("memdev.selectTarget")({ workspaceUri: project.folder.uri.toString(), profile }) };
}
async function seed(targets, project) {
  const f = fixture(); f.identity.workspace_uri = f.result.workspace_uri = project.folder.uri.toString();
  const result = await start(targets.publications, f); assert.equal(result.status, "published"); return { f, publication: result.publication };
}

test("activation registers target selection and persists independent workspace choices", async t => {
  const a = await project(t), b = await project(t, "beta"), h = host([a.folder, b.folder]);
  const targets = activate(h.vscode, h.context); t.after(() => h.context.subscriptions.toReversed().forEach(item => item.dispose()));
  assert.ok(h.commands.has("memdev.openObservationHistory"));
  for (const [p, profile] of [[a, "secondary"], [b, "primary"]]) {
    const state = await h.commands.get("memdev.selectTarget")({ workspaceUri: p.folder.uri.toString(), profile });
    assert.equal(state.status, "selected"); assert.equal(state.profile, profile);
    assert.equal(targets.selected(p.folder.uri.toString()).selection.profile, profile);
    assert.match(state.message, /resolution has not been performed/);
  }
  assert.equal(h.storage.size, 2); assert.equal(h.picks.length, 0);
  targets.dispose();
  const restored = new WorkspaceTargets(h.vscode, h.context); t.after(() => restored.dispose()); await restored.settled();
  assert.deepEqual(restored.states().map(state => state.profile), ["secondary", "primary"]);
});

test("picker cancellation preserves the selected target and default profile is only a suggested choice", async t => {
  const p = await project(t); let cancel = false;
  const h = using(t, [p], { pick: items => cancel ? undefined : items.find(item => item.label === "secondary") });
  const state = await h.commands.get("memdev.selectTarget")(); assert.equal(state.profile, "secondary");
  assert.equal(h.picks[0].items.find(item => item.label === "primary").picked, true);
  const before = h.targets.selected(p.folder.uri.toString()); cancel = true;
  assert.equal(await h.commands.get("memdev.selectTarget")(), undefined);
  assert.equal(h.targets.selected(p.folder.uri.toString()), before); assert.equal(h.writes.length, 1);
});

test("untrusted and virtual workspaces cannot read manifests or select targets", async t => {
  const p = await project(t), untrusted = using(t, [p], { trusted: false });
  await assert.rejects(untrusted.select(p), /trusted workspace/);
  assert.equal(untrusted.watchers.length, 0); assert.equal(untrusted.targets.states().length, 0);
  const h = host([{ uri: Uri.parse("vscode-remote:/virtual"), name: "virtual", index: 0 }]);
  const c = new WorkspaceTargets(h.vscode, h.context); t.after(() => c.dispose());
  await assert.rejects(c.select(), /filesystem workspace/); assert.equal(h.watchers.length, 0);
});

test("ordinary source edits invalidate only their root and permit unsaved source hints", async t => {
  const a = await project(t), b = await project(t, "beta"), h = using(t, [a, b]);
  await h.select(a); await h.select(b);
  const readyA = await seed(h.targets, a), readyB = await seed(h.targets, b);
  const document = h.document(join(a.path, "source.py"), true, "python");
  assert.equal(h.targets.publications.current(readyA.f.identity, readyA.f.scope), undefined);
  assert.equal(h.targets.publications.current(readyB.f.identity, readyB.f.scope), readyB.publication);
  assert.equal(h.targets.states()[0].status, "selected"); assert.equal(h.targets.states()[1].status, "selected");
  h.change(document); h.close(document);
});

test("dirty machine and manifest buffers gate target access; save and discard restore saved selection", async t => {
  const p = await project(t), h = using(t, [p]); await h.select(p);
  for (const name of ["machine.yaml", "memdev.json"]) {
    const before = await readFile(join(p.path, name)), ready = await seed(h.targets, p);
    const document = h.document(join(p.path, name), true, "yaml");
    assert.equal(h.targets.states()[0].status, "unapplied"); assert.equal(h.targets.selected(p.folder.uri.toString()), undefined);
    assert.equal(h.targets.publications.current(ready.f.identity, ready.f.scope), undefined);
    await until(() => h.targets.states()[0].status === "unapplied" && h.watchers.filter(item => !item.disposed).length > 0);
    assert.match(h.status.text, /unapplied/); assert.deepEqual(await readFile(join(p.path, name)), before, "no automatic save");
    h.save(document); await until(() => h.targets.states()[0].status === "selected");
    h.change(document, true); assert.equal(h.targets.states()[0].status, "unapplied");
    h.close(document); await until(() => h.targets.states()[0].status === "selected");
  }
});

test("a dirty symlink alias is an unapplied input while unrelated dirty documents leave other roots alone", async t => {
  const a = await project(t), b = await project(t, "beta"), h = using(t, [a, b]); await h.select(a); await h.select(b);
  const alias = join(b.path, "machine-alias.yaml"); await symlink(join(a.path, "machine.yaml"), alias);
  const ready = await seed(h.targets, a), document = h.document(alias, true, "yaml");
  await until(() => h.targets.states()[0].status === "unapplied");
  assert.equal(h.targets.publications.current(ready.f.identity, ready.f.scope), undefined);
  assert.equal(h.targets.states()[1].status, "selected");
  h.close(document); await until(() => h.targets.states()[0].status === "selected");
});

test("saved manifest failures clear selection and preserve the explicit profile across repair", async t => {
  const p = await project(t), h = using(t, [p]); await h.select(p, "secondary"); const ready = await seed(h.targets, p);
  await writeFile(join(p.path, "memdev.json"), "{invalid"); h.file("change", join(p.path, "memdev.json"));
  assert.equal(h.targets.publications.current(ready.f.identity, ready.f.scope), undefined);
  assert.equal(h.targets.selected(p.folder.uri.toString()), undefined);
  await until(() => h.targets.states()[0].status === "error");
  await writeFile(join(p.path, "memdev.json"), JSON.stringify(p.manifest)); h.file("change", join(p.path, "memdev.json"));
  await until(() => h.targets.states()[0].status === "selected"); assert.equal(h.targets.states()[0].profile, "secondary");
  delete p.manifest.profiles.secondary;
  await writeFile(join(p.path, "memdev.json"), JSON.stringify(p.manifest)); h.file("change", join(p.path, "memdev.json"));
  await until(() => h.targets.states()[0].status === "error");
  assert.equal(h.targets.states()[0].profile, "secondary"); assert.match(h.targets.states()[0].message, /absent/);
});

test("a selected missing machine recovers when that file is created without editing the manifest", async t => {
  for (const switching of [false, true]) {
    const p = await project(t), h = using(t, [p]);
    if (switching) await h.select(p);
    const path = join(p.path, "other.yaml"), manifest = await readFile(join(p.path, "memdev.json"));
    await rm(path);
    const failed = await h.select(p, "secondary");
    assert.equal(failed.status, "error");
    assert.equal(h.targets.selected(p.folder.uri.toString()), undefined);
    await writeFile(path, "new saved machine input\n");
    h.file("create", path);
    assert.equal(h.targets.states()[0].status, "loading", "creation of the selected missing input must schedule recovery");
    await until(() => h.targets.states()[0].status === "selected");
    assert.equal(h.targets.selected(p.folder.uri.toString()).machineUri, Uri.file(path).toString());
    assert.equal(h.targets.states()[0].profile, "secondary");
    assert.deepEqual(await readFile(join(p.path, "memdev.json")), manifest);
  }
});

test("an older open picker cannot overwrite a later explicit choice", async t => {
  const p = await project(t), waiting = deferred(), entered = deferred();
  const h = using(t, [p], { pick: () => { entered.resolve(); return waiting.promise; } });
  const old = h.commands.get("memdev.selectTarget")(); await entered.promise;
  await h.select(p, "secondary"); waiting.resolve({ label: "primary" });
  assert.equal(await old, undefined); assert.equal(h.targets.states()[0].profile, "secondary");
  assert.deepEqual(h.writes.map(([, name]) => name), ["secondary"]);
});

test("profile switching exposes no old machine under the new profile while persistence is pending", async t => {
  const p = await project(t), waiting = deferred(); let delay = false;
  const h = using(t, [p], { persist: () => delay ? waiting.promise : undefined });
  await h.select(p); delay = true;
  const pending = h.select(p, "secondary"); await until(() => h.writes.length === 2);
  const state = h.targets.states()[0]; assert.equal(state.profile, "secondary"); assert.equal(state.status, "loading");
  assert.equal(state.machineUri, null); assert.equal(h.targets.selected(p.folder.uri.toString()), undefined);
  waiting.resolve(); assert.equal((await pending).status, "selected");
});

test("workspace removal aborts pending context, disposes watchers, and prevents a late picker from restoring it", async t => {
  const p = await project(t), waiting = deferred(), entered = deferred();
  const h = using(t, [p], { pick: () => { entered.resolve(); return waiting.promise; } }); await h.select(p);
  const f = fixture(); f.identity.workspace_uri = f.result.workspace_uri = p.folder.uri.toString(); const resolver = deferred(); let signal;
  const work = start(h.targets.publications, f, { resolve: async value => { signal = value; return resolver.promise; } }); await Promise.resolve();
  const picking = h.commands.get("memdev.selectTarget")(); await entered.promise;
  h.folders([], [p.folder]); assert.equal(signal.aborted, true); assert.ok(h.watchers.every(item => item.disposed));
  waiting.resolve({ label: "secondary" }); assert.equal(await picking, undefined);
  resolver.resolve(f.result); assert.equal((await work).status, "superseded"); assert.deepEqual(h.targets.states(), []);
  h.folders([p.folder], []); await h.targets.settled(); assert.equal(h.targets.states()[0].profile, "primary");
});

test("disposal removes event listeners, watchers, status and pending debounce work", async t => {
  const p = await project(t), h = using(t, [p]); await h.select(p); h.file("change", join(p.path, "machine.yaml"));
  h.targets.dispose(); await sleep(130);
  assert.deepEqual(h.targets.states(), []); assert.ok(h.watchers.every(item => item.disposed));
  assert.ok(Object.values(h.events).every(event => event.listeners.size === 0)); assert.equal(h.status.disposed, true);
  assert.equal(h.commands.size, 0); assert.equal(h.targets.publications.stats.closed, true);
});

test("literal watcher paths do not become globs and directory membership includes creates and deletes", async t => {
  const p = await project(t), h = host(), changes = [], watchers = new InputWatchSet(h.vscode, uri => changes.push(uri.toString()));
  t.after(() => watchers.dispose());
  const literal = join(p.path, "file[1]*?.yaml"), directory = join(p.path, "catalog"); await mkdir(directory);
  watchers.replace([{ kind: "file", uri: Uri.file(literal).toString() }, { kind: "directory", uri: Uri.file(directory).toString() }]);
  assert.ok(h.watchers.every(item => item.pattern.pattern === "*"));
  h.file("change", join(p.path, "file1Z.yaml")); assert.equal(changes.length, 0);
  h.file("change", literal); h.file("create", join(directory, "new.yaml")); h.file("remove", join(directory, "old.yaml"));
  assert.deepEqual(changes.map(uri => Uri.parse(uri).fsPath), [literal, join(directory, "new.yaml"), join(directory, "old.yaml")]);
});

test("watcher replacement failure cleans candidates and retains the prior subscription", async t => {
  const p = await project(t), h = host([], { failWatcherAt: 3 }), changed = [];
  const watchers = new InputWatchSet(h.vscode, uri => changed.push(uri.toString())); t.after(() => watchers.dispose());
  const input = join(p.path, "machine.yaml"); watchers.replace([{ kind: "file", uri: Uri.file(input).toString() }]);
  assert.throws(() => watchers.replace([
    { kind: "file", uri: Uri.file(join(p.path, "new.yaml")).toString() },
    { kind: "file", uri: Uri.file(join(p.path, "sub", "more.yaml")).toString() },
  ]), /watcher failure/);
  assert.equal(h.watchers[0].disposed, false); assert.equal(h.watchers[1].disposed, true);
  h.file("change", input); assert.deepEqual(changed, [Uri.file(input).toString()]);
});

test("a failed watcher candidate cannot deliver queued events after a later replacement", async t => {
  const p = await project(t), h = host([], { failWatcherAt: 3 }), changed = [];
  const watchers = new InputWatchSet(h.vscode, uri => changed.push(uri.toString())); t.after(() => watchers.dispose());
  const input = name => ({ kind: "file", uri: Uri.file(join(p.path, name)).toString() });
  watchers.replace([input("machine.yaml")]);
  assert.throws(() => watchers.replace([input("failed.yaml"), input("sub/failed.yaml")]), /watcher failure/);
  const queued = h.watchers[1].change.registered[0];
  watchers.replace([input("current.yaml")]); queued(Uri.file(join(p.path, "failed.yaml")));
  assert.deepEqual(changed, []);
  h.file("change", join(p.path, "current.yaml")); assert.deepEqual(changed, [input("current.yaml").uri]);
});

test("a manifest changed during a picker clears known stale context even without a watcher event", async t => {
  const p = await project(t), waiting = deferred(), entered = deferred();
  const h = using(t, [p], { pick: () => { entered.resolve(); return waiting.promise; } }); await h.select(p);
  const ready = await seed(h.targets, p), picking = h.commands.get("memdev.selectTarget")(); await entered.promise;
  await writeFile(join(p.path, "memdev.json"), JSON.stringify({ ...p.manifest, default_profile: "secondary" }));
  waiting.resolve({ label: "secondary" }); await assert.rejects(picking, /differs from the captured revision/);
  assert.equal(h.targets.selected(p.folder.uri.toString()), undefined);
  assert.equal(h.targets.publications.current(ready.f.identity, ready.f.scope), undefined);
  assert.equal(h.targets.states()[0].status, "error");
});

test("serialized preferences retain the latest choice when an older write is delayed", async t => {
  const p = await project(t), wait = deferred(); let first = true;
  const h = using(t, [p], { persist: () => { if (first) { first = false; return wait.promise; } } });
  const old = h.select(p); await until(() => h.writes.length === 1);
  const newer = h.select(p, "secondary"); await until(() => h.targets.states()[0].profile === "secondary");
  wait.resolve(); assert.equal(await old, undefined); assert.equal((await newer).profile, "secondary");
  assert.deepEqual(h.writes.map(([, value]) => value), ["primary", "secondary"]);
  assert.deepEqual([...h.storage.values()], ["secondary"]);
});

test("repeated filesystem events coalesce while a real manifest read is still pending", async t => {
  const p = await project(t), h = using(t, [p]); await h.select(p);
  const original = fs.open, wait = deferred(); let active = 0, maximum = 0;
  fs.open = async (...args) => {
    if (args[0] === join(p.path, "memdev.json")) {
      active++; maximum = Math.max(maximum, active);
      try { await wait.promise; } finally { active--; }
    }
    return original(...args);
  };
  syncBuiltinESMExports();
  try {
    h.file("change", join(p.path, "memdev.json")); await until(() => active === 1);
    h.file("change", join(p.path, "memdev.json")); await sleep(130);
    h.file("change", join(p.path, "memdev.json")); await sleep(130);
    assert.equal(maximum, 1, "one root must not fan out overlapping configuration reads");
  } finally { wait.resolve(); fs.open = original; syncBuiltinESMExports(); await h.targets.settled(); }
  await until(() => h.targets.states()[0].status === "selected");
});
