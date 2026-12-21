import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { isAbsolute, join } from "node:path";
import test from "node:test";
import { importObservationFile, ObservationError, ObservationStore } from "../../../packages/core/build/index.js";

const root = process.env.MEMDEV_C_CAPTURE_DIR;
const sha = bytes => "sha256:" + createHash("sha256").update(bytes).digest("hex");
const plain = value => JSON.parse(JSON.stringify(value));
const sorted = value => Array.isArray(value) ? value.map(sorted) : value && typeof value === "object"
  ? Object.fromEntries(Object.keys(value).sort().map(key => [key, sorted(value[key])])) : value;
const json = async path => JSON.parse(await readFile(path, "utf8"));
const values = { tag: 165n, count: 305419896n, delta: -1234n };
const current = record => ({ source: { uri: record.subject.source_uri, sha256: record.subject.source_sha256 },
  buildFingerprint: record.build.fingerprint, machineFingerprint: null });
const producerInputs = [
  "native/memdev_observe/include/memdev_observe.h",
  "native/memdev_observe/src/layout.c", "native/memdev_observe/src/writer.c",
  "native/memdev_observe/src/writer.h", "native/memdev_observe/src/capture.c",
  "examples/workloads/c-layout/src/packet.h", "examples/workloads/c-layout/src/capture.c",
];
const checkInputs = ["layout/probe.c", "capture/probe.c", "capture/unit.c", "capture/sanitizer-control.c"]
  .map(name => "native/memdev_observe/tests/" + name);

async function evidence(variant) {
  assert.ok(root && isAbsolute(root), "Set MEMDEV_C_CAPTURE_DIR to an absolute completed check_c_capture.py evidence directory");
  const path = join(root, variant), report = await json(join(path, "report.json"));
  const build = await json(join(path, "build.json")), inputs = await json(join(path, "inputs.json"));
  const commands = await json(join(path, "commands.json")), wire = await readFile(join(path, "observations.jsonl"));
  assert.equal(report.status, "passed"); assert.equal(report.variant, variant);
  assert.equal(report.build_fingerprint, build.fingerprint);
  assert.equal(build.fingerprint, sha(JSON.stringify(sorted(build.inputs))));
  assert.equal(build.inputs.binary_sha256, sha(await readFile(join(path, "capture-demo"))));
  assert.equal(report.observations_sha256, sha(wire));
  assert.deepEqual(Object.keys(inputs).sort(), [...producerInputs, ...checkInputs].sort());
  assert.deepEqual(Object.keys(build.inputs.inputs).sort(), [...producerInputs].sort());
  for (const name of [...producerInputs, ...checkInputs]) {
    const captured = await readFile(join(path, "inputs", name));
    assert.equal(inputs[name].sha256, sha(captured));
    assert.equal(inputs[name].bytes, captured.length);
    if (producerInputs.includes(name)) assert.deepEqual(build.inputs.inputs[name], inputs[name]);
  }
  for (const command of commands) {
    assert.equal(command.reaped, true);
    if (command.label.startsWith("sanitizer-control-")) assert.notEqual(command.exit_code, 0);
    else assert.equal(command.exit_code, 0, command.label);
    for (const stream of ["stdout", "stderr"]) {
      assert.equal(command[stream], command.label + "." + stream);
      assert.equal(command[stream + "_sha256"], sha(await readFile(join(path, command[stream]))));
    }
  }
  for (const label of ["probe", "layout-probe"]) {
    const compilation = commands.find(command => command.label === "compile-" + label);
    assert.deepEqual(compilation.argv.filter(arg => arg.endsWith(".c")),
      [join(path, "inputs/native/memdev_observe/tests/" + (label === "probe" ? "capture" : "layout") + "/probe.c")]);
  }
  if (report.sanitizers) {
    assert.ok(build.inputs.flags.includes("-fsanitize=address,undefined"));
    assert.ok(build.inputs.flags.includes("-fno-sanitize-recover=all"));
    assert.match(await readFile(join(path, "sanitizer-control-address.stderr"), "utf8"), /AddressSanitizer: heap-buffer-overflow/);
    assert.match(await readFile(join(path, "sanitizer-control-undefined.stderr"), "utf8"), /runtime error: signed integer overflow/);
  }
  const execution = commands.find(command => command.label === "capture");
  const records = wire.toString("utf8").trimEnd().split("\n").map(line => JSON.parse(line));
  assert.equal(records.length, 3);
  assert.deepEqual(records.map(record => record.sequence), ["0", "1", "2"]);
  assert.deepEqual(records.map(record => record.payload),
    (await readFile(join(path, "capture.stdout"), "utf8")).trimEnd().split("\n").map(line => JSON.parse(line)));
  const source = inputs["examples/workloads/c-layout/src/capture.c"];
  for (const record of records) {
    assert.equal(record.run_id, records[0].run_id);
    assert.equal(record.process.pid, execution.pid);
    assert.equal(record.timestamp, execution.started_at);
    assert.equal(record.subject.source_uri, source.uri);
    assert.equal(record.subject.source_sha256, source.sha256);
    assert.deepEqual(record.build, { fingerprint: build.fingerprint, compiler: build.inputs.compiler.compiled_identity,
      target_triple: build.inputs.compiler.target_triple });
    assert.equal(record.machine_fingerprint, null); assert.equal(record.runtime_binding, null);
  }
  assert.equal(report.producer_pid, execution.pid); assert.equal(report.producer_reaped, true);
  assert.equal(report.padding_captured, false);
  assert.deepEqual(report.byte_oracle, await json(join(path, "probe.stdout")));
  assert.deepEqual(report.layout_oracle, await json(join(path, "layout-probe.stdout")));
  assert.equal(await readFile(join(path, "capture.stderr"), "utf8"),
    "process_virtual=" + records[2].payload.process_address.hex + "\n");
  return { path, report, records, wire };
}

async function ingest(store, item) {
  const receipt = await importObservationFile({ path: join(item.path, "observations.jsonl"), store, maxReadBytes: 31 });
  assert.equal(receipt.closed, true); assert.equal(receipt.reader.state, "finished");
  assert.equal(receipt.reader.records, 3); assert.equal(receipt.consumedBytes, item.wire.length);
  assert.equal(receipt.prefixSha256, sha(item.wire));
}

for (const variant of ["baseline", "reordered"]) test(variant + ": import actual selected/full field bytes without inventing omitted fields or padding", async () => {
  const item = await evidence(variant), store = new ObservationStore();
  await ingest(store, item);
  const views = store.select(current(item.records[0])).records;
  assert.equal(views.length, 3);
  assert.deepEqual(plain(views.map(view => view.observation.record)), item.records);
  for (const view of views) {
    assert.equal(view.freshness, "current"); assert.deepEqual(view.binding, { state: "unbound" });
    assert.ok(Object.isFrozen(view.observation.record.payload));
  }
  const layout = views[0].observation.record.payload;
  const fields = new Map(layout.fields.map(field => [field.name, field]));
  const reference = new Map(item.report.byte_oracle.fields.map(field => [field.name, field]));
  for (const [index, names] of [[1, new Set(["tag", "delta"])], [2, new Set(["tag", "count", "delta"])]]) {
    const sample = views[index].observation.record.payload;
    assert.deepEqual(new Set(sample.ranges.map(range => range.field)), names);
    assert.equal(sample.ranges.reduce((sum, range) => sum + Number(range.byte_width), 0), index === 1 ? 3 : 7);
    for (const range of sample.ranges) {
      const field = fields.get(range.field), probe = reference.get(range.field);
      assert.equal(range.offset, field.offset); assert.equal(range.byte_width, field.byte_width);
      assert.equal(range.offset, String(probe.offset)); assert.equal(range.hex, probe.hex);
      const bytes = [...Buffer.from(range.hex, "hex")];
      if (layout.endianness === "little") bytes.reverse();
      const unsigned = bytes.reduce((value, byte) => (value << 8n) | BigInt(byte), 0n);
      const value = field.scalar.signedness === "signed" ? BigInt.asIntN(field.scalar.bit_width, unsigned) : unsigned;
      assert.equal(value, values[range.field]); assert.equal(value.toString(), probe.value);
    }
  }
  assert.equal(views[1].observation.record.payload.process_address, undefined);
  assert.equal(views[2].observation.record.payload.process_address.space, "process_virtual");
});

test("all native samples keep their original layout and build when a reordered run becomes current", async () => {
  const before = await evidence("baseline"), after = await evidence("reordered"), store = new ObservationStore();
  await ingest(store, after); await ingest(store, before);
  assert.notEqual(before.records[0].build.fingerprint, after.records[0].build.fingerprint);
  assert.equal(store.select(current(after.records[0])).run.runId, after.records[0].run_id);
  const query = { ...current(after.records[0]), runId: before.records[0].run_id };
  assert.equal(store.select(query).run, null);
  const historical = store.select({ ...query, includeHistorical: true }).records;
  assert.deepEqual(plain(historical.map(view => view.observation.record)), before.records);
  for (const view of historical) {
    assert.equal(view.freshness, "historical"); assert.deepEqual(view.staleReasons, ["build_changed"]);
    assert.deepEqual(view.binding, { state: "unbound" });
  }
});

test("an actual capture cannot be attached to another native build or imported without its layout", async () => {
  const before = await evidence("baseline"), after = await evidence("reordered"), store = new ObservationStore();
  const reject = action => assert.throws(action, error => error instanceof ObservationError);
  reject(() => store.appendJson(JSON.stringify(before.records[1])));
  assert.equal(store.stats.records, 0);
  store.appendJson(JSON.stringify(after.records[0]));
  const mismatched = structuredClone(before.records[1]);
  mismatched.run_id = after.records[0].run_id;
  reject(() => store.appendJson(JSON.stringify(mismatched)));
  assert.equal(store.stats.records, 1);
});
