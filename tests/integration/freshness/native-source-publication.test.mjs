import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdir, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { isAbsolute, join } from "node:path";
import { fileURLToPath } from "node:url";
import { isDeepStrictEqual } from "node:util";
import test from "node:test";
import { TargetSessionClient } from "@memdev/core/target-client";
import { copySealedFixture, ensureFixtureModel, saveSealedRevision, sqliteRevision } from "../freshness/cli-session-fixture.mjs";
import { WorkspaceTargets } from "../../../packages/extension/build/configuration.js";
import { WorkspaceMachines } from "../../../packages/extension/build/machines.js";
import { SourcePublications } from "../../../packages/extension/build/requests/sourcePublication.js";
import { host, Uri } from "../../unit/freshness/editor-host.mjs";

const native = process.env.COMPUTWIN_NATIVE_FIXTURE_REPO ?? fileURLToPath(new URL("../../../", import.meta.url));
const binary = process.env.COMPUTWIN_BINARY ?? process.env.COMPUTWIN_BIN ?? join(native, "target/debug/computwin");
const name = "model.sqlite";
const sha = bytes => "sha256:" + createHash("sha256").update(bytes).digest("hex");
const gone = pid => { if (pid !== undefined) assert.throws(() => process.kill(pid, 0), { code: "ESRCH" }); };

test("current source adapter uses real native roles, rejects missed edits and recovers with an owned session", { timeout: 60000 }, async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), "memdev-current-source [fixture]-")));
  const fixtureModel = await ensureFixtureModel(native, "scoped-entities", binary);
  const machinePath = join(root, name), sourcePath = join(root, "source.c");
  const original = await readFile(fixtureModel);
  const worker = { kind: "device", path: "rack/servers[0]/host" };
  const memory = { kind: "internal_component", owner_path: "rack/servers[0]/host", component_id: "hardware/sockets[0]/socket/dimms[0]/dimm" };
  const sourceText = "// 😀\r\nint main(void) { return 0; }\r\n";
  const manifest = { version: 1, default_profile: "primary", profiles: { primary: { machine: name, roles: { worker, memory } } },
    bindings: [{ id: "source", source: { file: "source.c" }, intent: { target_role: "worker", memory_role: "memory", access: "sequential" } }] };
  await copySealedFixture(fixtureModel, machinePath, original); await writeFile(sourcePath, sourceText); await writeFile(join(root, "memdev.json"), JSON.stringify(manifest) + "\n");
  const folder = { uri: Uri.file(root), name: "native source context", index: 0 }, h = host([folder]);
  const targets = new WorkspaceTargets(h.vscode, h.context), clients = [], pids = new Map(), frames = [], outcomes = [];
  let wireBytes = 0, afterReply, status = "failed";
  const consumed = [];
  const machines = new WorkspaceMachines(h.vscode, targets, async (options, callOptions) => {
    for (const client of clients) gone(pids.get(client));
    const owner = `source-session:${clients.length + 1}`;
    const client = await TargetSessionClient.connect({ ...options, onWireFrame(frame) {
      pids.set(client, frame.pid);
      wireBytes += frame.byteLength; assert.ok(wireBytes <= 8 * 1024 * 1024 && frames.length < 1024);
      frames.push({ owner, sequence: frames.length, ...frame });
    } }, callOptions);
    clients.push(client);
    assert.equal(client.capabilities.features.native_system_model, true);
    const call = client.call.bind(client);
    client.call = async (...args) => { const reply = await call(...args); await afterReply?.(args[0], reply); return reply; };
    return client;
  });
  const sources = new SourcePublications(h.vscode, targets, machines);
  const publish = async label => {
    const result = await sources.publish({ folderUri: folder.uri.toString(), sourceUri: Uri.file(sourcePath).toString(), language: "c" }, { consume(current) {
      assert.equal(current.kind, "published"); assert.equal(current.capture.source.sha256, sha(current.capture.text));
      assert.equal(targets.publications.current(current.publication.identity, current.publication.result.context.scope), current.publication);
      consumed.push({ label, kind: current.kind, source: current.capture.source, snapshot: current.publication.identity.machine.snapshot });
    } });
    outcomes.push({ label, ...(result.status === "failed" ? { status: result.status, error: {
      name: result.error.name, message: result.error.message, code: result.error.code, native: result.error.native,
    } } : result) });
    return result;
  };
  try {
    h.settings(folder, { executable: binary, args: [], environment: {} });
    await targets.select({ workspaceUri: folder.uri.toString(), profile: "primary" });
    await machines.resolve(folder.uri.toString());
    const initial = await publish("disk"); assert.equal(initial.status, "published");
    const roles = initial.publication.result.context.role_bindings;
    assert.deepEqual({ ...roles.target_role.entity }, worker); assert.equal(roles.target_role.node_kind, "compute");
    assert.deepEqual({ ...roles.memory_role.entity }, memory); assert.equal(roles.memory_role.component_kind, "memory_module");
    assert.equal(initial.publication.result.source.sha256, sha(sourceText));
    assert.equal(initial.bindings.extraction.state, "unavailable");
    assert.equal(initial.publication.result.machine.authority.evidence_level, "diagnostic_only");
    assert.equal(initial.publication.result.machine.coverage.runtime, "not_observed");

    const doc = await h.vscode.workspace.openTextDocument(Uri.file(sourcePath));
    doc.text = "# unsaved Python architecture hints 😀\n"; doc.languageId = "python"; h.change(doc, true);
    const editor = await publish("unsaved-editor"); assert.equal(editor.status, "published");
    assert.equal(editor.publication.result.source.sha256, sha(doc.text));
    assert.equal(editor.publication.result.source.buffer_origin, "editor");
    assert.equal(editor.publication.result.source.language, "python");
    assert.equal(await readFile(sourcePath, "utf8"), sourceText); h.close(doc);

    afterReply = async (name, reply) => {
      if (name === "computwin_list_dependencies" && reply.status === "ok") { afterReply = undefined; await writeFile(sourcePath, sourceText + "// missed source event\n"); }
    };
    const staleSource = await publish("missed-source-edit"); assert.equal(staleSource.status, "failed"); assert.equal(staleSource.error.code, "SOURCE_CHANGED");
    assert.equal(targets.publications.stats.entries, 0);
    assert.equal((await publish("source-recovery")).status, "published");

    afterReply = async (name, reply) => {
      if (name === "computwin_list_components" && reply.status === "ok") { afterReply = undefined; await saveSealedRevision(machinePath, sqliteRevision(original, 20)); }
    };
    const staleMachine = await publish("missed-model-edit"); assert.equal(staleMachine.status, "failed");
    assert.match(staleMachine.error.native.error.code, /^(INPUT_CHANGED|STALE_SNAPSHOT)$/); assert.equal(targets.publications.stats.entries, 0);
    await machines.resolve(folder.uri.toString());
    const recovered = await publish("owned-session-recovery"); assert.equal(recovered.status, "published");
    assert.notEqual(recovered.publication.identity.machine.snapshot.session_id, initial.publication.identity.machine.snapshot.session_id);
    assert.equal(recovered.publication.identity.machine.source.sha256, sha(await readFile(machinePath)));
    assert.deepEqual(consumed.map(item => item.label), ["disk", "unsaved-editor", "source-recovery", "owned-session-recovery"]);
    gone(pids.get(clients[0])); status = "passed";
  } finally {
    await sources.close(); await machines.close(); targets.dispose(); await targets.settled(); await targets.publications.close();
    for (const client of clients) { await client.close(); gone(pids.get(client)); }
    assert.equal(sources.pending, 0); assert.equal(targets.publications.stats.entries, 0);
    assert.deepEqual(await readFile(fixtureModel), original);
    const artifacts = { "wire.jsonl": frames.map(frame => JSON.stringify(frame)).join("\n") + "\n", "outcomes.json": JSON.stringify(outcomes, null, 2) + "\n",
      "consumed.json": JSON.stringify(consumed, null, 2) + "\n", "model.initial.sqlite": original, "model.final.sqlite": await readFile(machinePath),
      "source.initial.c": sourceText, "source.final.c": await readFile(sourcePath), "memdev.json": JSON.stringify(manifest, null, 2) + "\n" };
    if (process.env.MEMDEV_SOURCE_PUBLICATION_TRACE_DIR) {
      const parent = process.env.MEMDEV_SOURCE_PUBLICATION_TRACE_DIR; assert.ok(isAbsolute(parent));
      await mkdir(parent, { recursive: true }); const destination = join(parent, "source-publication"); await mkdir(destination);
      for (const [name, bytes] of Object.entries(artifacts)) await writeFile(join(destination, name), bytes, { flag: "wx" });
      await writeFile(join(destination, "evidence.json"), JSON.stringify({ outcome: status, evidence_kind: "target_cli", work_package: "M05", packet: "E12",
        node: process.version, native_checkout: native, server: binary, server_sha256: sha(await readFile(binary)), source_sha256: sha(original),
        recorded_frames: frames.length, wire_bytes: wireBytes, processes: clients.map((client, index) => ({ owner: `source-session:${index + 1}`, pid: pids.get(client), reaped: true })),
        actual_editor_host: "not_run", production_components: ["WorkspaceTargets", "WorkspaceMachines", "SourcePublications", "ScopePublicationCoordinator", "TargetSessionClient"],
        artifacts: Object.fromEntries(Object.entries(artifacts).map(([name, bytes]) => [name, { sha256: sha(bytes), bytes: Buffer.byteLength(bytes) }])) }, null, 2) + "\n", { flag: "wx" });
    }
    await rm(root, { recursive: true, force: true });
  }
});
