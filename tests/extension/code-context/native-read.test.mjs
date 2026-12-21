import assert from "node:assert/strict";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import test from "node:test";
import { tmpdir } from "node:os";
import { TargetSessionClient } from "@memdev/core/target-client";
import { readMachine } from "../../../packages/extension/build/requests/nativeRead.js";
import { copySealedFixture, ensureFixtureModel } from "../../integration/freshness/cli-session-fixture.mjs";
import { nativeModelSeal } from "../../integration/native-model.mjs";

const repo = fileURLToPath(new URL("../../../", import.meta.url));
const binary = process.env.COMPUTWIN_BINARY ?? process.env.COMPUTWIN_BIN ?? join(repo, "target/debug/computwin");

test("cancelling a borrowed read withholds its late result and preserves the shared CLI session", async t => {
  const scratch = await mkdtemp(join(tmpdir(), "computwin-borrowed-read-"));
  t.after(() => rm(scratch, { recursive: true, force: true }));
  const fixture = await ensureFixtureModel(repo, "scoped-entities", binary);
  const model = join(scratch, "model.sqlite");
  await copySealedFixture(fixture, model, await readFile(fixture));
  const client = await TargetSessionClient.connect({ command: binary, cwd: scratch, roots: [scratch] });
  try {
    const machine = await client.call("computwin_resolve_machine", { contract_version: 1, source_uri: pathToFileURL(model).href });
    assert.equal(machine.status, "ok");
    const request = { contract_version: 1, entity: { kind: "device", path: "rack/servers[0]/host" }, snapshot: machine.snapshot };
    const cancellation = new AbortController();
    const rejected = assert.rejects(readMachine(client, "computwin_inspect_component", request, { signal: cancellation.signal }), /obsolete editor request/);
    cancellation.abort(new Error("obsolete editor request"));
    assert.equal((await readMachine(client, "computwin_inspect_component", request)).status, "ok");
    await rejected;
    assert.equal(client.closed, false);
    process.kill(client.pid, 0);
    assert.equal((await readMachine(client, "computwin_inspect_component", request)).status, "ok");
  } finally {
    await client.close();
    if (client.pid !== undefined) assert.throws(() => process.kill(client.pid, 0), { code: "ESRCH" });
  }
});

test("target input admission returns typed errors without starting a process", async t => {
  const scratch = await mkdtemp(join(tmpdir(), "computwin-target-admission-"));
  t.after(() => rm(scratch, { recursive: true, force: true }));
  const admitted = join(scratch, "admitted"), outside = join(scratch, "outside.sqlite");
  await mkdir(admitted); await writeFile(outside, "");
  const client = await TargetSessionClient.connect({ command: binary, roots: [admitted] });
  try {
    for (const [source, expected] of [[outside, "ROOT_DENIED"], [join(admitted, "absent.sqlite"), "SOURCE_NOT_FOUND"]]) {
      const reply = await client.call("computwin_resolve_machine", { contract_version: 1, source_uri: pathToFileURL(source).href });
      assert.equal(reply.status, "error"); assert.equal(reply.error.code, expected);
      assert.equal(client.pid, undefined);
    }
  } finally { await client.close(); }
});

test("an unresponsive owned transport is reaped before its resolution rejects", async t => {
  const scratch = await mkdtemp(join(tmpdir(), "computwin-target-timeout-"));
  t.after(() => rm(scratch, { recursive: true, force: true }));
  const source = join(scratch, "model.sqlite");
  await writeFile(source, "");
  const client = await TargetSessionClient.connect({ command: process.execPath, cwd: scratch, roots: [scratch],
    args: ["-e", "process.on('SIGTERM', () => {}); setInterval(() => {}, 100);", "--"] });
  try {
    const result = client.call("computwin_resolve_machine",
      { contract_version: 1, source_uri: pathToFileURL(source).href }, { timeoutMs: 500 });
    await assert.rejects(result, { name: "TimeoutError" });
    assert.ok(client.pid > 0); assert.equal(client.closed, true);
    assert.throws(() => process.kill(client.pid, 0), { code: "ESRCH" });
  } finally { await client.close(); }
});

test("native startup preserves the typed error for a missing integrity seal", async t => {
  const scratch = await mkdtemp(join(tmpdir(), "computwin-target-unsealed-"));
  t.after(() => rm(scratch, { recursive: true, force: true }));
  const fixture = await ensureFixtureModel(repo, "scoped-entities", binary);
  const model = join(scratch, "model.sqlite");
  await copySealedFixture(fixture, model, await readFile(fixture));
  await rm(nativeModelSeal(model));
  const client = await TargetSessionClient.connect({ command: binary, cwd: scratch, roots: [scratch] });
  try {
    const reply = await client.call("computwin_resolve_machine", { contract_version: 1, source_uri: pathToFileURL(model).href });
    assert.equal(reply.status, "error"); assert.match(reply.error.code, /^(SOURCE_NOT_FOUND|RESOLUTION_FAILED)$/);
    assert.match(reply.error.message, /seal|trust/i);
    assert.ok(client.pid > 0); assert.equal(client.closed, true);
    assert.throws(() => process.kill(client.pid, 0), { code: "ESRCH" });
  } finally { await client.close(); }
});
