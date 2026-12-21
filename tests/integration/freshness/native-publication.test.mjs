import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdir, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { isAbsolute, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { isDeepStrictEqual } from "node:util";
import test from "node:test";
import { loadManifest, normalizeBindings, selectProfile } from "@memdev/core";
import { TargetSessionClient } from "@memdev/core/target-client";
import { copySealedFixture, ensureFixtureModel, saveSealedRevision, sqliteRevision } from "../freshness/cli-session-fixture.mjs";
import { ScopePublicationCoordinator, publishScopeRoles } from "../../../packages/extension/build/requests/publication.js";
import { WorkspaceTargets } from "../../../packages/extension/build/configuration.js";
import { nativeModelSeal } from "../native-model.mjs";
import { host, Uri } from "../../unit/freshness/editor-host.mjs";

// Explicit native lane: no skips or substitute replies when the fixture is absent.
const native = process.env.COMPUTWIN_NATIVE_FIXTURE_REPO ?? fileURLToPath(new URL("../../../", import.meta.url));
const binary = process.env.COMPUTWIN_BINARY ?? process.env.COMPUTWIN_BIN ?? join(native, "target/debug/computwin");
const fixtureName = "model.sqlite";
const uri = path => pathToFileURL(path).href;
const sha = bytes => `sha256:${createHash("sha256").update(bytes).digest("hex")}`;
const plain = value => JSON.parse(JSON.stringify(value));
const ok = reply => { assert.equal(reply.status, "ok", JSON.stringify(reply)); return reply; };
const device = { kind: "device", path: "rack/servers[0]/host" };
const memory = { kind: "internal_component", owner_path: "rack/servers[0]/host", component_id: "hardware/sockets[0]/socket/dimms[0]/dimm" };
const sourceText = "#include <stddef.h>\nint main(void) { return 0; }\n";

async function using(label, action) {
  const root = await realpath(await mkdtemp(join(tmpdir(), "memdev-native-publication-")));
  const fixtureModel = await ensureFixtureModel(native, "scoped-entities", binary);
  const original = await readFile(fixtureModel);
  const path = join(root, fixtureName), sourcePath = join(root, "source.c");
  const manifestText = JSON.stringify({ version: 1, default_profile: "primary",
    profiles: { primary: { machine: fixtureName, roles: { worker: device, memory } } },
    bindings: [{ id: "source", source: { file: "source.c" }, intent: { target_role: "worker", memory_role: "memory", access: "sequential" } }],
  }, null, 2) + "\n";
  await copySealedFixture(fixtureModel, path, original);
  await writeFile(sourcePath, sourceText);
  await writeFile(join(root, "memdev.json"), manifestText);
  const configuration = await loadManifest({ workspaceRoot: root });
  const selection = selectProfile(configuration.workspace_uri, configuration.manifest);
  const captureSource = async () => {
    const bytes = await readFile(sourcePath), text = bytes.toString("utf8");
    return { uri: uri(sourcePath), sha256: sha(bytes), buffer_origin: "disk", document_version: null, language: "c", utf16_length: text.length };
  };
  const frames = [], outcomes = [], clients = [];
  const coordinator = new ScopePublicationCoordinator();
  let wireBytes = 0, nativeClient, notes, outcome = "failed";
  const client = {
    call: (...args) => nativeClient.call(...args),
    get capabilities() { return nativeClient.capabilities; },
  };
  const record = value => {
    outcomes.push(value.status === "failed" ? { status: value.status, error: {
      name: value.error.name, code: value.error.code, message: value.error.message, native: value.error.native,
    } } : value);
    return value;
  };
  try {
    const connect = () => TargetSessionClient.connect({ command: binary, cwd: root, roots: [root],
      onWireFrame(frame) {
        wireBytes += frame.byteLength;
        assert.ok(wireBytes <= 2 * 1024 * 1024 && frames.length < 256, "bounded fixture traffic");
        frames.push({ sequence: frames.length, ...frame });
      },
    });
    const queries = {
      inspect: (request, options) => client.call("computwin_inspect_component", request, options),
      listComponents: (request, options) => client.call("computwin_list_components", request, options),
    };
    const resolve = async () => {
      if (nativeClient) {
        await nativeClient.close();
        assert.throws(() => process.kill(nativeClient.pid, 0), { code: "ESRCH" });
      }
      nativeClient = await connect(); clients.push(nativeClient);
      assert.equal(nativeClient.pid, undefined, "client discovery starts no native process");
      assert.equal(client.capabilities.features.native_system_model, true);
      assert.equal(client.capabilities.worker_memory_ceiling, "unsupported");
      const resolved = ok(await client.call("computwin_resolve_machine", {
        contract_version: 1, source_uri: uri(path), expected_source_sha256: sha(await readFile(path)),
      }));
      assert.ok(nativeClient.pid > 0);
      return resolved;
    };
    const request = async machine => {
      const source = await captureSource();
      const normalized = await normalizeBindings({ configuration, source, extraction: {
        source, extraction: { state: "unavailable", reason: "C uses manifest file hints in this scenario." }, scopes: [], declarations: [], diagnostics: [],
      } });
      assert.deepEqual(normalized.diagnostics, []);
      return { configuration, selection, intent: { ...normalized, scope: { kind: "file" } }, machine, queries: { ...queries } };
    };
    // Re-read actual current files, not the request's identity. This fixture has
    // one native source file; a general host must revalidate the dependency closure.
    const verify = async machine => {
      const current = await loadManifest({ workspaceRoot: root });
      const selected = selectProfile(current.workspace_uri, current.manifest);
      return { workspace_uri: selected.workspace_uri, profile: selected.profile, manifest: selected.manifest,
        source: await captureSource(), machine: { source: { ...machine.source, sha256: sha(await readFile(path)) }, snapshot: machine.snapshot } };
    };
    const publish = async (input, check = () => verify(input.machine)) => record(await publishScopeRoles(coordinator, input, check));
    notes = await action({ root, coordinator, client, queries, path, sourcePath, original, resolve, request, verify, publish });
    outcome = "passed";
  } finally {
    await coordinator.close();
    assert.equal(coordinator.stats.pending, 0); assert.equal(coordinator.stats.entries, 0);
    for (const owner of clients) {
      await owner.close();
      assert.ok(owner.pid > 0);
      assert.throws(() => process.kill(owner.pid, 0), { code: "ESRCH" });
    }
    assert.deepEqual(await readFile(fixtureModel), original);
    const messages = frames.map(frame => {
      const raw = Buffer.from(frame.dataBase64, "base64");
      assert.equal(raw.length, frame.byteLength); assert.equal(frame.complete, true);
      return { pid: frame.pid, direction: frame.direction, value: JSON.parse(raw.toString("utf8")) };
    });
    const requests = messages.filter(m => m.direction === "send");
    const responses = new Map(messages.filter(m => m.direction === "receive" && m.value.id !== undefined)
      .map(m => [`${m.pid}:${m.value.id}`, m.value]));
    for (const call of requests) assert.ok(responses.has(`${call.pid}:${call.value.id}`), "each sent query has a reply from its own child");
    assert.equal(messages.filter(m => m.direction === "receive" && m.value.status === "ready").length, clients.length);
    const artifacts = {
      "wire.jsonl": frames.map(frame => JSON.stringify(frame)).join("\n") + "\n",
      "outcomes.json": JSON.stringify(outcomes, null, 2) + "\n",
      "notes.json": JSON.stringify(notes ?? [], null, 2) + "\n",
      "model.initial.sqlite": original, "model.final.sqlite": await readFile(path),
      "memdev.json": manifestText,
      "source.initial.c": sourceText, "source.final.c": await readFile(sourcePath),
    };
    if (process.env.MEMDEV_PUBLICATION_TRACE_DIR) {
      assert.ok(isAbsolute(process.env.MEMDEV_PUBLICATION_TRACE_DIR));
      await mkdir(process.env.MEMDEV_PUBLICATION_TRACE_DIR, { recursive: true });
      const destination = join(process.env.MEMDEV_PUBLICATION_TRACE_DIR, label);
      await mkdir(destination); // Use a new evidence directory for each run.
      for (const [name, content] of Object.entries(artifacts)) await writeFile(join(destination, name), content, { flag: "wx" });
      await writeFile(join(destination, "evidence.json"), JSON.stringify({
        evidence_kind: "target_cli", work_package: "M05", outcome, scenario: label,
        node: process.version, platform: process.platform, architecture: process.arch,
        native_checkout: native, server: binary, server_sha256: sha(await readFile(binary)),
        source_sha256: sha(original), processes: clients.map(client => ({ pid: client.pid, reaped: true })),
        recorded_frames: frames.length, wire_bytes: wireBytes, tool_calls: requests.length,
        artifacts: Object.fromEntries(Object.entries(artifacts).map(([name, content]) => [name, { sha256: sha(content), bytes: Buffer.byteLength(content) }])),
      }, null, 2) + "\n", { flag: "wx" });
    }
    await rm(root, { recursive: true, force: true });
  }
}

test("native role context publishes with independent entity identities and original handle ownership", { timeout: 60000 }, async () => {
  await using("publish", async ({ coordinator, client, resolve, request, publish }) => {
    const machine = await resolve(), input = await request(machine), result = await publish(input);
    assert.equal(result.status, "published");
    const publication = result.publication, roles = publication.result.context.role_bindings;
    assert.deepEqual(plain(roles.target_role.entity), device); assert.deepEqual(plain(roles.memory_role.entity), memory);
    for (const binding of Object.values(roles)) {
      assert.ok(binding.source_refs.length > 0);
      for (const ref of binding.source_refs) assert.equal(ref.sha256, sha(await readFile(fileURLToPath(ref.uri))));
    }
    assert.equal(publication.result.machine.authority.evidence_level, "diagnostic_only");
    assert.equal(publication.result.machine.coverage.runtime, "not_observed");
    assert.equal(coordinator.current(publication.identity, input.intent.scope), publication);
    assert.throws(() => { publication.result.context.effective.access = "random"; }, TypeError);
    const foreign = await client.call("computwin_inspect_component", {
      contract_version: 1, snapshot: { ...publication.identity.machine.snapshot, session_id: "another-session" }, entity: device,
    });
    assert.equal(foreign.status, "error"); assert.equal(foreign.error.code, "SNAPSHOT_EXPIRED");
    ok(await client.call("computwin_inspect_component", { contract_version: 1, snapshot: machine.snapshot, entity: device }));
  });
});

test("complete native dependencies install through the editor and stale collection or final checks require fresh resolution", { timeout: 60000 }, async () => {
  await using("dependency-watches", async ({ root, coordinator, client, path, original, resolve, request, publish }) => {
    const folder = { uri: Uri.file(root), name: "native dependency fixture", index: 0 }, h = host([folder]);
    const targets = new WorkspaceTargets(h.vscode, h.context, coordinator), notes = [];
    const select = () => targets.select({ workspaceUri: folder.uri.toString(), profile: "primary" });
    const selected = () => targets.selected(folder.uri.toString());
    const list = (request, options) => client.call("computwin_list_dependencies", request, options);
    const track = (machine, listDependencies = list) => targets.trackMachineDependencies(folder.uri.toString(), selected(), {
      machine, nativeLimits: client.capabilities.limits, queries: { listDependencies },
    });
    try {
      await select(); const machine = await resolve(), collection = await track(machine);
      assert.equal(collection.records.length, 2);
      assert.deepEqual([...collection.files], [uri(path), uri(nativeModelSeal(path))]); assert.deepEqual([...collection.directories], []);
      assert.equal(collection.records[1].sha256, sha(await readFile(nativeModelSeal(path))));
      assert.equal(collection.records[0].sha256, sha(original)); assert.equal(collection.machine.authority.evidence_level, "diagnostic_only");
      notes.push({ stage: "installed", collection, state: targets.states()[0] });
      const initial = await publish({ ...await request(machine), configuration: selected().configuration, selection: selected().selection });
      assert.equal(initial.status, "published");
      await saveSealedRevision(path, sqliteRevision(original, 35)); h.file("change", path);
      assert.equal(selected(), undefined); assert.equal(coordinator.stats.entries, 0);
      for (let i = 0; i < 200 && !selected(); i++) await new Promise(resolve => setTimeout(resolve, 5));
      assert.ok(selected());
      await assert.rejects(track(machine), error => {
        assert.match(error.native.error.code, /^(INPUT_CHANGED|STALE_SNAPSHOT)$/); notes.push({ stage: "stale-collection", error: plain(error.native), state: targets.states()[0] }); return true;
      });
      await select(); const interim = await resolve(); let calls = 0;
      await assert.rejects(track(interim, async (...args) => {
        if (++calls === 2) await saveSealedRevision(path, sqliteRevision(original, 36));
        return list(...args);
      }), error => {
        assert.match(error.native.error.code, /^(INPUT_CHANGED|STALE_SNAPSHOT)$/); notes.push({ stage: "stale-final-check", error: plain(error.native), state: targets.states()[0] }); return true;
      });
      assert.equal(calls, 2); assert.equal(selected(), undefined);
      await select(); const fresh = await resolve(), installed = await track(fresh);
      assert.notEqual(fresh.snapshot.fingerprint, machine.snapshot.fingerprint);
      assert.notEqual(fresh.snapshot.fingerprint, interim.snapshot.fingerprint);
      const current = await publish({ ...await request(fresh), configuration: selected().configuration, selection: selected().selection });
      assert.equal(current.status, "published");
      notes.push({ stage: "fresh-recovery", collection: installed, state: targets.states()[0] }); return notes;
    } finally {
      targets.dispose(); await targets.settled(); assert.ok(h.watchers.every(w => w.disposed));
    }
  });
});

test("an actual source edit at final verification suppresses publication without a watcher event", { timeout: 60000 }, async () => {
  await using("source-change", async ({ coordinator, sourcePath, resolve, request, verify, publish }) => {
    const machine = await resolve(), input = await request(machine);
    const previous = await publish(input); assert.equal(previous.status, "published");
    const changed = sourceText + "// new source revision\n";
    const stale = await publish(input, async () => { await writeFile(sourcePath, changed); return verify(machine); });
    assert.equal(stale.status, "superseded");
    assert.equal(coordinator.current(previous.publication.identity, input.intent.scope), undefined);
    assert.equal(previous.publication.identity.source.sha256, sha(sourceText));
    const fresh = await publish(await request(machine)); assert.equal(fresh.status, "published");
    assert.equal(fresh.publication.identity.source.sha256, sha(changed));
    assert.ok(fresh.publication.generation > previous.publication.generation);
  });
});

test("a native stale-snapshot reply blocks publication and fresh resolution recovers", { timeout: 60000 }, async () => {
  await using("machine-change", async ({ coordinator, path, original, queries, resolve, request, publish }) => {
    const before = await resolve(), input = await request(before), changed = sqliteRevision(original, 23);
    const previous = await publish(input); assert.equal(previous.status, "published");
    input.queries.listComponents = async (query, options) => { await saveSealedRevision(path, changed); return queries.listComponents(query, options); };
    const stale = await publish(input, async () => { throw new Error("native stale work must not reach publication verification"); });
    assert.equal(stale.status, "failed"); assert.equal(stale.error.code, "NATIVE_QUERY_FAILED");
    assert.match(stale.error.native.error.code, /^(INPUT_CHANGED|STALE_SNAPSHOT)$/);
    assert.equal(coordinator.current(previous.publication.identity, input.intent.scope), undefined);
    coordinator.invalidate(input.selection.workspace_uri, "machine");
    const after = await resolve(), fresh = await publish(await request(after));
    assert.equal(fresh.status, "published"); assert.equal(fresh.publication.identity.machine.source.sha256, sha(changed));
    assert.notEqual(after.snapshot.fingerprint, before.snapshot.fingerprint);
    assert.equal(previous.publication.identity.machine.source.sha256, sha(original));
  });
});

test("the resolver adapter captures inputs and callbacks before deferred work starts", { timeout: 60000 }, async () => {
  await using("input-capture", async ({ resolve, request, verify, publish }) => {
    const machine = await resolve();
    for (const change of ["intent", "callbacks", "machine"]) {
      const input = await request(machine);
      input.intent = plain(input.intent);
      input.machine = { ...plain(machine), snapshot: machine.snapshot };
      const pending = publish(input, () => verify(machine));
      if (change === "intent") input.intent.declarations[0].intent.access = "random";
      if (change === "callbacks") input.queries.inspect = async () => { throw new Error("replaced query callback"); };
      if (change === "machine") input.machine.source.sha256 = "sha256:" + "0".repeat(64);
      const result = await pending;
      assert.equal(result.status, "published", change);
      assert.equal(result.publication.result.context.effective.access, "sequential", change);
      assert.equal(result.publication.identity.machine.source.sha256, machine.source.sha256, change);
    }
  });
});

test("controlled editor selection/events invalidate real native context and saved machine recovery re-resolves", { timeout: 60000 }, async () => {
  await using("editor-events", async ({ root, coordinator, path, sourcePath, original, resolve, request, publish }) => {
    const folder = { uri: Uri.file(root), name: "native scenario", index: 0 }, h = host([folder]);
    const targets = new WorkspaceTargets(h.vscode, h.context, coordinator), notes = [];
    const waitSelected = async () => {
      for (let i = 0; i < 200; i++) {
        if (targets.states()[0].status === "selected") return;
        await new Promise(done => setTimeout(done, 5));
      }
      assert.fail("saved target did not settle");
    };
    try {
      await targets.select({ workspaceUri: folder.uri.toString(), profile: "primary" });
      const selected = targets.selected(folder.uri.toString()); assert.equal(selected.machineUri, uri(path));
      notes.push(targets.states()[0]);
      const machine = await resolve(), input = { ...await request(machine), configuration: selected.configuration, selection: selected.selection };
      const initial = await publish(input); assert.equal(initial.status, "published");
      assert.deepEqual(plain(initial.publication.result.context.role_bindings.target_role.entity), device);
      const sourceDocument = h.document(sourcePath, true);
      assert.equal(coordinator.current(initial.publication.identity, input.intent.scope), undefined);
      assert.equal(targets.states()[0].status, "selected"); h.close(sourceDocument);
      const repeated = await publish(input); assert.equal(repeated.status, "published");
      const machineDocument = h.document(path, true, "json");
      assert.equal(coordinator.current(repeated.publication.identity, input.intent.scope), undefined);
      assert.equal(targets.selected(folder.uri.toString()), undefined); notes.push(targets.states()[0]);
      await saveSealedRevision(path, sqliteRevision(original, 23)); h.save(machineDocument); await waitSelected();
      const stale = await publish(input); assert.equal(stale.status, "failed"); assert.match(stale.error.native.error.code, /^(INPUT_CHANGED|STALE_SNAPSHOT)$/);
      const freshMachine = await resolve(), freshTarget = targets.selected(folder.uri.toString());
      const fresh = await publish({ ...await request(freshMachine), configuration: freshTarget.configuration, selection: freshTarget.selection });
      assert.equal(fresh.status, "published"); assert.notEqual(freshMachine.snapshot.fingerprint, machine.snapshot.fingerprint);
      assert.equal(fresh.publication.result.machine.authority.evidence_level, "diagnostic_only"); notes.push(targets.states()[0]);
      return notes;
    } finally {
      targets.dispose(); await targets.settled();
      assert.ok(h.watchers.every(watcher => watcher.disposed));
      assert.equal(coordinator.stats.entries, 0);
    }
  });
});
