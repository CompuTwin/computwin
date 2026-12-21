import assert from "node:assert/strict";
import test from "node:test";
import { activate, deactivate } from "../../../packages/extension/build/extension.js";
import { host, event } from "../freshness/editor-host.mjs";
import { join } from "node:path";
import { setupDetails, project, until, MachineDetails } from "./details-fixture.mjs";

test("activation registers the read-only entity detail command and content provider", async () => {
  const h = host(), providers = new Map();
  h.vscode.workspace.registerTextDocumentContentProvider = (scheme, provider) => { providers.set(scheme, provider); return { dispose() { providers.delete(scheme); } }; };
  try {
    activate(h.vscode, h.context);
    assert.ok(h.commands.has("memdev.openMachineDetails"), "native details command must be registered");
    assert.ok(providers.has("memdev-machine"), "native details must use a read-only content provider");
  } finally {
    for (const subscription of h.context.subscriptions.toReversed()) subscription.dispose();
    await deactivate();
  }
  assert.equal(providers.size, 0);
});

test("selecting a tree entity displays exact native values, unknown reasons and source evidence", async t => {
  let staged;
  const h = setupDetails(t, [await project()], { host: { openDocument(document) { staged = document.getText(); } } });
  await h.ready(); const node = await h.entity(), uri = await h.open(node), text = h.text(uri);
  assert.equal(uri.scheme, "memdev-machine"); assert.match(staged, /loading/); assert.doesNotMatch(staged, /capacity_bytes/);
  assert.match(text, /"capacity_bytes": unknown \(not_modeled\)/);
  assert.match(text, /"capacity_bytes_per_second": "18446744073709551615" "bytes_per_second"/);
  assert.match(text, /"enabled": false/); assert.match(text, /"zero_count": 0/);
  assert.match(text, /Evidence: derived; method: "fixture declaration"/);
  assert.match(text, /Label: "Native memory\\nnot a header"/);
  assert.match(text, /Runtime: not_observed/); assert.match(text, /Evidence: diagnostic_only/);
  assert.match(text, /Entity source references/); assert.match(text, /Related relations: 1 \(not loaded\)/);
  assert.equal(h.inspected.length, 1); assert.equal(h.shown.length, 1); assert.equal(h.shown[0].options.preview, true);
  assert.ok(h.contentChanges.some(changed => changed.toString() === uri.toString()));
});

test("forged, group, copied and obsolete nodes cannot authorize a native inspection", async t => {
  const p = await project(), h = setupDetails(t, [p]); await h.ready(); const node = await h.entity();
  for (const invalid of [undefined, null, {}, structuredClone(node), await h.group("Devices"), { workspaceUri: p.uri, entity: { kind: "device", path: "alpha.host" } }]) {
    await assert.rejects(h.details.open(invalid), /current entity/);
  }
  h.vscode.workspace.isTrusted = false; await assert.rejects(h.details.open(node), /current entity/);
  h.vscode.workspace.isTrusted = true; await h.resolve(p);
  await assert.rejects(h.details.open(node), /current entity/);
  assert.equal(h.inspected.length, 0); assert.equal(h.opened.length, 0);
});

test("selections preserve scoped identity and cannot mutate the retained tree identity", async t => {
  const h = setupDetails(t, [await project()]); await h.ready();
  const node = await h.entity(), selected = h.tree.selection(node);
  const original = selected.entity.owner_path; selected.entity.owner_path = "forged";
  assert.equal(h.tree.selection(node).entity.owner_path, original);
  const uri = await h.open(node); assert.ok(h.text(uri).includes(original)); assert.ok(!h.text(uri).includes("forged"));
});

test("target changes clear open details while ordinary source edits preserve native evidence", async t => {
  const p = await project(), h = setupDetails(t, [p]); await h.ready();
  const uri = await h.open(await h.entity()), original = h.text(uri);
  h.change(h.document(join(p.path, "program.py"), true, "python")); assert.equal(h.text(uri), original);
  await h.select(p, "secondary");
  assert.match(h.text(uri), /^Unavailable:/); assert.doesNotMatch(h.text(uri), /capacity_bytes/);
});

test("equal labels across roots remain separate and invalidating one root leaves the other detail readable", async t => {
  const [a, b] = await Promise.all([project(), project()]), h = setupDetails(t, [a, b]);
  await h.ready(a); await h.ready(b);
  const [ua, ub] = await Promise.all([h.open(await h.entity(0, a)), h.open(await h.entity(0, b))]);
  assert.notEqual(ua.toString(), ub.toString()); assert.notEqual(h.text(ua), h.text(ub));
  h.document(join(a.path, "machine.yaml"), true, "yaml");
  assert.match(h.text(ua), /^Unavailable:/); assert.match(h.text(ub), /"capacity_bytes": unknown/);
});

test("a delayed inspection cannot open a document after its target is replaced", async t => {
  let gate, entered = false;
  const p = await project(), h = setupDetails(t, [p], { inspect: async reply => { entered = true; await gate.promise; return reply; } });
  await h.ready(); gate = h.gate(); const pending = h.open(await h.entity());
  const rejected = assert.rejects(pending, /superseded|current/); await until(() => entered);
  await h.select(p, "secondary"); gate.resolve(); await rejected;
  assert.equal(h.opened.length, 0); assert.equal(h.shown.length, 0);
});

test("a dirty machine buffer during document opening cannot publish inspected properties", async t => {
  const p = await project(); let h, staged;
  h = setupDetails(t, [p], { host: { openDocument(document) { staged = document.getText(); h.document(join(p.path, "machine.yaml"), true, "yaml"); } } });
  await h.ready(); await assert.rejects(h.open(await h.entity()), /superseded|current/);
  assert.match(staged, /loading/); assert.equal(h.shown.length, 0);
  assert.match(h.opened[0].getText(), /^Unavailable:/);
});

test("native freshness failure after document opening clears the placeholder without showing a report", async t => {
  let opened = false;
  const h = setupDetails(t, [await project()], { host: { openDocument() { opened = true; } }, call: (client, name) => {
    if (opened && name === "computwin_list_dependencies") return { contract_version: 1, status: "error", error: { code: "SNAPSHOT_EXPIRED", message: "expired", retryable: true, diagnostics: [] } };
  } });
  await h.ready(); await assert.rejects(h.open(await h.entity()), /SNAPSHOT_EXPIRED/);
  assert.equal(h.shown.length, 0); assert.match(h.opened[0].getText(), /^Unavailable:/);
});

for (const [name, change, pattern] of [
  ["entity", reply => { reply.detail.entity = { kind: "device", path: "not-selected" }; }, /different entity/],
  ["source", reply => { reply.source = { ...reply.source, sha256: "sha256:" + "f".repeat(64) }; }, /identity or evidence/],
  ["authority", reply => { reply.authority.evidence_level = "unchecked"; }, /identity or evidence/],
]) test(`an inspection with changed ${name} never opens a detail document`, async t => {
  const h = setupDetails(t, [await project()], { inspect: reply => { change(reply); return reply; } });
  await h.ready(); await assert.rejects(h.open(await h.entity()), pattern);
  assert.equal(h.opened.length, 0); assert.equal(h.shown.length, 0);
});

test("closing a pending document releases retention without allowing a late report", async t => {
  let closeFirst = true, h;
  h = setupDetails(t, [await project()], { limits: { maxDocuments: 1 }, host: { openDocument(document) {
    if (closeFirst) { closeFirst = false; h.close(document); }
  } } });
  await h.ready(); const node = await h.entity(); await assert.rejects(h.open(node), /closed|current/);
  const uri = await h.open(node); assert.match(h.text(uri), /"capacity_bytes": unknown/);
  assert.equal(h.shown.length, 1);
});

for (const failure of ["openDocument", "showDocument"]) test(`${failure} failure does not leak an uncloseable retained document`, async t => {
  let fail = true;
  const h = setupDetails(t, [await project()], { limits: { maxDocuments: 1 }, host: { [failure]() { if (fail) throw new Error("deliberate editor failure"); } } });
  await h.ready(); const node = await h.entity(); await assert.rejects(h.open(node), /deliberate editor failure/);
  fail = false; const uri = await h.open(node); assert.match(h.text(uri), /"capacity_bytes": unknown/);
});

test("detail documents open without resource budgets", async t => {
  const h = setupDetails(t, [await project()], { limits: { maxDocuments: 1, maxBytes: 1, maxDocumentBytes: 1 } }); await h.ready();
  const node = await h.entity(), first = await h.open(node), second = await h.open(node);
  assert.notEqual(first.toString(), second.toString()); assert.equal(h.inspected.length, 2);
});
test("cancelled inspection retains pending admission until its promise actually settles", async t => {
  let gate, entered = false;
  const p = await project(), h = setupDetails(t, [p], { limits: { maxPending: 1 }, inspect: async (reply, client) => {
    if (client.id === 1) { entered = true; await gate.promise; } return reply;
  } });
  await h.ready(); gate = h.gate(); const pending = h.open(await h.entity()), rejected = assert.rejects(pending, /superseded|current/);
  await until(() => entered); await h.resolve(p); const fresh = await h.entity();
  gate.resolve(); await rejected;
  assert.match(h.text(await h.open(fresh)), /"capacity_bytes": unknown/);
});

test("a target replacement from a content-change listener prevents an old document from being shown", async t => {
  const p = await project(); let h, replaced = false, replacement;
  h = setupDetails(t, [p], { host: { contentChanged(uri) {
    if (!replaced && h.text(uri).startsWith("CompuTwin entity details\n")) { replaced = true; replacement = h.resolve(p); }
  } } });
  await h.ready(); await assert.rejects(h.open(await h.entity()), /superseded|current/); await replacement;
  assert.equal(replaced, true); assert.equal(h.shown.length, 0); assert.match(h.opened[0].getText(), /^Unavailable:/);
});

test("changes during showTextDocument clear the visible report and reject its command receipt", async t => {
  const p = await project(); let h;
  h = setupDetails(t, [p], { host: { showDocument() { h.document(join(p.path, "machine.yaml"), true, "yaml"); } } });
  await h.ready(); await assert.rejects(h.open(await h.entity()), /superseded|current/);
  assert.equal(h.shown.length, 1); assert.match(h.shown[0].document.getText(), /^Unavailable:/);
});

test("disposal clears content and commands and waits for outstanding inspection work", async t => {
  let gate, entered = false;
  const h = setupDetails(t, [await project()], { inspect: async reply => { entered = true; await gate.promise; return reply; } });
  await h.ready(); gate = h.gate(); const pending = h.open(await h.entity()), rejected = assert.rejects(pending, /closed|current|superseded/);
  await until(() => entered); h.details.dispose();
  assert.equal(h.commands.has("memdev.openMachineDetails"), false); assert.equal(h.contentProviders.has("memdev-machine"), false);
  let done = false; const settled = h.details.settled().then(() => { done = true; }); await Promise.resolve(); assert.equal(done, false);
  gate.resolve(); await rejected; await settled; assert.equal(done, true); assert.equal(h.shown.length, 0);
});

test("content provider registration failure rolls back activation and invalid limits register nothing", async t => {
  const broken = host([], { failContentProvider: "memdev-machine" });
  assert.throws(() => activate(broken.vscode, broken.context), /deliberate content provider failure/); await deactivate();
  assert.equal(broken.trees.size, 0); assert.equal(broken.providers.size, 0); assert.equal(broken.commands.size, 0);
  assert.ok(Object.values(broken.events).every(event => event.listeners.size === 0));
  const h = setupDetails(t, [await project()]);
  assert.throws(() => new MachineDetails(h.vscode, h.targets, h.machines, h.tree, { maxPending: 0 }), /Invalid machine detail limit/);
});

test("the last detail tab releases ownership while another tab preserves it even before document unload", async t => {
  const tabs = event(), group = { tabs: [] };
  class TabInputText { constructor(uri) { this.uri = uri; } }
  const h = setupDetails(t, [await project()], { limits: { maxDocuments: 1 }, configureHost(host) {
    host.vscode.TabInputText = TabInputText;
    host.vscode.window.tabGroups = { all: [group], onDidChangeTabs: tabs.register };
  } });
  await h.ready(); const node = await h.entity(), uri = await h.open(node), text = h.text(uri);
  const first = { input: new TabInputText(uri) }, second = { input: new TabInputText(uri) };
  group.tabs = [second]; tabs.fire({ opened: [], changed: [], closed: [first] });
  assert.equal(h.text(uri), text, "another tab still owns the report");
  group.tabs = []; tabs.fire({ opened: [], changed: [], closed: [second] });
  assert.match(h.text(uri), /^Unavailable:/);
  // No text-document close event occurs: the editor model is still loaded.
  assert.match(h.text(await h.open(node)), /"capacity_bytes": unknown/);
  assert.equal(h.inspected.length, 2);
});

test("stand-in properties render as stand-ins and keep their source references", async t => {
  const { machineSourceReferences } = await import("../../../packages/extension/build/machineDetails/sources.js");
  let replied;
  const h = setupDetails(t, [await project()], { inspect(reply) {
    const ref = { ...reply.detail.evidence[0].source_refs[0], selector: { collection: "materialized.devices", index: 7 } };
    reply.detail.evidence.push({ category: "modeled", source_refs: [ref] });
    reply.detail.properties.node_kind = { state: "stand_in", value: "switch", evidence_index: reply.detail.evidence.length - 1,
      stand_in: { selector: "", fact: "", actual: "fixture spine chassis", reason: "no part" } };
    replied = reply; return reply;
  } });
  await h.ready(); const text = h.text(await h.open(await h.entity()));
  assert.match(text, /"node_kind": "switch" \(stand-in for "fixture spine chassis": "no part"\)/);
  assert.match(text, /"index":7/);
  assert.ok(machineSourceReferences(replied).some(ref => ref.selector.collection === "materialized.devices" && ref.selector.index === 7));
});
