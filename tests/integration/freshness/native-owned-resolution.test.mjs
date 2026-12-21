import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fs, { mkdir, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { syncBuiltinESMExports } from "node:module";
import { tmpdir } from "node:os";
import { isAbsolute, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import test from "node:test";
import { TargetSessionClient } from "@memdev/core/target-client";
import { afterStateChange, copySealedFixture, ensureFixtureModel, saveSealedRevision, sqliteRevision } from "../freshness/cli-session-fixture.mjs";
import { readServerLaunch } from "../../../packages/extension/build/serverLaunch.js";
import { activate, deactivate } from "../../../packages/extension/build/extension.js";
import { host, Uri } from "../../unit/freshness/editor-host.mjs";

const native = process.env.COMPUTWIN_NATIVE_FIXTURE_REPO ?? fileURLToPath(new URL("../../../", import.meta.url));
const binary = process.env.COMPUTWIN_BINARY ?? process.env.COMPUTWIN_BIN ?? join(native, "target/debug/computwin");
const name = "model.sqlite";
const hostPath = "rack/servers[0]/host";
const sha = bytes => "sha256:" + createHash("sha256").update(bytes).digest("hex");
const plain = value => JSON.parse(JSON.stringify(value));
const gone = pid => { if (pid !== undefined) assert.throws(() => process.kill(pid, 0), { code: "ESRCH" }); };
const ok = reply => { assert.equal(reply.status, "ok", JSON.stringify(reply)); return reply; };

async function using(label, action) {
  const root = await realpath(await mkdtemp(join(tmpdir(), "memdev-owned [fixture]-")));
  const fixtureModel = await ensureFixtureModel(native, "scoped-entities", binary);
  const original = await readFile(fixtureModel);
  const projects = [];
  for (const key of ["a", "b"]) {
    const path = join(root, key + " [target]"); await mkdir(path);
    const source = join(path, name); await copySealedFixture(fixtureModel, source, original);
    const manifest = { version: 1, default_profile: "primary", profiles: { primary: { machine: name, roles: { worker: { kind: "device", path: hostPath } } } } };
    await writeFile(join(path, "memdev.json"), JSON.stringify(manifest) + "\n");
    projects.push({ key, path, source, manifest, folder: { uri: Uri.file(path), name: key, index: projects.length } });
  }
  const h = host(projects.map(p => p.folder)), frames = [], connections = [], outcomes = [];
  const originalConnect = TargetSessionClient.connect;
  let totalBytes = 0, status = "failed", sequence = 0, targets;
  const connect = async (options, callOptions = {}, kind = "extension") => {
    // This check happens at the next connect boundary, not after the replacement
    // has already started. Independent host consumers have separate ownership.
    if (kind === "extension") for (const entry of connections.filter(entry => entry.kind === kind && entry.cwd === options.cwd)) gone(entry.pid);
    const owner = `${kind}:${++sequence}`;
    const client = await originalConnect({ ...options, onWireFrame(frame) {
      totalBytes += frame.byteLength; assert.ok(totalBytes <= 8 * 1024 * 1024 && frames.length < 1024);
      frames.push({ owner, sequence: frames.length, ...frame });
    } }, callOptions);
    const entry = { owner, kind, client, get pid() { return client.pid; }, cwd: options.cwd, resolved: undefined, dependencyCalls: 0 };
    connections.push(entry);
    const call = client.call.bind(client);
    client.call = async (...args) => {
      const reply = await call(...args);
      if (args[0] === "computwin_resolve_machine" && reply.status === "ok") entry.resolved = reply;
      if (args[0] === "computwin_list_dependencies") entry.dependencyCalls++;
      return reply;
    };
    assert.equal(client.capabilities.features.native_system_model, true);
    assert.equal(client.capabilities.worker_memory_ceiling, "unsupported");
    return client;
  };
  // Instrument the actual activation path; all replies, handles, framing and
  // subprocess ownership still come from the production client implementation.
  TargetSessionClient.connect = connect;
  const request = p => ({ workspaceUri: p.folder.uri.toString() });
  try {
    targets = activate(h.vscode, h.context);
    for (const p of projects) {
      h.settings(p.folder, { executable: binary, args: [], environment: {} });
      await h.commands.get("memdev.selectTarget")({ ...request(p), profile: "primary" });
    }
    assert.equal(connections.length, 0, "activation, settings and selection do not launch a server");
    await action({ h, targets, projects, original, connections, connect, outcomes,
      resolve: p => h.commands.get("memdev.resolveMachine")(request(p)) });
    status = "passed";
  } finally {
    TargetSessionClient.connect = originalConnect;
    await deactivate();
    for (const subscription of h.context.subscriptions.toReversed()) subscription.dispose();
    await targets?.settled();
    for (const entry of connections) { await entry.client.close(); gone(entry.pid); }
    assert.deepEqual(await readFile(fixtureModel), original);
    const artifacts = {
      "wire.jsonl": frames.map(frame => JSON.stringify(frame)).join("\n") + "\n",
      "outcomes.json": JSON.stringify(outcomes, null, 2) + "\n",
      "model.initial.sqlite": original,
      "model.a.final.sqlite": await readFile(projects[0].source), "model.b.final.sqlite": await readFile(projects[1].source),
      "manifests.json": JSON.stringify(projects.map(p => ({ workspace: p.folder.uri.toString(), manifest: p.manifest })), null, 2) + "\n",
    };
    if (process.env.MEMDEV_PUBLICATION_TRACE_DIR) {
      const parent = process.env.MEMDEV_PUBLICATION_TRACE_DIR; assert.ok(isAbsolute(parent));
      await mkdir(parent, { recursive: true }); const destination = join(parent, label); await mkdir(destination);
      for (const [name, bytes] of Object.entries(artifacts)) await writeFile(join(destination, name), bytes, { flag: "wx" });
      await writeFile(join(destination, "evidence.json"), JSON.stringify({ outcome: status, evidence_kind: "target_cli", work_package: "M03",
        node: process.version, native_checkout: native, server: binary, server_sha256: sha(await readFile(binary)),
        source_sha256: sha(original), recorded_frames: frames.length, wire_bytes: totalBytes,
        processes: connections.map(entry => ({ owner: entry.owner, pid: entry.pid, reaped: true })),
        actual_editor_host: "not_run", actual_activation_code: true,
        artifacts: Object.fromEntries(Object.entries(artifacts).map(([name, bytes]) => [name, { sha256: sha(bytes), bytes: Buffer.byteLength(bytes) }])) }, null, 2) + "\n", { flag: "wx" });
    }
    await rm(root, { recursive: true, force: true });
  }
}

test("activated resolve command owns independent native roots, refreshes saved inputs and awaits deactivation cleanup", { timeout: 60000 }, async t => {
  await using("owned-resolution", async ({ h, targets, projects: [a, b], original, connections, connect, outcomes, resolve }) => {
    const [first, second] = await Promise.all([resolve(a), resolve(b)]);
    assert.notEqual(first.machine.snapshot.session_id, second.machine.snapshot.session_id);
    assert.equal(first.machine.source.sha256, sha(original)); assert.equal(first.machine.authority.evidence_level, "diagnostic_only");
    assert.equal(second.machine.coverage.runtime, "not_observed");
    const byRoot = p => connections.filter(entry => entry.kind === "extension" && entry.cwd === p.path).at(-1);
    const firstA = byRoot(a), firstB = byRoot(b), entity = { kind: "device", path: hostPath };
    const inspect = async entry => ok(await entry.client.call("computwin_inspect_component", { contract_version: 1, snapshot: entry.resolved.snapshot, entity }));
    assert.deepEqual(plain((await inspect(firstA)).detail.entity), entity);
    assert.equal((await firstA.client.call("computwin_inspect_component", { contract_version: 1, snapshot: second.machine.snapshot, entity })).error.code, "SNAPSHOT_EXPIRED");
    const launch = await readServerLaunch(h.vscode, b.folder);
    const hostClient = await connect(launch, {}, "independent-cli-consumer");
    ok(await hostClient.call("computwin_resolve_machine", { contract_version: 1, source_uri: pathToFileURL(b.source).href }));
    const hostEntry = connections.at(-1);
    const source = h.document(join(a.path, "program.py"), true, "python"); h.change(source);
    process.kill(firstA.pid, 0); process.kill(firstB.pid, 0);
    await saveSealedRevision(a.source, sqliteRevision(original, 15));
    await afterStateChange(targets.onDidChangeState,
      state => state.folderUri === a.folder.uri.toString() && state.message.startsWith("Resolved") && byRoot(a) !== firstA,
      () => h.file("change", a.source), t.signal);
    gone(firstA.pid); process.kill(firstB.pid, 0);
    const freshA = byRoot(a); assert.notEqual(freshA.resolved.source.sha256, first.machine.source.sha256);
    assert.notEqual(freshA.resolved.snapshot.fingerprint, first.machine.snapshot.fingerprint);
    assert.deepEqual(plain((await inspect(freshA)).detail.entity), entity);
    // Kill only the exact extension-owned child captured above, then verify
    // close observation and explicit reconnection without a restart loop.
    await afterStateChange(targets.onDidChangeState,
      state => state.folderUri === b.folder.uri.toString() && state.message.includes("connection closed"),
      () => process.kill(firstB.pid, "SIGKILL"), t.signal);
    const reconnect = await resolve(b), freshB = byRoot(b); gone(firstB.pid);
    assert.notEqual(reconnect.machine.snapshot.session_id, second.machine.snapshot.session_id);
    await deactivate(); gone(freshA.pid); gone(freshB.pid);
    process.kill(hostEntry.pid, 0); assert.deepEqual(plain((await inspect(hostEntry)).detail.entity), entity);
    outcomes.push({ first, second, refreshed: plain(freshA.resolved), reconnected: reconnect,
      deactivation_reaped_extension_children: true, independent_host_consumer_remained_usable: true });
  });
});

test("an actual model edit during final launch verification rejects the old native resolution", { timeout: 60000 }, async () => {
  await using("owned-final-freshness", async ({ projects: [a], original, connections, outcomes, resolve }) => {
    const access = fs.access; let edited = false;
    fs.access = async (...args) => {
      if (!edited && args[0] === binary && connections[0]?.dependencyCalls === 2) {
        edited = true; await saveSealedRevision(a.source, sqliteRevision(original, 66));
      }
      return access(...args);
    };
    syncBuiltinESMExports();
    try { await assert.rejects(resolve(a), /INPUT_CHANGED|STALE_SNAPSHOT/); }
    finally { fs.access = access; syncBuiltinESMExports(); }
    assert.equal(edited, true); gone(connections[0].pid);
    const next = await resolve(a); assert.notEqual(next.machine.source.sha256, sha(original));
    outcomes.push({ stale_resolution_rejected: true, old_child_reaped: true, recovered: next });
  });
});
