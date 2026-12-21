import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { CodeContextPages, CodeContextError, codeContextError } from "../../../packages/extension/build/codeContext/pages.js";
import { validateContract } from "../../../packages/contracts/build/index.js";

const cases = JSON.parse(await readFile(new URL("../../../contracts/memdev/v1/fixtures/cases.json", import.meta.url)));
const fixture = () => { const { range, ...context } = structuredClone(cases.find(item => item.id === "context-complete").value.context); return context; };
const request = (context, fields = {}) => ({ contract_version: 1, source_uri: context.source.uri, page_size: 1, ...fields });
const bytes = value => Buffer.byteLength(JSON.stringify(value));
const plain = value => JSON.parse(JSON.stringify(value));
const replace = (value, from, to) => JSON.parse(JSON.stringify(value).split(from).join(to));

test("pages repeat complete file context, declarations, exact roles, authority and coverage", () => {
  const pages = new CodeContextPages(), context = fixture(), input = request(context);
  const first = pages.publish(context, input), second = pages.publish(context, { ...input, cursor: first.page.next_cursor });
  assert.equal(first.page.returned_count, 1); assert.equal(first.page.total_count, 2); assert.equal(second.page.next_cursor, null);
  assert.deepEqual(plain(first.context.file_context), context.file_context); assert.deepEqual(plain(second.context.file_context), context.file_context);
  assert.deepEqual(plain([first.context.scopes[0], second.context.scopes[0]]), context.scopes);
  assert.deepEqual(plain(first.context.authority), context.authority); assert.deepEqual(plain(second.context.coverage), context.coverage);
  assert.equal(second.context.scopes[0].role_bindings.memory_role.state, "resolved");
  assert.deepEqual(pages.publish(context, input), first, "same verified traversal can reuse its first page");
  assert.deepEqual(pages.publish(context, { ...input, cursor: first.page.next_cursor }), second, "owned cursors replay deterministically");
});

for (const language of ["c", "haskell"]) test(`${language} receives file hints when static extraction is unavailable`, () => {
  const context = fixture(); context.source.language = language; context.extraction = { state: "unavailable", reason: "language_adapter_unavailable" }; context.scopes = [];
  const pages = new CodeContextPages(), result = pages.publish(context, request(context));
  assert.equal(result.context.source.language, language); assert.equal(result.context.file_context.effective.target_role, "worker");
  assert.deepEqual(result.context.scopes, []); assert.equal(result.page.total_count, 0); assert.equal(result.page.next_cursor, null);
  assert.equal(pages.stats.contexts, 0);
});

test("supported empty extraction and current parser errors retain only valid file hints", () => {
  const context = fixture(); context.scopes = [];
  const pages = new CodeContextPages(); assert.deepEqual(pages.publish(context, request(context)).context.scopes, []);
  context.extraction.state = "parse_error";
  context.diagnostics = [{ id: "parse", code: "SOURCE_PARSE_ERROR", message: "Current parser error.", severity: "error",
    location: { uri: context.source.uri, sha256: context.source.sha256, span: { unit: "utf16_code_units", start: 0, end: 1 } } }];
  const result = pages.publish(context, request(context)); assert.equal(result.context.extraction.state, "parse_error");
  assert.equal(result.context.diagnostics[0].code, "SOURCE_PARSE_ERROR"); assert.equal(result.context.file_context.effective.target_role, "worker");
  context.scopes = fixture().scopes; assert.throws(() => pages.publish(context, request(context)), /annotation|extraction/);
});

for (const [start, end, expected] of [[70, 70, 2], [95, 95, 1], [160, 160, 0], [0, 20, 0], [94, 96, 2]]) {
  test(`range [${start}, ${end}) selects whole enclosing/intersecting scopes`, () => {
    const context = fixture(), pages = new CodeContextPages();
    const result = pages.publish(context, request(context, { range: { unit: "utf16_code_units", start, end }, page_size: 64 }));
    assert.equal(result.page.total_count, expected); assert.equal(result.context.scopes.length, expected);
    if (expected === 2) assert.deepEqual(plain(result.context.scopes[1].declarations), context.scopes[1].declarations);
  });
}

test("serialized payload budget rejects indivisible scopes with RESULT_TOO_LARGE", () => {
  const context = fixture(), pages = new CodeContextPages({ max_payload_bytes: 512 });
  assert.throws(() => pages.publish(context, request(context, { page_size: 64 })), { code: "RESULT_TOO_LARGE" });
});
for (const limits of [{ maxPages: 1 }, { maxScopes: 1 }, { maxContextBytes: 512 }, { maxRetainedBytes: 1 }]) test(`context resource ceiling ${Object.keys(limits)[0]} rejects oversized results with RESULT_TOO_LARGE`, () => {
  const context = fixture(), pages = new CodeContextPages(limits);
  assert.throws(() => pages.publish(context, request(context)), { code: "RESULT_TOO_LARGE" });
});

for (const mutation of ["source", "version", "language", "manifest", "profile", "workspace", "generation", "session", "snapshot", "machine", "authority"]) {
  test(`a cursor is invalid after a changed ${mutation} identity`, () => {
    const original = fixture(), pages = new CodeContextPages(), input = request(original), first = pages.publish(original, input);
    let context = structuredClone(original);
    if (mutation === "source") context = replace(context, context.source.sha256, "sha256:" + "e".repeat(64));
    if (mutation === "version") context.source.document_version++;
    if (mutation === "language") context.source.language = "c";
    if (mutation === "manifest") context = replace(context, context.manifest.sha256, "sha256:" + "e".repeat(64));
    if (mutation === "profile") context.profile = "changed-profile";
    if (mutation === "workspace") context.workspace_uri = "file:///different-workspace";
    if (mutation === "generation") context.generation++;
    if (mutation === "session") context.snapshot.session_id += "-changed";
    if (mutation === "snapshot") context.snapshot.snapshot_id += "-changed";
    if (mutation === "machine") context = replace(context, context.machine_source.sha256, "sha256:" + "e".repeat(64));
    if (mutation === "authority") context.authority.evidence_level = "unchecked";
    assert.throws(() => pages.publish(context, { ...input, cursor: first.page.next_cursor }), { code: "INVALID_CURSOR" });
    assert.equal(pages.stats.cursors, 0);
  });
}

test("cursor ownership binds all query arguments and rejects forged or cross-instance tokens", () => {
  const context = fixture(), pages = new CodeContextPages(), input = request(context), first = pages.publish(context, input);
  for (const changes of [{ page_size: 2 }, { profile: context.profile }, { expected_source_sha256: context.source.sha256 },
    { range: { unit: "utf16_code_units", start: 0, end: 200 } }, { source_uri: "file:///different.py" }]) {
    assert.throws(() => pages.publish(context, { ...input, cursor: first.page.next_cursor, ...changes }), { code: "INVALID_CURSOR" });
  }
  assert.throws(() => pages.publish(context, { ...input, cursor: first.page.next_cursor + "forged" }), { code: "INVALID_CURSOR" });
  assert.throws(() => new CodeContextPages().publish(context, { ...input, cursor: first.page.next_cursor }), { code: "INVALID_CURSOR" });
  assert.equal(pages.publish(context, { ...input, cursor: first.page.next_cursor }).page.next_cursor, null);
});

test("expected hash mismatch and invalid ranges never expose current hints", () => {
  const context = fixture(), pages = new CodeContextPages();
  assert.throws(() => pages.publish(context, request(context, { expected_source_sha256: "sha256:" + "f".repeat(64) })), { code: "SOURCE_CHANGED" });
  assert.throws(() => pages.publish(context, request(context, { range: { unit: "utf16_code_units", start: 199, end: 201 } })), { code: "INVALID_ARGUMENT" });
  assert.throws(() => pages.publish(context, request(context, { page_size: 65 })), /configured maximum/);
  assert.throws(() => pages.publish(context, request(context, { arbitrary: true })), /additional properties/);
});

for (const limits of [{ maxContexts: 1 }, { maxCursors: 1 }]) test(`independent context admission evicts oldest retained pages under ${Object.keys(limits)[0]}`, () => {
  const context = fixture(), pages = new CodeContextPages(limits), input = request(context), first = pages.publish(context, input);
  const other = replace(context, context.source.uri, "file:///workspace/other.py");
  assert.equal(pages.publish(other, request(other)).status, "ok");
  assert.ok(pages.stats.contexts <= (limits.maxContexts ?? 16));
  assert.ok(pages.stats.cursors <= (limits.maxCursors ?? 256));
  assert.throws(() => pages.publish(context, { ...input, cursor: first.page.next_cursor }), { code: "INVALID_CURSOR" });
});

test("results detach producer data and explicit invalidation/disposal revoke owned cursors", () => {
  const context = fixture(), original = structuredClone(context), pages = new CodeContextPages(), input = request(context);
  const first = pages.publish(context, input); context.source.language = "mutated";
  assert.equal(first.context.source.language, "python"); assert.throws(() => { first.context.source.language = "x"; }, TypeError);
  const second = pages.publish(original, { ...input, cursor: first.page.next_cursor });
  validateContract("https://computwin.invalid/contracts/memdev/v1/code-context.response.schema.json", second, { request: { ...input, cursor: first.page.next_cursor }, limits: pages.responseLimits });
  pages.invalidate(original.workspace_uri, "file:///unrelated.py"); assert.equal(pages.stats.contexts, 1);
  pages.invalidate(original.workspace_uri, original.source.uri); assert.equal(pages.stats.retainedBytes, 0);
  assert.throws(() => pages.publish(original, { ...input, cursor: first.page.next_cursor }), { code: "INVALID_CURSOR" });
  pages.publish(original, input); pages.dispose(); pages.dispose(); assert.equal(pages.stats.cursors, 0);
  assert.throws(() => pages.publish(original, input), { code: "CANCELLED" });
});

test("invalid limit objects cannot raise bounds or create unencodable error budgets", () => {
  for (const limits of [null, [], { maxScopes: 0 }, { maxPages: NaN }, { max_page_size: 1 }, { surprise: 1 }]) {
    assert.throws(() => new CodeContextPages(limits));
  }
  for (const text of ["😀".repeat(200), '"'.repeat(200), "\uD800".repeat(200)]) {
    const result = codeContextError(new CodeContextError("RESULT_TOO_LARGE", text));
    assert.equal(JSON.parse(JSON.stringify(result)).status, "error"); assert.ok(result.error.message.length > 0); assert.ok(result.error.suggestion);
  }
});
