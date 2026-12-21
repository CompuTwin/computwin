import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import childProcess from "node:child_process";
import { readFile, mkdir, writeFile } from "node:fs/promises";
import { syncBuiltinESMExports } from "node:module";
import { isAbsolute, join } from "node:path";
import { pathToFileURL } from "node:url";
import test from "node:test";
import { RunnerBuildVerifier } from "../../../packages/extension/build/observations/runnerBuild.js";

const root = process.env.MEMDEV_C_DEMO_RUNS, destination = process.env.MEMDEV_RUNNER_BUILD_TRACE_DIR;
const sha = bytes => "sha256:" + createHash("sha256").update(bytes).digest("hex");
test("verified real C runner artifacts agree with their saved inputs and preserve historical mismatches", async () => {
  assert.ok(root && isAbsolute(root), "Set MEMDEV_C_DEMO_RUNS to the completed runner-check directory");
  const verifier = new RunnerBuildVerifier(), results = [], identities = {}, originals = new Map();
  for (const name of ["spawn", "spawnSync", "exec", "execSync", "execFile", "execFileSync", "fork"]) {
    originals.set(name, childProcess[name]); childProcess[name] = () => { throw new Error("Build verification executed " + name); };
  } syncBuiltinESMExports();
  try {
    for (const name of ["baseline", "flags-edit", "reordered", "unbound", "source-edit", "header-edit"]) {
      const directory = join(root, name), buildBytes = await readFile(join(directory, "build.json")), runBytes = await readFile(join(directory, "run.json"));
      const build = JSON.parse(buildBytes).inputs, run = JSON.parse(runBytes);
      const request = { directoryUri: pathToFileURL(directory).href, sourceUri: run.source.uri, allowedInputRoots: [pathToFileURL(process.cwd()).href],
        recipe: { compilerUri: pathToFileURL(build.compiler.path).href, variant: build.variant, sanitizers: build.sanitizers, flags: build.flags, environment: build.environment } };
      identities[name] = { build_sha256: sha(buildBytes), receipt_sha256: sha(runBytes) };
      if (["source-edit", "header-edit"].includes(name)) {
        await assert.rejects(verifier.verify(request), /Current saved source\/header differs/);
        results.push({ name, status: "historical_inputs_differ" }); continue;
      }
      const proof = await verifier.verify(request);
      assert.equal(proof.data.fingerprint, run.build_fingerprint); assert.equal(proof.data.source.sha256, run.source.sha256);
      assert.equal(proof.data.bindingState, name === "unbound" ? "unbound" : "declared"); assert.equal(proof.filesCurrent(request.recipe), true);
      results.push({ name, status: "verified_saved_inputs", data: proof.data });
    }
    if (destination) {
      assert.ok(isAbsolute(destination)); await mkdir(destination, { recursive: true });
      await writeFile(join(destination, "evidence.json"), JSON.stringify({ outcome: "passed", evidence_kind: "existing_real_C_runner_artifacts", node: process.version,
        compiler_or_producer_executed: false, actual_editor_host: "not_run", native_MCP: "not_run", editor_buffer_integration: "pending", current_build_selection_policy: "pending",
        artifact_identities: identities, results }, null, 2) + "\n", { flag: "wx" });
    }
  } finally { await verifier.close(); for (const [name, value] of originals) childProcess[name] = value; syncBuiltinESMExports(); }
});
