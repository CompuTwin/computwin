import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { validateContract } from "@memdev/contracts";
import { capturePythonSource } from "@memdev/python-adapter";

const root = new URL("./fixtures/", import.meta.url);
const expected = JSON.parse(readFileSync(new URL("coordinates.json", root), "utf8"));
const text = readFileSync(new URL("coordinates.py", root), "utf8");
const input = value => ({ uri: "file:///project/coordinates.py", text: value, buffer_origin: "disk", document_version: null });
const fail = (code, action) => assert.throws(action, error => error instanceof Error && error.code === code);
const capture = () => capturePythonSource(input(text));

test("exact source capture agrees with independent Unicode/CRLF coordinates and hash", () => {
  const result = capture();
  assert.equal(result.text, "# 😀 e\u0301\r\nx = 'é'\r\n");
  assert.equal(result.source.sha256, expected.sha256);
  assert.equal(result.source.utf16_length, 18);
  assert.equal(result.utf8Length, 22);
  assert.equal(result.source.language, "python");
  assert.equal(result.source.buffer_origin, "disk");
  assert.equal(result.source.document_version, null);
  validateContract("https://computwin.invalid/contracts/memdev/v1/common.schema.json#/$defs/Document", result.source);
});

test("each independent UTF-8 boundary maps to its exact UTF-16 offset", () => {
  const result = capture();
  for (const [byte, utf16] of expected.boundaries) {
    assert.equal(result.toUtf16(byte, "utf8_bytes"), utf16, `byte ${byte}`);
    assert.equal(result.toUtf8(utf16), byte, `UTF-16 ${utf16}`);
    assert.equal(result.toUtf16(utf16, "utf16_code_units"), utf16);
  }
});

test("byte offsets splitting emoji, combining marks, or accented characters are rejected", () => {
  const result = capture();
  for (const byte of [3, 4, 5, 9, 18]) fail("INVALID_COORDINATE", () => result.toUtf16(byte, "utf8_bytes"));
  fail("INVALID_COORDINATE", () => result.toUtf8(3));
  // UTF-16 is the editor's actual unit, including a cursor inside a pair.
  assert.equal(result.toUtf16(3, "utf16_code_units"), 3);
});

test("half-open spans preserve exact substring and support empty EOF diagnostics", () => {
  const result = capture();
  for (const [start, end, substring] of [[2, 6, "😀"], [7, 10, "e\u0301"], [12, 20, "x = 'é'"]]) {
    const span = result.span(start, end, "utf8_bytes");
    assert.equal(result.text.slice(span.start, span.end), substring);
    assert.equal(span.unit, "utf16_code_units");
    assert.ok(Object.isFrozen(span));
    validateContract("https://computwin.invalid/contracts/memdev/v1/common.schema.json#/$defs/Span", span);
  }
  assert.deepEqual(result.span(22, 22, "utf8_bytes"), { unit: "utf16_code_units", start: 18, end: 18 });
  fail("INVALID_COORDINATE", () => result.span(12, 11, "utf8_bytes"));
});

test("LF rows preserve CRLF width and a final empty row", () => {
  const result = capture();
  for (const row of expected.points) {
    assert.equal(result.offsetAt(row.utf16, "utf16_code_units"), row.offset);
    assert.equal(result.offsetAt(row.utf8, "utf8_bytes"), row.offset);
    assert.deepEqual(result.pointAt(row.offset, "utf16_code_units"), row.utf16);
    assert.deepEqual(result.pointAt(row.offset, "utf8_bytes"), row.utf8);
  }
  fail("INVALID_COORDINATE", () => result.offsetAt({ row: 0, column: 12 }, "utf8_bytes"));
  fail("INVALID_COORDINATE", () => result.offsetAt({ row: 1, column: 9 }, "utf16_code_units"));
  fail("INVALID_COORDINATE", () => result.offsetAt({ row: 2, column: 1 }, "utf16_code_units"));
});

test("point conversions round-trip every UTF-16 offset including a surrogate interior", () => {
  const result = capture();
  for (let offset = 0; offset <= result.source.utf16_length; offset += 1) {
    const point = result.pointAt(offset, "utf16_code_units");
    assert.equal(result.offsetAt(point, "utf16_code_units"), offset);
  }
  assert.deepEqual(result.pointAt(3, "utf16_code_units"), { row: 0, column: 3 });
  fail("INVALID_COORDINATE", () => result.pointAt(3, "utf8_bytes"));
});

test("empty and unterminated final lines have valid endpoints", () => {
  for (const value of ["", "a", "\n", "\n\n", "a\nb", "a\r\nb", "\r"]) {
    const result = capturePythonSource(input(value));
    assert.equal(result.offsetAt(result.pointAt(value.length, "utf8_bytes"), "utf8_bytes"), value.length);
    assert.equal(result.toUtf8(value.length), Buffer.byteLength(value));
  }
  const empty = capturePythonSource(input(""));
  assert.equal(empty.source.sha256, "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
  assert.deepEqual(empty.pointAt(0, "utf16_code_units"), { row: 0, column: 0 });
});

test("row counting does not silently normalize lone CR or Unicode line separators", () => {
  const result = capturePythonSource(input("a\rb\u2028c\u2029d\n"));
  assert.deepEqual(result.pointAt(7, "utf16_code_units"), { row: 0, column: 7 });
  assert.deepEqual(result.pointAt(8, "utf16_code_units"), { row: 1, column: 0 });
  assert.equal(result.offsetAt({ row: 0, column: 11 }, "utf8_bytes"), 7);
});

test("hashing preserves BOM, newline spelling, combining sequences and NUL text", () => {
  const values = ["é", "e\u0301", "é\n", "é\r\n", "\ufeffé", "é\0"];
  const results = values.map(value => capturePythonSource(input(value)));
  assert.equal(new Set(results.map(result => result.source.sha256)).size, values.length);
  assert.deepEqual(results.map(result => result.text), values);
  assert.equal(results[4].toUtf8(1), 3);
});

test("editor identity includes the exact version even when bytes are unchanged", () => {
  const disk = capture(), edited = capturePythonSource({ ...input(text), buffer_origin: "editor", document_version: 0 });
  const next = capturePythonSource({ ...input(text), buffer_origin: "editor", document_version: 1 });
  assert.equal(edited.source.sha256, disk.source.sha256);
  assert.equal(next.source.sha256, edited.source.sha256);
  assert.equal(edited.source.document_version, 0);
  assert.equal(next.source.document_version, 1);
  assert.equal(edited.source.buffer_origin, "editor");
  assert.notDeepEqual(next.source, edited.source);
});

test("new text produces independent coordinates and does not mutate the previous revision", () => {
  const before = capture();
  const after = capturePythonSource({ ...input("😀\n" + text), buffer_origin: "editor", document_version: 2 });
  assert.notEqual(before.source.sha256, after.source.sha256);
  assert.equal(after.source.utf16_length, before.source.utf16_length + 3);
  assert.equal(after.offsetAt({ row: 2, column: 0 }, "utf16_code_units"), 12);
  assert.equal(before.offsetAt({ row: 1, column: 0 }, "utf16_code_units"), 9);
  assert.equal(before.source.document_version, null);
});

test("captured input and returned document, points and spans are immutable", () => {
  const mutable = input(text), result = capturePythonSource(mutable);
  mutable.text = "changed"; mutable.uri = "file:///other.py";
  assert.equal(result.text, text);
  assert.equal(result.source.uri, "file:///project/coordinates.py");
  for (const value of [result, result.source, result.pointAt(0, "utf8_bytes"), result.span(0, 0, "utf16_code_units")]) assert.ok(Object.isFrozen(value));
  assert.throws(() => { result.source.sha256 = "changed"; }, TypeError);
  assert.equal(Object.hasOwn(result, "declarations"), false);
  assert.equal(Object.hasOwn(result, "extraction"), false);
});

test("source capture validates URI and disk/editor identity against the frozen contract", () => {
  for (const change of [{ uri: "https://example.com/source.py" }, { buffer_origin: "disk", document_version: 1 }, { buffer_origin: "editor", document_version: null }, { buffer_origin: "editor", document_version: -1 }, { buffer_origin: "editor", document_version: 0.5 }]) {
    assert.throws(() => capturePythonSource({ ...input(text), ...change }), { name: "ContractError" });
  }
});

test("unpaired surrogates fail instead of hashing replacement characters", () => {
  for (const value of ["\ud800", "\udc00", "a\ud800b", "\ud800\ud800", "\udc00\ud800"]) fail("INVALID_UNICODE", () => capturePythonSource(input(value)));
  const valid = capturePythonSource(input("\ud800\udc00"));
  assert.equal(valid.utf8Length, 4);
  assert.equal(valid.toUtf16(4, "utf8_bytes"), 2);
});

test("source capture accepts multibyte and large text without provisional caps", () => {
  assert.equal(capturePythonSource(input(text), { maxBytes: 1 }).utf8Length, 22);
  assert.equal(capturePythonSource(input("😀"), { maxBytes: 3 }).utf8Length, 4);
  assert.equal(capturePythonSource(input("a".repeat(1_048_577))).utf8Length, 1_048_577);
});

test("legacy budget options do not gate source while invalid text still fails", () => {
  for (const maxBytes of [0, -1, 0.5, Infinity, NaN, 16_777_217, "100"]) assert.equal(capturePythonSource(input(""), { maxBytes }).utf8Length, 0);
  for (const value of [null, undefined, {}, Buffer.from("source")]) fail("INVALID_TEXT", () => capturePythonSource(input(value)));
});

test("negative, fractional, unsafe and out-of-range coordinates never clamp", () => {
  const result = capture();
  for (const offset of [-1, 0.5, NaN, Infinity, Number.MAX_SAFE_INTEGER + 1, "0", undefined, 23]) fail("INVALID_COORDINATE", () => result.toUtf16(offset, "utf8_bytes"));
  for (const offset of [-1, 0.5, 19]) fail("INVALID_COORDINATE", () => result.toUtf8(offset));
  for (const point of [{ row: -1, column: 0 }, { row: 3, column: 0 }, { row: 0.5, column: 0 }, { row: 0, column: -1 }, { row: 0, column: 0.5 }, { row: 0, column: 3 }]) fail("INVALID_COORDINATE", () => result.offsetAt(point, "utf8_bytes"));
});

test("coordinate units cannot be omitted or inferred from values", () => {
  const result = capture();
  for (const unit of [undefined, "bytes", "utf16", null]) {
    fail("INVALID_COORDINATE", () => result.toUtf16(0, unit));
    fail("INVALID_COORDINATE", () => result.span(0, 0, unit));
    fail("INVALID_COORDINATE", () => result.offsetAt({ row: 0, column: 0 }, unit));
    fail("INVALID_COORDINATE", () => result.pointAt(0, unit));
  }
});
