import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { ContractError, decodeContract, validateContract } from "../../../packages/contracts/build/index.js";

const base = "https://computwin.invalid/contracts/memdev/observations/v1/";
const response = base + "get-observations.response.schema.json", request = base + "get-observations.request.schema.json";
const cases = JSON.parse(readFileSync(new URL("../../../contracts/memdev/observations-v1/fixtures/tool-cases.json", import.meta.url), "utf8"));
const fixture = id => structuredClone(cases.find(item => item.id === id).value);
const fails = (stage, action) => assert.throws(action, error => error instanceof ContractError && error.stage === stage);

test("observation tool decoder agrees with independently authored pages and failure layers", () => {
  for (const item of cases) {
    const decode = () => decodeContract(base + item.schema, JSON.stringify(item.value), item.context);
    if (item.valid) assert.doesNotThrow(decode, item.id);
    else assert.throws(decode, error => error instanceof ContractError && error.stage === item.failure_stage, item.id);
  }
  assert.equal(cases.length, 66); assert.equal(cases.filter(item => item.valid).length, 19);
});

test("observation tool contract_version 1 is accepted and any other version is rejected", () => {
  const accepted = decodeContract(request, '{"contract_version":1,"source_uri":"file:///a.c"}');
  assert.equal(accepted.contract_version, 1);
  for (const version of [0, 2, 7]) fails("schema", () => decodeContract(request, `{"contract_version":${version},"source_uri":"file:///a.c"}`));
});

test("unavailable collection is independent of retained data and original binding assertions", () => {
  for (const id of ["tool-collector-unavailable", "tool-history-with-unavailable-collector", "tool-unverified-runtime-binding"]) {
    const input = fixture(id), value = validateContract(response, input);
    assert.deepEqual(JSON.parse(JSON.stringify(value)), input); assert.notEqual(value, input);
  }
  const value = fixture("tool-unverified-runtime-binding"); value.items[1].binding.assertion.evidence_ref.record_id = "different-evidence";
  fails("semantic", () => validateContract(response, value));
});

test("response decoding measures complete UTF-8 bytes and honors stricter caller budgets", () => {
  const value = fixture("tool-current-page"); value.future_text = "🧪".repeat(70000);
  const wire = JSON.stringify(value);
  assert.ok(Buffer.byteLength(wire) > 262144); assert.doesNotThrow(() => decodeContract(response, wire));
  fails("decode", () => decodeContract(response, wire, { maxBytes: Buffer.byteLength(wire) - 1 }));
  value.limits.max_payload_bytes = 262144;
  fails("semantic", () => validateContract(response, value));
  value.future_text = "a".repeat(1048576);
  fails("decode", () => validateContract(response, value, { maxBytes: 2097152 }));
});

test("request hard bounds and duplicate members cannot be relaxed by a caller", () => {
  const value = fixture("tool-request-minimal"); value.source_uri += "a".repeat(16384);
  fails("decode", () => validateContract(request, value, { maxBytes: 1048576 }));
  fails("decode", () => decodeContract(request, '{"contract_version":1,"contract_version":1,"source_uri":"file:///a.c"}'));
});

test("named page, view, limits and selection definitions preserve their invariants", () => {
  const value = fixture("tool-current-page");
  for (const [name, item] of [["Page", value.page], ["View", value.layout], ["Limits", value.limits], ["Context", value.context]]) {
    assert.doesNotThrow(() => validateContract(response + "#/$defs/" + name, item));
  }
  value.page.next_cursor = "false-continuation"; fails("semantic", () => validateContract(response + "#/$defs/Page", value.page));
  value.layout.record.payload.fields[0].byte_width = "2"; fails("semantic", () => validateContract(response + "#/$defs/View", value.layout));
  value.limits.default_page_size = 64; value.limits.max_page_size = 16; fails("semantic", () => validateContract(response + "#/$defs/Limits", value.limits));
  value.context.expires_at = value.context.created_at; fails("semantic", () => validateContract(response + "#/$defs/Context", value.context));
});

test("tool contexts are validated without evaluating getters or weakening record contexts", () => {
  const value = fixture("tool-current-page"), requested = fixture("tool-request-minimal"); let calls = 0;
  Object.defineProperty(requested, "source_uri", { get() { calls++; return "file:///a.c"; }, enumerable: true });
  fails("context", () => validateContract(response, value, { request: requested })); assert.equal(calls, 0);
  fails("context", () => validateContract(request, fixture("tool-request-minimal"), { request: {} }));
  fails("context", () => validateContract(base + "envelope.schema.json", value.layout.record, { request: fixture("tool-request-minimal") }));
});

test("named definitions cannot silently accept inapplicable request or limit context", () => {
  const value = fixture("tool-current-page"), requested = fixture("tool-request-minimal");
  fails("context", () => validateContract(response + "#/$defs/Capabilities", value.capabilities, { request: requested }));
  fails("context", () => validateContract(response + "#/$defs/View", value.layout, { limits: value.limits }));
});

test("standalone selection context retains the absolute cursor lifetime ceiling", () => {
  const value = fixture("tool-current-page").context;
  value.expires_at = "2026-10-06T12:16:00.001Z";
  fails("semantic", () => validateContract(response + "#/$defs/Context", value));
});
