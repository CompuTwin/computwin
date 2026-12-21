import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { ContractError, decodeContract, validateContract } from "../../../packages/contracts/build/index.js";

const base = "https://computwin.invalid/contracts/memdev/observations/v1/";
const envelopeRef = base + "envelope.schema.json";
const cases = JSON.parse(readFileSync(new URL("../../../contracts/memdev/observations-v1/fixtures/cases.json", import.meta.url), "utf8"));
const fixture = id => structuredClone(cases.find(item => item.id === id).value);
const failsAt = (stage, action) => assert.throws(action, error => error instanceof ContractError && error.stage === stage);

test("production decoder agrees with the independent C observation corpus and failure layers", () => {
  for (const item of cases) {
    const decode = () => decodeContract(base + item.schema, item.json ?? JSON.stringify(item.value), item.context);
    if (item.valid) assert.doesNotThrow(decode, item.id);
    else assert.throws(decode, error => error instanceof ContractError && error.stage === item.failure_stage, item.id);
  }
  assert.equal(cases.length, 108, "review observation corpus changes");
  assert.equal(cases.filter(item => item.valid).length, 21);
});

test("observation envelope version 1 is read and any other version is rejected", () => {
  const layout = fixture("unbound-layout");
  assert.equal(validateContract(envelopeRef, layout).version, 1);
  for (const version of [0, 2, 7]) failsAt("schema", () => validateContract(envelopeRef, { ...layout, version }));
});

test("field boundary arithmetic distinguishes adjacent offsets beyond binary64 precision", () => {
  const layout = fixture("unbound-layout"), sample = fixture("matched-capture");
  layout.payload = {
    ...layout.payload, byte_size: "9007199254740994", alignment: "1", field_coverage: "partial",
    fields: [{ name: "tag", offset: "9007199254740993", byte_width: "1", scalar: { kind: "integer", signedness: "unsigned", bit_width: 8 } }],
  };
  sample.payload.ranges = [{ field: "tag", offset: "9007199254740993", byte_width: "1", hex: "ff" }];
  const context = { observationLayout: layout };
  assert.doesNotThrow(() => validateContract(envelopeRef, sample, context));
  sample.payload.ranges[0].offset = "9007199254740992";
  failsAt("semantic", () => validateContract(envelopeRef, sample, context));
  sample.payload.ranges[0].offset = "9007199254740994";
  failsAt("semantic", () => validateContract(envelopeRef, sample, context));
});

test("sequence comparisons retain every bit beyond the safe JSON integer range", () => {
  const layout = fixture("unbound-layout"), sample = fixture("matched-capture");
  layout.sequence = "9007199254740992";
  sample.sequence = "9007199254740993";
  assert.doesNotThrow(() => validateContract(envelopeRef, sample, { observationLayout: layout }));
  sample.sequence = layout.sequence;
  failsAt("semantic", () => validateContract(envelopeRef, sample, { observationLayout: layout }));
});

test("standalone sample bounds account for the total bytes of all ranges", () => {
  const sample = fixture("sample-payload");
  sample.ranges = [
    { field: "a", offset: "0", byte_width: "32768", hex: "aa".repeat(32768) },
    { field: "b", offset: "32768", byte_width: "32768", hex: "bb".repeat(32768) },
  ];
  // Self-contained limits only; these ranges would not match the Packet layout.
  assert.doesNotThrow(() => validateContract(base + "c-field-bytes.schema.json", sample));
  sample.ranges[1].byte_width = "32769";
  sample.ranges[1].hex += "bb";
  failsAt("semantic", () => validateContract(base + "c-field-bytes.schema.json", sample));
});

test("record size and depth are bounded before schema and layout work", () => {
  const raw = JSON.stringify(fixture("unbound-layout"));
  const bytes = Buffer.byteLength(raw);
  assert.doesNotThrow(() => decodeContract(envelopeRef, raw, { maxBytes: bytes }));
  failsAt("decode", () => decodeContract(envelopeRef, raw, { maxBytes: bytes - 1 }));
  failsAt("decode", () => decodeContract(envelopeRef, raw, { maxDepth: 2 }));
});

test("named field and range schemas keep their semantic checks", () => {
  const member = fixture("layout-payload").fields[1];
  const range = fixture("sample-payload").ranges[1];
  assert.doesNotThrow(() => validateContract(base + "c-layout.schema.json#/$defs/Field", member));
  assert.doesNotThrow(() => validateContract(base + "c-field-bytes.schema.json#/$defs/Range", range));
  member.byte_width = "3";
  range.byte_width = "3";
  failsAt("semantic", () => validateContract(base + "c-layout.schema.json#/$defs/Field", member));
  failsAt("semantic", () => validateContract(base + "c-field-bytes.schema.json#/$defs/Range", range));
});

test("layout context is rejected by unrelated machine and application contracts", () => {
  const context = { observationLayout: fixture("unbound-layout") };
  for (const reference of [
    "https://computwin.invalid/contracts/development/v1/common.schema.json#/$defs/Identifier",
    "https://computwin.invalid/contracts/memdev/v1/common.schema.json#/$defs/Identifier",
  ]) failsAt("context", () => validateContract(reference, "name", context));
});

test("decoding detaches inputs and neither interprets scalar bytes nor verifies external evidence", () => {
  const layout = fixture("unbound-layout"), input = fixture("matched-capture");
  const before = structuredClone({ layout, input });
  const decoded = validateContract(envelopeRef, input, { observationLayout: layout });
  assert.deepEqual({ layout, input }, before);
  input.payload.ranges[0].hex = "ff";
  assert.equal(decoded.payload.ranges[0].hex, "07");
  assert.equal(decoded.payload.ranges[0].value, undefined);
  const assertion = validateContract(envelopeRef, fixture("asserted-runtime-binding"));
  assert.equal(assertion.runtime_binding.evidence_kind, "synthetic-independent-test-method");
  assert.equal(assertion.runtime_binding.verified, undefined);
  assert.equal(assertion.runtime_binding.evidence_ref.uri, "file:///synthetic/evidence.json");
});

test("invalid parsed values and layout getters cannot execute during serialization", () => {
  let calls = 0;
  const sample = fixture("matched-capture"), layout = fixture("unbound-layout");
  Object.defineProperty(layout.payload, "fields", { get() { calls += 1; return []; }, enumerable: true });
  failsAt("context", () => validateContract(envelopeRef, sample, { observationLayout: layout }));
  Object.defineProperty(sample.payload, "ranges", { get() { calls += 1; return []; }, enumerable: true });
  failsAt("decode", () => validateContract(envelopeRef, sample));
  assert.equal(calls, 0);
});

test("identifier rules use ECMAScript whitespace and code point lengths", () => {
  const reference = base + "common.schema.json#/$defs/Identifier";
  for (const value of ["\u001c", "\u0085", "😀".repeat(256)]) assert.doesNotThrow(() => validateContract(reference, value));
  for (const value of ["\ufeff", "\u2000", "😀".repeat(257)]) failsAt("schema", () => validateContract(reference, value));
});
