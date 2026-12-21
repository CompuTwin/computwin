import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import test from "node:test";
import { ObservationStore } from "../../../packages/core/build/index.js";
import { append, current, fails, fixture, pair, sha } from "./helpers.mjs";

test("store owns frozen records with exact JSON byte hashes and no input mutation", () => {
  const store = new ObservationStore(), [layout, sample] = pair();
  const raw = " " + JSON.stringify(layout);
  const first = store.appendJson(raw);
  append(store, sample);
  assert.equal(first.jsonBytes, Buffer.byteLength(raw));
  assert.equal(first.jsonSha256, "sha256:" + createHash("sha256").update(raw).digest("hex"));
  layout.payload.fields[0].name = "changed";
  assert.equal(first.record.payload.fields[0].name, "tag");
  assert.throws(() => { first.record.payload.fields[0].name = "changed"; }, TypeError);
  const selection = store.select(current(sample));
  assert.equal(selection.records.length, 2);
  assert.throws(() => { selection.records.pop(); }, TypeError);
  assert.throws(() => { selection.current.source.sha256 = sha("9"); }, TypeError);
  assert.equal(selection.records[1].observation.record.payload.ranges[1].hex, "78563412");
  assert.equal(selection.records[1].freshness, "current");
  assert.deepEqual(selection.records[1].binding, { state: "unbound" });
});

test("sample must reference an earlier layout in exactly its own run and source", () => {
  const store = new ObservationStore(), [layout, sample] = pair();
  fails("MISSING_LAYOUT", () => append(store, sample));
  assert.deepEqual(store.stats, { runs: 0, records: 0, retainedBytes: 0 });
  append(store, layout);
  for (const change of [r => { r.run_id = "other"; }, r => { r.payload.layout_id = "other"; }, r => { r.subject.source_uri = "file:///other.c"; }, r => { r.subject.source_sha256 = sha("9"); }]) {
    const wrong = structuredClone(sample); change(wrong);
    fails("MISSING_LAYOUT", () => append(store, wrong));
    assert.equal(store.stats.records, 1);
  }
  append(store, sample);
});

test("capturing padding or an unknown member leaves sequence and stored bytes unchanged", () => {
  const store = new ObservationStore(), [layout, sample] = pair(); append(store, layout);
  const stats = store.stats;
  for (const change of [r => { r.payload.ranges[0].offset = "1"; }, r => { r.payload.ranges[0].field = "missing"; }]) {
    const invalid = structuredClone(sample); change(invalid);
    fails("INVALID_RECORD", () => append(store, invalid));
    assert.deepEqual(store.stats, stats);
    assert.equal(store.listRuns()[0].lastSequence, "1");
  }
  append(store, sample);
});

test("sequences strictly increase per run across interleaved imports with exact 64-bit values", () => {
  const store = new ObservationStore(), [layout, sample] = pair(), [other, otherSample] = pair("other");
  layout.sequence = "9007199254740992"; sample.sequence = "9007199254740993";
  append(store, layout); append(store, other); append(store, sample); append(store, otherSample);
  fails("SEQUENCE_ORDER", () => append(store, sample));
  sample.sequence = "9007199254740991";
  fails("SEQUENCE_ORDER", () => append(store, sample));
  sample.sequence = "18446744073709551615";
  append(store, sample);
  sample.sequence = "18446744073709551616";
  fails("INVALID_RECORD", () => append(store, sample));
  assert.equal(store.select(current(layout, { runId: "run" })).run.lastSequence, "18446744073709551615");
});

test("run identity ignores JSON property order but detects changed build and process facts", () => {
  const store = new ObservationStore(), [layout, sample] = pair(); append(store, layout);
  sample.build = { target_triple: sample.build.target_triple, compiler: sample.build.compiler, fingerprint: sample.build.fingerprint };
  append(store, sample);
  for (const change of [r => { r.build.compiler = "another"; }, r => { r.build.fingerprint = sha("9"); }, r => { r.adapter.version = "changed"; }, r => { r.process.pid += 1; }, r => { r.process.host_observation_id = "new"; }, r => { r.machine_fingerprint = sha("4"); }]) {
    const wrong = structuredClone(sample); wrong.sequence = "3"; change(wrong);
    fails("RUN_IDENTITY_MISMATCH", () => append(store, wrong));
    assert.equal(store.stats.records, 2);
  }
});

test("a layout identity is immutable, while other layouts and source files share a run", () => {
  const store = new ObservationStore(), [layout, sample] = pair(); append(store, layout); append(store, sample);
  const repeated = structuredClone(layout); repeated.sequence = "3";
  fails("LAYOUT_REDEFINED", () => append(store, repeated));
  repeated.payload.layout_id = "AnotherPacket";
  append(store, repeated);
  const other = structuredClone(layout); other.sequence = "4"; other.subject.source_uri = "file:///other.c";
  append(store, other);
  assert.equal(store.listRuns().length, 1);
  assert.equal(store.listRuns()[0].subjects.length, 2);
  assert.equal(store.select(current(other)).records.length, 1);
  assert.equal(store.select(current(layout)).records.length, 3);
});

test("source and header revisions cannot change inside a run", () => {
  const store = new ObservationStore(), [layout] = pair(); append(store, layout);
  const wrong = structuredClone(layout); wrong.sequence = "2"; wrong.payload.layout_id = "another";
  wrong.subject.source_sha256 = sha("9");
  fails("SOURCE_REVISION_MISMATCH", () => append(store, wrong));
  wrong.subject.source_sha256 = layout.subject.source_sha256;
  wrong.payload.fields[0].source_ref.sha256 = sha("9");
  fails("SOURCE_REVISION_MISMATCH", () => append(store, wrong));
  assert.equal(store.stats.records, 1);
});

test("storage resource limits reject oversized records and full capacity without mutating state", () => {
  const [layout, sample] = pair(), raw = JSON.stringify(layout), bytes = Buffer.byteLength(raw);
  for (const limits of [{ maxRecords: 1 }, { maxRetainedBytes: bytes }, { maxRuns: 1 }]) {
    const store = new ObservationStore(limits); append(store, layout);
    const before = store.stats;
    if (limits.maxRuns) { const [other] = pair("other"); fails("STORE_FULL", () => append(store, other)); }
    else fails("STORE_FULL", () => append(store, sample));
    assert.deepEqual(store.stats, before);
  }
  const exact = new ObservationStore({ maxRecordBytes: bytes });
  exact.appendJson(raw);
  fails("RECORD_TOO_LARGE", () => new ObservationStore({ maxRecordBytes: bytes - 1 }).appendJson(raw));
});

test("limits reject invalid settings and remain immutable after construction", () => {
  for (const limits of [null, [], { maxRecords: null }, { maxRecords: 0 }, { maxRuns: 1.5 }, { maxRecordBytes: 262145 }, { maxRetainedBytes: Infinity }, { typo: 2 }]) fails("INVALID_OPTIONS", () => new ObservationStore(limits));
  let getterCalls = 0;
  fails("INVALID_OPTIONS", () => new ObservationStore({ get maxRecords() { getterCalls += 1; return 1; } }));
  assert.equal(getterCalls, 0);
  const limits = { maxRecords: 1 }, store = new ObservationStore(limits); limits.maxRecords = 5;
  assert.equal(store.limits.maxRecords, 1);
  assert.throws(() => { store.limits = { maxRecords: 100000 }; }, TypeError);
  assert.throws(() => { store.limits.maxRecords = 5; }, TypeError);
});

test("source, header/build and machine changes require explicit historical selection", () => {
  const store = new ObservationStore(), [layout, sample] = pair(); layout.machine_fingerprint = sample.machine_fingerprint = sha("4");
  append(store, layout); append(store, sample);
  for (const [extra, expected] of [
    [{ source: { uri: layout.subject.source_uri, sha256: sha("9") } }, "source_changed"],
    [{ buildFingerprint: sha("9") }, "build_changed"],
    [{ buildFingerprint: null }, "build_unknown"],
    [{ machineFingerprint: sha("9") }, "machine_changed"],
    [{ machineFingerprint: null }, "machine_changed"],
  ]) {
    const input = current(layout, extra);
    assert.equal(store.select(input).run, null);
    assert.equal(store.select({ ...input, runId: "run" }).records.length, 0);
    const history = store.select({ ...input, includeHistorical: true });
    assert.equal(history.run.runId, "run");
    for (const item of history.records) { assert.equal(item.freshness, "historical"); assert.deepEqual(item.staleReasons, [expected]); }
  }
  assert.equal(store.select(current(layout)).records[0].freshness, "current");
});

test("unbound logical observations stay unbound across selected machine changes", () => {
  const store = new ObservationStore(), [layout] = pair(); append(store, layout);
  for (const machineFingerprint of [null, sha("4"), sha("9")]) {
    const selected = store.select(current(layout, { machineFingerprint }));
    assert.equal(selected.records[0].freshness, "current");
    assert.equal(selected.records[0].binding.state, "unbound");
    assert.equal(selected.records[0].observation.record.machine_fingerprint, null);
  }
});

test("latest selection uses recorded run start, prefers matching revisions, and supports explicit history", () => {
  const store = new ObservationStore(), [recent] = pair("recent"), [old] = pair("old"), [changed] = pair("new-source");
  old.timestamp = "2025-01-01T00:00:00.000Z";
  changed.timestamp = "2027-01-01T00:00:00.000Z"; changed.subject.source_sha256 = sha("9");
  append(store, recent); append(store, old); append(store, changed);
  assert.deepEqual(store.listRuns().map(r => r.runId), ["new-source", "recent", "old"]);
  assert.equal(store.select(current(recent)).run.runId, "recent");
  assert.equal(store.select(current(recent, { includeHistorical: true })).run.runId, "recent");
  assert.equal(store.select(current(recent, { runId: "new-source", includeHistorical: true })).records[0].freshness, "historical");
  assert.equal(store.select(current(recent, { runId: "old" })).run.runId, "old");
  assert.equal(store.select(current(recent, { source: { uri: "file:///absent.c", sha256: sha("1") }, includeHistorical: true })).run, null);
  const [tie] = pair("tie"); append(store, tie);
  assert.equal(store.select(current(recent)).run.runId, "tie");
});

test("declared associations and producer hardware assertions never become verified observations", () => {
  const store = new ObservationStore(), declared = fixture("declared-association"), assertion = fixture("asserted-runtime-binding");
  declared.run_id = "declared"; assertion.run_id = "assertion";
  append(store, declared); append(store, assertion);
  assert.deepEqual(store.select(current(declared, { runId: declared.run_id })).records[0].binding, { state: "declared", bindingId: "packet-role" });
  const binding = store.select(current(assertion)).records[0].binding;
  assert.equal(binding.state, "unverified");
  assert.equal(binding.assertion.evidence_ref.uri, "file:///synthetic/evidence.json");
  assert.throws(() => { binding.assertion.entity.path = "guessed"; }, TypeError);
});

test("retention deletion frees capacity without mutating existing selections or permitting dangling samples", () => {
  const store = new ObservationStore({ maxRuns: 1 }), [layout, sample] = pair(); append(store, layout); append(store, sample);
  const before = store.select(current(layout));
  assert.equal(store.deleteRun("run"), true);
  assert.equal(store.deleteRun("run"), false);
  assert.deepEqual(store.stats, { runs: 0, records: 0, retainedBytes: 0 });
  assert.equal(before.records.length, 2);
  fails("MISSING_LAYOUT", () => append(store, sample));
  const [other] = pair("new"); append(store, other);
  assert.equal(store.listRuns()[0].runId, "new");
});

test("invalid raw records and invalid current-state values cannot manufacture stored/current observations", () => {
  const store = new ObservationStore(), [layout] = pair();
  for (const raw of ["", "{}", '{"version":1,"version":1}', JSON.stringify({ ...layout, version: 2 })]) fails("INVALID_RECORD", () => store.appendJson(raw));
  fails("INVALID_UTF8", () => store.appendJson(JSON.stringify(layout).replace("Packet", "\ud800")));
  assert.equal(store.stats.records, 0); append(store, layout);
  assert.throws(() => store.select(current(layout, { buildFingerprint: "not-a-hash" })));
  fails("INVALID_OPTIONS", () => store.select(current(layout, { includeHistorical: null })));
});
