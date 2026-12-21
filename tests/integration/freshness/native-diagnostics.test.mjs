import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { cp, mkdir, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, isAbsolute, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { TargetSessionClient } from "@memdev/core/target-client";
import { copySealedFixture, ensureFixtureModel, saveSealedRevision, sqliteRevision } from "../freshness/cli-session-fixture.mjs";
import { buildNativeModel } from "../native-model.mjs";
import { WorkspaceTargets } from "../../../packages/extension/build/configuration.js";
import { WorkspaceMachines } from "../../../packages/extension/build/machines.js";
import { SourcePublications } from "../../../packages/extension/build/requests/sourcePublication.js";
import { DiagnosticController } from "../../../packages/extension/build/diagnostics/controller.js";
import { host, Uri } from "../../unit/freshness/editor-host.mjs";

const native = process.env.COMPUTWIN_NATIVE_FIXTURE_REPO ?? fileURLToPath(new URL("../../../", import.meta.url));
const binary = process.env.COMPUTWIN_BINARY ?? process.env.COMPUTWIN_BIN ?? join(native, "target/debug/computwin");
const name = "model.sqlite";
const sha = bytes => "sha256:" + createHash("sha256").update(bytes).digest("hex");
const gone = pid => { if (pid !== undefined) assert.throws(() => process.kill(pid, 0), { code: "ESRCH" }); };

test("diagnostic controller dogfoods real native stdio, rejects missed edits and recovers after session replacement", { timeout: 60000 }, async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), "memdev-diagnostics [fixture]-")));
  const fixtureModel = await ensureFixtureModel(native, "scoped-entities", binary);
  const modelPath = join(root, name), sourcePath = join(root, "source.c");
  const original = await readFile(fixtureModel), binaryHash = sha(await readFile(binary));
  const memory = { kind: "internal_component", owner_path: "rack/servers[0]/host", component_id: "hardware/sockets[0]/socket/dimms[0]/dimm" };
  const text = "// real native role query\nint main(void) { return 0; }\n";
  const manifest = { version: 1, default_profile: "primary", profiles: { primary: { machine: name, roles: { memory } } },
    bindings: [{ id: "deliberate-kind-mismatch", source: { file: "source.c" }, intent: { target_role: "memory" } }] };
  await copySealedFixture(fixtureModel, modelPath, original); await writeFile(sourcePath, text); await writeFile(join(root, "memdev.json"), JSON.stringify(manifest) + "\n");
  const folder = { uri: Uri.file(root), name: "native diagnostic context", index: 0 }, h = host([folder]);
  const folderUri = folder.uri.toString(), sourceUri = Uri.file(sourcePath).toString();
  const targets = new WorkspaceTargets(h.vscode, h.context), clients = [], pids = new Map(), frames = [], outcomes = [];
  let wireBytes = 0, afterReply, status = "failed";
  const machines = new WorkspaceMachines(h.vscode, targets, async (options, callOptions) => {
    for (const client of clients) gone(pids.get(client));
    const owner = `diagnostic-session:${clients.length + 1}`;
    const client = await TargetSessionClient.connect({ ...options, onWireFrame(frame) {
      pids.set(client, frame.pid);
      wireBytes += frame.byteLength; assert.ok(wireBytes <= 8 * 1024 * 1024 && frames.length < 1024);
      frames.push({ owner, sequence: frames.length, ...frame });
    } }, callOptions);
    clients.push(client); assert.equal(client.capabilities.features.native_system_model, true);
    const call = client.call.bind(client);
    client.call = async (...args) => { const reply = await call(...args); await afterReply?.(args[0], reply); return reply; };
    return client;
  });
  const sources = new SourcePublications(h.vscode, targets, machines), controller = new DiagnosticController(h.vscode, targets, machines, sources);
  const diagnostics = () => h.diagnosticCollections.flatMap(collection => [...collection].flatMap(([uri, values]) => values.map(value => ({ uri: uri.toString(), ...value }))));
  const refresh = async label => {
    const result = await controller.refreshSource({ folderUri, sourceUri, language: "c" });
    outcomes.push({ label, status: result.status, diagnostics: diagnostics(), ...(result.reportUri ? {
      report: h.contentProviders.get("memdev-diagnostics").provideTextDocumentContent(Uri.parse(result.reportUri)),
    } : {}) }); return result;
  };
  try {
    h.settings(folder, { executable: binary, args: [], environment: {} });
    await targets.select({ workspaceUri: folderUri, profile: "primary" }); await controller.settled(); assert.equal(clients.length, 0);
    await machines.resolve(folderUri); await controller.settled();
    const initial = await refresh("initial-role-mismatch"); assert.equal(initial.status, "published");
    assert.equal(diagnostics().filter(item => item.code === "ROLE_KIND_MISMATCH").length, 1);
    assert.equal(diagnostics().filter(item => item.code === "VALIDATION_UNAVAILABLE").length, 0);
    const machineReport = await controller.refreshMachine(folderUri);
    assert.equal(machineReport.status, "published");
    const reportText = h.contentProviders.get("memdev-diagnostics").provideTextDocumentContent(Uri.parse(machineReport.reportUri));
    assert.match(reportText, /Native validation: valid; policy diagnostic_review; evidence diagnostic_only;/);
    assert.match(reportText, /graph\.no_bridges/);
    assert.equal(h.opened.length, 0, "automatic diagnostics do not open documents");
    const firstSnapshot = machines.current(folderUri).machine.snapshot;
    afterReply = async (name, reply) => {
      if (name === "computwin_list_dependencies" && reply.status === "ok") { afterReply = undefined; await writeFile(sourcePath, text + "// missed source event\n"); }
    };
    assert.notEqual((await refresh("missed-source-edit")).status, "published"); assert.equal(diagnostics().length, 0);
    assert.equal((await refresh("source-recovery")).status, "published");
    afterReply = async (name, reply) => {
      if (name === "computwin_inspect_component" && reply.status === "ok") { afterReply = undefined; await saveSealedRevision(modelPath, sqliteRevision(original, 20)); }
    };
    assert.notEqual((await refresh("missed-model-edit")).status, "published"); assert.equal(diagnostics().length, 0);
    await machines.resolve(folderUri); await controller.settled();
    assert.equal((await refresh("session-recovery")).status, "published");
    assert.notEqual(machines.current(folderUri).machine.snapshot.session_id, firstSnapshot.session_id);
    assert.equal(machines.current(folderUri).machine.source.sha256, sha(await readFile(modelPath)));
    assert.equal(diagnostics().filter(item => item.code === "ROLE_KIND_MISMATCH").length, 1);
    assert.equal(diagnostics().filter(item => item.code === "VALIDATION_UNAVAILABLE").length, 0);
    assert.equal(clients.length, 2); gone(pids.get(clients[0]));
    h.folders([], [folder]); assert.equal(diagnostics().length, 0);
    await controller.settled(); status = "passed";
  } finally {
    await controller.close(); await sources.close(); await machines.close(); targets.dispose(); await targets.settled(); await targets.publications.close();
    for (const client of clients) { await client.close(); gone(pids.get(client)); }
    assert.equal(controller.pending, 0); assert.equal(sources.pending, 0); assert.equal(targets.publications.stats.entries, 0);
    assert.deepEqual(await readFile(fixtureModel), original);
    assert.equal(sha(await readFile(binary)), binaryHash);
    const artifacts = { "wire.jsonl": frames.map(frame => JSON.stringify(frame)).join("\n") + "\n", "outcomes.json": JSON.stringify(outcomes, null, 2) + "\n",
      "model.initial.sqlite": original, "model.final.sqlite": await readFile(modelPath),
      "source.initial.c": text, "source.final.c": await readFile(sourcePath), "memdev.json": JSON.stringify(manifest, null, 2) + "\n" };
    if (process.env.MEMDEV_DIAGNOSTICS_TRACE_DIR) {
      const parent = process.env.MEMDEV_DIAGNOSTICS_TRACE_DIR; assert.ok(isAbsolute(parent));
      await mkdir(parent, { recursive: true }); const destination = join(parent, "diagnostics"); await mkdir(destination);
      for (const [name, bytes] of Object.entries(artifacts)) await writeFile(join(destination, name), bytes, { flag: "wx" });
      await writeFile(join(destination, "evidence.json"), JSON.stringify({ outcome: status, evidence_kind: "target_cli", work_package: "M05", packet: "E04",
        node: process.version, native_checkout: native, server: binary, server_sha256: binaryHash, source_sha256: sha(original),
        recorded_frames: frames.length, wire_bytes: wireBytes, processes: clients.map((client, index) => ({ owner: `diagnostic-session:${index + 1}`, pid: pids.get(client), reaped: true })),
        actual_editor_host: "not_run", native_validation: "diagnostic_only_historical_fixture", transport: "target_cli",
        production_components: ["WorkspaceTargets", "WorkspaceMachines", "SourcePublications", "DiagnosticController", "DiagnosticCollections", "TargetSessionClient"],
        artifacts: Object.fromEntries(Object.entries(artifacts).map(([name, bytes]) => [name, { sha256: sha(bytes), bytes: Buffer.byteLength(bytes) }])) }, null, 2) + "\n", { flag: "wx" });
    }
    await rm(root, { recursive: true, force: true });
  }
});

test("a checked normalized target upgrades the evidence in the editor's complete validation report", { timeout: 120000 }, async t => {
  const root = await realpath(await mkdtemp(join(tmpdir(), "memdev-checked-diagnostics-")));
  t.after(() => rm(root, { recursive: true, force: true }));
  const retained = process.env.COMPUTWIN_VALIDATION_MODEL;
  const model = retained ? join(root, "machine", "model.sqlite") : await buildNativeModel({
    COMPUTWIN_BINARY: binary, COMPUTWIN_NATIVE_ROOT: native,
  }, root, "board-pads", { checked: true, outputName: "machine" });
  if (retained) await cp(dirname(retained), dirname(model), { recursive: true });
  const manifest = { version: 1, default_profile: "primary", profiles: { primary: { machine: relative(root, model), roles: {} } } };
  await writeFile(join(root, "memdev.json"), JSON.stringify(manifest) + "\n");
  const folder = { uri: Uri.file(root), name: "checked normalized target", index: 0 };
  const h = host([folder]), targets = new WorkspaceTargets(h.vscode, h.context), pages = [];
  const machines = new WorkspaceMachines(h.vscode, targets, async (options, callOptions) => {
    const client = await TargetSessionClient.connect(options, callOptions);
    const call = client.call.bind(client);
    client.call = async (name, request, options) => {
      const reply = await call(name, request, options);
      if (name === "computwin_validate_machine") pages.push(reply);
      return reply;
    };
    return client;
  });
  const sources = new SourcePublications(h.vscode, targets, machines);
  const controller = new DiagnosticController(h.vscode, targets, machines, sources, { pageSize: 2 });
  const folderUri = folder.uri.toString();
  try {
    h.settings(folder, { executable: binary, args: [], environment: {} });
    await targets.select({ workspaceUri: folderUri, profile: "primary" });
    await machines.resolve(folderUri);
    const { machine, client } = machines.current(folderUri);
    assert.equal(machine.authority.evidence_level, "diagnostic_only");
    await controller.settled(); pages.length = 0;
    const published = await controller.refreshMachine(folderUri);
    assert.equal(published.status, "published");
    assert.ok(pages.length > 1);
    assert.ok(pages.every(page => page.status === "ok" && page.authority.evidence_level === "checked"
      && page.snapshot.session_id === machine.snapshot.session_id && page.report_sha256 === pages[0].report_sha256));
    assert.equal(pages.at(-1).next_cursor, null);
    const report = h.contentProviders.get("memdev-diagnostics").provideTextDocumentContent(Uri.parse(published.reportUri));
    assert.match(report, /Native validation: valid; policy diagnostic_review; evidence checked;/);
    assert.doesNotMatch(report, /VALIDATION_UNAVAILABLE/);
    await machines.close(); gone(client.pid);
  } finally {
    await controller.close(); await sources.close(); await machines.close();
    targets.dispose(); await targets.settled(); await targets.publications.close();
  }
});
