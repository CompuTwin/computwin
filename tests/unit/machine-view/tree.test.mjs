import assert from "node:assert/strict";
import test from "node:test";
import { activate, deactivate } from "../../../packages/extension/build/extension.js";
import { host } from "../freshness/editor-host.mjs";
import { join } from "node:path";
import { writeFile } from "node:fs/promises";
import { machineEntityKey } from "../../../packages/contracts/build/index.js";
import { setupTree, project, collect, entities, until, MachineTree } from "./fixture.mjs";

test("activation registers the lazy CompuTwin hardware tree without launching a process", async () => {
  const h = host(), providers = new Map();
  h.vscode.window.registerTreeDataProvider = (id, provider) => {
    providers.set(id, provider); return { dispose() { providers.delete(id); } };
  };
  try {
    activate(h.vscode, h.context);
    const tree = providers.get("memdev.hardware");
    assert.ok(tree, "activation must register the hardware tree provider");
    assert.match(tree.getTreeItem((await tree.getChildren())[0]).label, /Open a filesystem workspace/);
  } finally {
    for (const item of h.context.subscriptions.toReversed()) item.dispose();
    await deactivate();
  }
  assert.equal(providers.size, 0);
});

test("browsing selected but unresolved workspaces stays idle and trust gates every view", async t => {
  const p = await project(), h = setupTree(t, [p]);
  await h.select(p);
  const root = await h.root(), initial = await h.tree.getChildren(root);
  assert.match(h.tree.getTreeItem(initial[0]).label, /Resolve Machine/);
  assert.equal(h.clients.length, 0); assert.equal(h.listed.length, 0);
  h.vscode.workspace.isTrusted = false;
  assert.match(h.tree.getTreeItem((await h.tree.getChildren())[0]).label, /Trust/);
  assert.deepEqual(await h.tree.getChildren(root), []);
  assert.equal(h.clients.length, 0);
});

test("lazy kind pages show exact scoped identities including internal components and physical cables", async t => {
  const h = setupTree(t, [await project()]); await h.ready();
  const root = await h.root(), groups = await h.tree.getChildren(root);
  assert.equal(groups.length, 8); assert.equal(h.listed.length, 0);
  assert.match(h.tree.getTreeItem(root).tooltip, /diagnostic_only/);
  assert.match(h.tree.getTreeItem(root).tooltip, /not_observed/);
  const rows = [];
  for (const group of groups) rows.push(...await collect(h.tree, group));
  assert.deepEqual(rows.map(row => JSON.parse(row.item.description)).map(machineEntityKey).sort(), entities.map(machineEntityKey).sort());
  assert.equal(new Set(rows.map(row => row.item.id)).size, entities.length);
  assert.ok(groups.some(group => h.tree.getTreeItem(group).label === "Physical cables"));
  const memory = rows.filter(row => row.item.description.includes('"component_id":"memory"') && row.item.description.includes('"kind":"internal_component"'));
  assert.equal(memory.length, 2); assert.notEqual(memory[0].item.id, memory[1].item.id);
  assert.ok(rows.every(row => typeof row.item.tooltip === "string" && row.item.tooltip.includes("Source references:")));
  assert.ok(h.listed.every(call => call.request.page_size === 2));
  assert.ok(h.listed.some(call => call.request.cursor));
});

test("cached pages coalesce simultaneous reads but recheck native freshness before reuse", async t => {
  const h = setupTree(t, [await project()]); const lease = await h.ready();
  const group = await h.group("Internal components"), gate = h.gate();
  const original = lease.client.call.bind(lease.client); let waiting = false;
  lease.client.call = async (...args) => { if (args[0] === "computwin_list_components") { waiting = true; await gate.promise; } return original(...args); };
  const first = h.tree.getChildren(group), second = h.tree.getChildren(group);
  await until(() => waiting); gate.resolve();
  const [a, b] = await Promise.all([first, second]); assert.deepEqual(a, b); assert.equal(h.listed.length, 1);
  const before = lease.client.calls.filter(call => call.name === "computwin_list_dependencies").length;
  a.pop(); // No returned array mutation can delete a retained page node.
  const c = await h.tree.getChildren(group);
  assert.equal(c.length, 3); assert.equal(h.listed.length, 1);
  assert.equal(lease.client.calls.filter(call => call.name === "computwin_list_dependencies").length, before + 1);
  assert.deepEqual(await h.tree.getChildren({ view: "hardware" }), []);
  assert.match(h.tree.getTreeItem({ view: "hardware" }).label, /unavailable/);
});

test("root identity separates equal labels and a target change clears only its own old nodes", async t => {
  const [a, b] = await Promise.all([project(), project()]), h = setupTree(t, [a, b]);
  await h.ready(a); await h.ready(b);
  const ga = await h.group("Devices", a), gb = await h.group("Devices", b);
  const [ca, cb] = await Promise.all([h.tree.getChildren(ga), h.tree.getChildren(gb)]);
  assert.notEqual(h.tree.getTreeItem(ca[0]).id, h.tree.getTreeItem(cb[0]).id);
  const stable = h.tree.getTreeItem(cb[0]).id;
  await h.select(a, "secondary");
  assert.deepEqual(await h.tree.getChildren(ga), []);
  assert.match(h.tree.getTreeItem(ca[0]).label, /unavailable/);
  assert.equal(h.tree.getTreeItem(cb[0]).id, stable);
  assert.equal((await h.tree.getChildren(gb)).length, cb.length);
});

test("delayed old replies cannot replace a newly resolved target", async t => {
  let gate, entered = false;
  const p = await project(), h = setupTree(t, [p], { list: async (reply, client) => {
    if (client.id === 1) { entered = true; await gate.promise; } return reply;
  } });
  await h.ready(); gate = h.gate();
  const old = await h.group("Devices"), pending = h.tree.getChildren(old);
  await until(() => entered);
  await h.select(p, "secondary"); await h.resolve(p);
  const fresh = await h.group("Devices"), children = await h.tree.getChildren(fresh);
  gate.resolve(); assert.deepEqual(await pending, []);
  assert.equal(children.length, 2); assert.match(h.tree.getTreeItem(children[0]).id, /secondary/);
  assert.equal(h.tree.getTreeItem(await h.root()).description, "secondary");
});

test("ordinary source edits retain the tree while dirty machine inputs clear its entries", async t => {
  const p = await project(), h = setupTree(t, [p]); await h.ready();
  const group = await h.group("Devices"), children = await h.tree.getChildren(group), id = h.tree.getTreeItem(children[0]).id;
  const code = h.document(join(p.path, "program.py"), true, "python"); h.change(code);
  assert.equal(h.tree.getTreeItem(children[0]).id, id); assert.equal(h.clients.length, 1);
  const machine = h.document(join(p.path, "machine.yaml"), true, "yaml"); h.change(machine);
  assert.match(h.tree.getTreeItem(children[0]).label, /unavailable/);
  assert.deepEqual(await h.tree.getChildren(group), []);
});

test("a native expired-snapshot result clears accepted pages until explicit fresh resolution", async t => {
  let expired = false;
  const p = await project(), h = setupTree(t, [p], { list: reply => expired ? { contract_version: 1, status: "error",
    error: { code: "SNAPSHOT_EXPIRED", message: "resolve again", retryable: true, diagnostics: [] } } : reply });
  await h.ready(); const group = await h.group("Internal components"), first = await h.tree.getChildren(group);
  expired = true;
  const error = await h.tree.getChildren(first.at(-1));
  assert.match(h.tree.getTreeItem(error[0]).label, /SNAPSHOT_EXPIRED/);
  assert.match(h.tree.getTreeItem(first[0]).label, /unavailable/);
  assert.equal(h.tree.getTreeItem(await h.root()).description, "unavailable");
  expired = false; await h.resolve(p);
  assert.equal((await h.tree.getChildren(await h.group("Devices"))).length, 2);
});

test("final selected-input checks reject a dirty buffer introduced after the entity reply", async t => {
  const p = await project(), h = setupTree(t, [p]); await h.ready();
  const original = h.targets.verifySelected.bind(h.targets); let checks = 0;
  h.targets.verifySelected = async (...args) => { if (++checks === 2) h.document(join(p.path, "machine.yaml"), true, "yaml"); return original(...args); };
  const result = await h.tree.getChildren(await h.group("Devices"));
  assert.equal(checks, 2); assert.deepEqual(result, []);
  assert.equal(h.machines.current(p.uri), undefined);
});

for (const [name, change, expected] of [
  ["authority", reply => { reply.authority.evidence_level = "unchecked"; }, /native identity or evidence/],
  ["source revision", reply => { reply.source = { ...reply.source, sha256: "sha256:" + "f".repeat(64) }; }, /native identity or evidence/],
  ["kind filter", reply => { reply.items[0].entity = { kind: "cable", id: "unrelated" }; }, /requested filter/],
  ["returned count", reply => { reply.returned_count++; }, /returned count/],
]) test(`mismatched ${name} cannot become a hardware page`, async t => {
  const h = setupTree(t, [await project()], { list: reply => { change(reply); return reply; } });
  await h.ready(); const page = await h.tree.getChildren(await h.group("Devices"));
  assert.match(h.tree.getTreeItem(page[0]).label, expected);
  assert.equal(h.tree.getTreeItem(await h.root()).description, "unavailable");
});

for (const [name, change, expected] of [
  ["cross-page duplicates", reply => { reply.items[0].entity = { kind: "internal_component", owner_path: "alpha.host", component_id: "memory" }; }, /repeated or moved backwards/],
  ["repeated cursor", reply => { reply.next_cursor = "page-2"; delete reply.total_count; }, /cursor|count/],
  ["changed total", reply => { reply.total_count = 4; }, /count changed/],
]) test(`${name} reject continuation and invalidate the earlier visible page`, async t => {
  const h = setupTree(t, [await project()], { list: (reply, client, request) => { if (request.cursor) change(reply); return reply; } });
  await h.ready(); const first = await h.tree.getChildren(await h.group("Internal components"));
  assert.equal(first.length, 3);
  const next = await h.tree.getChildren(first.at(-1));
  assert.match(h.tree.getTreeItem(next[0]).label, expected);
  assert.match(h.tree.getTreeItem(first[0]).label, /unavailable/);
});



test("unsupported and unmodeled kinds stay explicit without querying or manufacturing empty counts", async t => {
  const h = setupTree(t, [await project()]); const lease = await h.ready();
  lease.client.capabilities.entity_kinds = lease.client.capabilities.entity_kinds.filter(kind => kind !== "cable");
  lease.machine.coverage.internal_topology = "not_modeled";
  const groups = (await h.tree.getChildren(await h.root())).map(node => h.tree.getTreeItem(node));
  assert.ok(groups.some(item => item.label === "Physical cables: unsupported by this server"));
  assert.ok(groups.some(item => item.label === "Internal components: topology not modeled"));
  assert.ok(groups.some(item => item.label === "Internal ports: topology not modeled"));
  assert.equal(h.listed.length, 0);
});

test("same-profile refresh preserves entity keys while revoking the old objects", async t => {
  const p = await project(), h = setupTree(t, [p]); await h.ready();
  const old = await h.tree.getChildren(await h.group("Devices")), id = h.tree.getTreeItem(old[0]).id;
  await h.resolve(p);
  const fresh = await h.tree.getChildren(await h.group("Devices"));
  assert.equal(h.tree.getTreeItem(fresh[0]).id, id);
  assert.match(h.tree.getTreeItem(old[0]).label, /unavailable/);
});

test("saved manifest changes without events are checked before displaying a cached page", async t => {
  const p = await project(), h = setupTree(t, [p]); await h.ready();
  const group = await h.group("Devices"), old = await h.tree.getChildren(group);
  await writeFile(join(p.path, "memdev.json"), JSON.stringify({ ...p.manifest, bindings: [] }));
  assert.deepEqual(await h.tree.getChildren(group), []);
  assert.match(h.tree.getTreeItem(old[0]).label, /unavailable/);
});

test("workspace removal and disposal reject late results and release the tree registration", async t => {
  let gate, entered = false;
  const p = await project(), h = setupTree(t, [p], { list: async reply => { entered = true; await gate.promise; return reply; } });
  await h.ready(); gate = h.gate(); const root = await h.root();
  const pending = h.tree.getChildren(await h.group("Devices")); await until(() => entered);
  h.folders([], [p.folder]); h.tree.dispose(); gate.resolve();
  assert.deepEqual(await pending, []); await h.tree.settled();
  assert.deepEqual(await h.tree.getChildren(root), []); assert.deepEqual(await h.tree.getChildren(), []);
  assert.equal(h.trees.size, 0);
});


test("activation failure at tree registration cleans earlier providers and listeners", async () => {
  const h = host([], { failTree: true });
  assert.throws(() => activate(h.vscode, h.context), /deliberate tree registration failure/);
  await deactivate();
  assert.equal(h.providers.size, 0); assert.equal(h.trees.size, 0); assert.equal(h.commands.size, 0);
  assert.ok(Object.values(h.events).every(event => event.listeners.size === 0));
});

test("a failed page withholds another borrowed read's late result without closing the shared session", async t => {
  let entered = false, release;
  const gate = new Promise(resolve => { release = resolve; }); t.after(() => release());
  const p = await project(), h = setupTree(t, [p], { list: async (reply, client, request) => {
    if (request.kinds[0] === "fabric_port") { entered = true; await gate; }
    else reply.authority.evidence_level = "unchecked";
    return reply;
  } });
  await h.ready();
  const other = h.tree.getChildren(await h.group("Fabric ports")); await until(() => entered);
  const failed = await h.tree.getChildren(await h.group("Devices"));
  assert.equal(failed.length, 1); assert.equal(h.tree.selection(failed[0]), undefined);
  release(); assert.deepEqual(await other, []);
  assert.equal(h.clients[0].closed, false);
  assert.ok(h.machines.current(p.uri), "view failure retains machine ownership");
});

test("a reentrant error listener may resolve a new session without receiving the old error row", async t => {
  let fail = true, replacement;
  const p = await project(), h = setupTree(t, [p], { list: reply => { if (fail) reply.authority.evidence_level = "unchecked"; return reply; } });
  await h.ready(); const root = await h.root();
  const subscription = h.tree.onDidChangeTreeData(() => {
    if (fail && h.tree.getTreeItem(root).description === "unavailable") { fail = false; replacement = h.resolve(p); }
  });
  t.after(() => subscription.dispose());
  assert.deepEqual(await h.tree.getChildren(await h.group("Devices")), []);
  assert.ok(replacement); await replacement;
  const rows = await h.tree.getChildren(await h.group("Devices")); assert.equal(rows.length, 2);
  assert.equal(h.tree.getTreeItem(root).description, "primary");
});


test("passive panel groups retain exact opaque owner and face identities", async t => {
  const panelEntities = [{kind:"panel",path:"opaque/panel"},
    {kind:"panel_port",panel_path:"opaque/panel",bank:"front",path:"unrelated.front"},
    {kind:"panel_port",panel_path:"opaque/panel",bank:"back",path:"unrelated.back"}];
  const h=setupTree(t,[await project()],{entities:panelEntities}); const lease=await h.ready();
  lease.client.capabilities.entity_kinds.push("panel","panel_port");
  const rows=[...await collect(h.tree,await h.group("Passive panels")),...await collect(h.tree,await h.group("Panel ports"))];
  assert.deepEqual(rows.map(row=>machineEntityKey(JSON.parse(row.item.description))).sort(),panelEntities.map(machineEntityKey).sort());
  assert.equal(new Set(rows.map(row=>row.item.id)).size,3);
});
