import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdir, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { isAbsolute, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { machineEntityKey } from "../../../packages/contracts/build/index.js";
import { TargetSessionClient } from "@memdev/core/target-client";
import { afterStateChange, copySealedFixture, ensureFixtureModel, saveSealedRevision, sqliteRevision } from "../freshness/cli-session-fixture.mjs";
import { WorkspaceTargets } from "../../../packages/extension/build/configuration.js";
import { WorkspaceMachines } from "../../../packages/extension/build/machines.js";
import { MachineTree } from "../../../packages/extension/build/machineTree/tree.js";
import { host, Uri } from "../../unit/freshness/editor-host.mjs";

const native = process.env.COMPUTWIN_NATIVE_FIXTURE_REPO ?? fileURLToPath(new URL("../../../", import.meta.url));
const binary = process.env.COMPUTWIN_BINARY ?? process.env.COMPUTWIN_BIN ?? join(native, "target/debug/computwin");
const name = "model.sqlite";
const sha = bytes => "sha256:" + createHash("sha256").update(bytes).digest("hex");
const gone = pid => { if (pid !== undefined) assert.throws(() => process.kill(pid, 0), { code: "ESRCH" }); };
async function using(label, action) {
  const root = await realpath(await mkdtemp(join(tmpdir(), "memdev-tree [fixture]-")));
  const fixtureModel = await ensureFixtureModel(native, "scoped-entities", binary);
  const source = join(root, name), original = await readFile(fixtureModel);
  const manifest = { version: 1, default_profile: "primary", profiles: { primary: { machine: name, roles: {} } } };
  await copySealedFixture(fixtureModel, source, original); await writeFile(join(root, "memdev.json"), JSON.stringify(manifest) + "\n");
  const folder = { uri: Uri.file(root), name: "native tree", index: 0 }, h = host([folder]);
  const targets = new WorkspaceTargets(h.vscode, h.context), clients = [], pids = new Map(), frames = [], calls = [], outcomes = [];
  let totalBytes = 0, status = "failed", afterList;
  const machines = new WorkspaceMachines(h.vscode, targets, async (options, callOptions) => {
    for (const client of clients) gone(pids.get(client));
    const owner = `tree-session:${clients.length + 1}`;
    const client = await TargetSessionClient.connect({ ...options, onWireFrame(frame) {
      pids.set(client, frame.pid);
      totalBytes += frame.byteLength; assert.ok(totalBytes <= 16 * 1024 * 1024 && frames.length < 2048);
      frames.push({ owner, sequence: frames.length, ...frame });
    } }, callOptions);
    clients.push(client);
    assert.equal(client.capabilities.features.native_system_model, true);
    assert.equal(client.capabilities.worker_memory_ceiling, "unsupported");
    const originalCall = client.call.bind(client);
    client.call = async (...args) => {
      calls.push({ owner, name: args[0], request: args[1] });
      const reply = await originalCall(...args);
      if (args[0] === "computwin_list_components" && reply.status === "ok") await afterList?.();
      return reply;
    };
    return client;
  });
  // Lower the production provider's paging ceiling to exercise real opaque
  // continuation cursors across multiple entity kinds.
  const pageSize = 4;
  const tree = new MachineTree(h.vscode, targets, machines, { pageSize });
  const rootNode = (await tree.getChildren())[0];
  const group = async label => (await tree.getChildren(rootNode)).find(node => tree.getTreeItem(node).label === label);
  const collect = async node => {
    const rows = [];
    for (const child of await tree.getChildren(node)) {
      const item = tree.getTreeItem(child);
      if (item.label.startsWith("Next page")) rows.push(...await collect(child));
      else if (item.label !== "No entities of this kind in this snapshot.") rows.push({ node: child, item });
    }
    return rows;
  };
  const resolve = () => h.commands.get("memdev.resolveMachine")({ workspaceUri: folder.uri.toString() });
  try {
    h.settings(folder, { executable: binary, args: [], environment: {} });
    await targets.select({ workspaceUri: folder.uri.toString(), profile: "primary" });
    assert.equal(clients.length, 0);
    assert.match(tree.getTreeItem((await tree.getChildren(rootNode))[0]).label, /Resolve Machine/);
    await action({ h, targets, machines, tree, rootNode, group, collect, resolve, clients, pids, calls, source, original, pageSize, outcomes,
      afterList(callback) { afterList = callback; } });
    status = "passed";
  } finally {
    tree.dispose(); await machines.close(); await tree.settled(); targets.dispose(); await targets.settled(); await targets.publications.close();
    for (const client of clients) { await client.close(); gone(pids.get(client)); }
    assert.deepEqual(await readFile(fixtureModel), original);
    const artifacts = {
      "wire.jsonl": frames.map(frame => JSON.stringify(frame)).join("\n") + "\n",
      "outcomes.json": JSON.stringify(outcomes, null, 2) + "\n",
      "model.initial.sqlite": original, "model.final.sqlite": await readFile(source),
      "memdev.json": JSON.stringify(manifest, null, 2) + "\n",
    };
    if (process.env.MEMDEV_MACHINE_TREE_TRACE_DIR) {
      const parent = process.env.MEMDEV_MACHINE_TREE_TRACE_DIR; assert.ok(isAbsolute(parent));
      await mkdir(parent, { recursive: true }); const destination = join(parent, label); await mkdir(destination);
      for (const [name, bytes] of Object.entries(artifacts)) await writeFile(join(destination, name), bytes, { flag: "wx" });
      await writeFile(join(destination, "evidence.json"), JSON.stringify({ outcome: status, evidence_kind: "target_cli", work_package: "M04",
        node: process.version, native_checkout: native, server: binary, server_sha256: sha(await readFile(binary)),
        source_sha256: sha(original), recorded_frames: frames.length, wire_bytes: totalBytes,
        processes: clients.map((client, index) => ({ owner: `tree-session:${index + 1}`, pid: pids.get(client), reaped: true })),
        actual_editor_host: "not_run", production_components: ["WorkspaceTargets", "WorkspaceMachines", "MachineTree", "TargetSessionClient"], page_size: pageSize,
        artifacts: Object.fromEntries(Object.entries(artifacts).map(([name, bytes]) => [name, { sha256: sha(bytes), bytes: Buffer.byteLength(bytes) }])) }, null, 2) + "\n", { flag: "wx" });
    }
    await rm(root, { recursive: true, force: true });
  }
}

test("live hardware tree pages through the native entity catalog and refreshes saved revisions", { timeout: 60000 }, async t => {
  await using("tree-catalog", async ({ h, machines, tree, rootNode, group, collect, resolve, clients, pids, calls, source, original, pageSize, outcomes }) => {
    const first = await resolve(), groups = await tree.getChildren(rootNode), rows = [];
    for (const node of groups) rows.push(...await collect(node));
    assert.ok(rows.length > 0);
    assert.equal(new Set(rows.map(row => row.item.id)).size, rows.length);
    assert.ok(rows.every(row => row.item.tooltip.includes("diagnostic_only") && row.item.tooltip.includes("not_observed")));
    assert.equal(rows.filter(row => JSON.parse(row.item.description).kind === "device").length, first.machine.summary.devices);
    assert.equal(rows.filter(row => JSON.parse(row.item.description).kind === "internal_component").length, first.machine.summary.internal_components);
    const listCalls = calls.filter(call => call.name === "computwin_list_components");
    const listedKinds = new Set(listCalls.map(call => call.request.kinds[0]));
    assert.equal(listedKinds.size, 8);
    const expectedCalls = [...listedKinds].reduce((total, kind) => total + Math.max(1, Math.ceil(rows.filter(row => JSON.parse(row.item.description).kind === kind).length / pageSize)), 0);
    assert.equal(listCalls.length, expectedCalls); assert.ok(listCalls.some(call => call.request.cursor));
    assert.ok(listCalls.every(call => call.request.page_size === pageSize && !Object.hasOwn(call.request, "owner_path")));
    const devices = await group("Devices"); await tree.getChildren(devices);
    assert.equal(calls.filter(call => call.name === "computwin_list_components").length, expectedCalls, "cached expansion reuses the entity page");
    const changed = sqliteRevision(original, 29);
    await saveSealedRevision(source, changed);
    await afterStateChange(machines.onDidChangeMachine,
      state => state.status === "resolved" && clients.length === 2 && tree.getTreeItem(rootNode).tooltip?.includes(sha(changed)),
      () => {
        h.file("change", source);
        assert.match(tree.getTreeItem(rows[0].node).label, /unavailable/);
      }, t.signal);
    gone(pids.get(clients[0]));
    const freshRows = await collect(await group("Devices"));
    const previousIds = rows.filter(row => JSON.parse(row.item.description).kind === "device").map(row => row.item.id).sort();
    assert.deepEqual(freshRows.map(row => row.item.id).sort(), previousIds);
    assert.ok(freshRows.every(row => !row.item.tooltip.includes(first.machine.source.sha256)));
    outcomes.push({ initial_root: first, initial_entities: rows.map(row => row.item), refreshed_devices: freshRows.map(row => row.item), stale_nodes_revoked: true, old_child_reaped_before_replacement: true });
  });
});

test("actual native bytes changed after an entity reply cannot be published without a watcher event", { timeout: 60000 }, async () => {
  await using("tree-final-freshness", async ({ tree, rootNode, group, collect, resolve, clients, pids, source, original, outcomes, afterList }) => {
    await resolve(); let edited = false;
    afterList(async () => {
      if (!edited) { edited = true; await saveSealedRevision(source, sqliteRevision(original, 41)); }
    });
    const result = await tree.getChildren(await group("Devices"));
    assert.equal(edited, true); assert.equal(result.length, 1);
    assert.match(tree.getTreeItem(result[0]).label, /INPUT_CHANGED|STALE_SNAPSHOT/);
    assert.equal(tree.getTreeItem(rootNode).description, "unavailable");
    afterList(undefined); const recovered = await resolve(); gone(pids.get(clients[0]));
    const rows = await collect(await group("Devices")); assert.equal(rows.length, recovered.machine.summary.devices);
    assert.notEqual(recovered.machine.source.sha256, sha(original));
    outcomes.push({ stale_page_rejected: true, recovered, recovered_entities: rows.map(row => row.item), old_child_reaped: true });
  });
});
