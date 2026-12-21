import assert from "node:assert/strict";
import test from "node:test";
import { createNativeLayoutView } from "../../../packages/extension/build/nativeLayout/layout.js";
import { renderObservationHistory } from "../../../packages/extension/build/nativeLayout/report.js";
import { ObservationStore } from "../../../packages/core/build/index.js";
import { pair, sha } from "../observations/helpers.mjs";

const fields = view => view.segments.filter(part => part.kind === "field");

test("known little-endian fields and padding have independent exact display expectations", () => {
  const [layout, sample] = pair(), view = createNativeLayoutView(layout, sample);
  assert.deepEqual(view.segments, [
    { kind: "field", offset: "0", byteWidth: "1", name: "tag", scalar: "u8", bytes: ["07"], coverage: "complete", decimal: "7" },
    { kind: "padding", offset: "1", byteWidth: "3" },
    { kind: "field", offset: "4", byteWidth: "4", name: "count", scalar: "u32", bytes: ["78", "56", "34", "12"], coverage: "complete", decimal: "305419896" },
    { kind: "field", offset: "8", byteWidth: "2", name: "flags", scalar: "u16", bytes: ["cd", "ab"], coverage: "complete", decimal: "43981" },
    { kind: "padding", offset: "10", byteWidth: "2" },
  ]);
  assert.equal(view.capturedBytes, "7");
  assert.equal(view.sample.payload.process_address.hex, "0x7ffe1234");
});

test("partial and absent fields keep unknown bytes and cannot acquire a decoded value", () => {
  const [layout, sample] = pair();
  sample.payload.ranges = [{ field: "count", offset: "5", byte_width: "2", hex: "5634" }];
  const view = createNativeLayoutView(layout, sample), [tag, count, flags] = fields(view);
  assert.deepEqual(count.bytes, [null, "56", "34", null]);
  assert.equal(count.coverage, "partial"); assert.equal(count.decimal, null);
  assert.deepEqual(tag.bytes, [null]); assert.deepEqual(flags.bytes, [null, null]);
  assert.equal(tag.coverage, "unavailable"); assert.equal(flags.decimal, null);
  assert.equal(view.capturedBytes, "2");
  const layoutOnly = createNativeLayoutView(layout);
  assert.equal(layoutOnly.sample, null); assert.equal(layoutOnly.capturedBytes, "0");
  assert.ok(fields(layoutOnly).every(field => field.coverage === "unavailable" && field.decimal === null));
});

test("both byte orders decode every exact integer width without JavaScript number rounding", () => {
  const cases = [
    [8, "signed", "80", "80", "-128"], [8, "unsigned", "ff", "ff", "255"],
    [16, "signed", "0080", "8000", "-32768"], [16, "unsigned", "ffff", "ffff", "65535"],
    [32, "signed", "00000080", "80000000", "-2147483648"], [32, "unsigned", "ffffffff", "ffffffff", "4294967295"],
    [64, "signed", "0000000000000080", "8000000000000000", "-9223372036854775808"],
    [64, "unsigned", "ffffffffffffffff", "ffffffffffffffff", "18446744073709551615"],
    [64, "signed", "ffffffffffffff7f", "7fffffffffffffff", "9223372036854775807"],
    [64, "unsigned", "0100000000002000", "0020000000000001", "9007199254740993"],
    [16, "signed", "2efb", "fb2e", "-1234"], [16, "signed", "0000", "0000", "0"],
  ];
  for (const [bits, signedness, little, big, expected] of cases) {
    for (const [endianness, hex] of [["little", little], ["big", big]]) {
      const [layout, sample] = pair();
      layout.payload = { ...layout.payload, byte_size: String(bits / 8), alignment: "1", endianness,
        fields: [{ name: "value", offset: "0", byte_width: String(bits / 8), scalar: { kind: "integer", signedness, bit_width: bits } }] };
      sample.payload.ranges = [{ field: "value", offset: "0", byte_width: String(bits / 8), hex }];
      assert.equal(fields(createNativeLayoutView(layout, sample))[0].decimal, expected, `${endianness} ${signedness} ${bits}`);
    }
  }
});

test("partial registration and huge exact offsets do not invent padding or allocate struct-sized storage", () => {
  const [layout, sample] = pair();
  layout.payload = { ...layout.payload, byte_size: "18446744073709551615", alignment: "1", field_coverage: "partial",
    fields: [{ name: "last", offset: "18446744073709551607", byte_width: "8", scalar: { kind: "integer", signedness: "unsigned", bit_width: 64 } }] };
  sample.payload.ranges = [{ field: "last", offset: "18446744073709551607", byte_width: "8", hex: "ffffffffffffffff" }];
  const view = createNativeLayoutView(layout, sample);
  assert.equal(view.segments.length, 2);
  assert.deepEqual(view.segments[0], { kind: "unregistered", offset: "0", byteWidth: "18446744073709551607" });
  assert.equal(view.segments[1].decimal, "18446744073709551615");
  assert.equal(view.segments[1].bytes.length, 8);
});

test("mismatched run, build, source, process, adapter, machine and layout fail before projection", () => {
  const [layout, sample] = pair();
  const mutations = [
    item => { item.run_id = "another"; }, item => { item.sequence = layout.sequence; },
    item => { item.build.fingerprint = sha("4"); }, item => { item.build.compiler = "other compiler"; },
    item => { item.subject.source_uri = "file:///elsewhere.c"; }, item => { item.subject.source_sha256 = sha("5"); },
    item => { item.process.pid++; }, item => { item.adapter.version = "2"; },
    item => { item.machine_fingerprint = sha("6"); }, item => { item.payload.layout_id = "different"; },
    item => { item.payload.ranges[0].offset = "1"; }, item => { item.payload.ranges[0].field = "unknown"; },
  ];
  for (const mutate of mutations) {
    const invalid = structuredClone(sample); mutate(invalid);
    assert.throws(() => createNativeLayoutView(layout, invalid));
  }
  assert.throws(() => createNativeLayoutView(sample));
  assert.throws(() => createNativeLayoutView(layout, layout));
});

test("projection owns frozen copies without changing caller records", () => {
  const [layout, sample] = pair(), original = structuredClone([layout, sample]);
  const view = createNativeLayoutView(layout, sample);
  assert.deepEqual([layout, sample], original);
  layout.payload.fields[0].name = "mutated"; sample.payload.ranges[0].hex = "00";
  assert.equal(view.segments[0].name, "tag"); assert.equal(view.segments[0].bytes[0], "07");
  assert.throws(() => { view.segments[0].bytes[0] = "00"; }, TypeError);
  assert.throws(() => { view.sample.subject.source_sha256 = sha("7"); }, TypeError);
});

test("history reports preserve provenance and distinguish declared/unbound placement and unavailable bytes", () => {
  const [layout, sample] = pair(), store = new ObservationStore();
  layout.subject.binding_id = sample.subject.binding_id = "declared-worker";
  sample.payload.ranges = [{ field: "count", offset: "5", byte_width: "2", hex: "5634" }];
  store.appendJson(JSON.stringify(layout)); store.appendJson(JSON.stringify(sample));
  const text = renderObservationHistory(store, sample.run_id, sample.subject.source_uri, sample.sequence);
  for (const expected of ["Historical capture — current source, build and machine are not verified.",
    "Hardware binding: declared \"declared-worker\"; runtime placement not observed",
    "0 | 1 | tag (u8) | ?? | unavailable", "1 | 3 | padding | unavailable | unavailable",
    "4 | 4 | count (u32) | ?? 56 34 ?? | unavailable", sample.subject.source_sha256,
    sample.build.fingerprint, "Process virtual address at capture: 0x7ffe1234"]) assert.ok(text.includes(expected), expected);
  assert.ok(!text.includes("305419896"));
  assert.throws(() => renderObservationHistory(store, "missing", sample.subject.source_uri, "2"));
  assert.throws(() => renderObservationHistory(store, sample.run_id, sample.subject.source_uri, "99"));
  store.deleteRun(sample.run_id);
  assert.ok(text.includes("declared-worker"), "existing report is an immutable string snapshot");
});
