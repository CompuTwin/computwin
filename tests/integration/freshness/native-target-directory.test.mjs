import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFile, mkdir, mkdtemp, readFile, realpath, rm, symlink } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { promisify } from "node:util";
import test from "node:test";
import { TargetSessionClient } from "@memdev/core/target-client";

const repo = process.env.COMPUTWIN_NATIVE_FIXTURE_REPO ?? fileURLToPath(new URL("../../../", import.meta.url));
const binary = process.env.COMPUTWIN_BINARY ?? process.env.COMPUTWIN_BIN ?? join(repo, "target/debug/computwin");
const run = promisify(execFile);
const uri = path => pathToFileURL(path).href;
const digest = bytes => `sha256:${createHash("sha256").update(bytes).digest("hex")}`;

async function withTarget(roots, request, check) {
  const client = await TargetSessionClient.connect({ command: binary, roots });
  try {
    const response = await client.call("computwin_resolve_machine", { contract_version: 1, ...request });
    return await check(response, client);
  } finally {
    await client.close();
  }
}

test("the target client admits the canonical model selected by a sealed directory", async t => {
  const root = await realpath(await mkdtemp(join(tmpdir(), "memdev-target-directory-")));
  t.after(() => rm(root, { recursive: true, force: true }));
  const allowed = join(root, "allowed");
  const archive = join(allowed, "site.graph");
  const model = join(archive, "model.sqlite");
  await mkdir(allowed);
  await run(binary, ["build", join(repo, "examples/designs/site-to-die/design.v"), "-o", archive]);
  const sourceDigest = digest(await readFile(model));
  const records = [];

  for (const path of [archive, model]) {
    await t.test(`inspect every bound site node through ${path === archive ? "directory" : "SQLite"}`, async () => {
      const specs = await withTarget([allowed], { source_uri: uri(path), expected_source_sha256: sourceDigest }, async (reply, client) => {
        assert.equal(reply.status, "ok", JSON.stringify(reply));
        assert.equal(reply.source.uri, uri(model));
        assert.equal(reply.source.sha256, sourceDigest);
        const answer = [];
        for (let i = 0; i < 4; i += 1) {
          const node = `SITE/hall/row/racks[${Math.floor(i / 2)}]/rack/nodes[${i % 2}]/node`;
          const inspected = await client.call("computwin_inspect_component", {
            contract_version: 1,
            snapshot: reply.snapshot,
            entity: { kind: "device", path: node },
          });
          assert.equal(inspected.status, "ok", JSON.stringify(inspected));
          const { specification, specification_id, specification_sha256 } = inspected.detail.properties;
          assert.equal(specification_id.value, "site-to-die.node.v1");
          assert.equal(specification.state, "known");
          assert.equal(specification_sha256.state, "known");
          answer.push([specification.value, specification_sha256.value]);
        }
        for (const spec of answer) assert.deepEqual(spec, answer[0]);
        return answer;
      });
      records.push(specs);
    });
  }
  assert.equal(records.length, 2);
  assert.deepEqual(records[0], records[1]);

  await t.test("a directory alias does not override the requested digest", async () => {
    await withTarget([allowed], {
      source_uri: uri(archive), expected_source_sha256: digest("a different model"),
    }, reply => {
      assert.equal(reply.status, "error");
      assert.equal(reply.error.code, "INPUT_CHANGED");
    });
  });

  await t.test("the selected artifact must stay in the allowed root", async () => {
    const outside = join(root, "outside.sqlite");
    const redirected = join(allowed, "redirected.graph");
    await copyFile(model, outside);
    await mkdir(redirected);
    await symlink(outside, join(redirected, "model.sqlite"));
    for (const path of [outside, redirected]) {
      await withTarget([allowed], { source_uri: uri(path) }, (reply, client) => {
        assert.equal(reply.status, "error");
        assert.equal(reply.error.code, "ROOT_DENIED");
        assert.equal(client.pid, undefined);
      });
    }
  });

  await t.test("a directory without model.sqlite is rejected with SOURCE_NOT_FOUND", async () => {
    const empty = join(allowed, "empty.graph");
    await mkdir(join(empty, "trust"), { recursive: true });
    await copyFile(join(archive, "trust/model.sqlite.json"), join(empty, "trust/model.sqlite.json"));
    await withTarget([allowed], { source_uri: uri(empty) }, reply => {
      assert.equal(reply.status, "error");
      assert.equal(reply.error.code, "SOURCE_NOT_FOUND");
    });
  });

  await t.test("absent non-matching roots are tolerated when an existing root matches", async () => {
    await withTarget([join(root, "missing-root"), allowed], {
      source_uri: uri(model),
      expected_source_sha256: sourceDigest,
    }, reply => {
      assert.equal(reply.status, "ok", JSON.stringify(reply));
    });
  });

  await t.test("tampering with trust/model.sqlite.json preserves STALE_SNAPSHOT with changed_sources", async () => {
    const copy = join(allowed, "tamper.graph");
    await mkdir(join(copy, "trust"), { recursive: true });
    const copyModel = join(copy, "model.sqlite");
    const copySeal = join(copy, "trust/model.sqlite.json");
    await copyFile(model, copyModel);
    await copyFile(join(archive, "trust/model.sqlite.json"), copySeal);
    await withTarget([allowed], { source_uri: uri(copyModel) }, async (reply, client) => {
      assert.equal(reply.status, "ok");
      const origSeal = JSON.parse(await readFile(copySeal, "utf8"));
      await import("node:fs/promises").then(({ writeFile }) =>
        writeFile(copySeal, JSON.stringify({ ...origSeal, sha256: "0".repeat(64) })));
      const checked = await client.call("computwin_validate_machine", {
        contract_version: 1,
        snapshot: reply.snapshot,
        policy: "diagnostic_review",
      });
      assert.equal(checked.status, "error");
      assert.equal(checked.error.code, "STALE_SNAPSHOT");
      assert.ok(Array.isArray(checked.error.changed_sources) && checked.error.changed_sources.length >= 1);
      assert.equal(checked.error.changed_sources[0].uri, uri(copySeal));
    });
  });
});
