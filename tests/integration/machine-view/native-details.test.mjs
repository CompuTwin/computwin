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
import { activate, deactivate } from "../../../packages/extension/build/extension.js";
import { host, Uri } from "../../unit/freshness/editor-host.mjs";

const native = process.env.COMPUTWIN_NATIVE_FIXTURE_REPO ?? fileURLToPath(new URL("../../../", import.meta.url));
const binary = process.env.COMPUTWIN_BINARY ?? process.env.COMPUTWIN_BIN ?? join(native, "target/debug/computwin");
const name = "model.sqlite";
const sha = bytes => "sha256:" + createHash("sha256").update(bytes).digest("hex");
const gone = pid => { if (pid !== undefined) assert.throws(() => process.kill(pid, 0), { code: "ESRCH" }); };
async function using(label, action) {
  const root = await realpath(await mkdtemp(join(tmpdir(), "memdev-details [fixture]-")));
  const fixtureModel = await ensureFixtureModel(native, "scoped-entities", binary);
  const source = join(root, name), original = await readFile(fixtureModel), oracleBytes = await readFile(new URL("./details.expectations.json", import.meta.url));
  const oracle = JSON.parse(oracleBytes); const manifest = { version: 1, default_profile: "primary", profiles: { primary: { machine: name, roles: {} } } };
  await copySealedFixture(fixtureModel, source, original); await writeFile(join(root, "memdev.json"), JSON.stringify(manifest) + "\n");
  const folder = { uri: Uri.file(root), name: "native details", index: 0 };
  let duringOpen, h, targets, totalBytes = 0, status = "failed";
  const frames = [], clients = [], inspections = [], outcomes = [], documentEvents = [];
  h = host([folder], { async openDocument(document) {
    // This query fixture admits one wire call at a time. Opening a file also
    // schedules production diagnostics; finish that independent consumer before
    // the navigation's final native recheck. Concurrent consumer qualification
    // belongs to the production host, not this single-flight fixture.
    await targets?.diagnostics.settled();
    // Inject missed edits after background readers finish, so this test still
    // observes navigation itself receiving the native STALE_SNAPSHOT reply.
    await duringOpen?.(document);
  }, contentChanged(uri) {
    const provider = h.contentProviders.get(uri.scheme);
    if (provider) documentEvents.push({ uri: uri.toString(), text: provider.provideTextDocumentContent(uri) });
  } });
  const originalConnect = TargetSessionClient.connect;
  TargetSessionClient.connect = async (options, callOptions) => {
    for (const entry of clients) gone(entry.pid);
    const owner = `detail-session:${clients.length + 1}`;
    const client = await originalConnect({ ...options, onWireFrame(frame) {
      totalBytes += frame.byteLength; assert.ok(totalBytes <= 16 * 1024 * 1024 && frames.length < 2048);
      frames.push({ owner, sequence: frames.length, ...frame });
    } }, callOptions);
    assert.equal(client.capabilities.features.native_system_model, true);
    clients.push({ owner, client, get pid() { return client.pid; } });
    const call = client.call.bind(client);
    client.call = async (...args) => {
      const result = await call(...args);
      if (args[0] === "computwin_inspect_component" && result.status === "ok") inspections.push(result);
      return result;
    };
    return client;
  };
  try {
    targets = activate(h.vscode, h.context);
    h.settings(folder, { executable: binary, args: [], environment: { TMPDIR: root } });
    await targets.select({ workspaceUri: folder.uri.toString(), profile: "primary" });
    const tree = h.trees.get("memdev.hardware"), rootNode = (await tree.getChildren())[0];
    assert.equal(clients.length, 0);
    const select = async spec => {
      const group = (await tree.getChildren(rootNode)).find(node => tree.getTreeItem(node).label === spec.group);
      assert.ok(group);
      const targetKey = machineEntityKey(spec.entity);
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
      const entity = await findIn(group);
      assert.ok(entity, JSON.stringify(spec.entity)); return entity;
    };
    const open = async node => {
      await targets.diagnostics.settled();
      const command = tree.getTreeItem(node).command;
      const uri = await h.commands.get(command.command)(...command.arguments);
      await targets.diagnostics.settled();
      return uri;
    };
    const content = uri => h.contentProviders.get("memdev-machine").provideTextDocumentContent(uri);
    await action({ h, targets, tree, rootNode, select, open, content, clients, inspections, documentEvents, source, original, oracle, outcomes,
      resolve: () => h.commands.get("memdev.resolveMachine")({ workspaceUri: folder.uri.toString() }),
      duringOpen(callback) { duringOpen = callback; } });
    status = "passed";
  } finally {
    TargetSessionClient.connect = originalConnect;
    await deactivate(); for (const subscription of h.context.subscriptions.toReversed()) subscription.dispose();
    await targets?.settled();
    for (const entry of clients) { await entry.client.close(); gone(entry.pid); }
    assert.deepEqual(await readFile(fixtureModel), original);
    assert.deepEqual(await readFile(new URL("./details.expectations.json", import.meta.url)), oracleBytes);
    const artifacts = {
      "wire.jsonl": frames.map(frame => JSON.stringify(frame)).join("\n") + "\n",
      "outcomes.json": JSON.stringify(outcomes, null, 2) + "\n", "oracle.json": oracleBytes,
      "document-events.json": JSON.stringify(documentEvents, null, 2) + "\n",
      "model.initial.sqlite": original, "model.final.sqlite": await readFile(source), "memdev.json": JSON.stringify(manifest, null, 2) + "\n",
    };
    if (process.env.MEMDEV_MACHINE_DETAILS_TRACE_DIR) {
      const parent = process.env.MEMDEV_MACHINE_DETAILS_TRACE_DIR; assert.ok(isAbsolute(parent));
      await mkdir(parent, { recursive: true }); const destination = join(parent, label); await mkdir(destination);
      for (const [name, bytes] of Object.entries(artifacts)) await writeFile(join(destination, name), bytes, { flag: "wx" });
      await writeFile(join(destination, "evidence.json"), JSON.stringify({ outcome: status, evidence_kind: "target_cli", work_package: "M04",
        node: process.version, native_checkout: native, server: binary, server_sha256: sha(await readFile(binary)),
        source_sha256: sha(original), oracle_sha256: sha(oracleBytes), recorded_frames: frames.length, wire_bytes: totalBytes,
        processes: clients.map(entry => ({ owner: entry.owner, pid: entry.pid, reaped: true })), actual_editor_host: "not_run", actual_activation_code: true,
        artifacts: Object.fromEntries(Object.entries(artifacts).map(([name, bytes]) => [name, { sha256: sha(bytes), bytes: Buffer.byteLength(bytes) }])) }, null, 2) + "\n", { flag: "wx" });
    }
    await rm(root, { recursive: true, force: true });
  }
}

test("activated native detail documents match independent property facts and clear when saved inputs refresh", { timeout: 60000 }, async t => {
  await using("detail-properties", async ({ h, targets, tree, rootNode, select, open, content, clients, inspections, source, original, oracle, outcomes, resolve }) => {
    await resolve(); const documents = [];
    for (const spec of oracle.cases) {
      const node = await select(spec), uri = await open(node), text = content(uri), reply = inspections.at(-1);
      assert.equal(machineEntityKey(reply.detail.entity), machineEntityKey(spec.entity));
      for (const [name, expected] of Object.entries(spec.properties)) {
        for (const [key, value] of Object.entries(expected)) assert.equal(reply.detail.properties[name][key], value);
        assert.ok(text.includes(JSON.stringify(name) + ": " + (expected.state === "unknown" ? `unknown (${expected.reason})` : JSON.stringify(expected.value))), name);
      }
      assert.ok(text.includes("Runtime: not_observed") && text.includes("Evidence: diagnostic_only"));
      assert.ok(text.includes(sha(original))); documents.push({ node, uri, text });
    }
    assert.notEqual(documents[0].text, documents[1].text, "same memory name retains distinct owners");
    h.change(h.document(join(h.vscode.workspace.workspaceFolders[0].uri.fsPath, "program.py"), true, "python"));
    assert.equal(content(documents[0].uri), documents[0].text);
    await saveSealedRevision(source, sqliteRevision(original, 16));
    await afterStateChange(targets.onDidChangeState,
      state => state.message.startsWith("Resolved") && clients.length === 2 && tree.getTreeItem(rootNode).description === "primary",
      () => {
        h.file("change", source);
        for (const document of documents) assert.match(content(document.uri), /^Unavailable:/);
      }, t.signal);
    gone(clients[0].pid);
    const fresh = await open(await select(oracle.cases[0])); assert.ok(!content(fresh).includes(sha(original)));
    outcomes.push({ initial_reports: documents.map(document => document.text), refreshed_report: content(fresh), old_documents_cleared: true, old_child_reaped_before_replacement: true });
  });
});

test("a real model edit during document opening leaves native properties unpublished", { timeout: 60000 }, async () => {
  await using("detail-final-freshness", async ({ h, select, open, content, clients, documentEvents, source, original, oracle, outcomes, resolve, duringOpen }) => {
    await resolve(); let staged;
    duringOpen(async document => { staged = document.getText(); await saveSealedRevision(source, sqliteRevision(original, 53)); });
    await assert.rejects(open(await select(oracle.cases[0])), /INPUT_CHANGED|STALE_SNAPSHOT/);
    assert.match(staged, /loading/); assert.equal(h.shown.length, 0);
    assert.ok(documentEvents.every(event => !event.text.includes("Properties\n")));
    assert.match(h.opened[0].getText(), /^Unavailable:/);
    duringOpen(undefined); await resolve(); gone(clients[0].pid);
    const recovered = await open(await select(oracle.cases[0])); assert.match(content(recovered), /"capacity_bytes_per_second": unknown \(not_modeled\)/);
    outcomes.push({ staged, stale_details_rejected: true, no_properties_published_before_failure: true, recovered_report: content(recovered), old_child_reaped: true });
  });
});

test("native record references open their exact materialized evidence without invented ranges", { timeout: 60000 }, async () => {
  await using("source-navigation", async ({ h, select, open, clients, inspections, source, original, oracle, outcomes, resolve }) => {
    await resolve(); const references = [];
    for (const spec of oracle.cases) {
      const uri = await open(await select(spec)), reply = inspections.at(-1);
      const [reference] = reply.detail.evidence[0].source_refs;
      assert.equal(reply.detail.evidence[0].source_refs.length, 1);
      assert.equal(reference.selector.collection, spec.source_selector.collection);
      assert.equal(reference.selector.path, spec.source_selector.path);
      const bytes = await readFile(fileURLToPath(reference.uri));
      assert.equal(sha(bytes), reference.sha256);
      const result = await h.commands.get("memdev.openMachineSource")(uri), openedCmd = h.executedCommands.at(-1);
      assert.equal(result.toString(), reference.uri);
      assert.equal(openedCmd.name, "vscode.open");
      assert.equal(openedCmd.args[0].toString(), result.toString());
      assert.equal(Object.hasOwn(openedCmd.args[1], "selection"), false);
      assert.ok(h.information.at(-1).includes(JSON.stringify(reference.selector.collection)));
      assert.equal(clients.length, 1, "clean source opening does not replace the machine session");
      references.push({ entity: spec.entity, reference: reply.detail.evidence[0].source_refs[0], opened_uri: result.toString(), displayed_sha256: sha(bytes), range_applied: false });
    }
    assert.deepEqual(await readFile(source), original);
    for (const pick of h.picks) {
      const keys = pick.items.map(item => `${item.label}\0${item.detail}`);
      assert.equal(new Set(keys).size, keys.length, "identical entity/property references are deduplicated");
    }
    outcomes.push({ references, original_source_preserved: true, stable_native_session: true, native_ranges_available: false });
  });
});

test("a missed native file edit does not replace separately captured source evidence", { timeout: 60000 }, async () => {
  await using("source-final-freshness", async ({ h, select, open, clients, inspections, source, original, oracle, outcomes, resolve }) => {
    await resolve(); const uri = await open(await select(oracle.cases[0]));
    await saveSealedRevision(source, sqliteRevision(original, 50));
    const opened = await h.commands.get("memdev.openMachineSource")(uri);
    const [reference] = inspections.at(-1).detail.evidence[0].source_refs;
    assert.equal(opened.toString(), reference.uri);
    assert.equal(h.executedCommands.filter(cmd => cmd.name === "vscode.open").length, 1);
    assert.equal(clients.length, 1); assert.equal(h.information.length, 1);
    outcomes.push({ source_before_edit_sha256: sha(original), changed_file_sha256: sha(await readFile(source)), navigation_opened: true, native_reload_required_for_new_model_context: true, watcher_event_delivered: false });
  });
});
