import assert from "node:assert/strict";
import childProcess from "node:child_process";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { syncBuiltinESMExports } from "node:module";
import { isAbsolute, join } from "node:path";
import test from "node:test";
import { importObservationFile, ObservationStore } from "../../../packages/core/build/index.js";

const root = process.env.MEMDEV_C_DEMO_RUNS;
const nativeReportPath = process.env.MEMDEV_C_DEMO_MACHINE_REPORT;
const sha = bytes => "sha256:" + createHash("sha256").update(bytes).digest("hex");
const plain = value => JSON.parse(JSON.stringify(value));
const json = async path => JSON.parse(await readFile(path, "utf8"));
const current = item => ({ source: item.receipt.source, buildFingerprint: item.receipt.build_fingerprint, machineFingerprint: null });

async function evidence() {
  assert.ok(root && isAbsolute(root), "Set MEMDEV_C_DEMO_RUNS to a completed runner-check directory");
  const report = await json(join(root, "report.json"));
  assert.equal(report.status, "passed");
  assert.deepEqual(Object.keys(report.cases), ["baseline", "source-edit", "header-edit", "flags-edit", "reordered", "unbound"]);
  const cases = {};
  for (const [name, item] of Object.entries(report.cases)) {
    assert.equal(item.path, join(root, name));
    const receipt = await json(join(item.path, "run.json")), context = await json(join(item.path, "context.json"));
    const wire = await readFile(join(item.path, "observations.jsonl"));
    assert.deepEqual(receipt, item.receipt);
    assert.equal(receipt.context_sha256, sha(await readFile(join(item.path, "context.json"))));
    assert.equal(receipt.observations_sha256, sha(wire));
    assert.equal(receipt.validation.receipt.prefixSha256, sha(wire));
    assert.equal(receipt.validation.receipt.closed, true);
    assert.equal(receipt.validation.records, 3);
    assert.equal(receipt.producer_reaped, true);
    cases[name] = { ...item, context, wire, records: wire.toString("utf8").trimEnd().split("\n").map(line => JSON.parse(line)) };
  }
  return cases;
}

async function ingest(store, item) {
  const receipt = await importObservationFile({ path: join(item.path, "observations.jsonl"), store, maxReadBytes: 19 });
  assert.equal(receipt.reader.records, 3); assert.equal(receipt.closed, true);
  assert.equal(receipt.prefixSha256, sha(item.wire));
}

test("all real runner variants import with exact capture and declaration provenance", async () => {
  const cases = await evidence(), store = new ObservationStore();
  for (const item of Object.values(cases)) await ingest(store, item);
  assert.equal(store.stats.runs, 6); assert.equal(store.stats.records, 18);
  for (const [name, item] of Object.entries(cases)) {
    const selected = store.select({ ...current(item), runId: item.receipt.run_id });
    assert.equal(selected.records.length, 3);
    assert.deepEqual(plain(selected.records.map(view => view.observation.record)), item.records);
    for (const view of selected.records) {
      assert.equal(view.freshness, "current");
      assert.deepEqual(view.binding, name === "unbound" ? { state: "unbound" } : { state: "declared", bindingId: "packet-capture" });
      assert.equal(view.observation.record.machine_fingerprint, null);
      assert.equal(view.observation.record.runtime_binding, null);
    }
    const layout = selected.records[0].observation.record.payload;
    assert.equal(layout.fields.find(field => field.name === "delta").byte_width, String(item.delta_width));
    assert.equal(selected.records[2].observation.record.payload.ranges.find(part => part.field === "tag").hex,
      item.expected_tag.toString(16));
  }
});

test("source, header and flag rebuilds preserve original records as explicit history", async () => {
  const cases = await evidence(), store = new ObservationStore();
  for (const item of Object.values(cases).reverse()) await ingest(store, item);
  for (const [name, reasons] of [["source-edit", ["source_changed", "build_changed"]], ["header-edit", ["build_changed"]], ["flags-edit", ["build_changed"]]]) {
    const item = cases[name], query = { ...current(cases.baseline), runId: item.receipt.run_id };
    assert.equal(store.select(query).run, null);
    const historical = store.select({ ...query, includeHistorical: true });
    assert.deepEqual(plain(historical.records.map(view => view.observation.record)), item.records);
    for (const view of historical.records) {
      assert.equal(view.freshness, "historical"); assert.deepEqual(view.staleReasons, reasons);
    }
  }
});

test("the declared manifest roles match independently checked native synthetic model facts", async () => {
  assert.ok(nativeReportPath && isAbsolute(nativeReportPath), "Set MEMDEV_C_DEMO_MACHINE_REPORT to the native CLI check report");
  const native = await json(nativeReportPath), cases = await evidence(), item = cases.baseline;
  assert.equal(native.status, "passed");
  assert.equal(native.warnings.length, 1);
  assert.equal(native.warnings[0].check_name, "verify.CableLengthFeasibility");
  assert.equal(native.warnings[0].details.unknown_geometry_cable_count, 2);
  assert.ok(native.checks > 0);
  assert.equal(native.authority.evidence_level, "diagnostic_only");
  assert.match(item.context.machine_source.uri, /\/machine\.graph\/model\.sqlite$/);
  assert.equal(item.context.machine_source.sha256, native.materialized_sha256);
  assert.equal(sha(await readFile(join(item.path, "machine.input"))), native.materialized_sha256);
  assert.equal(sha(await readFile(join(native.scratch, "machine.graph", "trust", "model.sqlite.json"))), native.seal_sha256);
  assert.equal(sha(await readFile(join(item.path, "memdev.json"))), item.context.manifest.sha256);
  assert.deepEqual(item.context.roles, native.roles);
  assert.deepEqual(item.context.intent, { target_role: "worker", memory_role: "memory", access: "sequential" });
  assert.equal(item.context.entity_membership, "not_checked", "runner alone must not claim native verification");
  assert.equal(item.context.machine_fingerprint, null);
});

test("importing complete native runs never calls a child-process execution API", async () => {
  const cases = await evidence(), originals = new Map();
  const names = ["spawn", "spawnSync", "exec", "execSync", "execFile", "execFileSync", "fork"];
  for (const name of names) {
    originals.set(name, childProcess[name]);
    childProcess[name] = () => { throw new Error("Unexpected process execution while importing: " + name); };
  }
  syncBuiltinESMExports();
  try {
    const store = new ObservationStore();
    await ingest(store, cases.baseline);
    await ingest(store, cases["header-edit"]);
    assert.equal(store.stats.records, 6);
  } finally {
    for (const [name, original] of originals) childProcess[name] = original;
    syncBuiltinESMExports();
  }
});
