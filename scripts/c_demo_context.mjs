// CLI glue around the production core. No C compiler or source program is run.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { constants } from "node:fs";
import { open, realpath } from "node:fs/promises";
import { resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import {
  loadManifest, mergeIntent, normalizeBindings, resolveProfileMachine, selectProfile, verifyManifest,
  importObservationFile, ObservationStore,
} from "../packages/core/build/index.js";

const sha = bytes => "sha256:" + createHash("sha256").update(bytes).digest("hex");
async function bytes(path) {
  const handle = await open(path, constants.O_RDONLY | constants.O_NONBLOCK);
  try {
    const info = await handle.stat();
    assert.ok(info.isFile() && info.size <= 1048576, "input must be a regular file of at most 1 MiB");
    const buffer = Buffer.alloc(1048577);
    let length = 0;
    while (length < buffer.length) {
      const read = await handle.read(buffer, length, buffer.length - length, length);
      if (!read.bytesRead) break;
      length += read.bytesRead;
    }
    assert.ok(length <= 1048576, "input exceeds 1 MiB");
    return buffer.subarray(0, length);
  } finally { await handle.close(); }
}

async function prepare(options) {
  assert.ok(options.project && options.capture && options["source-uri"] && options["source-sha"], "missing source context");
  const project = await realpath(options.project), captured = await bytes(options.capture);
  assert.equal(sha(captured), options["source-sha"], "captured source hash differs");
  const text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(captured);
  const expectedSource = pathToFileURL(await realpath(resolve(project, "src/capture.c"))).href;
  assert.equal(options["source-uri"], expectedSource, "source alias changed");
  const configuration = await loadManifest({ workspaceRoot: project });
  const selection = selectProfile(configuration.workspace_uri, configuration.manifest, options.profile);
  const source = { uri: expectedSource, sha256: sha(captured), language: "c", buffer_origin: "disk",
    document_version: null, utf16_length: text.length };
  const normalized = await normalizeBindings({ configuration, source, extraction: {
    source, extraction: { state: "unavailable", reason: "This C example uses a manifest file binding." },
    scopes: [], declarations: [], diagnostics: [],
  } });
  const merged = mergeIntent({ ...normalized, scope: { kind: "file" } });
  assert.equal(merged.diagnostics.length, 0, "conflicting C file hints");
  const declarations = merged.declarations.filter(item => item.scope.kind === "file");
  assert.equal(declarations.length, 1, "the demo requires exactly one matching file binding");
  const declaration = declarations[0];
  assert.equal(declaration.origin.kind, "manifest");
  assert.ok(merged.effective.target_role, "file binding needs a target role");
  for (const role of [merged.effective.target_role, merged.effective.memory_role].filter(Boolean)) {
    assert.ok(Object.hasOwn(selection.roles, role), "declared role is absent from the selected profile");
  }
  const machine = await resolveProfileMachine(configuration, selection);
  const model = await bytes(fileURLToPath(machine.source_uri));
  const manifest = await bytes(fileURLToPath(configuration.manifest.revision.uri));
  assert.equal(sha(manifest), configuration.manifest.revision.sha256, "manifest changed");
  assert.equal((await resolveProfileMachine(configuration, selection)).source_uri, machine.source_uri);
  await verifyManifest(configuration);
  return {
    version: 1, state: "declared", binding_id: declaration.origin.binding_id,
    source: { uri: source.uri, sha256: source.sha256 }, profile: selection.profile,
    manifest: configuration.manifest.revision, location: declaration.origin.location,
    intent: merged.effective, roles: selection.roles, diagnostics: normalized.diagnostics,
    machine_source: { uri: machine.source_uri, sha256: sha(model) },
    machine_fingerprint: null, runtime_binding: null, entity_membership: "not_checked",
    // These exact sidecar inputs are captured by the runner; never interpreted as code.
    manifest_base64: manifest.toString("base64"), machine_base64: model.toString("base64"),
  };
}

async function validate(options) {
  assert.ok(options.observations && options["source-uri"] && options["source-sha"] && options.build, "missing observation identity");
  const store = new ObservationStore();
  const receipt = await importObservationFile({ path: resolve(options.observations), store });
  assert.equal(store.stats.runs, 1); assert.equal(store.stats.records, 3);
  const selected = store.select({
    source: { uri: options["source-uri"], sha256: options["source-sha"] },
    buildFingerprint: options.build, machineFingerprint: null,
  });
  assert.equal(selected.records.length, 3);
  assert.deepEqual(selected.records.map(view => view.observation.record.payload.kind), ["c_layout", "c_field_bytes", "c_field_bytes"]);
  for (const view of selected.records) {
    assert.equal(view.freshness, "current");
    assert.deepEqual(view.binding, options.binding ? { state: "declared", bindingId: options.binding } : { state: "unbound" });
    assert.equal(view.observation.record.machine_fingerprint, null);
    assert.equal(view.observation.record.runtime_binding, null);
  }
  return { version: 1, status: "validated", run_id: selected.run.runId, records: selected.records.length, receipt };
}

try {
  const { values: options, positionals } = parseArgs({ allowPositionals: true, options: Object.fromEntries(
    ["project", "capture", "source-uri", "source-sha", "profile", "observations", "build", "binding"].map(name => [name, { type: "string" }])) });
  assert.equal(positionals.length, 1);
  assert.ok(["prepare", "validate"].includes(positionals[0]));
  process.stdout.write(JSON.stringify(await (positionals[0] === "prepare" ? prepare(options) : validate(options))) + "\n");
} catch (error) {
  process.stderr.write("C demo context: " + error.message + "\n");
  process.exitCode = 1;
}
