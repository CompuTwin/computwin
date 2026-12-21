import assert from "node:assert/strict";
import { mkdtemp, mkdir, realpath, rename, writeFile, rm, symlink } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { WorkspaceTargets } from "../../../packages/extension/build/configuration.js";
import { host, Uri } from "./editor-host.mjs";
import { dependencyFixture, digest } from "./dependency-fixture.mjs";
import { deferred, fixture, start } from "./helpers.mjs";

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
async function until(predicate) { for (let i = 0; i < 300; i++) { if (predicate()) return; await sleep(5); } assert.fail("state did not settle"); }
async function project(t, destination) {
  if (destination) await mkdir(destination);
  const path = destination ?? await realpath(await mkdtemp(join(tmpdir(), "memdev-dependency-targets-")));
  t.after(() => rm(path, { recursive: true, force: true }));
  await mkdir(join(path, "catalog"));
  await writeFile(join(path, "catalog/a.yaml"), "consumed catalog\n");
  await writeFile(join(path, "catalog/b.yaml"), "membership only\n");
  await writeFile(join(path, "machine.yaml"), "native callback fixture\n");
  await writeFile(join(path, "other.yaml"), "other model\n");
  await writeFile(join(path, "memdev.json"), JSON.stringify({ version: 1, default_profile: "primary", profiles: {
    primary: { machine: "machine.yaml", roles: {} }, secondary: { machine: "other.yaml", roles: {} },
  } }));
  return { path, folder: { uri: Uri.file(path), name: "project", index: 0 } };
}
function setup(t, projects, options) {
  const h = host(projects.map(p => p.folder), options), targets = new WorkspaceTargets(h.vscode, h.context);
  t.after(async () => { targets.dispose(); await targets.settled(); await targets.publications.close(); });
  const select = (p, profile = "primary") => targets.select({ workspaceUri: p.folder.uri.toString(), profile });
  const state = p => targets.states().find(s => s.folderUri === p.folder.uri.toString());
  const chosen = p => targets.selected(p.folder.uri.toString());
  const track = (p, f = dependencyFixture(p.folder.uri.toString()), target = chosen(p)) => targets.trackMachineDependencies(p.folder.uri.toString(), target, f.input);
  return { ...h, targets, select, state, chosen, track };
}
async function seed(targets, project) {
  const f = fixture(); f.identity.workspace_uri = f.result.workspace_uri = project.folder.uri.toString();
  const value = await start(targets.publications, f); assert.equal(value.status, "published"); return { f, publication: value.publication };
}

test("complete dependencies install with the original handle and retain directory events across saved reloads", async t => {
  const p = await project(t), h = setup(t, [p]); await h.select(p);
  const before = await seed(h.targets, p), f = dependencyFixture(p.folder.uri.toString()), selected = h.chosen(p);
  const collection = await h.track(p, f);
  assert.equal(collection.records.length, 5); assert.equal(f.seen.length, 6);
  assert.ok(f.seen.every(call => call.request.snapshot === f.input.machine.snapshot));
  assert.equal(h.chosen(p), selected); assert.equal(h.targets.publications.current(before.f.identity, before.f.scope), undefined);
  assert.ok(h.watchers.some(w => !w.disposed && w.pattern.baseUri.fsPath === join(p.path, "catalog")));
  for (const [kind, name] of [["create", "new.yaml"], ["remove", "a.yaml"], ["change", "b.yaml"]]) {
    const ready = await seed(h.targets, p); h.file(kind, join(p.path, "catalog", name));
    assert.equal(h.chosen(p), undefined); assert.equal(h.targets.publications.current(ready.f.identity, ready.f.scope), undefined);
    await until(() => h.state(p).status === "selected");
    assert.ok(h.watchers.some(w => !w.disposed && w.pattern.baseUri.fsPath === join(p.path, "catalog")));
  }
});

test("consumed dirty files and aliases gate selection; membership-only buffers do not", async t => {
  const p = await project(t), h = setup(t, [p]); await h.select(p); await h.track(p);
  const member = h.document(join(p.path, "catalog/b.yaml"), true); await h.targets.settled();
  assert.equal(h.state(p).status, "selected"); h.close(member);
  const dirty = h.document(join(p.path, "catalog/a.yaml"), true);
  assert.equal(h.state(p).status, "unapplied");
  await sleep(130); await h.targets.settled(); assert.equal(h.state(p).status, "unapplied");
  h.save(dirty); await until(() => h.state(p).status === "selected");
  const alias = join(p.path, "alias.yaml"); await symlink(join(p.path, "catalog/a.yaml"), alias);
  const doc = h.document(alias, true); await until(() => h.state(p).status === "unapplied");
  h.close(doc); await until(() => h.state(p).status === "selected");
});

test("dirty consumed files present before discovery remain gated after installation", async t => {
  const p = await project(t), h = setup(t, [p]); await h.select(p);
  const doc = h.document(join(p.path, "catalog/a.yaml"), true); await h.targets.settled();
  assert.equal(h.state(p).status, "selected");
  await h.track(p); assert.equal(h.state(p).status, "unapplied"); assert.equal(h.chosen(p), undefined);
  h.save(doc); await until(() => h.state(p).status === "selected");
});

test("dependency events affect their root, and a different profile drops the old catalog", async t => {
  const a = await project(t), b = await project(t), h = setup(t, [a, b]);
  await h.select(a); await h.select(b); await h.track(a); await h.track(b);
  const ready = await seed(h.targets, b); h.file("create", join(a.path, "catalog/new.yaml"));
  assert.equal(h.state(b).status, "selected"); assert.equal(h.targets.publications.current(ready.f.identity, ready.f.scope), ready.publication);
  await h.select(a, "secondary"); const current = h.chosen(a);
  h.file("change", join(a.path, "catalog/a.yaml")); assert.equal(h.chosen(a), current);
});

test("copied and obsolete selections or mismatched source identities fail before querying", async t => {
  const p = await project(t), h = setup(t, [p]); await h.select(p);
  const old = h.chosen(p), f = dependencyFixture(p.folder.uri.toString());
  await assert.rejects(h.track(p, f, { ...old }), /current selected target/);
  await h.select(p, "secondary"); await assert.rejects(h.track(p, f, old), /current selected target/);
  await assert.rejects(h.track(p, f), /source/); assert.equal(f.seen.length, 0);
});

test("an obsolete page cannot install after a profile switch; its signal is aborted", async t => {
  const p = await project(t), h = setup(t, [p]); await h.select(p);
  const f = dependencyFixture(p.folder.uri.toString()), gate = deferred(), entered = deferred(), list = f.input.queries.listDependencies;
  let signal; f.input.queries.listDependencies = async (...args) => { signal = args[1].signal; entered.resolve(); await gate.promise; return list(...args); };
  const pending = h.track(p, f), rejected = assert.rejects(pending, /superseded|cancel|changed/i); await entered.promise;
  assert.equal(h.chosen(p), undefined); await h.select(p, "secondary"); assert.equal(signal.aborted, true);
  gate.resolve(); await rejected; assert.equal(h.state(p).profile, "secondary");
  assert.ok(!h.watchers.some(w => !w.disposed && w.pattern.baseUri.fsPath === join(p.path, "catalog")));
});

test("candidate watches and document events cancel the final native recheck", async t => {
  for (const kind of ["disk", "document"]) {
    const p = await project(t), h = setup(t, [p]); await h.select(p);
    const f = dependencyFixture(p.folder.uri.toString()), gate = deferred(), entered = deferred(), list = f.input.queries.listDependencies;
    f.input.queries.listDependencies = async (...args) => { if (f.seen.length === 5) { entered.resolve(); await gate.promise; } return list(...args); };
    const pending = h.track(p, f), rejected = assert.rejects(pending, /superseded|cancel|changed/i); await entered.promise;
    if (kind === "disk") h.file("create", join(p.path, "catalog/new.yaml"));
    else h.document(join(p.path, "catalog/a.yaml"), true);
    assert.ok(!h.watchers.some(w => !w.disposed && w.pattern.baseUri.fsPath === join(p.path, "catalog")), "cancellation disposes candidates before the query returns");
    gate.resolve(); await rejected;
    assert.ok(!h.watchers.some(w => !w.disposed && w.pattern.baseUri.fsPath === join(p.path, "catalog")), "failed candidate is disposed");
  }
});

test("caller cancellation and disposal keep late work from committing", async t => {
  for (const operation of ["cancel", "remove", "dispose"]) {
    const p = await project(t), h = setup(t, [p]); await h.select(p);
    const f = dependencyFixture(p.folder.uri.toString()), gate = deferred(), controller = new AbortController(); f.input.signal = controller.signal;
    let signal; f.input.queries.listDependencies = async (_req, options) => { signal = options.signal; return gate.promise; };
    const pending = h.track(p, f), rejected = assert.rejects(pending);
    await until(() => !!signal);
    if (operation === "cancel") controller.abort(new Error("caller cancelled"));
    else if (operation === "remove") h.folders([], [p.folder]); else h.targets.dispose();
    assert.equal(signal.aborted, true); gate.resolve(f.response([f.records[0]], "page-1")); await rejected;
    assert.equal(h.chosen(p), undefined);
  }
});

test("partial pages and final native failures never replace the previous watch knowledge", async t => {
  const p = await project(t), h = setup(t, [p]); await h.select(p); await h.track(p);
  const old = h.watchers.filter(w => !w.disposed), f = dependencyFixture(p.folder.uri.toString()), list = f.input.queries.listDependencies;
  f.input.queries.listDependencies = async (...args) => { if (f.seen.length === 5) throw new Error("stale final native query"); return list(...args); };
  await assert.rejects(h.track(p, f), /stale final/); assert.equal(h.state(p).status, "error");
  assert.ok(old.every(w => !w.disposed)); h.file("change", join(p.path, "catalog/a.yaml"));
  await until(() => h.state(p).status === "selected");
  const partial = dependencyFixture(p.folder.uri.toString()); partial.input.queries.listDependencies = async () => partial.response([partial.records[0]]);
  await assert.rejects(h.track(p, partial)); assert.equal(h.chosen(p), undefined);
});

test("noncanonical, wrong-kind and out-of-root dependency paths fail without installing", async t => {
  for (const mode of ["alias", "kind", "outside"]) {
    const p = await project(t), outside = await project(t), h = setup(t, [p]); await h.select(p);
    const f = dependencyFixture(p.folder.uri.toString());
    if (mode === "alias") { await symlink(join(p.path, "catalog/a.yaml"), join(p.path, "catalog/alias.yaml")); f.records[3].uri = Uri.file(join(p.path, "catalog/alias.yaml")).toString(); }
    if (mode === "kind") { await rm(join(p.path, "catalog/a.yaml")); await mkdir(join(p.path, "catalog/a.yaml")); }
    if (mode === "outside") {
      f.records[3].uri = Uri.file(join(outside.path, "machine.yaml")).toString();
      f.records.splice(3, 2, ...f.records.slice(3).sort((a, b) => a.uri < b.uri ? -1 : 1));
    }
    await assert.rejects(h.track(p, f), /canonical|kind|root/);
    assert.ok(!h.watchers.some(w => !w.disposed && w.pattern.baseUri.fsPath === join(p.path, "catalog")));
  }
});

test("watch capacity rejects a complete oversized ledger without clipping it", async t => {
  const p = await project(t), h = setup(t, [p]); await h.select(p);
  const f = dependencyFixture(p.folder.uri.toString());
  f.records.splice(0, f.records.length, ...Array.from({ length: 128 }, (_, i) => ({ kind: "file", uri: p.folder.uri.toString() + `/dependency-${String(i).padStart(3, "0")}.yaml`, sha256: digest("c"), bytes: "1", roles: ["helper"] })),
    { kind: "file", uri: f.input.machine.source.uri, sha256: digest("a"), bytes: "20", roles: ["entry"] });
  f.input.machine.dependencies.count = f.records.length; f.input.limits = { pageSize: 500 };
});

test("a catalog shared by nested workspace roots invalidates both consumers", async t => {
  const a = await project(t), b = await project(t, join(a.path, "nested")), h = setup(t, [a, b]);
  await h.select(a); await h.select(b);
  const f = dependencyFixture(a.folder.uri.toString()), shared = b.folder.uri.toString() + "/catalog";
  for (const i of [0, 1]) f.records[i].directory_uri = shared;
  f.records[2].uri = shared; f.records[3].uri = shared + "/a.yaml";
  f.records.splice(3, 2, f.records[4], f.records[3]); // machine.yaml sorts before nested/catalog/a.yaml.
  await h.track(a, f); await h.track(b);
  const readyA = await seed(h.targets, a), readyB = await seed(h.targets, b);
  h.file("create", join(b.path, "catalog/new.yaml"));
  assert.equal(h.chosen(a), undefined); assert.equal(h.chosen(b), undefined);
  for (const ready of [readyA, readyB]) assert.equal(h.targets.publications.current(ready.f.identity, ready.f.scope), undefined);
  await until(() => h.state(a).status === "selected" && h.state(b).status === "selected");
  h.document(join(b.path, "catalog/a.yaml"), true);
  assert.equal(h.state(a).status, "unapplied"); assert.equal(h.state(b).status, "unapplied");
});

test("a failed candidate watcher keeps the previous subscriptions and frees admission", async t => {
  const p = await project(t), options = {}, h = setup(t, [p], options); await h.select(p); await h.track(p);
  const before = h.watchers.filter(w => !w.disposed); options.failWatcherAt = h.watchers.length + 2;
  await assert.rejects(h.track(p), /deliberate watcher failure/); assert.ok(before.every(w => !w.disposed));
  options.failWatcherAt = undefined; await h.select(p); await h.track(p); assert.equal(h.state(p).status, "selected");
});

test("dependency installation captures input values and query callbacks before waiting", async t => {
  const p = await project(t), h = setup(t, [p]); await h.select(p);
  const f = dependencyFixture(p.folder.uri.toString()), gate = deferred(), entered = deferred(), list = f.input.queries.listDependencies;
  const machine = f.input.machine;
  f.input.queries.listDependencies = async (...args) => { if (!f.seen.length) { entered.resolve(); await gate.promise; } return list(...args); };
  const pending = h.track(p, f); await entered.promise;
  f.input.machine = { ...machine, source: { ...machine.source, sha256: digest("e") } }; f.input.nativeLimits = {};
  f.input.limits = { pageSize: 0 }; f.input.queries.listDependencies = async () => { throw new Error("replaced callback"); };
  gate.resolve(); const collection = await pending;
  assert.equal(collection.machine.source.sha256, digest("a")); assert.equal(f.seen.length, 6);
  assert.ok(f.seen.every(call => call.request.snapshot === machine.snapshot));
});

test("cancelled callbacks occupy admission until their actual completion and settled waits for cleanup", async t => {
  const p = await project(t), h = setup(t, [p]), gate = deferred(), pending = [];
  t.after(() => gate.resolve());
  for (let i = 0; i < 8; i++) {
    await h.select(p); const f = dependencyFixture(p.folder.uri.toString()), entered = deferred();
    f.input.queries.listDependencies = async () => { entered.resolve(); await gate.promise; return f.response([f.records[0]], "page-1"); };
    pending.push(assert.rejects(h.track(p, f), /superseded/)); await entered.promise;
  }
  await h.select(p); const target = h.chosen(p);
  let settled = false; const drained = h.targets.settled().then(() => { settled = true; });
  await sleep(10); assert.equal(settled, false);
  gate.resolve(); await Promise.all(pending); await drained;
  await h.track(p); assert.equal(h.state(p).status, "selected");
});

test("a selected machine alias retargeted during final recheck cannot commit the old canonical model", async t => {
  const p = await project(t), alias = join(p.path, "machine.yaml"), original = join(p.path, "z-machine.yaml");
  await rename(alias, original); await symlink(original, alias);
  const h = setup(t, [p]); await h.select(p);
  const f = dependencyFixture(p.folder.uri.toString()), list = f.input.queries.listDependencies;
  f.input.machine.source.uri = f.records[4].uri = Uri.file(original).toString();
  f.input.queries.listDependencies = async (...args) => {
    if (f.seen.length === 5) { await rm(alias); await symlink(join(p.path, "other.yaml"), alias); }
    return list(...args); // Original canonical source remains unchanged and queryable.
  };
  await assert.rejects(h.track(p, f), /machine source changed/);
  assert.equal(h.chosen(p), undefined); assert.equal(h.state(p).status, "error");
  assert.ok(!h.watchers.some(w => !w.disposed && w.pattern.baseUri.fsPath === join(p.path, "catalog")));
});
