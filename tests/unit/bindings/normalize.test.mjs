import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fs from "node:fs";
import { mkdtemp, mkdir, realpath, rm, symlink, unlink, writeFile } from "node:fs/promises";
import { syncBuiltinESMExports } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import test from "node:test";
import { validateContract } from "@memdev/contracts";
import { loadManifest, matchSourceBindings, mergeIntent, normalizeBindings } from "@memdev/core";

const base = "https://computwin.invalid/contracts/memdev/v1/";
const uri = path => pathToFileURL(path).href;
const plain = value => JSON.parse(JSON.stringify(value));
const sha = text => `sha256:${createHash("sha256").update(text).digest("hex")}`;
const byCode = code => error => error instanceof Error && error.code === code;
const sourceText = '# 😀\r\ndef pipeline(values):\r\n    return values\r\n\r\ndef pipeline_child():\r\n    return 1\r\n';
const adapter = { name: "controlled-test-adapter", version: "1" };
const symbol = { kind: "symbol", symbol: "pipeline", span: { unit: "utf16_code_units", start: 6, end: 46 } };
const parameter = { kind: "parameter", symbol: "pipeline", parameter: "values", span: { unit: "utf16_code_units", start: 19, end: 25 } };
const child = { kind: "symbol", symbol: "pipeline_child", span: { unit: "utf16_code_units", start: 50, end: 85 } };
const unavailable = document => ({
  source: structuredClone(document), extraction: { state: "unavailable", reason: "No adapter installed for this language." },
  scopes: [], declarations: [], diagnostics: [],
});
const annotation = (id, scope, intent, document) => ({
  id, scope: structuredClone(scope), intent,
  origin: {
    kind: "annotation", adapter: structuredClone(adapter),
    location: { uri: document.uri, sha256: document.sha256, span: { ...scope.span } },
  },
});
const supported = document => ({
  source: structuredClone(document), extraction: { state: "supported", adapter: structuredClone(adapter) },
  scopes: [structuredClone(parameter), structuredClone(child), structuredClone(symbol)],
  declarations: [annotation("annotation:workload", symbol, { access: "random" }, document), annotation("annotation:memory", parameter, { memory_role: "fast-memory" }, document)],
  diagnostics: [],
});
const defaultManifest = () => ({
  version: 1, default_profile: "local", profiles: { local: { machine: "machine.yaml", roles: {} } },
  bindings: [
    { id: "defaults", source: { file: "pipeline.py" }, intent: { target_role: "worker", access: "sequential" } },
    { id: "workload", source: { file: "pipeline.py", language: "python", symbol: "pipeline" }, intent: { objective: "latency" } },
  ],
});
async function project(t, modify = () => {}) {
  const root = await realpath(await mkdtemp(join(tmpdir(), "memdev-normalize-")));
  t.after(() => rm(root, { recursive: true, force: true }));
  const path = join(root, "project");
  await mkdir(path);
  const manifest = defaultManifest();
  modify(manifest);
  await writeFile(join(path, "memdev.json"), JSON.stringify(manifest));
  await writeFile(join(path, "pipeline.py"), sourceText);
  await writeFile(join(path, "other.py"), "other source\n");
  const source = {
    uri: uri(join(path, "pipeline.py")), sha256: sha(sourceText), buffer_origin: "disk", document_version: null,
    utf16_length: sourceText.length, language: "python",
  };
  const configuration = await loadManifest({ workspaceRoot: path });
  return { root, path, configuration, source, extraction: supported(source) };
}

test("manifest files and exact symbols compose with annotation and parameter intent", async t => {
  assert.equal(sourceText.slice(symbol.span.start, symbol.span.end), "def pipeline(values):\r\n    return values");
  assert.equal(sourceText.slice(parameter.span.start, parameter.span.end), "values");
  assert.equal(sourceText.slice(child.span.start, child.span.end), "def pipeline_child():\r\n    return 1");
  const input = await project(t);
  const actual = await normalizeBindings(input);
  assert.deepEqual(actual.declarations.map(item => item.id), ["manifest:defaults", "annotation:workload", "manifest:workload", "annotation:memory"]);
  assert.deepEqual(actual.scopes.map(item => [item.kind, item.symbol]), [["symbol", "pipeline"], ["parameter", "pipeline"], ["symbol", "pipeline_child"]]);
  const declared = actual.declarations.find(item => item.id === "manifest:workload");
  assert.deepEqual(plain(declared.scope), symbol);
  assert.equal(declared.origin.binding_id, "workload");
  assert.deepEqual(plain(declared.origin.location), {
    ...plain(input.configuration.manifest.revision), selector: { collection: "bindings", index: 1 },
  });
  for (const declaration of actual.declarations) validateContract(`${base}intent.schema.json#/$defs/Declaration`, declaration);
  const merged = mergeIntent({ ...actual, scope: parameter });
  assert.deepEqual(plain(merged.effective), { target_role: "worker", memory_role: "fast-memory", access: "random", objective: "latency" });
  assert.deepEqual(plain(merged.field_sources), {
    target_role: ["manifest:defaults"], memory_role: ["annotation:memory"], access: ["annotation:workload"], objective: ["manifest:workload"],
  });
  assert.deepEqual(actual.diagnostics, []);
  assert.equal(Object.hasOwn(actual, "snapshot"), false);
  assert.equal(Object.hasOwn(actual, "role_bindings"), false);
});

test("file declarations require no adapter for C, Rust or an unknown language", async t => {
  const input = await project(t, manifest => { manifest.bindings.pop(); });
  for (const language of ["c", "rust", "custom-language"]) {
    const source = { ...input.source, language };
    const actual = await normalizeBindings({ ...input, source, extraction: unavailable(source) });
    assert.deepEqual(actual.scopes, []);
    assert.deepEqual(actual.diagnostics, []);
    assert.equal(actual.declarations.length, 1);
    assert.deepEqual(plain(mergeIntent({ ...actual, scope: { kind: "file" } }).effective), { target_role: "worker", access: "sequential" });
  }
});

test("unavailable symbol extraction keeps file defaults and a manifest diagnostic", async t => {
  const input = await project(t);
  const actual = await normalizeBindings({ ...input, extraction: unavailable(input.source) });
  assert.deepEqual(actual.declarations.map(item => item.id), ["manifest:defaults"]);
  assert.deepEqual(actual.scopes, []);
  assert.deepEqual(actual.diagnostics.map(item => item.code), ["BINDING_SYMBOL_UNAVAILABLE"]);
  assert.equal(actual.diagnostics[0].location.uri, input.configuration.manifest.revision.uri);
  assert.equal(actual.diagnostics[0].location.selector.index, 1);
});

test("a current parse error yields only file defaults and keeps its source span", async t => {
  const input = await project(t);
  const extraction = {
    ...unavailable(input.source), extraction: { state: "parse_error", adapter },
    diagnostics: [{ id: "parse:1", code: "SOURCE_PARSE_ERROR", severity: "error", message: "Controlled parse failure.",
      location: { uri: input.source.uri, sha256: input.source.sha256, span: { unit: "utf16_code_units", start: sourceText.length, end: sourceText.length } } }],
  };
  const actual = await normalizeBindings({ ...input, extraction });
  assert.deepEqual(actual.scopes, []);
  assert.deepEqual(actual.declarations.map(item => item.id), ["manifest:defaults"]);
  assert.deepEqual(actual.diagnostics.map(item => item.code), ["SOURCE_PARSE_ERROR", "BINDING_SYMBOL_UNAVAILABLE"]);
  assert.deepEqual(plain(actual.diagnostics[0].location), extraction.diagnostics[0].location);
  await assert.rejects(normalizeBindings({ ...input, extraction: { ...extraction, diagnostics: [] } }), byCode("INVALID_DIAGNOSTIC"));
});

test("unavailable and failed extraction cannot carry cached scopes or annotations", async t => {
  const input = await project(t);
  for (const extraction of [{ state: "unavailable", reason: "missing" }, { state: "parse_error", adapter }]) {
    await assert.rejects(normalizeBindings({ ...input, extraction: { ...input.extraction, extraction } }), byCode("INVALID_EXTRACTION"));
  }
});

test("a supported extraction can be empty without becoming unavailable", async t => {
  const input = await project(t, manifest => { manifest.bindings = []; });
  const actual = await normalizeBindings({ ...input, extraction: { ...input.extraction, declarations: [], scopes: [] } });
  assert.equal(actual.extraction.state, "supported");
  assert.deepEqual(actual.declarations, []);
  assert.deepEqual(actual.scopes, []);
  assert.deepEqual(actual.diagnostics, []);
});

test("manifest symbols require exact language and lexical identity, never prefixes", async t => {
  const input = await project(t);
  const extraction = { ...input.extraction, declarations: [], scopes: [structuredClone(child)] };
  const missing = await normalizeBindings({ ...input, extraction });
  assert.deepEqual(missing.declarations.map(item => item.id), ["manifest:defaults"]);
  assert.deepEqual(missing.diagnostics.map(item => item.code), ["BINDING_SYMBOL_NOT_FOUND"]);
  const source = { ...input.source, language: "rust" };
  const wrongLanguage = await normalizeBindings({ ...input, source, extraction: { ...extraction, source } });
  assert.deepEqual(wrongLanguage.declarations.map(item => item.id), ["manifest:defaults"]);
  assert.deepEqual(wrongLanguage.diagnostics.map(item => item.code), ["BINDING_LANGUAGE_MISMATCH"]);
});

test("same-scope manifest and annotation conflicts remain available to the merger", async t => {
  const input = await project(t, manifest => { manifest.bindings[1].intent.access = "sequential"; });
  const actual = await normalizeBindings(input);
  const merged = mergeIntent({ ...actual, scope: symbol });
  assert.deepEqual(plain(merged.effective), { target_role: "worker", objective: "latency" });
  assert.equal(Object.hasOwn(merged.field_sources, "access"), false);
  assert.deepEqual(merged.diagnostics[0].declaration_ids, ["annotation:workload", "manifest:workload"]);
  assert.equal(merged.diagnostics[0].code, "INTENT_CONFLICT");
});

test("matching uses canonical files while annotation locations retain the requested document URI", async t => {
  const input = await project(t, manifest => {
    manifest.bindings.push({ id: "alias", source: { file: "alias.py" }, intent: { target_role: "worker" } });
  });
  const alias = join(input.path, "alias.py");
  await symlink(join(input.path, "pipeline.py"), alias);
  const source = { ...input.source, uri: uri(alias) };
  const actual = await normalizeBindings({ ...input, source, extraction: supported(source) });
  assert.equal(actual.source.uri, uri(alias));
  assert.equal(actual.canonical_source_uri, input.source.uri);
  assert.equal(actual.declarations.find(item => item.id === "annotation:workload").origin.location.uri, uri(alias));
  const file = mergeIntent({ ...actual, scope: { kind: "file" } });
  assert.deepEqual(file.field_sources.target_role, ["manifest:alias", "manifest:defaults"]);
});

test("other files never receive the current file's bindings", async t => {
  const input = await project(t, manifest => {
    manifest.bindings.push({ id: "other", source: { file: "other.py" }, intent: { target_role: "other-worker" } });
  });
  const actual = await normalizeBindings(input);
  assert.equal(actual.declarations.some(item => item.id === "manifest:other"), false);
  const source = { ...input.source, uri: uri(join(input.path, "other.py")), sha256: sha("other source\n"), utf16_length: 13 };
  const other = await normalizeBindings({ ...input, source, extraction: unavailable(source) });
  assert.deepEqual(other.declarations.map(item => item.id), ["manifest:other"]);
});

test("unavailable binding files diagnose exact manifest selectors without losing valid bindings", async t => {
  const input = await project(t, manifest => {
    manifest.bindings.push(
      { id: "missing", source: { file: "missing.py" }, intent: { access: "random" } },
      { id: "directory", source: { file: "folder" }, intent: { access: "random" } },
      { id: "outside", source: { file: "../outside.py" }, intent: { access: "random" } },
    );
  });
  await mkdir(join(input.path, "folder"));
  await writeFile(join(input.root, "outside.py"), "outside\n");
  const actual = await normalizeBindings(input);
  assert.equal(actual.declarations.length, 4);
  assert.deepEqual(actual.diagnostics.map(item => [item.code, item.location.selector.index]), [
    ["BINDING_SOURCE_UNAVAILABLE", 2], ["BINDING_SOURCE_UNAVAILABLE", 3], ["BINDING_SOURCE_OUTSIDE_ROOTS", 4],
  ]);
  for (const diagnostic of actual.diagnostics) {
    assert.equal(diagnostic.location.uri, input.configuration.manifest.revision.uri);
    assert.equal(diagnostic.location.sha256, input.configuration.manifest.revision.sha256);
    validateContract(`${base}common.schema.json#/$defs/Diagnostic`, diagnostic);
  }
  await assert.rejects(matchSourceBindings(input.configuration, uri(join(input.root, "outside.py"))), byCode("PATH_OUTSIDE_ROOTS"));
});

test("all six source identity fields must match the extraction", async t => {
  const input = await project(t);
  const changes = [
    { uri: "file:///other/source.py" }, { sha256: sha("other") }, { utf16_length: sourceText.length + 1 },
    { language: "another" }, { buffer_origin: "editor", document_version: 0 },
  ];
  for (const change of changes) {
    const extraction = { ...input.extraction, source: { ...input.source, ...change } };
    await assert.rejects(normalizeBindings({ ...input, extraction }), byCode("EXTRACTION_REVISION_MISMATCH"));
  }
  const source = { ...input.source, buffer_origin: "editor", document_version: 1 };
  await assert.rejects(normalizeBindings({ ...input, source, extraction: { ...input.extraction, source: { ...source, document_version: 2 } } }), byCode("EXTRACTION_REVISION_MISMATCH"));
});

test("an unsaved editor revision can differ from disk without losing its identity", async t => {
  const input = await project(t);
  const dirty = sourceText + "# unsaved change\r\n";
  const source = { ...input.source, sha256: sha(dirty), utf16_length: dirty.length, buffer_origin: "editor", document_version: 9 };
  const actual = await normalizeBindings({ ...input, source, extraction: supported(source) });
  assert.deepEqual(plain(actual.source), source);
  assert.equal(actual.declarations.find(item => item.id === "annotation:workload").origin.location.sha256, sha(dirty));
  assert.notEqual(actual.source.sha256, sha(sourceText));
});

test("invalid scope inventories and annotation scope or adapter mismatches fail closed", async t => {
  const input = await project(t);
  const mutations = [
    ["INVALID_SCOPE_INVENTORY", extraction => { extraction.scopes.push(structuredClone(symbol)); }],
    ["INVALID_SCOPE_INVENTORY", extraction => { extraction.scopes[0].span.end = sourceText.length + 1; }],
    ["INVALID_SCOPE_INVENTORY", extraction => { extraction.scopes[0].span.start = 0; }],
    ["ANNOTATION_SCOPE_MISMATCH", extraction => { extraction.scopes = [structuredClone(child)]; }],
    ["ANNOTATION_SCOPE_MISMATCH", extraction => { extraction.declarations[0].scope.span.end -= 1; }],
    ["ANNOTATION_ADAPTER_MISMATCH", extraction => { extraction.declarations[0].origin.adapter.version = "old"; }],
    ["REVISION_MISMATCH", extraction => { extraction.declarations[0].origin.location.sha256 = sha("old"); }],
  ];
  for (const [code, mutate] of mutations) {
    const extraction = structuredClone(input.extraction);
    mutate(extraction);
    await assert.rejects(normalizeBindings({ ...input, extraction }), byCode(code));
  }
});

test("adapter diagnostics must stay on the captured source and reference present annotations", async t => {
  const input = await project(t);
  const diagnostic = {
    id: "dynamic:1", code: "DYNAMIC_ANNOTATION", severity: "warning", message: "Computed metadata is not inferred.",
    location: { uri: input.source.uri, sha256: input.source.sha256, span: { unit: "utf16_code_units", start: 0, end: 5 } },
  };
  const actual = await normalizeBindings({ ...input, extraction: { ...input.extraction, diagnostics: [diagnostic] } });
  assert.deepEqual(plain(actual.diagnostics[0]), diagnostic);
  for (const mutate of [
    value => { value.location.sha256 = sha("old"); },
    value => { value.location.uri = input.configuration.manifest.revision.uri; },
    value => { value.location.span.end = sourceText.length + 1; },
    value => { value.declaration_ids = ["absent-annotation"]; },
  ]) {
    const invalid = structuredClone(diagnostic);
    mutate(invalid);
    await assert.rejects(normalizeBindings({ ...input, extraction: { ...input.extraction, diagnostics: [invalid] } }), byCode("INVALID_DIAGNOSTIC"));
  }
  await assert.rejects(normalizeBindings({ ...input, extraction: { ...input.extraction, diagnostics: [diagnostic, diagnostic] } }), byCode("INVALID_DIAGNOSTIC"));
});

test("duplicate annotation IDs and collisions with manifest IDs cannot erase provenance", async t => {
  const input = await project(t);
  const duplicate = structuredClone(input.extraction);
  duplicate.declarations.push(structuredClone(duplicate.declarations[0]));
  await assert.rejects(normalizeBindings({ ...input, extraction: duplicate }), byCode("DUPLICATE_DECLARATION_ID"));
  const collision = structuredClone(input.extraction);
  collision.declarations[0].id = "manifest:defaults";
  await assert.rejects(normalizeBindings({ ...input, extraction: collision }), byCode("DUPLICATE_DECLARATION_ID"));
});

test("input mutations during I/O cannot change the captured normalized result", async t => {
  const input = await project(t);
  const expected = structuredClone(input.source);
  const pending = normalizeBindings(input);
  input.source.sha256 = sha("later");
  input.extraction.declarations[0].intent.access = "sequential";
  input.extraction.scopes[2].symbol = "later-symbol";
  const actual = await pending;
  assert.deepEqual(plain(actual.source), expected);
  assert.equal(actual.declarations.find(item => item.id === "annotation:workload").intent.access, "random");
  assert.equal(actual.scopes[0].symbol, "pipeline");
  assert.throws(() => { actual.declarations[0].intent.target_role = "changed"; }, TypeError);
  assert.throws(() => { actual.scopes.push(symbol); }, TypeError);
});

test("a changed manifest invalidates normalization instead of publishing old bindings", async t => {
  const input = await project(t);
  await writeFile(join(input.path, "memdev.json"), "{");
  await assert.rejects(normalizeBindings(input), byCode("MANIFEST_CHANGED"));
});

test("source and manifest aliases cannot name the same canonical file", async t => {
  const input = await project(t, manifest => {
    manifest.bindings = [{ id: "self", source: { file: "manifest-alias.json" }, intent: { target_role: "worker" } }];
  });
  const alias = join(input.path, "manifest-alias.json");
  await symlink(join(input.path, "memdev.json"), alias);
  const source = {
    ...input.source, uri: uri(alias), sha256: input.configuration.manifest.revision.sha256,
    language: "json", utf16_length: JSON.stringify(input.configuration.manifest.value).length,
  };
  await assert.rejects(normalizeBindings({ ...input, source, extraction: unavailable(source) }), byCode("SOURCE_MANIFEST_COLLISION"));
});

test("a source alias moving during a matching batch invalidates the whole result", async t => {
  const input = await project(t, manifest => {
    manifest.bindings = [
      { id: "alias", source: { file: "alias.py" }, intent: { target_role: "worker" } },
      { id: "later", source: { file: "later.py" }, intent: { access: "random" } },
    ];
  });
  const alias = join(input.path, "alias.py"), later = join(input.path, "later.py");
  await symlink(join(input.path, "pipeline.py"), alias);
  await writeFile(later, "later lookup\n");
  const original = fs.promises.realpath;
  let moved = false;
  const mocked = t.mock.method(fs.promises, "realpath", async function(path, ...args) {
    if (!moved && path === later) {
      moved = true;
      await unlink(alias);
      await symlink(join(input.path, "other.py"), alias);
    }
    return original.call(this, path, ...args);
  });
  syncBuiltinESMExports();
  t.after(() => { mocked.mock.restore(); syncBuiltinESMExports(); });
  await assert.rejects(normalizeBindings(input), byCode("FILE_CHANGED"));
  assert.equal(moved, true, "the controlled real-filesystem change must actually occur");
});
