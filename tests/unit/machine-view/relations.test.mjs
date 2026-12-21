import assert from "node:assert/strict";
import { join } from "node:path";
import test from "node:test";
import { activate, deactivate } from "../../../packages/extension/build/extension.js";
import { machineEntityKey, machinePageItemKey } from "../../../packages/contracts/build/index.js";
import { host, Uri } from "../freshness/editor-host.mjs";
import { setupRelations, project, until, facts, fabric, internal, other, resource } from "./relations-fixture.mjs";
const opened = h => h.opened.filter(document => document.uri.scheme === "memdev-relations");

test("activation registers lazy relation commands and a read-only provider", async () => {
  const h = host();
  try {
    activate(h.vscode, h.context);
    for (const name of ["memdev.openMachineRelations", "memdev.nextMachineRelations", "memdev.openRelatedMachineEntity"]) assert.ok(h.commands.has(name));
    assert.ok(h.contentProviders.has("memdev-relations")); assert.equal(h.opened.length, 0);
  } finally { for (const d of h.context.subscriptions.toReversed()) d.dispose(); await deactivate(); }
  assert.equal(h.contentProviders.size, 0);
});

test("all five explicit relation kinds page in place with native counts and evidence", async t => {
  const staged = [], h = setupRelations(t, [await project()], { host: { openDocument(document) { if (document.uri.scheme === "memdev-relations") staged.push(document.getText()); } } });
  const detail = await h.start(); assert.equal(h.queried.length, 0);
  const uri = await h.relations(detail), reports = [h.relationText(uri)];
  assert.match(reports[0], /Page: 1; records 1-2 of 5/); assert.match(reports[0], /More pages: yes/);
  assert.equal((await h.next(uri)).toString(), uri.toString()); reports.push(h.relationText(uri));
  await h.next(uri); reports.push(h.relationText(uri));
  assert.match(reports[2], /Page: 3; records 5-5 of 5/); assert.match(reports[2], /Connector B: "other.end"; port: unmapped/);
  assert.match(reports.join("\n"), /Physical segment cable IDs: \["explicit-segment"\]/);
  assert.match(reports.join("\n"), /Direction: directed/); assert.match(reports.join("\n"), /Direction: association/);
  for (const fact of facts) assert.ok(reports.join("\n").includes(machinePageItemKey("connections", fact)));
  assert.ok(staged.every(text => text === staged[0] && text.startsWith("CompuTwin relations are loading.")));
  assert.equal(h.shown.at(-1).options.preview, false); assert.equal(await h.next(uri), undefined); assert.equal(h.queried.length, 3);
  assert.match(reports[0], /Source reference:.*explicit.relations/); assert.match(reports[0], /runtime: not_observed/);
});

test("related entities preserve exact identity, ignore picker mutation and open outside loaded tree pages", async t => {
  let selected;
  const h = setupRelations(t, [await project()], { host: { pick(items) {
    selected = items.find(item => item.detail === machineEntityKey(other)); assert.ok(selected);
    selected.detail = machineEntityKey({ kind: "device", path: "forged" }); selected.entity = { kind: "device", path: "forged" }; return selected;
  } } });
  const detail = await h.start(), uri = await h.relations(detail), child = await h.related(uri);
  assert.equal(machineEntityKey(h.inspected.at(-1).request.entity), machineEntityKey(other));
  assert.match(h.text(child), /switch.S/); assert.doesNotMatch(h.text(child), /forged/); assert.equal(h.shown.at(-1).options.preview, false);
  assert.deepEqual(h.picks[0].items.map(item => item.label).sort(), ["cable", "fabric_port", "fabric_port", "internal_port", "service_resource"].sort());
  await h.commands.get("memdev.openMachineSource")(child); assert.equal(h.shown.at(-1).document.uri.scheme, "file");
  const nested = await h.relations(child); assert.match(h.relationText(nested), /Subject:.*switch.S/);
});

test("a current relation page exposes native source evidence to verified file navigation", async t => {
  const h = setupRelations(t, [await project()]), uri = await h.relations(await h.start());
  await h.commands.get("memdev.openMachineSource")(uri);
  assert.equal(h.shown.at(-1).document.uri.scheme, "file"); assert.match(h.information.at(-1), /explicit.relations/);
});

test("closing origin details preserves independently retained relation pages until their machine changes", async t => {
  const p = await project(), h = setupRelations(t, [p]), detail = await h.start(), uri = await h.relations(detail);
  h.close(h.opened.find(document => document.uri.toString() === detail.toString()));
  await h.next(uri); assert.match(h.relationText(uri), /Page: 2/);
  await h.resolve(p); assert.match(h.relationText(uri), /^Unavailable:/); await assert.rejects(h.related(uri), /current relation page/);
});

test("empty native relation pages remain explicitly empty and do not invent related identities", async t => {
  const h = setupRelations(t, [await project()], { facts: [] }), uri = await h.relations(await h.start());
  assert.match(h.relationText(uri), /records 0-0 of 0/); assert.match(h.relationText(uri), /No explicit incident relations/);
  assert.equal(await h.related(uri), undefined); assert.equal(h.picks.length, 0);
});

test("opaque cable connectors are displayed without deriving ports from their spelling", async t => {
  const h = setupRelations(t, [await project()], { host: { pick: items => items[0] } }), uri = await h.relations(await h.start());
  await h.next(uri); await h.next(uri); await h.related(uri);
  assert.deepEqual(h.picks[0].items.map(item => item.detail).sort(), [machineEntityKey({ kind: "cable", id: "d-cable" }), machineEntityKey(fabric)].sort());
});

test("cable assemblies list every terminal and relate only resolved ports and named cables", async t => {
  const peer = { kind: "fabric_port", device_path: "switch.S", bank: "ports", path: "lane.1" };
  const assembly = { kind: "cable_assembly", id: "e-harness", terminals: [
    { id: "common", role: "common", state: "mated", bind_port: fabric, bind_port_path: fabric.path, lane_ports: [fabric, null], lane_port_paths: [fabric.path, "panel.front.2"] },
    { id: "b0", role: "branch", state: "mated", bind_port: peer, bind_port_path: peer.path, lane_ports: [peer], lane_port_paths: [peer.path] },
    { id: "b1", role: "branch", state: "spliced", segment_cable_id: "splice" },
    { id: "b2", role: "branch", state: "unmated" },
  ], member_cable_ids: ["member"], direction: "association", medium: "fiber", resources: [] };
  const h = setupRelations(t, [await project()], { facts: [assembly], host: { pick: items => items[0] } }), uri = await h.relations(await h.start());
  const text = h.relationText(uri);
  assert.match(text, /\[1\] cable_assembly/); assert.match(text, /Direction: association/); assert.match(text, /Medium: "fiber"/);
  assert.match(text, new RegExp(`Terminal "common" \\(common\\): mated; bind port: ${machineEntityKey(fabric).replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}; lane ports: .*, unmapped at "panel\\.front\\.2"`));
  assert.match(text, /Terminal "b1" \(branch\): spliced; segment cable: "splice"/); assert.match(text, /Terminal "b2" \(branch\): unmated\n/);
  assert.match(text, /Member cable IDs: \["member"\]/);
  await h.related(uri);
  assert.deepEqual(h.picks[0].items.map(item => item.detail).sort(), [fabric, peer, ...["e-harness", "member", "splice"].map(id => ({ kind: "cable", id }))].map(machineEntityKey).sort());
});

test("foreign documents, obsolete reports and untrusted workspaces cannot query relations", async t => {
  const p = await project(), h = setupRelations(t, [p]), detail = await h.start();
  for (const arg of [null, {}, detail.toString(), Uri.file(join(p.path, "machine.yaml")), Uri.parse("memdev-machine:/foreign/entity.txt")]) await assert.rejects(h.relations(arg), /current CompuTwin/);
  h.vscode.workspace.isTrusted = false; await assert.rejects(h.relations(detail), /current CompuTwin/); h.vscode.workspace.isTrusted = true;
  await h.resolve(p); await assert.rejects(h.relations(detail), /current CompuTwin/); assert.equal(h.queried.length, 0);
});

test("two roots with equal entity names own independent relation documents", async t => {
  const [a, b] = await Promise.all([project(), project()]), h = setupRelations(t, [a, b]);
  const ua = await h.relations(await h.start(a)), ub = await h.relations(await h.start(b));
  h.document(join(a.path, "machine.yaml"), true, "yaml");
  assert.match(h.relationText(ua), /^Unavailable:/); assert.match(h.relationText(ub), /^CompuTwin incident relations/);
  await h.next(ub); assert.match(h.relationText(ub), /Page: 2/);
});

for (const [name, mutate, pattern] of [
  ["subject", r => { r.entity = { kind: "device", path: "foreign" }; }, /different subject/],
  ["source", r => { r.source = { ...r.source, sha256: "sha256:" + "f".repeat(64) }; }, /identity or evidence/],
  ["authority", r => { r.authority.evidence_level = "unchecked"; }, /identity or evidence/],
  ["nonincident relation", r => { r.items = [{ ...facts[4], connector_a: { id: "a", port: null }, evidence: r.items[0].evidence }]; r.returned_count = 1; }, /not incident/],
  ["count", r => { r.total_count++; }, /inspected incident count/],
]) test(`a changed ${name} cannot become a relation report`, async t => {
  const h = setupRelations(t, [await project()], { page(reply) { mutate(reply); } });
  await assert.rejects(h.relations(await h.start()), pattern); assert.equal(opened(h).length, 0);
});

for (const [name, mutate, pattern] of [
  ["duplicate identity", (r, first) => { r.items = first.items; }, /repeat or move backwards/],
  ["repeated cursor", (r, first) => { r.next_cursor = first.next_cursor; }, /cursor repeats/],
  ["terminal omission", r => { r.next_cursor = null; delete r.total_count; }, /inspected incident count/],
]) test(`${name} invalidates the previous page instead of publishing a partial catalog`, async t => {
  let first;
  const h = setupRelations(t, [await project()], { page(reply, client, request) { if (!request.cursor) first = structuredClone(reply); else mutate(reply, first); } });
  const uri = await h.relations(await h.start()); await assert.rejects(h.next(uri), pattern);
  assert.match(h.relationText(uri), /^Unavailable:/); await assert.rejects(h.related(uri), /current relation page/);
});

test("relation traversal and reports work without resource budgets", async t => {
  const h = setupRelations(t, [await project()], { limits: { maxPages: 1, maxItems: 1, maxBytes: 1, maxDocumentBytes: 1 } });
  const uri = await h.relations(await h.start()); await h.next(uri);
  assert.match(h.relationText(uri), /Page: 2/);
});

test("closed reports and failed editor opens release relation document admission", async t => {
  let fail = true;
  const h = setupRelations(t, [await project()], { limits: { maxDocuments: 1 }, host: { openDocument(document) {
    if (document.uri.scheme === "memdev-relations" && fail) throw new Error("deliberate relation open failure");
  } } }), detail = await h.start();
  await assert.rejects(h.relations(detail), /deliberate relation open/); fail = false;
  const uri = await h.relations(detail); assert.ok(await h.relations(detail));
  h.close(h.opened.find(document => document.uri.toString() === uri.toString())); await h.relations(detail);
});

test("dirty inputs during editor opening leave relation records unpublished", async t => {
  const p = await project(); let h, staged;
  h = setupRelations(t, [p], { host: { openDocument(document) {
    if (document.uri.scheme === "memdev-relations") { staged = document.getText(); h.document(join(p.path, "machine.yaml"), true, "yaml"); }
  } } });
  await assert.rejects(h.relations(await h.start()), /superseded|current/); assert.match(staged, /loading/);
  assert.ok(h.shown.every(item => item.document.uri.scheme !== "memdev-relations")); assert.match(opened(h)[0].getText(), /^Unavailable:/);
});

test("native expiry after opening the relation document cannot publish records", async t => {
  let opening = false;
  const h = setupRelations(t, [await project()], { host: { openDocument(document) { if (document.uri.scheme === "memdev-relations") opening = true; } }, call(client, name) {
    if (opening && name === "computwin_list_dependencies") return { contract_version: 1, status: "error", error: { code: "SNAPSHOT_EXPIRED", message: "expired", retryable: true, diagnostics: [] } };
  } });
  await assert.rejects(h.relations(await h.start()), /SNAPSHOT_EXPIRED/); assert.match(opened(h)[0].getText(), /^Unavailable:/);
});

test("cancelled queries retain capacity until the native promise settles", async t => {
  let gate, blocked = true, entered = false;
  const p = await project(), h = setupRelations(t, [p], { limits: { maxPending: 1 }, page: async r => { if (blocked) { entered = true; await gate.promise; } return r; } });
  const detail = await h.start(); gate = h.gate(); const rejected = assert.rejects(h.relations(detail), /superseded|current/);
  await until(() => entered); await h.resolve(p); const fresh = await h.start();
  blocked = false; gate.resolve(); await rejected;
  await h.relations(fresh); assert.equal(opened(h).length, 1);
});

test("related picker cancellation preserves the page and forged items never authorize inspection", async t => {
  let forged = false;
  const h = setupRelations(t, [await project()], { host: { pick: items => forged ? { ...items[0] } : undefined } });
  const uri = await h.relations(await h.start()), before = h.inspected.length;
  assert.equal(await h.related(uri), undefined); assert.match(h.relationText(uri), /Page: 1/);
  forged = true; await assert.rejects(h.related(uri), /unknown identity/); assert.equal(h.inspected.length, before);
});

test("closing a relation page aborts its pending related inspection and blocks late details", async t => {
  let gate, entered = false;
  const h = setupRelations(t, [await project()], { host: { pick: items => items.find(item => item.detail === machineEntityKey(internal)) }, inspect: async (reply, client, request) => {
    if (request.entity.kind === "internal_port") { entered = true; await gate.promise; } return reply;
  } });
  const uri = await h.relations(await h.start()); gate = h.gate(); const rejected = assert.rejects(h.related(uri), /superseded|current/);
  await until(() => entered); h.close(opened(h)[0]); gate.resolve(); await rejected;
  assert.equal(h.opened.filter(document => document.uri.scheme === "memdev-machine").length, 1);
});

test("a reentrant page listener cannot show old relations under a replacement machine", async t => {
  const p = await project(); let h, replacement, replaced = false;
  h = setupRelations(t, [p], { host: { contentChanged(uri) {
    if (uri.scheme === "memdev-relations" && !replaced && h.relationText(uri).startsWith("CompuTwin incident relations")) { replaced = true; replacement = h.resolve(p); }
  } } });
  await assert.rejects(h.relations(await h.start()), /superseded|current/); await replacement;
  assert.equal(h.shown.filter(item => item.document.uri.scheme === "memdev-relations").length, 0);
});

test("disposal cancels an active related picker and awaits its actual settlement", async t => {
  let gate;
  const h = setupRelations(t, [await project()], { host: { pick: () => gate.promise } });
  const uri = await h.relations(await h.start()); gate = h.gate(); const rejected = assert.rejects(h.related(uri), /superseded|current/);
  await until(() => h.picks.length > 0); h.details.dispose(); let done = false; const settled = h.details.settled().then(() => { done = true; });
  await Promise.resolve(); assert.equal(done, false); assert.equal(h.picks[0].token.isCancellationRequested, true);
  gate.resolve(); await rejected; await settled; assert.equal(h.contentProviders.has("memdev-relations"), false);
});

test("relation provider registration failure rolls activation back", async () => {
  const h = host([], { failContentProvider: "memdev-relations" });
  assert.throws(() => activate(h.vscode, h.context), /deliberate content provider/);
  for (const d of h.context.subscriptions.toReversed()) d.dispose(); await deactivate();
  assert.equal(h.contentProviders.size, 0); assert.equal(h.trees.size, 0); assert.equal(h.providers.size, 0);
});

test("a referenced but unmaterialized cable reports native absence while preserving the current relation page", async t => {
  const cable = { kind: "cable", id: "explicit-segment" };
  const h = setupRelations(t, [await project()], { host: { pick: items => items.find(item => item.detail === machineEntityKey(cable)) }, inspect(reply, client, request) {
    if (request.entity.kind === "cable") return { contract_version: 1, status: "error", error: { code: "ENTITY_NOT_FOUND", message: "segment is not materialized", retryable: false, diagnostics: [] } };
  } });
  const uri = await h.relations(await h.start()), text = h.relationText(uri);
  await assert.rejects(h.related(uri), /ENTITY_NOT_FOUND/);
  assert.equal(h.relationText(uri), text); assert.equal(h.errors.length, 1);
  assert.equal(h.opened.filter(document => document.uri.scheme === "memdev-machine").length, 1);
});
