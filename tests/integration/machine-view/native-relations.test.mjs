import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdir, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { isAbsolute, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { machineEntityKey, machinePageItemKey, compareMachinePageKeys } from "../../../packages/contracts/build/index.js";
import { TargetSessionClient } from "@memdev/core/target-client";
import { copySealedFixture, ensureFixtureModel, saveSealedRevision, sqliteRevision } from "../freshness/cli-session-fixture.mjs";
import { WorkspaceTargets } from "../../../packages/extension/build/configuration.js";
import { WorkspaceMachines } from "../../../packages/extension/build/machines.js";
import { MachineTree } from "../../../packages/extension/build/machineTree/tree.js";
import { MachineDetails } from "../../../packages/extension/build/machineDetails/documents.js";
import { host, Uri } from "../../unit/freshness/editor-host.mjs";

const native = process.env.COMPUTWIN_NATIVE_FIXTURE_REPO ?? fileURLToPath(new URL("../../../", import.meta.url));
const binary = process.env.COMPUTWIN_BINARY ?? process.env.COMPUTWIN_BIN ?? join(native, "target/debug/computwin");
const name = "model.sqlite";
const sha = bytes => "sha256:" + createHash("sha256").update(bytes).digest("hex");
const plain = value => JSON.parse(JSON.stringify(value));
const gone = pid => { if (pid !== undefined) assert.throws(() => process.kill(pid, 0), { code: "ESRCH" }); };
const groups = { device: "Devices", fabric_port: "Fabric ports", internal_component: "Internal components", internal_port: "Internal ports", cable: "Physical cables", service_resource: "Service resources" };
const probeEntities = [
  { name: "host0", entity: { kind: "device", path: "rack/servers[0]/host" } },
  { name: "spine_a", entity: { kind: "device", path: "spine_a" } },
  { name: "nic0_port", entity: { kind: "fabric_port", device_path: "rack/servers[0]/host", bank: "ports", path: "rack/servers[0]/host/nic0" } },
  { name: "nic0_cable", entity: { kind: "cable", id: "rack/servers[0]/nic0_cable" } },
  { name: "nic0_component", entity: { kind: "internal_component", owner_path: "rack/servers[0]/host", component_id: "hardware/sockets[0]/socket/nic" } },
];

async function using(label, action) {
  const root = await realpath(await mkdtemp(join(tmpdir(), "memdev-relations [fixture]-"))), source = join(root, name);
  const fixtureModel = await ensureFixtureModel(native, "explicit-relations", binary);
  const original = await readFile(fixtureModel);
  const manifest = { version: 1, default_profile: "primary", profiles: { primary: { machine: name, roles: {} } } };
  await copySealedFixture(fixtureModel, source, original); await writeFile(join(root, "memdev.json"), JSON.stringify(manifest) + "\n");
  const folder = { uri: Uri.file(root), name: "native relations", index: 0 };
  let duringOpen, pick, h, totalBytes = 0, status = "failed";
  const frames = [], clients = [], inspected = [], queried = [], outcomes = [], documentEvents = [];
  h = host([folder], { openDocument: document => duringOpen?.(document), pick: (items, options) => pick?.(items, options), contentChanged(uri) {
    const provider = h.contentProviders.get(uri.scheme); if (provider) documentEvents.push({ uri: uri.toString(), text: provider.provideTextDocumentContent(uri) });
  } });
  const targets = new WorkspaceTargets(h.vscode, h.context);
  const machines = new WorkspaceMachines(h.vscode, targets, async (options, callOptions) => {
    for (const entry of clients) gone(entry.pid);
    const owner = `relation-session:${clients.length + 1}`;
    const client = await TargetSessionClient.connect({ ...options, onWireFrame(frame) {
      totalBytes += frame.byteLength; assert.ok(totalBytes <= 32 * 1024 * 1024 && frames.length < 4096);
      frames.push({ owner, sequence: frames.length, ...frame });
    } }, callOptions);
    assert.equal(client.capabilities.features.native_system_model, true);
    clients.push({ owner, client, get pid() { return client.pid; } });
    const call = client.call.bind(client); let owned;
    client.call = async (...args) => {
      if (args[0] === "computwin_query_connections" || args[0] === "computwin_inspect_component") assert.equal(args[1].snapshot, owned, "preserve the client-owned native handle");
      const reply = await call(...args);
      if (args[0] === "computwin_resolve_machine" && reply.status === "ok") owned = reply.snapshot;
      if (args[0] === "computwin_inspect_component") inspected.push({ request: args[1], reply });
      if (args[0] === "computwin_query_connections") queried.push({ request: args[1], reply });
      return reply;
    };
    return client;
  });
  const tree = new MachineTree(h.vscode, targets, machines), details = new MachineDetails(h.vscode, targets, machines, tree, {}, { pageSize: 2 });
  const command = (name, uri) => h.commands.get(name)(uri);
  try {
    h.settings(folder, { executable: binary, args: [], environment: { TMPDIR: root } });
    await targets.select({ workspaceUri: folder.uri.toString(), profile: "primary" }); await machines.resolve(folder.uri.toString());
    const rootNode = (await tree.getChildren())[0];
    const open = async entity => {
      const group = (await tree.getChildren(rootNode)).find(node => tree.getTreeItem(node).label === groups[entity.kind]); assert.ok(group);
      const targetKey = machineEntityKey(entity);
      const findIn = async parent => {
        for (const child of await tree.getChildren(parent)) {
          const item = tree.getTreeItem(child);
          if (item.description === targetKey) return child;
          if (item.label.startsWith("Next page")) {
            const found = await findIn(child);
            if (found) return found;
          }
        }
        return undefined;
      };
      const node = await findIn(group); assert.ok(node, targetKey);
      const c = tree.getTreeItem(node).command; return h.commands.get(c.command)(...c.arguments);
    };
    await action({ h, clients, inspected, queried, original, source, outcomes, documentEvents, open,
      relations: uri => command("memdev.openMachineRelations", uri), next: uri => command("memdev.nextMachineRelations", uri), related: uri => command("memdev.openRelatedMachineEntity", uri),
      content: uri => h.contentProviders.get(uri.scheme).provideTextDocumentContent(uri),
      duringOpen(callback) { duringOpen = callback; }, pick(callback) { pick = callback; } });
    status = "passed";
  } finally {
    details.dispose(); tree.dispose(); targets.dispose();
    await machines.close(); await tree.settled(); await details.settled(); await targets.settled(); await targets.publications.close();
    for (const entry of clients) { await entry.client.close(); gone(entry.pid); }
    assert.deepEqual(await readFile(fixtureModel), original);
    const artifacts = {
      "wire.jsonl": frames.map(frame => JSON.stringify(frame)).join("\n") + "\n",
      "outcomes.json": JSON.stringify(outcomes, null, 2) + "\n", "document-events.json": JSON.stringify(documentEvents, null, 2) + "\n",
      "model.initial.sqlite": original, "model.final.sqlite": await readFile(source), "memdev.json": JSON.stringify(manifest, null, 2) + "\n",
    };
    if (process.env.MEMDEV_MACHINE_RELATIONS_TRACE_DIR) {
      const parent = process.env.MEMDEV_MACHINE_RELATIONS_TRACE_DIR; assert.ok(isAbsolute(parent)); await mkdir(parent, { recursive: true });
      const destination = join(parent, label); await mkdir(destination);
      for (const [name, bytes] of Object.entries(artifacts)) await writeFile(join(destination, name), bytes, { flag: "wx" });
      await writeFile(join(destination, "evidence.json"), JSON.stringify({ outcome: status, evidence_kind: "target_cli", work_package: "M04", node: process.version,
        native_checkout: native, server: binary, server_sha256: sha(await readFile(binary)), source_sha256: sha(original),
        recorded_frames: frames.length, wire_bytes: totalBytes, processes: clients.map(entry => ({ owner: entry.owner, pid: entry.pid, reaped: true })),
        actual_editor_host: "not_run", actual_activation_code: false, page_size: 2,
        production_components: ["WorkspaceTargets", "WorkspaceMachines", "MachineTree", "MachineDetails", "MachineRelations", "TargetSessionClient"],
        artifacts: Object.fromEntries(Object.entries(artifacts).map(([name, bytes]) => [name, { sha256: sha(bytes), bytes: Buffer.byteLength(bytes) }])) }, null, 2) + "\n", { flag: "wx" });
    }
    await rm(root, { recursive: true, force: true });
  }
}

test("native relation browsing pages incidents across entity kinds and navigates exact scoped endpoints", { timeout: 60000 }, async () => {
  await using("relation-catalog", async ({ h, clients, queried, inspected, open, relations, next, related, pick, content, source, original, outcomes }) => {
    const queries = [];
    let pages = 0;
    for (const spec of probeEntities) {
      const detail = await open(spec.entity), uri = await relations(detail), actual = [], reports = [];
      let total;
      // Page up to 3 pages (6 relations) for large devices, or all pages for smaller entities.
      for (let pageIndex = 0; pageIndex < 3; pageIndex++) {
        const { request, reply } = queried.at(-1); pages++;
        assert.equal(request.page_size, 2); assert.equal(request.direction, "both"); assert.equal(reply.status, "ok");
        assert.equal(request.include_internal_ports, spec.entity.kind === "device" ? true : undefined);
        total = reply.total_count;
        actual.push(...reply.items); reports.push(content(uri));
        assert.ok(content(uri).includes("Evidence: diagnostic_only") && content(uri).includes("runtime: not_observed"));
        if (reply.next_cursor === null) break;
        assert.equal((await next(uri)).toString(), uri.toString());
      }
      assert.ok(total > 0, `${spec.name} should have incident relations`);
      assert.ok(actual.length > 0 && actual.length <= total);
      const keys = actual.map(item => machinePageItemKey("connections", item));
      const sorted = [...keys].sort(compareMachinePageKeys);
      assert.deepEqual(keys, sorted, `${spec.name} relations are ordered by canonical page key`);
      for (const key of keys) assert.ok(reports.join("\n").includes(key));
      queries.push({ name: spec.name, entity: spec.entity, identities: keys, total, pages: reports.length });
      for (const value of [detail, uri]) h.close(h.vscode.workspace.textDocuments.find(document => document.uri.toString() === value.toString()));
    }
    assert.equal(queries.length, probeEntities.length);
    const detail = await open(probeEntities[0].entity), uri = await relations(detail);
    const binding = queried.at(-1).reply.items.find(item => item.kind === "fabric_binding");
    assert.ok(binding, "host0 first page includes a fabric_binding relation");
    pick(items => items.find(item => item.detail === machineEntityKey(binding.internal)));
    const child = await related(uri); assert.equal(machineEntityKey(inspected.at(-1).request.entity), machineEntityKey(binding.internal));
    assert.match(content(child), /"owner_path":"rack\/servers\[0\]\/host"/); assert.equal(h.shown.at(-1).options.preview, false);
    pick(items => items[0]);
    const openedSource = await h.commands.get("memdev.openMachineSource")(uri);
    const references = queried.at(-1).reply.items.flatMap(item => item.evidence.source_refs);
    const selected = references.find(reference => reference.uri === openedSource.toString());
    assert.ok(selected); assert.equal(sha(await readFile(fileURLToPath(selected.uri))), selected.sha256);
    const openedCmd = h.executedCommands.at(-1);
    assert.equal(openedCmd.name, "vscode.open");
    assert.equal(openedCmd.args[0].toString(), selected.uri);
    assert.equal(Object.hasOwn(openedCmd.args[1], "selection"), false);
    assert.deepEqual(await readFile(source), original); assert.equal(clients.length, 1);
    outcomes.push({ queries, query_count: queries.length, catalog_pages: pages, related_entity: binding.internal, related_report: content(child), source_navigation_verified: true, stable_native_session: true });
  });
});

test("native edits during relation document opening leave relation records unpublished", { timeout: 60000 }, async () => {
  await using("relation-final-freshness", async ({ h, open, relations, duringOpen, source, original, documentEvents, outcomes }) => {
    const detail = await open(probeEntities[0].entity); let staged;
    duringOpen(async document => {
      if (document.uri.scheme !== "memdev-relations") return;
      staged = document.getText(); await saveSealedRevision(source, sqliteRevision(original, 52));
    });
    await assert.rejects(relations(detail), /INPUT_CHANGED|STALE_SNAPSHOT/);
    assert.match(staged, /loading/); assert.ok(h.shown.every(item => item.document.uri.scheme !== "memdev-relations"));
    assert.ok(documentEvents.filter(event => event.uri.startsWith("memdev-relations:")).every(event => !event.text.startsWith("CompuTwin incident relations")));
    outcomes.push({ staged, stale_relations_rejected: true, no_records_published: true, watcher_event_delivered: false });
  });
});

test("native edits while choosing a related entity prevent its inspection and detail display", { timeout: 60000 }, async () => {
  await using("relation-related-freshness", async ({ open, relations, related, pick, inspected, content, source, original, outcomes }) => {
    const uri = await relations(await open(probeEntities[0].entity)), before = inspected.length;
    pick(async items => { await saveSealedRevision(source, sqliteRevision(original, 53)); return items[0]; });
    await assert.rejects(related(uri), /INPUT_CHANGED|STALE_SNAPSHOT/); assert.equal(inspected.length, before); assert.match(content(uri), /^Unavailable:/);
    outcomes.push({ stale_related_navigation_rejected: true, no_related_inspection: true, page_cleared: true, watcher_event_delivered: false });
  });
});

test("native missing entity inspection returns ENTITY_NOT_FOUND without disturbing an open relation report", { timeout: 60000 }, async () => {
  await using("relation-missing-entity", async ({ clients, queried, open, relations, content, outcomes }) => {
    const uri = await relations(await open(probeEntities[0].entity));
    const text = content(uri);
    const cable = { kind: "cable", id: "nonexistent-segment" };
    const reply = await clients[0].client.call("computwin_inspect_component", {
      contract_version: 1,
      snapshot: queried.at(-1).request.snapshot,
      entity: cable,
    });
    assert.equal(reply.status, "error");
    assert.equal(reply.error.code, "ENTITY_NOT_FOUND");
    assert.equal(content(uri), text);
    outcomes.push({ missing_entity: cable, native_error: reply, relation_report_preserved: true, no_fabricated_detail: true });
  });
});
