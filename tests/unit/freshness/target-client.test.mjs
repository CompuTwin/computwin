import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { chmod, mkdir, mkdtemp, readFile, realpath, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import test from "node:test";
import { TargetSessionClient } from "@memdev/core/target-client";

const sha = bytes => `sha256:${createHash("sha256").update(bytes).digest("hex")}`;

async function makeTempDir(t, prefix) {
  const dir = await realpath(await mkdtemp(join(tmpdir(), prefix)));
  t.after(() => rm(dir, { recursive: true, force: true }));
  return dir;
}

async function writeFakeCli(dir, script) {
  const executable = join(dir, "fake-cli.mjs");
  await writeFile(executable, `#!/usr/bin/env node\n${script}`, { mode: 0o755 });
  await chmod(executable, 0o755);
  return executable;
}

test("TargetSessionClient populates required schema fields on TargetStartupError", async t => {
  const dir = await makeTempDir(t, "memdev-target-startup-err-");
  const model = join(dir, "model.sqlite");
  await writeFile(model, "sqlite-placeholder");

  for (const [code, extraAssert] of [
    ["CAPABILITY_UNSUPPORTED", err => assert.equal(err.capability, "computwin_resolve_machine")],
    ["RESULT_TOO_LARGE", err => assert.ok(typeof err.suggestion === "string" && err.suggestion.length > 0)],
    ["STALE_SNAPSHOT", err => {
      assert.ok(Array.isArray(err.changed_sources) && err.changed_sources.length >= 1);
      assert.equal(err.changed_sources[0].uri, pathToFileURL(model).href);
    }],
  ]) {
    const cli = await writeFakeCli(dir, `
      process.stderr.write(JSON.stringify({
        format: "computwin.target-error.v1",
        version: 1,
        status: "error",
        error: { code: ${JSON.stringify(code)}, message: "startup failure" }
      }) + "\\n");
      process.exit(1);
    `);
    const client = await TargetSessionClient.connect({ command: cli, roots: [dir] });
    t.after(() => client.close());
    const reply = await client.call("computwin_resolve_machine", {
      contract_version: 1,
      source_uri: pathToFileURL(model).href,
    });
    assert.equal(reply.status, "error");
    assert.equal(reply.error.code, code);
    extraAssert(reply.error);
  }
});

test("TargetSessionClient tolerates non-existent roots when an existing root matches", async t => {
  const dir = await makeTempDir(t, "memdev-target-missing-root-");
  const model = join(dir, "model.sqlite");
  const bytes = Buffer.from("model-bytes");
  await writeFile(model, bytes);
  const missingRoot = join(dir, "does-not-exist");
  const cli = await writeFakeCli(dir, `
    import { readFileSync } from "node:fs";
    import { createHash } from "node:crypto";
    import { pathToFileURL } from "node:url";
    const modelPath = process.argv[4];
    const hash = "sha256:" + createHash("sha256").update(readFileSync(modelPath)).digest("hex");
    process.stdout.write(JSON.stringify({
      protocol_version: 1,
      status: "ready",
      snapshot_mode: "strict",
      target: {
        contract_version: 1,
        status: "ok",
        snapshot: { session_id: "s1", snapshot_id: "snap1", fingerprint: hash },
        source: { uri: pathToFileURL(modelPath).href, sha256: hash, kind: "system_model", version: "1" },
        engine: { version: "0.1.0", build_id: "test" },
        validation: { decode: "passed", identities: "passed", full_report: "not_run" },
        authority: { policy: "diagnostic_review", evidence_level: "diagnostic_only", policy_satisfied: true },
        coverage: { internal_topology: "not_modeled", runtime: "not_observed" },
        summary: { devices: 0, internal_components: 0 },
        dependencies: { count: 1, query_tool: "computwin_list_dependencies" }
      }
    }) + "\\n");
    process.stdin.resume();
    process.stdin.on("end", () => process.exit(0));
  `);
  const client = await TargetSessionClient.connect({ command: cli, roots: [missingRoot, dir] });
  t.after(() => client.close());
  const reply = await client.call("computwin_resolve_machine", {
    contract_version: 1,
    source_uri: pathToFileURL(model).href,
  });
  assert.equal(reply.status, "ok");
  assert.equal(reply.source.uri, pathToFileURL(model).href);
});

test("TargetSessionClient converts ELOOP and EACCES on target paths to structured errors", async t => {
  const dir = await makeTempDir(t, "memdev-target-path-err-");
  const loopA = join(dir, "loop-a.sqlite");
  const loopB = join(dir, "loop-b.sqlite");
  await symlink(loopB, loopA);
  await symlink(loopA, loopB);
  const client = await TargetSessionClient.connect({ command: "/nonexistent/computwin", roots: [dir] });
  t.after(() => client.close());
  const loopReply = await client.call("computwin_resolve_machine", {
    contract_version: 1,
    source_uri: pathToFileURL(loopA).href,
  });
  assert.equal(loopReply.status, "error");
  assert.equal(client.pid, undefined);

  if (process.getuid && process.getuid() !== 0) {
    const locked = join(dir, "locked");
    await mkdir(locked, { mode: 0o700 });
    const inner = join(locked, "model.sqlite");
    await writeFile(inner, "x");
    await chmod(locked, 0o000);
    try {
      const accessReply = await client.call("computwin_resolve_machine", {
        contract_version: 1,
        source_uri: pathToFileURL(inner).href,
      });
      assert.equal(accessReply.status, "error");
      assert.equal(client.pid, undefined);
    } finally {
      await chmod(locked, 0o700);
    }
  }
});

test("TargetSessionClient preserves STALE_SNAPSHOT when trust sidecars are tampered or deleted", async t => {
  const dir = await makeTempDir(t, "memdev-target-sidecar-stale-");
  const trustDir = join(dir, "trust");
  await mkdir(trustDir, { recursive: true });
  const model = join(dir, "model.sqlite");
  const seal = join(trustDir, "model.sqlite.json");
  const authority = join(trustDir, "authority.json");
  await writeFile(model, "model-bytes");
  await writeFile(seal, '{"sha256":"orig"}');
  await writeFile(authority, '{"policy":"orig"}');

  const cli = await writeFakeCli(dir, `
    import { readFileSync } from "node:fs";
    import { createHash } from "node:crypto";
    import { pathToFileURL } from "node:url";
    import * as readline from "node:readline";
    const modelPath = process.argv[4];
    const hash = "sha256:" + createHash("sha256").update(readFileSync(modelPath)).digest("hex");
    const snapshot = { session_id: "s1", snapshot_id: "snap1", fingerprint: hash };
    process.stdout.write(JSON.stringify({
      protocol_version: 1,
      status: "ready",
      snapshot_mode: "strict",
      target: {
        contract_version: 1,
        status: "ok",
        snapshot,
        source: { uri: pathToFileURL(modelPath).href, sha256: hash, kind: "system_model", version: "1" },
        engine: { version: "0.1.0", build_id: "test" },
        validation: { decode: "passed", identities: "passed", full_report: "not_run" },
        authority: { policy: "diagnostic_review", evidence_level: "diagnostic_only", policy_satisfied: true },
        coverage: { internal_topology: "not_modeled", runtime: "not_observed" },
        summary: { devices: 0, internal_components: 0 },
        dependencies: { count: 1, query_tool: "computwin_list_dependencies" }
      }
    }) + "\\n");
    const rl = readline.createInterface({ input: process.stdin });
    rl.on("line", line => {
      const req = JSON.parse(line);
      if (req.operation === "close") { process.exit(0); }
      process.stdout.write(JSON.stringify({
        protocol_version: 1,
        id: req.id,
        status: "error",
        error: { code: "STALE_SNAPSHOT", message: "trust sidecar changed" }
      }) + "\\n");
    });
  `);

  for (const action of ["modify-seal", "delete-authority"]) {
    await writeFile(seal, '{"sha256":"orig"}');
    await writeFile(authority, '{"policy":"orig"}');
    const client = await TargetSessionClient.connect({ command: cli, roots: [dir] });
    t.after(() => client.close());
    const resolved = await client.call("computwin_resolve_machine", {
      contract_version: 1,
      source_uri: pathToFileURL(model).href,
    });
    assert.equal(resolved.status, "ok");
    if (action === "modify-seal") {
      await writeFile(seal, '{"sha256":"tampered"}');
    } else {
      await rm(authority);
    }
    const validate = await client.call("computwin_validate_machine", {
      contract_version: 1,
      snapshot: resolved.snapshot,
      policy: "diagnostic_review",
    });
    assert.equal(validate.status, "error");
    assert.equal(validate.error.code, "STALE_SNAPSHOT");
    assert.ok(Array.isArray(validate.error.changed_sources) && validate.error.changed_sources.length >= 1);
    const expectedUri = pathToFileURL(action === "modify-seal" ? seal : authority).href;
    assert.equal(validate.error.changed_sources[0].uri, expectedUri);
    assert.equal(validate.error.changed_sources[0].change, action === "modify-seal" ? "modified" : "removed");
    await client.close();
  }
});
