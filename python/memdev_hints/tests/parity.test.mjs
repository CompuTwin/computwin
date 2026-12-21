import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { validateContract } from "@memdev/contracts";
import { mergeIntent } from "@memdev/core";

const fixture = JSON.parse(readFileSync(new URL("./fixtures/metadata.json", import.meta.url), "utf8"));
const environment = { ...process.env, PYTHONDONTWRITEBYTECODE: "1" };
if (process.env.MEMDEV_HINTS_INSTALLED === "1") delete environment.PYTHONPATH;
else environment.PYTHONPATH = fileURLToPath(new URL("../src", import.meta.url));
const actual = JSON.parse(execFileSync(process.env.MEMDEV_HINTS_PYTHON ?? "python3", ["-B", fileURLToPath(new URL("./emit_metadata.py", import.meta.url))], {
  env: environment, encoding: "utf8", timeout: 10000, maxBuffer: 1048576,
}));
const common = "https://computwin.invalid/contracts/memdev/v1/common.schema.json#/$defs/";
const plain = value => JSON.parse(JSON.stringify(value));

test("runtime metadata matches every shared literal-value expectation and v1 intent shape", () => {
  assert.equal(fixture.cases.length, 26);
  assert.equal(actual.cases.length, fixture.cases.length);
  assert.equal(actual.version, "0.1.0");
  for (const [index, expected] of fixture.cases.entries()) {
    const result = actual.cases[index];
    assert.equal(result.id, expected.id);
    if (expected.valid) {
      assert.deepEqual(result.intent, expected.intent, expected.id);
      assert.deepEqual(plain(validateContract(`${common}IntentInput`, result.intent)), expected.intent);
    } else {
      assert.equal(result.error, expected.error, expected.id);
      assert.equal(Object.hasOwn(result, "intent"), false);
    }
  }
});

test("Python role validation matches the Identifier schema across differing whitespace definitions", () => {
  for (const expected of fixture.cases.filter(value => /bom-only|next-line-character|control-identifier|unicode-whitespace/.test(value.id))) {
    const value = expected.form === "workload" ? expected.arguments.target : expected.arguments.role;
    if (expected.valid) assert.equal(validateContract(`${common}Identifier`, value), value);
    else assert.throws(() => validateContract(`${common}Identifier`, value), { name: "ContractError" });
  }
});

test("preserved runtime declarations produce the independently expected core conflicts and effective fields", () => {
  assert.equal(fixture.duplicates.length, 5);
  assert.equal(actual.duplicates.length, 5);
  const source = { uri: "file:///fixture/source.py", sha256: `sha256:${"a".repeat(64)}`, buffer_origin: "disk", document_version: null, utf16_length: 200, language: "python" };
  const manifest = { uri: "file:///fixture/memdev.json", sha256: `sha256:${"b".repeat(64)}` };
  const scope = { kind: "symbol", symbol: "function", span: { unit: "utf16_code_units", start: 0, end: 200 } };
  for (const [index, expected] of fixture.duplicates.entries()) {
    const result = actual.duplicates[index];
    assert.equal(result.id, expected.id);
    assert.equal(result.intents.length, expected.declarations.length);
    const declarations = result.intents.map((intent, position) => ({
      id: `fixture:${position}`, scope, intent,
      origin: { kind: "annotation", adapter: { name: "runtime-parity-fixture", version: "1" },
        location: { uri: source.uri, sha256: source.sha256, span: { unit: "utf16_code_units", start: position, end: position + 1 } } },
    }));
    const merged = mergeIntent({ source, manifest, scope, declarations });
    assert.deepEqual(plain(merged.effective), expected.effective, expected.id);
    assert.deepEqual(merged.diagnostics.map(value => value.field), expected.conflicts, expected.id);
    for (const diagnostic of merged.diagnostics) assert.equal(diagnostic.code, "INTENT_CONFLICT");
    for (const [field, ids] of Object.entries(merged.field_sources)) {
      assert.deepEqual(plain(ids), declarations.filter(item => item.intent[field] === expected.effective[field]).map(item => item.id));
    }
  }
});
