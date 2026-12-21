import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import test from "node:test";
import { ContractError, validateContract } from "@memdev/contracts";
import { IntentInputError, mergeIntent } from "@memdev/core";

const base = "https://computwin.invalid/contracts/memdev/v1/";
const cases = JSON.parse(readFileSync(new URL("../../../contracts/memdev/v1/fixtures/cases.json", import.meta.url), "utf8"));
const fixture = id => structuredClone(cases.find(item => item.id === id).value);
const plain = value => JSON.parse(JSON.stringify(value));
const hash = text => `sha256:${createHash("sha256").update(text).digest("hex")}`;
const manifest = { uri: "file:///workspace/memdev.json", sha256: `sha256:${"b".repeat(64)}` };
const source = {
  uri: "file:///workspace/src/pipeline.py", sha256: `sha256:${"a".repeat(64)}`,
  buffer_origin: "disk", document_version: null, utf16_length: 200, language: "python",
};
const input = (id = "intent-parameter-memory") => {
  const value = fixture(id);
  return { source: structuredClone(source), manifest: structuredClone(manifest), scope: value.scope, declarations: value.declarations };
};
const fails = (code, value) => assert.throws(() => mergeIntent(value), error => error instanceof IntentInputError && error.code === code);
const conflicts = value => value.diagnostics.filter(item => item.code === "INTENT_CONFLICT")
  .map(({ code, severity, field, declaration_ids }) => ({ code, severity, field, declaration_ids }));

test("merge matches all sixteen independent valid intent fixtures", () => {
  const corpus = cases.filter(item => item.valid && item.schema === "intent.schema.json");
  assert.equal(corpus.length, 16, "review new corpus cases before changing this count");
  for (const { id, value } of corpus) {
    const request = input(id);
    request.declarations.reverse();
    const actual = mergeIntent(request);
    assert.deepEqual(plain(actual.scope), value.scope, id);
    assert.deepEqual(plain(actual.declarations), value.declarations, id);
    assert.deepEqual(plain(actual.effective), value.effective, id);
    assert.deepEqual(plain(actual.field_sources), value.field_sources, id);
    assert.deepEqual(plain(conflicts(actual)), conflicts(value), id);
    // The fixture supplies independently authored role states. This validates
    // contract composition, not native membership or a production role resolver.
    validateContract(`${base}intent.schema.json`, {
      ...actual, role_bindings: value.role_bindings,
      diagnostics: [...actual.diagnostics, ...value.diagnostics.filter(item => item.code !== "INTENT_CONFLICT")],
    });
  }
});

test("file hints work for any language without a parser or machine facts", () => {
  for (const language of ["python", "c", "rust", "unimplemented-language"]) {
    const request = input("intent-file-default");
    request.source.language = language;
    const actual = mergeIntent(request);
    assert.deepEqual(plain(actual.effective), { target_role: "worker", access: "sequential", objective: "throughput" });
    assert.equal(actual.source.language, language);
    assert.equal(Object.hasOwn(actual, "role_bindings"), false);
    assert.equal(Object.hasOwn(actual, "snapshot"), false);
  }
});

test("whole-source declarations inherit by exact lexical identity without prefix matching", () => {
  const request = input();
  const extraSymbol = structuredClone(request.declarations[1]);
  extraSymbol.id = "unrelated-symbol";
  extraSymbol.scope.symbol = "pipeline.child";
  extraSymbol.intent = { target_role: "other", access: "sequential" };
  const extraParameter = structuredClone(request.declarations[2]);
  extraParameter.id = "unrelated-parameter";
  extraParameter.scope.parameter = "values_extra";
  extraParameter.intent.memory_role = "other-memory";
  request.declarations.push(extraSymbol, extraParameter);
  const actual = mergeIntent(request);
  assert.deepEqual(actual.declarations.map(item => item.id), ["file-default", "symbol-workload", "parameter-memory"]);
  assert.deepEqual(plain(actual.effective), { target_role: "worker", memory_role: "host_memory", access: "random", objective: "latency" });
  const file = mergeIntent({ ...request, scope: { kind: "file" } });
  assert.deepEqual(file.declarations.map(item => item.id), ["file-default"]);
});

test("conflicting winning roles omit only that field and retain every conflicting origin", () => {
  const request = input();
  request.declarations[1].intent.target_role = "cpu-role";
  for (const [id, role] of [["copy", "cpu-role"], ["conflict", "gpu-role"]]) {
    const declaration = structuredClone(request.declarations[1]);
    declaration.id = id;
    declaration.intent = { target_role: role };
    request.declarations.push(declaration);
  }
  const actual = mergeIntent(request);
  assert.equal(Object.hasOwn(actual.effective, "target_role"), false, "must not fall back to worker");
  assert.equal(Object.hasOwn(actual.field_sources, "target_role"), false);
  assert.deepEqual(plain(actual.effective), { memory_role: "host_memory", access: "random", objective: "latency" });
  assert.deepEqual(plain(conflicts(actual)), [{
    code: "INTENT_CONFLICT", severity: "error", field: "target_role",
    declaration_ids: ["conflict", "copy", "symbol-workload"],
  }]);
});

test("winner provenance uses UTF-8 ordering independently of insertion order", () => {
  const request = input("intent-file-default");
  const template = request.declarations[0];
  request.declarations = ["😀", "\ue000", "z", "a", "__proto__"].map(id => ({ ...structuredClone(template), id }));
  const expected = ["__proto__", "a", "z", "\ue000", "😀"];
  const first = mergeIntent(request);
  assert.deepEqual(first.declarations.map(item => item.id), expected);
  assert.deepEqual(first.field_sources.target_role, expected);
  for (let i = 0; i < request.declarations.length; i += 1) {
    request.declarations.push(request.declarations.shift());
    assert.deepEqual(mergeIntent(request), first);
  }
});

test("exact lexical names use collision-free keys including prototype-looking names", () => {
  const request = input();
  request.scope.symbol = "__proto__";
  request.scope.parameter = '["x", "y"]';
  request.declarations[1].scope.symbol = "__proto__";
  request.declarations[2].scope.symbol = "__proto__";
  request.declarations[2].scope.parameter = '["x", "y"]';
  assert.equal(mergeIntent(request).effective.memory_role, "host_memory");
  request.scope.parameter = '["x","y"]';
  assert.equal(mergeIntent(request).effective.memory_role, undefined);
});

test("duplicate IDs fail even when identical or in an unrelated scope", () => {
  for (const unrelated of [false, true]) {
    const request = input();
    const duplicate = structuredClone(request.declarations[1]);
    if (unrelated) duplicate.scope.symbol = "unrelated";
    request.declarations.push(duplicate);
    fails("DUPLICATE_DECLARATION_ID", request);
  }
});

test("all declaration locations must match the exact source or manifest revision", () => {
  for (const index of [0, 1, 2]) {
    for (const property of ["uri", "sha256"]) {
      const request = input();
      request.declarations[index].origin.location[property] = property === "uri" ? "file:///other/file" : hash("changed");
      fails("REVISION_MISMATCH", request);
    }
  }
  const request = input();
  request.declarations[1].scope.symbol = "unrelated";
  request.declarations[1].origin.location.sha256 = hash("stale unrelated annotation");
  fails("REVISION_MISMATCH", request);
});

test("source and manifest cannot be the same file", () => {
  const request = input();
  request.source.uri = request.manifest.uri;
  fails("SOURCE_MANIFEST_COLLISION", request);
});

test("UTF-16 bounds handle astral characters, CRLF and the document end", () => {
  const text = "😀\r\nab";
  const request = input("intent-symbol-override");
  request.source = { ...request.source, sha256: hash(text), utf16_length: 6, buffer_origin: "editor", document_version: 4 };
  request.scope.span = { unit: "utf16_code_units", start: 4, end: 6 };
  request.declarations[1].scope = structuredClone(request.scope);
  request.declarations[1].origin.location = {
    uri: request.source.uri, sha256: request.source.sha256,
    span: { unit: "utf16_code_units", start: 0, end: 2 },
  };
  const actual = mergeIntent(request);
  assert.equal(actual.source.document_version, 4);
  assert.equal(actual.scope.span.end, 6);
  assert.equal(Buffer.byteLength(text), 8);
  const scopePastEnd = structuredClone(request);
  scopePastEnd.scope.span.end = 7;
  fails("SPAN_OUT_OF_BOUNDS", scopePastEnd);
  const annotationPastEnd = structuredClone(request);
  annotationPastEnd.declarations[1].origin.location.span.end = 7;
  fails("SPAN_OUT_OF_BOUNDS", annotationPastEnd);
});

test("the same scope identity cannot acquire different spans", () => {
  const request = input();
  request.declarations[2].scope.span.end += 1;
  fails("SCOPE_MISMATCH", request);
  const duplicateScope = input();
  const declaration = structuredClone(duplicateScope.declarations[1]);
  declaration.id = "second-symbol-default";
  declaration.scope.span.start += 1;
  duplicateScope.declarations.push(declaration);
  fails("SCOPE_MISMATCH", duplicateScope);
});

test("parameter spans must be enclosed by known defaults for their exact symbol", () => {
  for (const [start, end] of [[19, 40], [60, 161]]) {
    const request = input();
    request.scope.span = { unit: "utf16_code_units", start, end };
    request.declarations[2].scope.span = structuredClone(request.scope.span);
    fails("SCOPE_MISMATCH", request);
  }
  const request = input();
  request.declarations.splice(1, 1);
  assert.equal(mergeIntent(request).effective.memory_role, "host_memory", "symbol defaults are optional");
});

test("contract validation rejects malformed producer values before merging", () => {
  const mutations = [
    value => { value.declarations[0].intent.access = "sequental"; },
    value => { value.declarations[0].intent = {}; },
    value => { value.scope.span.end = value.scope.span.start; },
    value => { value.source.document_version = 0; },
    value => { value.declarations[1].origin.location.span.start = -1; },
    value => { value.declarations[0].scope = structuredClone(value.scope); },
    value => { value.declarations[1].scope = { kind: "file" }; },
  ];
  for (const change of mutations) {
    const request = input();
    change(request);
    assert.throws(() => mergeIntent(request), ContractError);
  }
  fails("INVALID_DECLARATIONS", { ...input(), declarations: {} });
});

test("new output fields are preserved on declarations but cannot invent effective intent", () => {
  const request = input();
  request.declarations[1].intent.future_hint = { value: "unexpected" };
  request.declarations[1].future_metadata = ["retained"];
  const actual = mergeIntent(request);
  assert.deepEqual(plain(actual.declarations[1].intent.future_hint), { value: "unexpected" });
  assert.deepEqual(actual.declarations[1].future_metadata, ["retained"]);
  assert.equal(Object.hasOwn(actual.effective, "future_hint"), false);
  assert.equal(Object.hasOwn(actual.field_sources, "future_hint"), false);
});

test("conflict IDs are stable across ordering and distinct across fields, scopes and revisions", () => {
  const request = input("intent-conflict-omits-field");
  const expected = mergeIntent(request);
  request.declarations.reverse();
  assert.deepEqual(mergeIntent(request), expected);
  request.declarations.find(item => item.id === "symbol-conflict").intent.objective = "throughput";
  const two = mergeIntent(request);
  assert.equal(two.diagnostics.length, 2);
  assert.notEqual(two.diagnostics[0].id, two.diagnostics[1].id);
  const parameter = fixture("intent-parameter-memory").scope;
  const child = mergeIntent({ ...request, scope: parameter });
  assert.notEqual(child.diagnostics[0].id, two.diagnostics[0].id);
  request.source.sha256 = hash("new source");
  for (const item of request.declarations) if (item.origin.kind === "annotation") item.origin.location.sha256 = request.source.sha256;
  assert.notEqual(mergeIntent(request).diagnostics[0].id, two.diagnostics[0].id);
});

test("output is detached and deeply immutable without freezing or changing the input", () => {
  const request = input();
  const before = structuredClone(request);
  const actual = mergeIntent(request);
  assert.deepEqual(request, before);
  request.declarations[0].intent.target_role = "changed";
  request.source.document_version = 123;
  assert.equal(actual.effective.target_role, "worker");
  assert.equal(actual.source.document_version, null);
  assert.throws(() => { actual.declarations[0].intent.target_role = "changed"; }, TypeError);
  assert.throws(() => { actual.field_sources.target_role.push("made-up"); }, TypeError);
  assert.throws(() => { actual.source.language = "other"; }, TypeError);
  assert.equal(Object.isFrozen(request), false);
});
