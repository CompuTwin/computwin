import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdir, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { isAbsolute, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { isDeepStrictEqual } from "node:util";
import test from "node:test";
import { loadManifest, normalizeBindings, resolveScopeRoles, selectProfile } from "@memdev/core";
import { TargetSessionClient } from "@memdev/core/target-client";
import { copySealedFixture, ensureFixtureModel, saveSealedRevision, sqliteRevision } from "../freshness/cli-session-fixture.mjs";

// The sealed normalized model built from the Verilog fixture design is read
// through the ordinary native target session.
const native = process.env.COMPUTWIN_NATIVE_FIXTURE_REPO ?? fileURLToPath(new URL("../../../", import.meta.url));
const binary = process.env.COMPUTWIN_BINARY ?? process.env.COMPUTWIN_BIN ?? join(native, "target/debug/computwin");
const fixtureName = "model.sqlite";
const primaryHost = "rack/servers[0]/host";
const shadowHost = "rack/servers[1]/host";
const memoryId = "hardware/sockets[0]/socket/dimms[0]/dimm";
const nicId = "hardware/sockets[0]/socket/nic";
const uri = path => pathToFileURL(path).href;
const sha = bytes => `sha256:${createHash("sha256").update(bytes).digest("hex")}`;
const plain = value => JSON.parse(JSON.stringify(value));
const ok = reply => { assert.equal(reply.status, "ok", JSON.stringify(reply)); return reply; };
const device = owner => ({ kind: "device", path: owner });
const component = (owner, id) => ({ kind: "internal_component", owner_path: owner, component_id: id });
const sourceText = "#include <stddef.h>\nint main(void) { return 0; }\n";

async function using(t, label, action) {
  const root = await realpath(await mkdtemp(join(tmpdir(), "memdev-native-roles-")));
  const fixtureModel = await ensureFixtureModel(native, "scoped-entities", binary);
  const original = await readFile(fixtureModel);
  const path = join(root, fixtureName);
  const profile = owner => ({ machine: fixtureName, roles: { worker: device(owner), memory: component(owner, memoryId) } });
  const manifest = {
    version: 1, default_profile: "primary", profiles: {
      primary: profile(primaryHost), shadow: profile(shadowHost),
      incompatible: { machine: fixtureName, roles: { worker: component(primaryHost, nicId), memory: device(primaryHost) } },
      absent: { machine: fixtureName, roles: { worker: device("rack/missing"), memory: component(primaryHost, "missing") } },
      unmapped: { machine: fixtureName, roles: {} },
    },
    bindings: [{ id: "source", source: { file: "source.c" }, intent: { target_role: "worker", memory_role: "memory", access: "sequential" } }],
  };
  const manifestText = JSON.stringify(manifest, null, 2) + "\n";
  await copySealedFixture(fixtureModel, path, original);
  await writeFile(join(root, "source.c"), sourceText);
  await writeFile(join(root, "memdev.json"), manifestText);
  const configuration = await loadManifest({ workspaceRoot: root });
  const source = { uri: uri(join(root, "source.c")), sha256: sha(sourceText), buffer_origin: "disk", document_version: null, language: "c", utf16_length: sourceText.length };
  const normalized = await normalizeBindings({ configuration, source, extraction: {
    source, extraction: { state: "unavailable", reason: "C needs only manifest file hints for this test." }, scopes: [], declarations: [], diagnostics: [],
  } });
  assert.deepEqual(normalized.diagnostics, []);
  const frames = [], inspected = [], results = [], clients = [];
  let bytes = 0, owner, outcome = "failed";
  const client = { call: (...args) => owner.call(...args) };
  try {
    const connect = () => TargetSessionClient.connect({ command: binary, cwd: root, roots: [root],
      onWireFrame(frame) {
        bytes += frame.byteLength;
        assert.ok(bytes <= 2 * 1024 * 1024 && frames.length < 256, "bound recorded fixture traffic");
        frames.push({ sequence: frames.length, ...frame });
      },
    });
    const queries = {
      async inspect(request, options) {
        const reply = await client.call("computwin_inspect_component", request, options);
        inspected.push(reply);
        return reply;
      },
      listComponents: (request, options) => client.call("computwin_list_components", request, options),
    };
    const resolve = async () => {
      if (owner) {
        await owner.close(); assert.throws(() => process.kill(owner.pid, 0), { code: "ESRCH" });
      }
      owner = await connect(); clients.push(owner);
      assert.equal(owner.pid, undefined); assert.equal(owner.capabilities.features.native_system_model, true);
      const machine = ok(await client.call("computwin_resolve_machine", {
        contract_version: 1, source_uri: uri(path), expected_source_sha256: sha(await readFile(path)),
      }));
      assert.ok(owner.pid > 0);
      return machine;
    };
    const scope = async (machine, name = "primary", overrides = {}) => {
      const result = await resolveScopeRoles({ configuration, selection: selectProfile(configuration.workspace_uri, configuration.manifest, name),
        intent: { ...normalized, scope: { kind: "file" } }, machine, queries, ...overrides });
      results.push(result);
      return result;
    };
    await action({ client, queries, path, original, inspected, resolve, scope });
    outcome = "passed";
  } finally {
    for (const session of clients) {
      await session.close(); assert.ok(session.pid > 0);
      assert.throws(() => process.kill(session.pid, 0), { code: "ESRCH" });
    }
    assert.deepEqual(await readFile(fixtureModel), original, "native fixture remains unchanged");
    // Audit exact traffic independently of the core resolver's returned context.
    const messages = frames.map(frame => {
      const raw = Buffer.from(frame.dataBase64, "base64");
      assert.equal(raw.length, frame.byteLength);
      assert.equal(frame.complete, true);
      return { pid: frame.pid, direction: frame.direction, value: JSON.parse(raw.toString("utf8")) };
    });
    const requests = messages.filter(m => m.direction === "send");
    const responses = new Map(messages.filter(m => m.direction === "receive" && m.value.id !== undefined)
      .map(m => [`${m.pid}:${m.value.id}`, m.value]));
    for (const { pid, value } of requests) assert.ok(responses.has(`${pid}:${value.id}`), "each query has a reply from its own child");
    assert.equal(messages.filter(m => m.direction === "receive" && m.value.status === "ready").length, clients.length);
    assert.ok(requests.some(({ value }) => value.operation === "inspect"));
    const wire = frames.map(frame => JSON.stringify(frame)).join("\n") + "\n";
    const artifacts = {
      "wire.jsonl": wire, "contexts.json": JSON.stringify(results, null, 2) + "\n",
      "model.initial.sqlite": original, "model.final.sqlite": await readFile(path),
      "memdev.json": manifestText, "source.c": sourceText,
    };
    if (process.env.MEMDEV_ROLE_TRACE_DIR) {
      assert.ok(isAbsolute(process.env.MEMDEV_ROLE_TRACE_DIR));
      await mkdir(process.env.MEMDEV_ROLE_TRACE_DIR, { recursive: true });
      const destination = join(process.env.MEMDEV_ROLE_TRACE_DIR, label);
      await mkdir(destination); // Repeated runs must select a new evidence directory.
      for (const [name, content] of Object.entries(artifacts)) await writeFile(join(destination, name), content, { flag: "wx" });
      await writeFile(join(destination, "evidence.json"), JSON.stringify({
        evidence_kind: "target_cli", work_package: "M01", outcome,
        scenario: label, node: process.version, platform: process.platform, architecture: process.arch,
        native_checkout: native, server: binary, server_sha256: sha(await readFile(binary)),
        source_sha256: sha(original), processes: clients.map(session => ({ pid: session.pid, reaped: true })),
        recorded_frames: frames.length, wire_bytes: bytes, tool_calls: requests.length,
        artifacts: Object.fromEntries(Object.entries(artifacts).map(([name, content]) => [name, { sha256: sha(content), bytes: Buffer.byteLength(content) }])),
      }, null, 2) + "\n", { flag: "wx" });
    }
    await rm(root, { recursive: true, force: true });
  }
}

test("native target session resolves C file roles, exact owners, incompatible kinds and absent entities", { timeout: 60000 }, async t => {
  await using(t, "profiles", async ({ resolve, scope, inspected }) => {
    const machine = await resolve();
    const primary = await scope(machine), shadow = await scope(machine, "shadow");
    for (const [result, owner] of [[primary, primaryHost], [shadow, shadowHost]]) {
      const bindings = result.context.role_bindings;
      assert.deepEqual(plain(bindings.target_role.entity), device(owner));
      assert.deepEqual(plain(bindings.memory_role.entity), component(owner, memoryId));
      assert.equal(bindings.target_role.node_kind, "compute");
      assert.equal(bindings.memory_role.component_kind, "memory_module");
      assert.equal(result.source.language, "c");
      assert.equal(result.machine.authority.evidence_level, "diagnostic_only");
      assert.equal(result.machine.coverage.runtime, "not_observed");
      for (const binding of Object.values(bindings)) {
        const nativeReply = inspected.find(reply => reply.status === "ok" && isDeepStrictEqual(plain(reply.detail.entity), plain(binding.entity)));
        assert.ok(nativeReply, "each resolved role matches a live native inspection");
        assert.deepEqual(plain(binding.source_refs), plain(nativeReply.detail.evidence[0].source_refs));
        assert.ok(binding.source_refs.length > 0);
        for (const ref of binding.source_refs) assert.equal(ref.sha256, sha(await readFile(fileURLToPath(ref.uri))));
      }
    }
    const incompatible = await scope(machine, "incompatible");
    assert.deepEqual(incompatible.context.diagnostics.map(d => d.code), ["ROLE_KIND_MISMATCH", "ROLE_KIND_MISMATCH"]);
    const absent = await scope(machine, "absent");
    assert.deepEqual(absent.context.diagnostics.map(d => d.code), ["ENTITY_MISSING", "ENTITY_MISSING"]);
    const count = inspected.length;
    const unmapped = await scope(machine, "unmapped");
    assert.deepEqual(unmapped.context.diagnostics.map(d => d.code), ["ROLE_MISSING", "ROLE_MISSING"]);
    assert.equal(inspected.length, count, "unmapped roles still use the final native freshness query");
  });
});

test("native final freshness check rejects scratch edits and fresh resolution recovers", { timeout: 60000 }, async t => {
  await using(t, "freshness", async ({ queries, resolve, scope, path, original }) => {
    const before = await resolve();
    const changed = sqliteRevision(original, 1);
    const interrupted = { ...queries, async listComponents(request, options) {
      await saveSealedRevision(path, changed);
      return queries.listComponents(request, options);
    } };
    await assert.rejects(scope(before, "primary", { queries: interrupted }), error => {
      assert.equal(error.code, "NATIVE_QUERY_FAILED");
      assert.match(error.native.error.code, /^(INPUT_CHANGED|STALE_SNAPSHOT)$/);
      return true;
    });
    const after = await resolve();
    assert.notEqual(after.snapshot.fingerprint, before.snapshot.fingerprint);
    assert.equal((await scope(after)).machine.source.sha256, sha(changed));
  });
});

test("native client ownership enforces the snapshot tuple and revokes it on release", { timeout: 60000 }, async t => {
  await using(t, "ownership", async ({ client, resolve, scope }) => {
    const machine = await resolve();
    const result = await scope(machine);
    assert.deepEqual(plain((await scope({ ...machine, snapshot: result.machine.snapshot })).machine.snapshot), plain(machine.snapshot));
    await assert.rejects(scope({ ...machine, snapshot: { ...result.machine.snapshot, snapshot_id: "another-snapshot" } }), error => {
      assert.equal(error.native.error.code, "SNAPSHOT_EXPIRED");
      return true;
    });
    const release = { contract_version: 1, snapshot: machine.snapshot };
    const released = ok(await client.call("computwin_release_machine", release));
    for (const key of ["snapshot", "source", "authority", "coverage"]) assert.deepEqual(plain(released[key]), plain(machine[key]));
    assert.equal(released.release_state, "released");
    assert.equal(ok(await client.call("computwin_release_machine", release)).release_state, "already_released");
    await assert.rejects(scope(machine), /closed/);
  });
});
