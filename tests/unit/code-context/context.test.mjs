import assert from "node:assert/strict";
import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { CodeContexts } from "../../../packages/extension/build/codeContext/context.js";
import { SourcePublications } from "../../../packages/extension/build/requests/sourcePublication.js";
import { validateContract } from "../../../packages/contracts/build/index.js";
import { project, setup, sha } from "../freshness/machine-fixture.mjs";
import { Uri } from "../freshness/editor-host.mjs";

const adapter = { name: "controlled-python-extraction", version: "1" };
const symbol = { kind: "symbol", symbol: "pipeline", span: { unit: "utf16_code_units", start: 20, end: 160 } };
const parameter = { kind: "parameter", symbol: "pipeline", parameter: "values", span: { unit: "utf16_code_units", start: 60, end: 95 } };
const parsed = capture => ({ source: capture.source, extraction: { state: "supported", adapter }, scopes: [symbol, parameter],
  declarations: [
    { id: "workload", scope: symbol, intent: { access: "random" } },
    { id: "memory", scope: parameter, intent: { memory_role: "memory" } },
  ].map(item => ({ ...item, origin: { kind: "annotation", adapter, location: { uri: capture.source.uri, sha256: capture.source.sha256, span: item.scope.span } } })), diagnostics: [] });
const parseError = capture => ({ source: capture.source, extraction: { state: "parse_error", adapter }, scopes: [], declarations: [], diagnostics: [{
  id: "parse", code: "SOURCE_PARSE_ERROR", severity: "error", message: "Current controlled parser failure.",
  location: { uri: capture.source.uri, sha256: capture.source.sha256, span: { unit: "utf16_code_units", start: 0, end: 1 } },
}] });

async function fixture(t, options = {}) {
  const projects = await Promise.all(Array.from({ length: options.roots ?? 1 }, () => project()));
  for (const p of projects) {
    p.sourcePath = join(p.path, "source.txt"); p.sourceUri = Uri.file(p.sourcePath).toString();
    await writeFile(p.sourcePath, "x".repeat(200));
    p.manifest.profiles.primary.roles = { worker: { kind: "device", path: "host" }, memory: { kind: "internal_component", owner_path: "host", component_id: "dram" } };
    p.manifest.bindings = [{ id: "file-hints", source: { file: "source.txt" }, intent: { target_role: options.missingRole ? "absent" : options.wrongKind ? "memory" : "worker", access: "sequential" } }];
    await writeFile(join(p.path, "memdev.json"), JSON.stringify(p.manifest));
  }
  let sources, contexts; const gates = [];
  t.after(async () => { for (const gate of gates) gate.resolve(); await contexts?.close(); await sources?.close(); });
  const state = { beforeReply: undefined, extract: options.parsed ? parsed : undefined, captures: 0 };
  const h = setup(t, projects, { async call(client, name, request, callOptions) {
    await state.beforeReply?.(client, name, request, callOptions);
    if (name === "computwin_resolve_machine") return;
    const machine = client.machine; assert.equal(request.snapshot, machine.snapshot);
    if (sha(await readFile(fileURLToPath(machine.source.uri))) !== machine.source.sha256) return {
      contract_version: 1, status: "error", request: { snapshot: structuredClone(machine.snapshot) },
      error: { code: "STALE_SNAPSHOT", message: "Changed model.", retryable: false, diagnostics: [], changed_sources: [{ uri: machine.source.uri, change: "modified" }] },
    };
    const metadata = { contract_version: 1, status: "ok", snapshot: machine.snapshot, source: machine.source,
      authority: { ...machine.authority, policy_satisfied: true }, coverage: machine.coverage };
    const refs = [{ uri: machine.source.uri, sha256: machine.source.sha256, selector: { collection: "components", index: 0 } }];
    if (name === "computwin_inspect_component") return { ...metadata, detail: { entity: request.entity, label: "fixture entity", evidence: [{ category: "modeled", source_refs: refs }],
      properties: { [request.entity.kind === "device" ? "node_kind" : "component_kind"]: {
        state: "known", value: request.entity.kind === "device" ? "compute" : "memory", evidence_index: 0,
      } }, related_counts: { relations: 0 } } };
    if (name === "computwin_list_components") return { ...metadata, items: [], returned_count: 0, total_count: 0, next_cursor: null };
  } });
  sources = new SourcePublications(h.vscode, h.targets, h.machines, { extract(capture, signal) {
    state.captures++;
    return state.extract ? state.extract(capture, signal) : { source: capture.source, extraction: { state: "unavailable", reason: "language_adapter_unavailable" }, scopes: [], declarations: [], diagnostics: [] };
  } });
  contexts = new CodeContexts(sources, h.machines, options.limits);
  if (options.start !== false) for (const p of projects) { await h.select(p); await h.resolve(p); }
  return { ...h, p: projects[0], projects, state, sources, contexts,
    gate() { const gate = h.gate(); gates.push(gate); return gate; },
    get(changes = {}, callOptions, p = projects[0], language = options.parsed ? "python" : "c") {
      return contexts.request({ contract_version: 1, source_uri: p.sourceUri, page_size: 1, ...changes }, { folderUri: p.uri, language }, callOptions);
    },
  };
}

for (const language of ["c", "haskell"]) test(`verified ${language} file hints use an owned native session without a parser`, async t => {
  const h = await fixture(t), delivered = [];
  const result = await h.get({}, { consume: page => { delivered.push(page); } }, h.p, language);
  assert.equal(result.status, "ok"); assert.equal(delivered[0], result);
  assert.equal(result.context.source.language, language); assert.equal(result.context.extraction.state, "unavailable");
  assert.equal(result.context.file_context.effective.access, "sequential");
  assert.equal(result.context.file_context.role_bindings.target_role.entity.path, "host");
  assert.equal(result.context.coverage.runtime, "not_observed"); assert.equal(result.context.authority.evidence_level, "diagnostic_only");
  assert.equal(h.launches.length, 1); assert.equal(h.contexts.pending, 0);
});

test("controlled Python scopes compose exact overrides, full declarations and whole-scope pages", async t => {
  const h = await fixture(t, { parsed: true }), first = await h.get();
  assert.equal(first.status, "ok"); assert.equal(first.context.scopes[0].scope.kind, "symbol");
  assert.equal(first.context.scopes[0].effective.access, "random"); assert.equal(first.context.file_context.effective.access, "sequential");
  const second = await h.get({ cursor: first.page.next_cursor }); assert.equal(second.status, "ok");
  assert.equal(second.context.generation, first.context.generation); assert.deepEqual(second.context.file_context, first.context.file_context);
  assert.equal(second.context.scopes[0].scope.kind, "parameter"); assert.equal(second.context.scopes[0].role_bindings.memory_role.component_kind, "memory");
  assert.deepEqual(second.context.scopes[0].declarations.map(item => item.id), ["manifest:file-hints", "workload", "memory"]);
  validateContract("https://computwin.invalid/contracts/memdev/v1/code-context.response.schema.json", second,
    { request: { contract_version: 1, source_uri: h.p.sourceUri, page_size: 1, cursor: first.page.next_cursor }, limits: h.contexts.pages.responseLimits });
});

for (const setting of ["missingRole", "wrongKind"]) test(`${setting} remains an unresolved role, never a guessed entity`, async t => {
  const h = await fixture(t, { [setting]: true }), result = await h.get(); assert.equal(result.status, "ok");
  const binding = result.context.file_context.role_bindings.target_role;
  assert.equal(binding.state, "unresolved"); assert.equal(binding.entity, undefined);
  assert.equal(binding.reason, setting === "missingRole" ? "missing_role" : "wrong_kind");
  assert.equal(result.context.file_context.diagnostics[0].id, binding.diagnostic_id);
});

test("equal-specificity conflicts omit the field while retaining both origins", async t => {
  const h = await fixture(t, { parsed: true });
  h.state.extract = capture => { const result = parsed(capture); result.declarations.push({ ...structuredClone(result.declarations[0]), id: "other-workload", intent: { access: "sequential" } }); return result; };
  const result = await h.get(); assert.equal(result.status, "ok"); const scope = result.context.scopes[0];
  assert.equal(scope.effective.access, undefined); assert.equal(scope.field_sources.access, undefined);
  const conflict = scope.diagnostics.find(item => item.code === "INTENT_CONFLICT");
  assert.deepEqual(conflict.declaration_ids, ["other-workload", "workload"]);
});

test("parser failure revokes earlier cursors and returns current file hints without old annotations", async t => {
  const h = await fixture(t, { parsed: true }), first = await h.get(); assert.equal(first.status, "ok");
  h.state.extract = parseError;
  const broken = await h.get(); assert.equal(broken.status, "ok"); assert.equal(broken.context.extraction.state, "parse_error");
  assert.deepEqual(broken.context.scopes, []); assert.equal(broken.context.diagnostics[0].code, "SOURCE_PARSE_ERROR");
  assert.equal(broken.context.file_context.declarations.length, 1); assert.equal(broken.context.file_context.role_bindings.target_role.state, "resolved");
  assert.equal((await h.get({ cursor: first.page.next_cursor })).error.code, "INVALID_CURSOR");
  h.state.extract = parsed; assert.equal((await h.get()).status, "ok");
});

for (const mutation of ["text", "version", "model", "manifest"]) test(`missed ${mutation} edits during final verification never reach a code-context consumer`, async t => {
  const h = await fixture(t, { parsed: true }), doc = await h.vscode.workspace.openTextDocument(Uri.file(h.p.sourcePath)); doc.languageId = "python";
  const delivered = []; let changed = false;
  h.state.beforeReply = async (_client, name) => {
    if (changed || h.state.captures !== 2 || name !== "computwin_list_dependencies") return; changed = true;
    if (mutation === "text") doc.text = "y" + doc.text.slice(1);
    if (mutation === "version") doc.version++;
    if (mutation === "model") await writeFile(join(h.p.path, "machine.yaml"), "changed model\n");
    if (mutation === "manifest") { h.p.manifest.bindings[0].intent.access = "random"; await writeFile(join(h.p.path, "memdev.json"), JSON.stringify(h.p.manifest)); }
  };
  const result = await h.get({}, { consume: value => { delivered.push(value); } });
  assert.equal(changed, true); assert.equal(result.status, "error"); assert.equal(result.context, undefined); assert.deepEqual(delivered, []);
  assert.equal(h.contexts.pages.stats.cursors, 0);
});

test("changes to extraction with unchanged bytes cannot mix scope bundles from two captures", async t => {
  const h = await fixture(t, { parsed: true });
  h.state.extract = capture => { const value = parsed(capture); if (h.state.captures === 2) value.declarations[0].intent.access = "sequential"; return value; };
  const result = await h.get(); assert.equal(result.status, "error"); assert.equal(result.error.code, "SOURCE_CHANGED");
});

test("source/profile expectations reject mismatches and no machine request starts a child", async t => {
  const h = await fixture(t, { start: false });
  assert.equal((await h.get()).error.code, "MACHINE_UNAVAILABLE"); assert.equal(h.launches.length, 0);
  await h.select(h.p); await h.resolve(h.p);
  assert.equal((await h.get({ profile: "secondary" })).error.code, "MACHINE_UNAVAILABLE");
  assert.equal((await h.get({ expected_source_sha256: "sha256:" + "f".repeat(64) })).error.code, "SOURCE_CHANGED");
  assert.equal(h.machines.current(h.p.uri).target.selection.profile, "primary"); assert.equal(h.launches.length, 1);
});

test("request data and consumer callbacks are captured before asynchronous work", async t => {
  const h = await fixture(t), input = { contract_version: 1, source_uri: h.p.sourceUri }, route = { folderUri: h.p.uri, language: "c" }, received = [];
  const options = { consume: value => { received.push(value); } };
  const pending = h.contexts.request(input, route, options); input.source_uri = "file:///changed.c"; route.language = "python"; options.consume = () => assert.fail("mutated consumer");
  const result = await pending; assert.equal(result.status, "ok"); assert.equal(result.context.source.language, "c"); assert.equal(received[0], result);
});

test("replacement, external cancellation and close wait for actual extraction cleanup", async t => {
  const h = await fixture(t), entered = h.gate(), release = h.gate(); let count = 0;
  h.state.extract = async capture => { if (++count === 1) { entered.resolve(); await release.promise; } return parsed(capture); };
  const old = h.get(); await entered.promise; const current = await h.get(); assert.equal(current.status, "ok");
  assert.equal(h.contexts.pending, 1); let closed = false; const closing = h.contexts.close().then(() => { closed = true; });
  await Promise.resolve(); assert.equal(closed, false); release.resolve(); await closing;
  assert.equal((await old).status, "error"); assert.equal(h.contexts.pending, 0); assert.equal(h.contexts.pages.stats.cursors, 0);
  assert.equal((await h.get()).error.code, "CANCELLED");
});

test("an external abort withholds delivery and keeps the slot until extraction settles", async t => {
  const h = await fixture(t), entered = h.gate(), release = h.gate(), cancellation = new AbortController(), delivered = [];
  h.state.extract = async capture => { entered.resolve(); await release.promise; return parsed(capture); };
  const work = h.get({}, { signal: cancellation.signal, consume: value => { delivered.push(value); } });
  await entered.promise; cancellation.abort(); assert.equal(h.contexts.pending, 1); release.resolve();
  const result = await work; assert.equal(result.error.code, "CANCELLED"); assert.deepEqual(delivered, []); assert.equal(h.contexts.pending, 0);
});

for (const trigger of ["consumer", "abort"]) test(`a reentrant ${trigger} replacement stays current`, async t => {
  const h = await fixture(t), entered = h.gate(), release = h.gate(); let replacement, calls = 0;
  if (trigger === "abort") h.state.extract = async (capture, signal) => {
    if (++calls === 1) { signal.addEventListener("abort", () => { replacement = h.get(); }, { once: true }); entered.resolve(); await release.promise; }
    return parsed(capture);
  };
  const old = h.get({}, trigger === "consumer" ? { consume() { replacement = h.get(); } } : undefined);
  let middle;
  if (trigger === "abort") { await entered.promise; middle = h.get(); release.resolve(); }
  assert.equal((await old).status, "error"); if (middle) assert.equal((await middle).status, "error");
  assert.equal((await replacement).status, "ok");
});


test("invalid consumers cannot leave a usable partial page or cursor", async t => {
  const h = await fixture(t, { parsed: true });
  const result = await h.get({}, { consume: () => Promise.resolve() });
  assert.equal(result.status, "error"); assert.equal(result.error.code, "INVALID_ARGUMENT"); assert.equal(h.contexts.pages.stats.cursors, 0);
});

test("two roots, source invalidation and remove/reopen keep cursor ownership isolated", async t => {
  const h = await fixture(t, { roots: 2, parsed: true }), [a, b] = h.projects;
  const first = await h.get({}, undefined, a), second = await h.get({}, undefined, b);
  h.file("change", a.sourcePath);
  assert.equal((await h.get({ cursor: first.page.next_cursor }, undefined, a)).error.code, "INVALID_CURSOR");
  assert.equal((await h.get({ cursor: second.page.next_cursor }, undefined, b)).status, "ok");
  h.folders([], [a.folder]); h.folders([a.folder], []); await h.targets.settled();
  assert.equal((await h.get({ cursor: first.page.next_cursor }, undefined, a)).error.code, "INVALID_CURSOR");
  assert.equal((await h.get({}, undefined, a)).error.code, "MACHINE_UNAVAILABLE");
});

test("AI context and diagnostics can publish the same current source without superseding each other", async t => {
  const h = await fixture(t), gate = h.gate(); let enter;
  const entered = new Promise(resolve => { enter = resolve; });
  h.state.extract = async capture => {
    if (h.state.captures === 1) { enter(); await gate.promise; }
    return { source: capture.source, extraction: { state: "unavailable", reason: "language_adapter_unavailable" }, scopes: [], declarations: [], diagnostics: [] };
  };
  const ai = h.get(); await entered;
  const diagnostics = h.sources.publish({ folderUri: h.p.uri, sourceUri: h.p.sourceUri, language: "c" });
  gate.resolve();
  const [context, findings] = await Promise.all([ai, diagnostics]);
  assert.equal(context.status, "ok"); assert.equal(findings.status, "published");
  assert.equal(context.context.source.sha256, findings.publication.identity.source.sha256);
  assert.equal(context.context.snapshot.fingerprint, findings.publication.result.machine.snapshot.fingerprint);
});
