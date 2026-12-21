import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { isAbsolute, join } from "node:path";
import test from "node:test";
import { importObservationFile, ObservationStore } from "../../../packages/core/build/index.js";

// Explicit native evidence is required. This lane imports artifacts from the
// Clang checker; it never compiles, executes a producer or substitutes fixtures.
const paths = {
  baseline: process.env.MEMDEV_C_LAYOUT_BASELINE,
  reordered: process.env.MEMDEV_C_LAYOUT_REORDERED,
};
const producerInputs = [
  "native/memdev_observe/include/memdev_observe.h",
  "native/memdev_observe/src/layout.c",
  "native/memdev_observe/src/writer.c",
  "native/memdev_observe/src/writer.h",
  "examples/workloads/c-layout/src/packet.h",
  "examples/workloads/c-layout/src/main.c",
];
const checkInputs = ["probe.c", "unit.c", "reject-bitfield.c", "reject-union.c"]
  .map(name => `native/memdev_observe/tests/layout/${name}`);
const sha = bytes => `sha256:${createHash("sha256").update(bytes).digest("hex")}`;
const plain = value => JSON.parse(JSON.stringify(value)); // The strict decoder uses null-prototype objects.
const sorted = value => Array.isArray(value) ? value.map(sorted) : value && typeof value === "object"
  ? Object.fromEntries(Object.keys(value).sort().map(key => [key, sorted(value[key])])) : value;
const json = async path => JSON.parse(await readFile(path, "utf8"));
const current = record => ({
  source: { uri: record.subject.source_uri, sha256: record.subject.source_sha256 },
  buildFingerprint: record.build.fingerprint, machineFingerprint: null,
});

async function evidence(variant) {
  const path = paths[variant];
  assert.ok(path && isAbsolute(path), `Set MEMDEV_C_LAYOUT_${variant.toUpperCase()} to an absolute Clang-checker output directory`);
  const report = await json(join(path, "report.json"));
  const build = await json(join(path, "build.json"));
  const inputs = await json(join(path, "inputs.json"));
  const commands = await json(join(path, "commands.json"));
  const wire = await readFile(join(path, "observations.jsonl"));
  assert.equal(report.status, "passed");
  assert.equal(report.variant, variant);
  assert.equal(build.inputs.variant, variant);
  assert.equal(report.observations_sha256, sha(wire));
  assert.equal(build.fingerprint, sha(JSON.stringify(sorted(build.inputs))));
  assert.equal(report.build_fingerprint, build.fingerprint);
  assert.equal(build.inputs.binary_sha256, sha(await readFile(join(path, "layout-demo"))));
  assert.deepEqual(Object.keys(inputs).sort(), [...producerInputs, ...checkInputs].sort());
  assert.deepEqual(Object.keys(build.inputs.inputs).sort(), [...producerInputs].sort());
  for (const name of [...producerInputs, ...checkInputs]) {
    const bytes = await readFile(join(path, "inputs", name));
    assert.equal(inputs[name].bytes, bytes.length, name);
    assert.equal(inputs[name].sha256, sha(bytes), name);
    if (producerInputs.includes(name)) assert.deepEqual(build.inputs.inputs[name], inputs[name]);
  }
  assert.deepEqual(build.inputs.flags, ["-std=c11", "-Wall", "-Wextra", "-Werror", "-pedantic-errors", "-O2",
    `-DMEMDEV_REORDERED=${variant === "reordered" ? 1 : 0}`]);
  const labels = ["compiler-version", "compiler-target", "compiler-resources", "compile-producer", "compile-probe",
    "compile-unit", "unit", "compiled-compiler-identity", "reject-bitfield", "reject-union", "layout", "probe"];
  assert.deepEqual(commands.map(command => command.label), labels);
  for (const command of commands) {
    assert.equal(command.reaped, true, command.label);
    assert.ok(Number.isSafeInteger(command.pid) && command.pid > 0);
    if (command.label.startsWith("reject-")) assert.ok(Number.isInteger(command.exit_code) && command.exit_code > 0);
    else assert.equal(command.exit_code, 0, command.label);
    for (const stream of ["stdout", "stderr"]) {
      assert.equal(command[stream], `${command.label}.${stream}`);
      assert.equal(command[`${stream}_sha256`], sha(await readFile(join(path, command[stream]))));
    }
  }
  const command = label => commands.find(item => item.label === label);
  assert.deepEqual(command("compile-probe").argv.filter(arg => arg.endsWith(".c")),
    [join(path, "inputs/native/memdev_observe/tests/layout/probe.c")], "oracle links no producer/helper code");
  const compiler = build.inputs.compiler;
  assert.equal((await readFile(join(path, "compiler-version.stdout"), "utf8")).trimEnd(), compiler.version);
  assert.equal((await readFile(join(path, "compiled-compiler-identity.stdout"), "utf8")).trim(), compiler.compiled_identity);
  assert.ok(compiler.version.includes(compiler.compiled_identity));
  assert.equal((await readFile(join(path, "compiler-target.stdout"), "utf8")).trim(), compiler.target_triple);
  assert.equal(report.target_triple, compiler.target_triple);
  assert.equal(report.producer_pid, command("layout").pid);
  assert.equal(report.producer_reaped, true);
  assert.deepEqual(command("layout").argv, [join(path, "layout-demo"), build.fingerprint]);
  const record = JSON.parse(wire.toString("utf8"));
  assert.equal(record.process.pid, command("layout").pid);
  assert.equal(record.timestamp, command("layout").started_at);
  assert.equal(record.subject.source_uri, inputs["examples/workloads/c-layout/src/main.c"].uri);
  assert.equal(record.subject.source_sha256, inputs["examples/workloads/c-layout/src/main.c"].sha256);
  assert.deepEqual(record.build, { fingerprint: build.fingerprint, compiler: compiler.compiled_identity, target_triple: compiler.target_triple });
  assert.equal(record.sequence, "0");
  assert.equal(record.machine_fingerprint, null);
  assert.equal(record.runtime_binding, null);
  assert.equal(record.payload.kind, "c_layout");
  assert.deepEqual(record.payload, await json(join(path, "layout.stdout")));
  assert.deepEqual(report.oracle, await json(join(path, "probe.stdout")));
  const oracle = report.oracle, layout = record.payload;
  for (const name of ["byte_size", "alignment"]) assert.equal(layout[name], String(oracle[name]));
  for (const name of ["char_bit", "endianness"]) assert.equal(layout[name], oracle[name]);
  assert.equal(layout.field_coverage, "complete");
  const fields = [...oracle.fields].sort((a, b) => a.offset - b.offset);
  assert.deepEqual(layout.fields, fields.map(field => ({
    name: field.name, offset: String(field.offset), byte_width: String(field.byte_width),
    scalar: { kind: "integer", signedness: field.signedness, bit_width: field.bit_width },
  })));
  const gaps = []; let end = 0;
  for (const field of fields) {
    if (end < field.offset) gaps.push({ offset: end, byte_width: field.offset - end });
    end = field.offset + field.byte_width;
  }
  if (end < oracle.byte_size) gaps.push({ offset: end, byte_width: oracle.byte_size - end });
  assert.deepEqual(report.padding_gaps, gaps);
  assert.equal(report.padding_captured, false);
  return { path, wire, record, report, build };
}

async function ingest(store, item) {
  const receipt = await importObservationFile({ path: join(item.path, "observations.jsonl"), store, maxReadBytes: 37 });
  assert.equal(receipt.closed, true);
  assert.equal(receipt.reader.state, "finished");
  assert.equal(receipt.reader.records, 1);
  assert.equal(receipt.consumedBytes, item.wire.length);
  assert.equal(receipt.prefixSha256, sha(item.wire));
}

for (const variant of ["baseline", "reordered"]) test(`${variant}: actual Clang payload imports with exact source/build/ABI provenance`, async () => {
  const item = await evidence(variant), store = new ObservationStore();
  await ingest(store, item);
  const selected = store.select(current(item.record));
  assert.equal(selected.run.runId, item.record.run_id);
  assert.equal(selected.records.length, 1);
  const view = selected.records[0];
  assert.deepEqual(plain(view.observation.record), item.record);
  assert.equal(view.freshness, "current");
  assert.deepEqual(view.staleReasons, []);
  assert.deepEqual(view.binding, { state: "unbound" });
  assert.ok(Object.isFrozen(view.observation.record.payload.fields));
});

test("real reordered build supersedes the old layout while preserving historical evidence", async () => {
  const baseline = await evidence("baseline"), reordered = await evidence("reordered"), store = new ObservationStore();
  assert.deepEqual(baseline.record.subject, reordered.record.subject, "same source, alternate compiled field order");
  assert.notEqual(baseline.record.build.fingerprint, reordered.record.build.fingerprint);
  assert.notEqual(baseline.record.run_id, reordered.record.run_id);
  assert.notDeepEqual(baseline.record.payload.fields, reordered.record.payload.fields);
  assert.equal(baseline.record.payload.fields[0].name, "tag");
  assert.equal(reordered.record.payload.fields[0].name, "count");
  await ingest(store, reordered); await ingest(store, baseline); // Older evidence may arrive later.
  assert.equal(store.stats.runs, 2);
  assert.equal(store.select(current(reordered.record)).run.runId, reordered.record.run_id);
  const old = { ...current(reordered.record), runId: baseline.record.run_id };
  assert.equal(store.select(old).run, null);
  const historic = store.select({ ...old, includeHistorical: true }).records[0];
  assert.equal(historic.freshness, "historical");
  assert.deepEqual(historic.staleReasons, ["build_changed"]);
  assert.deepEqual(plain(historic.observation.record.payload), baseline.record.payload);
  assert.deepEqual(historic.binding, { state: "unbound" });
});

test("edited source or unknown current build cannot present the captured layout as current", async () => {
  const item = await evidence("baseline"), store = new ObservationStore();
  await ingest(store, item);
  const source = await readFile(join(item.path, "inputs/examples/workloads/c-layout/src/main.c"));
  const changed = { ...current(item.record), source: { uri: item.record.subject.source_uri,
    sha256: sha(Buffer.concat([source, Buffer.from("\n/* pending editor change */\n")])) } };
  assert.equal(store.select(changed).run, null);
  assert.deepEqual(store.select({ ...changed, includeHistorical: true }).records[0].staleReasons, ["source_changed"]);
  const unknown = { ...current(item.record), buildFingerprint: null };
  assert.equal(store.select(unknown).run, null);
  assert.deepEqual(store.select({ ...unknown, includeHistorical: true }).records[0].staleReasons, ["build_unknown"]);
  assert.deepEqual(store.select({ ...current(item.record), machineFingerprint: "sha256:" + "a".repeat(64) }).records[0].binding,
    { state: "unbound" }, "selecting a machine cannot manufacture placement evidence");
});
