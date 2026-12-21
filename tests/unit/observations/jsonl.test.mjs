import assert from "node:assert/strict";
import test from "node:test";
import { ObservationJsonlReader, ObservationStore } from "../../../packages/core/build/index.js";
import { current, fails, line, pair } from "./helpers.mjs";

test("one-byte chunks preserve UTF-8 characters and commit only complete lines", () => {
  const store = new ObservationStore(), reader = new ObservationJsonlReader(store), [layout, sample] = pair();
  layout.subject.label = "Packet 😀 café"; sample.subject.label = "capture 😀";
  const first = line(layout);
  for (const byte of first.subarray(0, -1)) reader.append(Uint8Array.of(byte));
  assert.equal(store.stats.records, 0);
  assert.equal(reader.status.pendingBytes, first.length - 1);
  reader.append(Uint8Array.of(10));
  assert.equal(store.stats.records, 1);
  const second = line(sample);
  for (const byte of second) reader.append(Uint8Array.of(byte));
  assert.equal(store.select(current(sample)).records[1].observation.record.subject.label, "capture 😀");
  assert.deepEqual(reader.finish(), { state: "finished", inputBytes: first.length + second.length, records: 2, pendingBytes: 0 });
});

test("every possible two-part split gives the same two stored observations", () => {
  const [layout, sample] = pair();
  const bytes = Buffer.concat([line(layout), line(sample)]);
  for (let split = 0; split <= bytes.length; split += 1) {
    const store = new ObservationStore(), reader = new ObservationJsonlReader(store);
    reader.append(bytes.subarray(0, split)); reader.append(bytes.subarray(split)); reader.finish();
    assert.equal(store.stats.records, 2, `split ${split}`);
    assert.equal(reader.status.pendingBytes, 0, `split ${split}`);
  }
});

test("CRLF and explicit final EOF are supported without guessing completion during a tail", () => {
  const store = new ObservationStore(), reader = new ObservationJsonlReader(store), [layout, sample] = pair();
  reader.append(Buffer.from(JSON.stringify(layout) + "\r\n"));
  reader.append(Buffer.from(JSON.stringify(sample)));
  assert.equal(store.stats.records, 1);
  assert.ok(reader.status.pendingBytes > 0);
  reader.finish();
  assert.equal(store.stats.records, 2);
  assert.equal(reader.finish().state, "finished");
  fails("READER_FINISHED", () => reader.append(Buffer.alloc(0)));
});

test("malformed completed records terminate ingestion after the valid committed prefix", () => {
  for (const bad of ["\n", " \r\n", "{}\n", '{"version":1,}\n', '{"version":1,"version":1}\n']) {
    const store = new ObservationStore(), reader = new ObservationJsonlReader(store), [layout, sample] = pair();
    fails("INVALID_RECORD", () => reader.append(Buffer.concat([line(layout), Buffer.from(bad), line(sample)])));
    assert.equal(store.stats.records, 1);
    assert.equal(reader.status.state, "failed");
    fails("INVALID_RECORD", () => reader.append(line(sample)));
    fails("INVALID_RECORD", () => reader.finish());
    assert.equal(store.stats.records, 1);
  }
});

test("incomplete final JSON is buffered until explicit EOF, then rejected", () => {
  const store = new ObservationStore(), reader = new ObservationJsonlReader(store), [layout] = pair();
  reader.append(line(layout)); reader.append(Buffer.from('{"version":1,'));
  assert.equal(reader.status.state, "open");
  fails("INVALID_RECORD", () => reader.finish());
  assert.equal(store.stats.records, 1);
});

test("invalid UTF-8 and BOM records cannot be silently normalized", () => {
  for (const bytes of [Buffer.from([0xff, 10]), Buffer.from([0xc0, 0xaf, 10]), Buffer.from([0xed, 0xa0, 0x80, 10])]) {
    const store = new ObservationStore(), reader = new ObservationJsonlReader(store);
    fails("INVALID_UTF8", () => reader.append(bytes));
    assert.equal(store.stats.records, 0);
  }
  const reader = new ObservationJsonlReader(new ObservationStore()); reader.append(Buffer.from([0xf0, 0x9f]));
  assert.equal(reader.status.pendingBytes, 2);
  fails("INVALID_UTF8", () => reader.finish());
  const [layout] = pair();
  fails("INVALID_RECORD", () => new ObservationJsonlReader(new ObservationStore()).append(Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), line(layout)])));
});

test("pending input is copied so caller buffer reuse cannot change the observation", () => {
  const store = new ObservationStore(), reader = new ObservationJsonlReader(store), [layout] = pair();
  const bytes = line(layout); reader.append(bytes.subarray(0, -1)); bytes.fill(0);
  reader.append(Buffer.from("\n"));
  assert.equal(store.select(current(layout)).records[0].observation.record.payload.struct_name, "Packet");
});

test("record resource limits enforce exact maxRecordBytes and bound pre-newline buffering", () => {
  const [layout] = pair(); layout.subject.label = "😀";
  const bytes = line(layout), exact = bytes.length - 1;
  const good = new ObservationJsonlReader(new ObservationStore({ maxRecordBytes: exact })); good.append(bytes); good.finish();
  assert.equal(good.status.records, 1);
  const store = new ObservationStore({ maxRecordBytes: exact - 1 }), reader = new ObservationJsonlReader(store);
  fails("RECORD_TOO_LARGE", () => reader.append(bytes.subarray(0, exact)));
  assert.equal(store.stats.records, 0);
  assert.equal(reader.status.state, "failed");
});

test("stream and chunk resource limits reject oversized chunks and streams", () => {
  const [layout] = pair(), bytes = line(layout);
  const store = new ObservationStore(), exact = new ObservationJsonlReader(store, { maxStreamBytes: bytes.length });
  exact.append(bytes);
  fails("STREAM_TOO_LARGE", () => exact.append(Buffer.from(" ")));
  assert.equal(store.stats.records, 1);
  const small = new ObservationJsonlReader(new ObservationStore(), { maxChunkBytes: 2 });
  fails("STREAM_TOO_LARGE", () => small.append(Buffer.from("   ")));
  assert.equal(small.status.inputBytes, 0);
  fails("INVALID_CHUNK", () => new ObservationJsonlReader(new ObservationStore()).append("text"));
});

test("record resource limits stop ingestion after the valid prefix when store capacity fills", () => {
  const store = new ObservationStore({ maxRecords: 1 }), reader = new ObservationJsonlReader(store), [layout, sample] = pair();
  fails("STORE_FULL", () => reader.append(Buffer.concat([line(layout), line(sample)])));
  assert.equal(reader.status.records, 1);
  assert.equal(store.listRuns()[0].lastSequence, "1");
});

test("reader limits and status are immutable and empty streams finish without invented records", () => {
  const reader = new ObservationJsonlReader(new ObservationStore());
  assert.throws(() => { reader.limits = {}; }, TypeError);
  assert.throws(() => { reader.status.pendingBytes = 10; }, TypeError);
  assert.equal(reader.finish().records, 0);
  for (const limits of [null, [], { maxChunkBytes: 0 }, { maxStreamBytes: Infinity }, { unknown: 1 }]) fails("INVALID_OPTIONS", () => new ObservationJsonlReader(new ObservationStore(), limits));
});
