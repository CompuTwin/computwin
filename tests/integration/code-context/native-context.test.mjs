import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdir, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { isAbsolute, join } from "node:path";
import { fileURLToPath } from "node:url";
import { isDeepStrictEqual } from "node:util";
import test from "node:test";
import { validateContract } from "../../../packages/contracts/build/index.js";
import { TargetSessionClient } from "@memdev/core/target-client";
import { copySealedFixture, ensureFixtureModel, saveSealedRevision, sqliteRevision } from "../freshness/cli-session-fixture.mjs";
import { WorkspaceTargets } from "../../../packages/extension/build/configuration.js";
import { WorkspaceMachines } from "../../../packages/extension/build/machines.js";
import { SourcePublications } from "../../../packages/extension/build/requests/sourcePublication.js";
import { CodeContexts } from "../../../packages/extension/build/codeContext/context.js";
import { host, Uri } from "../../unit/freshness/editor-host.mjs";

const native = process.env.COMPUTWIN_NATIVE_FIXTURE_REPO ?? fileURLToPath(new URL("../../../", import.meta.url));
const binary = process.env.COMPUTWIN_BINARY ?? process.env.COMPUTWIN_BIN ?? join(native, "target/debug/computwin");
const name = "model.sqlite";
const sha = bytes => "sha256:" + createHash("sha256").update(bytes).digest("hex");
const gone = pid => { if (pid !== undefined) assert.throws(() => process.kill(pid, 0), { code: "ESRCH" }); };

test("language-neutral code context uses real native identities and withholds missed edits before delivery", { timeout: 60000 }, async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), "memdev-code-context [fixture]-")));
  const fixtureModel = await ensureFixtureModel(native, "scoped-entities", binary);
  const machinePath = join(root, name), sourcePath = join(root, "source.c"), sourceUri = Uri.file(sourcePath).toString();
  const original = await readFile(fixtureModel);
  const binaryHash = sha(await readFile(binary));
  const worker = { kind: "device", path: "rack/servers[0]/host" };
  const memory = { kind: "internal_component", owner_path: "rack/servers[0]/host", component_id: "hardware/sockets[0]/socket/dimms[0]/dimm" };
  const sourceText = "// 😀\r\nint main(void) { return 0; }\r\n";
  const manifest = { version: 1, default_profile: "primary", profiles: { primary: { machine: name, roles: { worker, memory } } },
    bindings: [{ id: "source", source: { file: "source.c" }, intent: { target_role: "worker", memory_role: "memory", access: "sequential" } }] };
  await copySealedFixture(fixtureModel, machinePath, original); await writeFile(sourcePath, sourceText); await writeFile(join(root, "memdev.json"), JSON.stringify(manifest) + "\n");
  const folder = { uri: Uri.file(root), name: "native code context", index: 0 }, folderUri = folder.uri.toString(), h = host([folder]);
  const targets = new WorkspaceTargets(h.vscode, h.context), clients = [], pids = new Map(), frames = [], outcomes = [], consumed = [];
  let wireBytes = 0, captures = 0, afterReply, status = "failed";
  const machines = new WorkspaceMachines(h.vscode, targets, async (options, callOptions) => {
    for (const client of clients) gone(pids.get(client));
    const owner = `context-session:${clients.length + 1}`;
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
  const sources = new SourcePublications(h.vscode, targets, machines, { extract(capture) {
    captures++;
    return { source: capture.source, extraction: { state: "unavailable", reason: "language_adapter_unavailable" }, scopes: [], declarations: [], diagnostics: [] };
  } });
  const contexts = new CodeContexts(sources, machines);
  const request = async (label, language = "c") => {
    const input = { contract_version: 1, source_uri: sourceUri, profile: "primary" };
    const result = await contexts.request(input, { folderUri, language }, { consume(page) {
      validateContract("https://computwin.invalid/contracts/memdev/v1/code-context.response.schema.json", page,
        { request: input, limits: contexts.pages.responseLimits });
      assert.equal(page.status, "ok"); consumed.push({ label, context: page.context, page: page.page });
    } });
    outcomes.push({ label, result }); return result;
  };
  try {
    h.settings(folder, { executable: binary, args: [], environment: {} });
    assert.equal((await request("no-owned-session")).error.code, "MACHINE_UNAVAILABLE"); assert.equal(clients.length, 0);
    await targets.select({ workspaceUri: folderUri, profile: "primary" }); await machines.resolve(folderUri);
    const initial = await request("c-file-hints"); assert.equal(initial.status, "ok");
    const roles = initial.context.file_context.role_bindings;
    assert.deepEqual({ ...roles.target_role.entity }, worker); assert.equal(roles.target_role.node_kind, "compute");
    assert.deepEqual({ ...roles.memory_role.entity }, memory); assert.equal(roles.memory_role.component_kind, "memory_module");
    assert.equal(initial.context.source.sha256, sha(sourceText)); assert.equal(initial.context.source.language, "c");
    assert.equal(initial.context.extraction.state, "unavailable"); assert.equal(initial.page.total_count, 0); assert.equal(initial.page.next_cursor, null);
    assert.equal(initial.context.authority.evidence_level, "diagnostic_only"); assert.equal(initial.context.coverage.runtime, "not_observed");
    assert.equal(initial.context.file_context.effective.access, "sequential");
    const unsupported = await request("unsupported-language-hints", "haskell"); assert.equal(unsupported.status, "ok");
    assert.equal(unsupported.context.source.language, "haskell"); assert.deepEqual(unsupported.context.file_context, initial.context.file_context);

    let expectedCapture = captures + 2, changedSource = false;
    afterReply = async (name, reply) => {
      if (captures === expectedCapture && name === "computwin_list_dependencies" && reply.status === "ok") {
        afterReply = undefined; changedSource = true; await writeFile(sourcePath, sourceText + "// missed source event\n");
      }
    };
    const staleSource = await request("missed-source-edit"); assert.equal(changedSource, true);
    assert.equal(staleSource.status, "error"); assert.equal(staleSource.error.code, "SOURCE_CHANGED"); assert.equal(staleSource.context, undefined);
    assert.equal(contexts.pages.stats.cursors, 0); assert.equal((await request("source-recovery")).status, "ok");
    expectedCapture = captures + 2; let changedModel = false;
    afterReply = async (name, reply) => {
      if (captures === expectedCapture && name === "computwin_inspect_component" && reply.status === "ok") {
        afterReply = undefined; changedModel = true; await saveSealedRevision(machinePath, sqliteRevision(original, 20));
      }
    };
    const staleModel = await request("missed-model-edit"); assert.equal(changedModel, true);
    assert.equal(staleModel.status, "error"); assert.match(staleModel.error.code, /^(STALE_SNAPSHOT|MACHINE_UNAVAILABLE)$/); assert.equal(staleModel.context, undefined);
    await machines.resolve(folderUri);
    const recovered = await request("session-recovery"); assert.equal(recovered.status, "ok");
    assert.notEqual(recovered.context.snapshot.session_id, initial.context.snapshot.session_id);
    assert.equal(recovered.context.machine_source.sha256, sha(await readFile(machinePath)));
    assert.deepEqual(consumed.map(item => item.label), ["c-file-hints", "unsupported-language-hints", "source-recovery", "session-recovery"]);
    assert.equal(clients.length, 2); gone(pids.get(clients[0])); assert.equal(h.opened.length, 0); status = "passed";
  } finally {
    await contexts.close(); await sources.close(); await machines.close(); targets.dispose(); await targets.settled(); await targets.publications.close();
    for (const client of clients) { await client.close(); gone(pids.get(client)); }
    assert.equal(contexts.pending, 0); assert.equal(sources.pending, 0); assert.equal(contexts.pages.stats.cursors, 0); assert.equal(targets.publications.stats.entries, 0);
    assert.deepEqual(await readFile(fixtureModel), original);
    assert.equal(sha(await readFile(binary)), binaryHash);
    const artifacts = { "wire.jsonl": frames.map(frame => JSON.stringify(frame)).join("\n") + "\n", "outcomes.json": JSON.stringify(outcomes, null, 2) + "\n",
      "consumed.json": JSON.stringify(consumed, null, 2) + "\n", "model.initial.sqlite": original, "model.final.sqlite": await readFile(machinePath),
      "source.initial.c": sourceText, "source.final.c": await readFile(sourcePath), "memdev.json": JSON.stringify(manifest, null, 2) + "\n" };
    if (process.env.MEMDEV_CODE_CONTEXT_TRACE_DIR) {
      const parent = process.env.MEMDEV_CODE_CONTEXT_TRACE_DIR; assert.ok(isAbsolute(parent));
      await mkdir(parent, { recursive: true }); const destination = join(parent, "code-context"); await mkdir(destination);
      for (const [name, bytes] of Object.entries(artifacts)) await writeFile(join(destination, name), bytes, { flag: "wx" });
      await writeFile(join(destination, "evidence.json"), JSON.stringify({ outcome: status, evidence_kind: "target_cli", work_packages: ["P03", "M01", "M05"], packet: "E05",
        node: process.version, native_checkout: native, server: binary, server_sha256: binaryHash, source_sha256: sha(original),
        recorded_frames: frames.length, wire_bytes: wireBytes, processes: clients.map((client, index) => ({ owner: `context-session:${index + 1}`, pid: pids.get(client), reaped: true })),
        actual_editor_host: "not_run", production_server: "not_run", production_python_parser: "not_run",
        production_components: ["CodeContexts", "CodeContextPages", "WorkspaceTargets", "WorkspaceMachines", "SourcePublications", "ScopePublicationCoordinator", "TargetSessionClient"],
        artifacts: Object.fromEntries(Object.entries(artifacts).map(([name, bytes]) => [name, { sha256: sha(bytes), bytes: Buffer.byteLength(bytes) }])) }, null, 2) + "\n", { flag: "wx" });
    }
    await rm(root, { recursive: true, force: true });
  }
});
