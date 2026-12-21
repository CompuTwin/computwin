import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { bindingDiagnosticFindings, nativeDiagnosticFindings, validationDiagnosticFindings, projectDiagnostics } from "../../../packages/extension/build/diagnostics/projection.js";

const sha = text => "sha256:" + createHash("sha256").update(text).digest("hex");
const source = "file:///project/source.py", manifest = "file:///project/memdev.json", reportUri = "memdev-diagnostics:/unit/report.txt";
const text = "😀\r\nalpha\nbeta\r", adapter = { name: "controlled-parser", version: "1" };
const span = (start, end) => ({ unit: "utf16_code_units", start, end });
const location = (start = 4, end = 9) => ({ uri: source, sha256: sha(text), span: span(start, end) });
const selector = { uri: manifest, sha256: sha("manifest"), selector: { collection: "bindings", index: 3 } };
const finding = (locations = [location()], extra = {}) => ({ id: "test-finding", code: "SOURCE_PARSE_ERROR", severity: "error", message: "A current source problem.", locations, ...extra });
const project = (findings = [finding()], documents = [{ uri: source, text }], limits = {}) => projectDiagnostics({ reportUri, caption: "Captured source diagnostics", findings, documents }, limits);
const plain = value => JSON.parse(JSON.stringify(value));
const declaration = (id, loc, symbol = "alpha") => ({ id, scope: { kind: "symbol", symbol, span: span(4, 9) }, intent: { access: "random" },
  origin: { kind: "annotation", adapter, location: loc } });
const cases = JSON.parse(await readFile(new URL("../../../contracts/development/v1/fixtures/machine-tools.json", import.meta.url)));
const validation = () => structuredClone(cases.find(item => item.id === "validate-response-valid").value);

test("exact UTF-16 ranges preserve emoji, CRLF, lone CR and zero-width EOF positions", () => {
  const result = project([
    finding([location()], { id: "word" }), finding([location(0, 2)], { id: "emoji" }),
    finding([location(2, 4)], { id: "line-break" }), finding([location(15, 15)], { id: "eof" }),
  ]);
  assert.deepEqual(result.diagnostics.map(item => item.range), [
    { start: { line: 1, character: 0 }, end: { line: 1, character: 5 } },
    { start: { line: 0, character: 0 }, end: { line: 0, character: 2 } },
    { start: { line: 0, character: 2 }, end: { line: 1, character: 0 } },
    { start: { line: 3, character: 0 }, end: { line: 3, character: 0 } },
  ]);
  assert.ok(result.diagnostics.every(item => item.uri === source));
  assert.ok(result.diagnostics.every(item => item.related[0].uri === reportUri));
});

test("selector-only findings point to their real report lines even when source text is supplied", () => {
  const result = project([finding([selector])], [{ uri: manifest, text: "manifest" }]);
  const diagnostic = result.diagnostics[0]; assert.equal(diagnostic.uri, reportUri);
  const line = result.report.split("\n")[diagnostic.range.start.line];
  assert.equal(line, '[error] "SOURCE_PARSE_ERROR": "A current source problem."');
  assert.equal(diagnostic.range.end.character, line.length);
  assert.match(result.report, /Selector: "bindings"\[3\]/);
  assert.match(result.report, /only a record selector/);
  assert.deepEqual(diagnostic.related, []);
});

for (const [name, loc, documents, reason] of [
  ["missing text", location(), [], /no verified displayed text/],
  ["changed source", location(), [{ uri: source, text: text + "edit" }], /differs from the finding revision/],
  ["span past EOF", location(4, 16), [{ uri: source, text }], /out of bounds/],
  ["CRLF interior", location(3, 4), [{ uri: source, text }], /splits a CRLF/],
]) test(`${name} never becomes a guessed or clamped source range`, () => {
  const result = project([finding([loc])], documents);
  assert.equal(result.diagnostics[0].uri, reportUri); assert.match(result.report, reason);
  assert.equal(result.diagnostics[0].related.length, 0);
});

test("a finding without any source location remains visible in the report", () => {
  const result = project([finding([], { severity: "info" })]);
  assert.equal(result.diagnostics[0].uri, reportUri); assert.equal(result.diagnostics[0].severity, "info");
  assert.match(result.report, /supplies no source location/);
});

test("conflicts preserve all declared source origins and their selectors", () => {
  const declarations = [declaration("one", location()), declaration("two", location(10, 14)), {
    id: "manifest:binding", scope: { kind: "symbol", symbol: "alpha", span: span(4, 9) }, intent: { access: "sequential" },
    origin: { kind: "manifest", binding_id: "binding", location: selector },
  }];
  const findings = bindingDiagnosticFindings([{ id: "conflict", code: "INTENT_CONFLICT", severity: "error", field: "access",
    message: "Conflicting access intent.", declaration_ids: declarations.map(item => item.id) }], declarations);
  const result = project(findings);
  assert.equal(result.diagnostics[0].uri, source); assert.equal(result.diagnostics[0].related[0].uri, source);
  assert.deepEqual(result.diagnostics[0].related[0].range, { start: { line: 2, character: 0 }, end: { line: 2, character: 4 } });
  assert.match(result.report, /Selector: "bindings"\[3\]/); assert.match(result.report, /Intent field: access/);
  assert.equal(findings[0].locations.length, 3);
});

test("missing and wrong-kind roles retain their original severity, codes and exact available origins", () => {
  const declarations = [declaration("annotation", location())];
  for (const code of ["ROLE_MISSING", "ROLE_KIND_MISMATCH"]) {
    const result = project(bindingDiagnosticFindings([{ id: code, code, severity: "error", message: "Role cannot be resolved.",
      location: location(), declaration_ids: ["annotation"] }], declarations));
    assert.equal(result.diagnostics[0].code, code); assert.equal(result.diagnostics[0].severity, "error");
    assert.equal(result.diagnostics[0].uri, source); assert.equal(result.diagnostics[0].related.length, 1, "duplicate origins collapse");
  }
});

test("native syntax errors retain provided spans and ignore additive command-like metadata", () => {
  const input = { code: "codec.syntax", message: "Invalid YAML.", severity: "error", source: { ...location(), command: "execute-me" }, command: "execute-me" };
  const findings = nativeDiagnosticFindings([input]);
  assert.equal(findings[0].locations[0].command, undefined);
  const result = project(findings); assert.equal(result.diagnostics[0].code, "codec.syntax"); assert.equal(result.diagnostics[0].uri, source);
  assert.ok(!result.report.includes("execute-me"));
});

test("native validation maps failed findings without turning passed checks into Problems", () => {
  const page = validation();
  const failed = { ...structuredClone(page.items[0]), sequence: 1, passed: false, severity: "error", message: "Synthetic identity mismatch.", occurrences: 3 };
  page.items.push(failed); page.returned_count = page.total_count = 2;
  // Row counts stay at two; the native ledger counts all four occurrences.
  page.totals.total = 4; page.totals.failed_errors = 3; page.verdict = "invalid";
  const findings = validationDiagnosticFindings(page); assert.equal(findings.length, 1);
  assert.equal(findings[0].message, failed.message); assert.deepEqual(findings[0].details, ["Stage: graph", "Occurrences: 3"]);
  const result = project(findings); assert.equal(result.diagnostics[0].uri, reportUri); assert.match(result.report, /internal_topology.instances/);
  assert.deepEqual(validationDiagnosticFindings(validation()), []);
});

test("native validation preserves string row keys and distinct addresses in a sealed model", () => {
  const page = validation();
  const model = new URL("model.sqlite", source).href;
  const locations = ["alpha", "beta"].map(path => ({
    uri: model, sha256: location().sha256, selector: { collection: "term.checks", index: "check-key", path },
  }));
  Object.assign(page.items[0], { passed: false, severity: "error", source_refs: locations });
  page.totals.passed = 0; page.totals.failed_errors = 1; page.verdict = "invalid";
  const findings = validationDiagnosticFindings(page);
  assert.deepEqual(findings[0].locations, locations);
  const result = project(findings);
  assert.equal(result.diagnostics[0].uri, reportUri);
  assert.match(result.report, /"term\.checks"\["check-key"\] at "alpha"/);
  assert.match(result.report, /"term\.checks"\["check-key"\] at "beta"/);
});

test("unavailable native validation cannot masquerade as an empty successful check", () => {
  const error = { contract_version: 1, status: "error", error: { code: "CAPABILITY_UNSUPPORTED", message: "Validation unavailable.", retryable: false, diagnostics: [], capability: "raw_validation" } };
  assert.throws(() => validationDiagnosticFindings(error), { code: "UNAVAILABLE" });
});

test("captured outputs are immutable and identical findings deduplicate without hiding conflicts", () => {
  const input = finding(), result = project([input, structuredClone(input)]);
  assert.equal(result.diagnostics.length, 1); input.locations[0].span.start = 0; input.message = "changed";
  assert.equal(result.diagnostics[0].message, "A current source problem.");
  assert.throws(() => { result.diagnostics[0].range.start.line = 99; }, TypeError);
  assert.throws(() => project([finding(), finding(undefined, { message: "conflicting producer" })]), { code: "INVALID_INPUT" });
});

test("multiline and control characters stay inert and cannot forge report lines", () => {
  const result = project([finding([], { message: 'first\n[error] forged\r\u0000"quoted"' })]);
  assert.equal(result.diagnostics[0].message, 'first\n[error] forged\r\u0000"quoted"');
  assert.equal(result.report.split("\n").filter(line => line.startsWith("[error]")).length, 1);
  assert.ok(result.report.includes('first\\n[error] forged\\r\\u0000\\"quoted\\"'));
});

test("complete findings are not clipped; invalid source identities remain invalid", () => {
  for (const limits of [{ maxFindings: 1 }, { maxReportBytes: 64 }, { maxDocumentBytes: 1 }, { maxSourceBytes: 1 }]) {
    assert.equal(project([finding(), finding([], { id: "second" })], undefined, limits).diagnostics.length, 2);
  }
  assert.throws(() => project([], [{ uri: source, text }, { uri: source, text }]), { code: "INVALID_INPUT" });
  assert.throws(() => project([], [{ uri: source, text: "\ud800" }]), { code: "INVALID_INPUT" });
  assert.throws(() => project([], undefined, { maxReportBytes: 0 }), TypeError);
  assert.throws(() => project([], undefined, { toString: 1 }), TypeError);
  assert.throws(() => projectDiagnostics({ reportUri: source, caption: "invalid report", findings: [] }), { code: "INVALID_INPUT" });
});

test("invalid declaration references and malformed ranges fail before projection", () => {
  assert.throws(() => bindingDiagnosticFindings([{ id: "missing", code: "INTENT_CONFLICT", severity: "error", message: "Conflict.", declaration_ids: ["missing"] }]), { code: "INVALID_INPUT" });
  const item = declaration("duplicate", location());
  assert.throws(() => bindingDiagnosticFindings([], [item, item]), { code: "INVALID_INPUT" });
  assert.throws(() => project([finding([{ ...location(), span: span(9, 4) }])]), {
    name: "ContractError", stage: "semantic", message: "semantic: source span end precedes its start",
  });
  assert.deepEqual(plain(project([]).diagnostics), []);
});
