import assert from "node:assert/strict";
import test from "node:test";
import fs from "node:fs";
import { syncBuiltinESMExports } from "node:module";
import { readFile, symlink, unlink, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { SourcePublications } from "../../../packages/extension/build/requests/sourcePublication.js";
import { activate, deactivate } from "../../../packages/extension/build/extension.js";
import { project, setup, sha } from "./machine-fixture.mjs";
import { dependencyFixture } from "./dependency-fixture.mjs";
import { host, Uri } from "./editor-host.mjs";
import { DiagnosticCollections } from "../../../packages/extension/build/diagnostics/collections.js";
import { bindingDiagnosticFindings, projectDiagnostics } from "../../../packages/extension/build/diagnostics/projection.js";

const text = "\uFEFF// 😀\r\nint main(void) { return 0; }\r\n";
const fileScope = { kind: "file" }, device = { kind: "device", path: "host" };
const adapter = { name: "controlled-extractor", version: "1" };
const unavailable = ({ source }) => ({ source, extraction: { state: "unavailable", reason: "test_unavailable" }, scopes: [], declarations: [], diagnostics: [] });
const parsed = capture => ({ ...unavailable(capture), extraction: { state: "supported", adapter } });
const parseError = capture => ({ ...unavailable(capture), extraction: { state: "parse_error", adapter }, diagnostics: [{
  id: "syntax", code: "SOURCE_PARSE_ERROR", severity: "error", message: "Controlled parse failure.",
  location: { uri: capture.source.uri, sha256: capture.source.sha256, span: { unit: "utf16_code_units", start: 0, end: 1 } },
}] });

async function fixture(t, options = {}) {
  const projects = await Promise.all(Array.from({ length: options.roots ?? 1 }, () => project()));
  for (const p of projects) {
    p.sourcePath = join(p.path, "source.c"); p.sourceUri = Uri.file(p.sourcePath).toString();
    p.manifest.profiles.primary.roles.worker = device;
    p.manifest.bindings = [{ id: "file-defaults", source: { file: options.bindingAlias ? "bound.c" : "source.c" }, intent: { target_role: "worker", access: "sequential" } }];
    await writeFile(join(p.path, "memdev.json"), JSON.stringify(p.manifest));
    await writeFile(p.sourcePath, text);
    if (options.bindingAlias) await symlink(p.sourcePath, join(p.path, "bound.c"));
  }
  let sources;
  const waits = [], records = new Map();
  t.after(async () => { for (const gate of waits) gate.resolve(); await sources?.close(); });
  const h = setup(t, projects, { async call(client, name, request, callOptions) {
    await options.beforeReply?.(client, name, request, callOptions);
    if (name === "computwin_resolve_machine") {
      const machine = dependencyFixture(Uri.file(client.cwd).toString()).input.machine;
      const bytes = await readFile(fileURLToPath(request.source_uri));
      machine.source.uri = request.source_uri; machine.source.sha256 = sha(bytes);
      machine.snapshot.session_id += "-" + client.id;
      const inputs = [{ kind: "file", uri: request.source_uri, sha256: sha(bytes), bytes: String(bytes.length), roles: ["entry"] }];
      if (options.dependency) {
        const path = join(client.cwd, "other.yaml"), extra = await readFile(path);
        inputs.push({ kind: "file", uri: Uri.file(path).toString(), sha256: sha(extra), bytes: String(extra.length), roles: ["catalog"] });
      }
      machine.dependencies.count = inputs.length; records.set(client, inputs); client.machine = machine;
      return machine;
    }
    const machine = client.machine;
    assert.equal(request.snapshot, machine.snapshot, "queries keep the original owned native handle");
    for (const record of records.get(client)) if (sha(await readFile(fileURLToPath(record.uri))) !== record.sha256) {
      return { contract_version: 1, status: "error", error: { code: "STALE_SNAPSHOT", message: "Native dependency changed.", retryable: false, diagnostics: [], changed_sources: [{ uri: record.uri, change: "modified" }] },
        request: { snapshot: structuredClone(machine.snapshot) } };
    }
    const metadata = { contract_version: 1, status: "ok", snapshot: machine.snapshot, source: machine.source,
      authority: { ...machine.authority, policy_satisfied: machine.authority.policy_satisfied ?? true }, coverage: machine.coverage };
    const refs = [{ uri: machine.source.uri, sha256: machine.source.sha256, selector: { collection: "components", index: 0 } }];
    if (name === "computwin_inspect_component") return { ...metadata, detail: { entity: request.entity, label: "host", evidence: [{ category: "modeled", source_refs: refs }],
      properties: { node_kind: { state: "known", value: "compute", evidence_index: 0 } }, related_counts: { relations: 0 } } };
    if (name === "computwin_list_components") return { ...metadata, items: [], returned_count: 0, total_count: 0, next_cursor: null };
    assert.equal(name, "computwin_list_dependencies");
    const all = records.get(client), offset = Number(request.cursor ?? 0), items = all.slice(offset, offset + request.page_size), end = offset + items.length;
    return { ...metadata, items, returned_count: items.length, total_count: all.length, next_cursor: end < all.length ? String(end) : null };
  } });
  sources = new SourcePublications(h.vscode, h.targets, h.machines, { ...(options.extract ? { extract: options.extract } : {}), ...(options.limits ? { limits: options.limits } : {}) });
  for (const p of projects) { await h.select(p); await h.resolve(p); }
  return { ...h, projects, p: projects[0], sources,
    gate() { const gate = h.gate(); waits.push(gate); return gate; },
    publish(p = projects[0], changes = {}, callOptions) { return sources.publish({ folderUri: p.uri, sourceUri: p.sourceUri, language: "c", ...changes }, callOptions); },
    current(outcome) { return h.targets.publications.current(outcome.publication.identity, outcome.publication.result.context.scope); },
  };
}

test("language-neutral file hints preserve disk bytes, UTF-16 coordinates and owned native queries", async t => {
  const h = await fixture(t), result = await h.publish();
  assert.equal(result.status, "published");
  assert.deepEqual({ ...result.publication.result.source }, { uri: h.p.sourceUri, sha256: sha(text), buffer_origin: "disk", document_version: null, utf16_length: text.length, language: "c" });
  assert.equal(result.bindings.extraction.state, "unavailable");
  assert.equal(result.publication.result.context.effective.access, "sequential");
  assert.equal(result.publication.result.context.role_bindings.target_role.state, "resolved");
  assert.equal(result.publication.result.context.role_bindings.target_role.node_kind, "compute");
  assert.equal(result.publication.result.context.declarations[0].origin.binding_id, "file-defaults");
  assert.equal(result.publication.result.machine.coverage.runtime, "not_observed");
  assert.deepEqual(h.clients[0].calls.slice(-3).map(item => item.name), ["computwin_inspect_component", "computwin_list_components", "computwin_list_dependencies"]);
  assert.equal(h.current(result), result.publication);
  assert.ok(Object.isFrozen(result.bindings.declarations));
  assert.notEqual(result.publication.identity.machine.snapshot, h.clients[0].machine.snapshot);
});

test("unsaved buffers use their actual text, version and language instead of saved disk hints", async t => {
  const h = await fixture(t), doc = await h.vscode.workspace.openTextDocument(Uri.file(h.p.sourcePath));
  doc.text = "# unsaved 😀\r\nprint('inert')\r\n"; doc.languageId = "python"; h.change(doc, true);
  const result = await h.publish();
  assert.equal(result.status, "published");
  assert.deepEqual({ ...result.publication.result.source }, { uri: h.p.sourceUri, sha256: sha(doc.text), buffer_origin: "editor", document_version: doc.version, utf16_length: doc.text.length, language: "python" });
  assert.equal(await readFile(h.p.sourcePath, "utf8"), text);
  h.close(doc);
  assert.equal(h.current(result), undefined);
  assert.equal((await h.publish()).publication.result.source.buffer_origin, "disk");
});

test("injected static extraction composes exact scope hints and rejects invented spans", async t => {
  const scope = { kind: "symbol", symbol: "main", span: { unit: "utf16_code_units", start: 9, end: text.length - 2 } };
  const h = await fixture(t, { extract: capture => ({ ...parsed(capture), scopes: [scope], declarations: [{
    id: "annotation:main", scope, intent: { access: "random" }, origin: { kind: "annotation", adapter,
      location: { uri: capture.source.uri, sha256: capture.source.sha256, span: scope.span } },
  }] }) });
  const result = await h.publish(h.p, { scope });
  assert.equal(result.status, "published");
  assert.equal(result.publication.result.context.effective.access, "random");
  assert.deepEqual(result.publication.result.context.field_sources.access, ["annotation:main"]);
  const invalid = await h.publish(h.p, { scope: { ...scope, span: { ...scope.span, end: scope.span.end - 1 } } });
  assert.equal(invalid.status, "failed"); assert.equal(invalid.error.code, "SCOPE_UNAVAILABLE");
  assert.equal(h.current(result), undefined);
});

test("parse failure clears current declarations and retains only a current parse diagnostic", async t => {
  let broken = false;
  const h = await fixture(t, { extract: capture => broken ? parseError(capture) : parsed(capture) });
  const prior = await h.publish(); assert.equal(prior.status, "published"); broken = true;
  const failed = await h.publish();
  assert.equal(failed.status, "failed"); assert.equal(failed.error.code, "PARSE_ERROR");
  assert.equal(failed.error.bindings.diagnostics[0].location.sha256, sha(text));
  assert.deepEqual(failed.error.bindings.scopes, []);
  assert.equal(h.current(prior), undefined); assert.equal(h.targets.publications.stats.entries, 0);
});

for (const obsoleteFailure of [false, true]) test(`late extraction ${obsoleteFailure ? "failure" : "success"} cannot replace a newer publication`, async t => {
  let call = 0, entered, release;
  const h = await fixture(t, { async extract(capture, signal) {
    if (++call === 1) { entered.resolve(signal); await release.promise; if (obsoleteFailure) throw new Error("late parse failure"); }
    return parsed(capture);
  } });
  entered = h.gate(); release = h.gate();
  const old = h.publish(), signal = await entered.promise;
  const newer = await h.publish(); assert.equal(newer.status, "published"); assert.equal(signal.aborted, true);
  assert.equal(h.sources.pending, 1); release.resolve();
  assert.deepEqual(await old, { status: "superseded" }); assert.equal(h.current(newer), newer.publication);
});

test("a disk source edit during final native verification is rejected without a watcher event", async t => {
  let armed = false, p;
  const h = await fixture(t, { async beforeReply(_client, name) {
    if (armed && name === "computwin_list_dependencies") { armed = false; await writeFile(p.sourcePath, text.replace("return 0", "return 1")); }
  } }); p = h.p; armed = true;
  const result = await h.publish(); assert.equal(result.status, "failed"); assert.equal(result.error.code, "SOURCE_CHANGED");
  assert.equal(h.targets.publications.stats.entries, 0);
});

test("a buffer opened without an event during the final disk read cannot publish disk context", async t => {
  const h = await fixture(t), original = fs.promises.open;
  let captures = 0;
  const hook = t.mock.method(fs.promises, "open", async (...args) => {
    const file = await original(...args);
    if (args[0] === h.p.sourcePath && ++captures === 2) {
      const close = file.close.bind(file);
      file.close = async () => {
        await close();
        h.vscode.workspace.textDocuments.push({ uri: Uri.file(h.p.sourcePath), isClosed: false, isDirty: true, version: 3, languageId: "c", getText: () => "unsaved during final disk read" });
      };
    }
    return file;
  });
  syncBuiltinESMExports();
  t.after(() => { hook.mock.restore(); syncBuiltinESMExports(); });
  const result = await h.publish(); assert.equal(result.status, "failed"); assert.equal(result.error.code, "SOURCE_CHANGED");
  assert.equal(h.targets.publications.stats.entries, 0);
});

for (const change of ["text", "version", "language", "close"]) test(`missed editor ${change} events cannot publish an earlier capture`, async t => {
  let armed = false, doc, h;
  h = await fixture(t, { beforeReply(_client, name) {
    if (armed && name === "computwin_list_dependencies") {
      armed = false;
      if (change === "text") doc.text = doc.text.replace("return 0", "return 1");
      if (change === "version") doc.version++;
      if (change === "language") doc.languageId = "rust";
      if (change === "close") { doc.isClosed = true; h.vscode.workspace.textDocuments = []; }
    }
  } });
  doc = await h.vscode.workspace.openTextDocument(Uri.file(h.p.sourcePath)); armed = true;
  const result = await h.publish(); assert.equal(result.status, "failed"); assert.equal(result.error.code, "SOURCE_CHANGED");
  assert.equal(h.targets.publications.stats.entries, 0);
});

test("the final source capture follows asynchronous selected-target verification", async t => {
  const h = await fixture(t), original = h.targets.verifySelected.bind(h.targets);
  let calls = 0;
  h.targets.verifySelected = async (...args) => { await original(...args); if (++calls === 2) await writeFile(h.p.sourcePath, text + "// later\n"); };
  const result = await h.publish(); assert.equal(result.status, "failed"); assert.equal(result.error.code, "SOURCE_CHANGED");
});

test("a manifest source alias retargeted during verification cannot retain its old binding", async t => {
  let armed = false, p;
  const h = await fixture(t, { bindingAlias: true, async beforeReply(_client, name) {
    if (armed && name === "computwin_list_dependencies") {
      armed = false; await unlink(join(p.path, "bound.c")); await symlink(join(p.path, "other.c"), join(p.path, "bound.c"));
    }
  } }); p = h.p; await writeFile(join(p.path, "other.c"), text); armed = true;
  const result = await h.publish(); assert.equal(result.status, "failed"); assert.equal(result.error.code, "SOURCE_CHANGED");
  assert.equal(h.targets.publications.stats.entries, 0);
  const recovered = await h.publish(); assert.equal(recovered.status, "published");
  assert.deepEqual(recovered.bindings.declarations, []);
});

test("native final verification checks a dependency beyond the entry file", async t => {
  let armed = false, path;
  const h = await fixture(t, { dependency: true, async beforeReply(_client, name) {
    if (armed && name === "computwin_list_dependencies") { armed = false; await writeFile(path, "changed catalog dependency\n"); }
  } }); path = join(h.p.path, "other.yaml"); armed = true;
  const result = await h.publish(); assert.equal(result.status, "failed");
  assert.equal(result.error.native.error.code, "STALE_SNAPSHOT");
  assert.equal(h.targets.publications.stats.entries, 0);
});

for (const input of ["manifest", "machine"]) test(`missed ${input} edits cannot publish current context`, async t => {
  let entered, release;
  const h = await fixture(t, { async extract(capture) { entered.resolve(); await release.promise; return unavailable(capture); } });
  entered = h.gate(); release = h.gate(); const result = h.publish(); await entered.promise;
  if (input === "manifest") { h.p.manifest.bindings[0].intent.access = "random"; await writeFile(join(h.p.path, "memdev.json"), JSON.stringify(h.p.manifest)); }
  else await writeFile(join(h.p.path, "machine.yaml"), "changed saved entry\n");
  release.resolve(); const outcome = await result; assert.equal(outcome.status, "failed");
  assert.equal(h.targets.publications.stats.entries, 0);
});

test("dirty machine buffers block publication even when their edit event was missed", async t => {
  const h = await fixture(t), doc = await h.vscode.workspace.openTextDocument(Uri.file(join(h.p.path, "machine.yaml")));
  doc.isDirty = true; doc.text += "# unapplied";
  assert.notEqual((await h.publish()).status, "published");
  assert.equal(h.targets.publications.stats.entries, 0); assert.equal(h.targets.selected(h.p.uri), undefined);
});

test("source watchers and workspace removal invalidate only their own root", async t => {
  const h = await fixture(t, { roots: 2 }), [a, b] = h.projects;
  const first = await h.publish(a), second = await h.publish(b);
  assert.equal(first.status, "published"); assert.equal(second.status, "published");
  h.file("change", a.sourcePath);
  assert.equal(h.current(first), undefined); assert.equal(h.current(second), second.publication);
  h.folders([], [b.folder]); assert.equal(h.current(second), undefined);
  assert.equal(h.targets.publications.stats.entries, 0);
});

test("profile changes and trust loss cancel extraction and clear retained publications", async t => {
  let block = false, entered, release;
  const h = await fixture(t, { async extract(capture) { if (block) { entered.resolve(); await release.promise; } return unavailable(capture); } });
  const prior = await h.publish(); assert.equal(prior.status, "published");
  entered = h.gate(); release = h.gate(); block = true;
  const old = h.publish(); await entered.promise; await h.select(h.p, "secondary"); release.resolve();
  assert.equal((await old).status, "superseded"); assert.equal(h.current(prior), undefined);
  block = false; await h.resolve(h.p); const next = await h.publish(); assert.equal(next.status, "published");
  entered = h.gate(); release = h.gate(); block = true;
  const untrusted = h.publish(); await entered.promise; h.vscode.workspace.isTrusted = false; release.resolve();
  assert.equal((await untrusted).status, "superseded"); assert.equal(h.current(next), undefined);
});

test("source aliases outside allowed roots fail, and one open alias supplies the actual buffer", async t => {
  const h = await fixture(t, { roots: 2 });
  const alias = join(h.p.path, "alias.c"); await symlink(h.p.sourcePath, alias);
  const doc = await h.vscode.workspace.openTextDocument(Uri.file(alias)); doc.text = "unsaved alias 😀"; h.change(doc, true);
  const result = await h.publish(); assert.equal(result.status, "published"); assert.equal(result.publication.result.source.sha256, sha(doc.text));
  const duplicate = await h.vscode.workspace.openTextDocument(Uri.file(h.p.sourcePath));
  assert.equal((await h.publish()).error.code, "INVALID_SOURCE"); h.close(doc); h.close(duplicate);
  const outside = join(h.p.path, "outside.c"); await symlink(h.projects[1].sourcePath, outside);
  assert.equal((await h.publish(h.p, { sourceUri: Uri.file(outside).toString() })).error.code, "INVALID_SOURCE");
});

test("invalid Unicode, malformed UTF-8 and oversized sources never reach extraction", async t => {
  let calls = 0;
  const h = await fixture(t, { limits: { maxSourceBytes: 64 }, extract(capture) { calls++; return unavailable(capture); } });
  await writeFile(h.p.sourcePath, Buffer.from([0xc0, 0xaf])); assert.equal((await h.publish()).status, "failed");
  await writeFile(h.p.sourcePath, "x".repeat(65)); assert.equal((await h.publish()).status, "published");
  await writeFile(h.p.sourcePath, text);
  const doc = await h.vscode.workspace.openTextDocument(Uri.file(h.p.sourcePath)); doc.text = "\ud800";
  assert.equal((await h.publish()).error.code, "INVALID_SOURCE"); assert.equal(calls, 1);
});

test("pending capacity includes ignored cancellation, and close waits for extractor cleanup", async t => {
  let entered, release, cleaned = false;
  const h = await fixture(t, { limits: { maxPending: 1 }, async extract(capture, signal) {
    entered.resolve(signal); try { await release.promise; return unavailable(capture); } finally { cleaned = true; }
  } }); entered = h.gate(); release = h.gate();
  const pending = h.publish(), signal = await entered.promise;
  const closing = h.sources.close(); assert.equal(h.sources.close(), closing); assert.equal(signal.aborted, true);
  let closed = false; void closing.then(() => { closed = true; }); await Promise.resolve();
  assert.equal(closed, false); assert.equal(cleaned, false); assert.equal(h.sources.pending, 1);
  assert.throws(() => h.publish(), { code: "CLOSED" }); release.resolve();
  assert.equal((await pending).status, "superseded"); await closing;
  assert.equal(cleaned, true); assert.equal(h.sources.pending, 0); assert.equal(h.targets.publications.stats.entries, 0);
  assert.equal(h.targets.publications.stats.closed, false, "targets retain ownership of the shared coordinator");
});

test("pre-execution cancellation does no extraction and releases the pending slot", async t => {
  let calls = 0;
  const h = await fixture(t, { extract(capture) { calls++; return unavailable(capture); } });
  const cancel = new AbortController(); cancel.abort();
  assert.deepEqual(await h.publish(h.p, {}, { signal: cancel.signal }), { status: "superseded" });
  assert.equal(calls, 0); assert.equal(h.sources.pending, 0);
});

test("activation exposes one adapter and deactivation closes it without starting a machine", async () => {
  const h = host([]), targets = activate(h.vscode, h.context), sources = targets.sourcePublications;
  assert.ok(sources instanceof SourcePublications); assert.equal(sources.pending, 0);
  assert.throws(() => { targets.sourcePublications = null; }, TypeError);
  for (const item of h.context.subscriptions.toReversed()) item.dispose(); await deactivate();
  assert.throws(() => sources.publish({}), { code: "CLOSED" });
  assert.equal(h.events.change.listeners.size, 0); assert.equal(h.contentProviders.size, 0);
});

test("current source consumers receive immutable exact capture and the callback is captured before deferral", async t => {
  const h = await fixture(t), doc = await h.vscode.workspace.openTextDocument(Uri.file(h.p.sourcePath));
  doc.text = "# current unsaved 😀\n"; doc.languageId = "python"; h.change(doc, true);
  let seen;
  const options = { consume(current) {
    seen = current; assert.equal(h.targets.publications.current(current.publication.identity, fileScope), current.publication);
    assert.ok(Object.isFrozen(current)); assert.ok(Object.isFrozen(current.capture)); assert.ok(Object.isFrozen(current.capture.source));
    assert.ok(Object.isFrozen(current.bindings.declarations));
  } };
  const work = h.publish(h.p, {}, options); options.consume = () => { throw new Error("mutated callback used"); };
  const result = await work; assert.equal(result.status, "published"); assert.equal(seen.kind, "published");
  assert.equal(seen.capture.text, doc.text); assert.equal(seen.capture.source.document_version, doc.version);
  assert.equal(seen.capture.source.sha256, sha(doc.text)); assert.equal(seen.publication, result.publication);
});

test("verified parse failures clear old context first and can publish current Problems through E11", async t => {
  let broken = false;
  const h = await fixture(t, { extract: capture => broken ? parseError(capture) : unavailable(capture) });
  const sink = new DiagnosticCollections(h.vscode), key = { folderUri: h.p.uri, channel: "source", sourceUri: h.p.sourceUri };
  t.after(() => sink.dispose());
  const events = [];
  const subscription = h.sources.onDidInvalidate(event => { events.push(event.reason); sink.clearRoot(event.folderUri); }); t.after(() => subscription.dispose());
  const previous = await h.publish(); broken = true;
  let consumed;
  const result = await h.publish(h.p, {}, { consume(current) {
    assert.equal(h.current(previous), undefined); assert.equal(events.at(-1), "parse_error"); consumed = current;
    const ticket = sink.begin(key), findings = bindingDiagnosticFindings(current.bindings.diagnostics, current.bindings.declarations);
    assert.equal(sink.publish(ticket, projectDiagnostics({ reportUri: ticket.reportUri, caption: "Current syntax",
      findings, documents: [{ uri: current.capture.source.uri, text: current.capture.text }] })), true);
  } });
  assert.equal(result.status, "failed"); assert.equal(result.error.code, "PARSE_ERROR"); assert.equal(consumed.kind, "parse_error");
  assert.equal(consumed.identity.source.sha256, sha(text)); assert.equal(h.targets.publications.stats.entries, 0);
  assert.equal(h.diagnosticCollections.at(-1).get(Uri.parse(h.p.sourceUri))[0].code, "SOURCE_PARSE_ERROR");
  h.file("change", h.p.sourcePath); assert.equal(h.diagnosticCollections.at(-1).disposed, true);
});

test("a reentrant source consumer cannot retain an obsolete result over its replacement", async t => {
  const h = await fixture(t); let replacement, consumed = 0;
  const first = await h.publish(h.p, {}, { consume() { replacement = h.publish(h.p, {}, { consume() { consumed++; } }); } });
  assert.equal(first.status, "superseded"); const next = await replacement;
  assert.equal(next.status, "published"); assert.equal(consumed, 1); assert.equal(h.current(next), next.publication);
});

test("parse-error invalidation can start a replacement that the obsolete parse result cannot erase", async t => {
  let broken = true, replacement, oldConsumed = false;
  const h = await fixture(t, { extract: capture => broken ? parseError(capture) : unavailable(capture) });
  const subscription = h.sources.onDidInvalidate(event => {
    if (event.reason === "parse_error" && broken) { broken = false; replacement = h.publish(); }
  }); t.after(() => subscription.dispose());
  const old = await h.publish(h.p, {}, { consume() { oldConsumed = true; } });
  assert.equal(old.status, "superseded"); assert.equal(oldConsumed, false);
  const next = await replacement; assert.equal(next.status, "published"); assert.equal(h.current(next), next.publication);
});

test("missed source and native edits never reach a current source consumer", async t => {
  for (const native of [false, true]) {
    let h, calls = 0;
    h = await fixture(t, { async extract(capture) {
      const path = native ? join(h.p.path, "machine.yaml") : h.p.sourcePath;
      await writeFile(path, (await readFile(path, "utf8")) + "# missed edit\n"); return unavailable(capture);
    } });
    assert.notEqual((await h.publish(h.p, {}, { consume() { calls++; } })).status, "published"); assert.equal(calls, 0);
  }
});

test("consumer failure clears current scope and emits invalidation, then a fresh request recovers", async t => {
  const h = await fixture(t), reasons = [], subscription = h.sources.onDidInvalidate(event => { reasons.push(event.reason); }); t.after(() => subscription.dispose());
  const result = await h.publish(h.p, {}, { consume() { throw new Error("display failure"); } });
  assert.equal(result.status, "failed"); assert.match(result.error.message, /display failure/);
  assert.equal(h.targets.publications.stats.entries, 0); assert.equal(reasons.at(-1), "revision_changed");
  assert.equal((await h.publish()).status, "published");
  const invalid = await h.publish(h.p, {}, { consume() { return "not synchronous void"; } });
  assert.equal(invalid.status, "failed"); assert.equal(invalid.error.name, "TypeError"); assert.equal(h.targets.publications.stats.entries, 0);
});

test('the same failed source revision emits one parse-state transition across repeated consumers', async t => {
  const h = await fixture(t, { extract: parseError }), events = [];
  const subscription = h.sources.onDidInvalidate(event => events.push(event));t.after(()=>subscription.dispose());
  const first = await h.publish();assert.equal(first.status,'failed');assert.equal(first.error.code,'PARSE_ERROR');
  const second = await h.publish();assert.equal(second.status,'failed');assert.equal(second.error.code,'PARSE_ERROR');
  assert.equal(events.filter(event=>event.reason==='parse_error').length,1);
  h.file('change',h.p.sourcePath);
  const third=await h.publish();assert.equal(third.status,'failed');
  assert.equal(events.filter(event=>event.reason==='parse_error').length,2);
});
