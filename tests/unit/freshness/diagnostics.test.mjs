import assert from "node:assert/strict";
import test from "node:test";
import { readFile, rm, symlink, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { DiagnosticController } from "../../../packages/extension/build/diagnostics/controller.js";
import { SourcePublications } from "../../../packages/extension/build/requests/sourcePublication.js";
import { activate, deactivate } from "../../../packages/extension/build/extension.js";
import { project, setup, sha, until } from "./machine-fixture.mjs";
import { host, Uri } from "./editor-host.mjs";

const adapter = { name: "controlled-diagnostic-extractor", version: "1" };
const extracted = (capture, broken = false) => ({ source: capture.source, extraction: { state: broken ? "parse_error" : "supported", adapter }, scopes: [], declarations: [], diagnostics: [{
  id: broken ? "parse-error" : "source-warning", code: broken ? "SOURCE_PARSE_ERROR" : "SOURCE_WARNING", severity: broken ? "error" : "warning",
  message: broken ? "Current parse error." : "Current source warning.",
  location: { uri: capture.source.uri, sha256: capture.source.sha256, span: { unit: "utf16_code_units", start: 0, end: 1 } },
}] });
const allDiagnostics = h => h.diagnosticCollections.flatMap(collection => [...collection].flatMap(([uri, values]) => values.map(value => ({ uri: uri.toString(), ...value }))));
const reports = h => h.contentChanges.filter(uri => uri.scheme === "memdev-diagnostics")
  .map(uri => h.contentProviders.get("memdev-diagnostics")?.provideTextDocumentContent(uri) ?? "");
const code = (h, name) => allDiagnostics(h).filter(item => item.code === name);

async function fixture(t, options = {}) {
  const projects = await Promise.all(Array.from({ length: options.roots ?? 1 }, () => project()));
  for (const p of projects) {
    p.sourcePath = join(p.path, "source.c"); p.sourceUri = Uri.file(p.sourcePath).toString();
    await writeFile(p.sourcePath, "int main(void) { return 0; }\n");
    p.manifest.bindings = [{ id: "source-binding", source: { file: "source.c" }, intent: { target_role: "worker" } }];
    if (!options.missingRole) p.manifest.profiles.primary.roles.worker = { kind: "device", path: "host" };
    await writeFile(join(p.path, "memdev.json"), JSON.stringify(p.manifest));
  }
  let sources, controller;
  const gates = [];
  t.after(async () => { for (const gate of gates) gate.resolve(); await controller?.close(); await sources?.close(); });
  const state = { validation: "normal", beforeReply: undefined, extract: options.extract };
  const h = setup(t, projects, { host: options.host, async call(client, name, request, callOptions) {
    await state.beforeReply?.(client, name, request, callOptions);
    if (name === "computwin_resolve_machine") return;
    const machine = client.machine;
    assert.equal(request.snapshot, machine.snapshot, "preserve the native client's owned handle");
    if (sha(await readFile(fileURLToPath(machine.source.uri))) !== machine.source.sha256) return {
      contract_version: 1, status: "error", request: { snapshot: structuredClone(machine.snapshot) },
      error: { code: "STALE_SNAPSHOT", message: "Machine input changed.", retryable: false, diagnostics: [], changed_sources: [{ uri: machine.source.uri, change: "modified" }] },
    };
    const metadata = { contract_version: 1, status: "ok", snapshot: machine.snapshot, source: machine.source,
      authority: { ...machine.authority, policy_satisfied: true }, coverage: machine.coverage };
    const refs = [{ uri: machine.source.uri, sha256: machine.source.sha256, selector: { collection: "components", index: 0 },
      span: { unit: "utf16_code_units", start: 0, end: 10 } }];
    if (name === "computwin_inspect_component") return { ...metadata, detail: { entity: request.entity, label: "host", evidence: [{ category: "modeled", source_refs: refs }],
      properties: { node_kind: { state: "known", value: options.wrongKind ? "switch" : "compute", evidence_index: 0 } }, related_counts: { relations: 0 } } };
    if (name === "computwin_list_components") return { ...metadata, items: [], returned_count: 0, total_count: 0, next_cursor: null };
    if (name !== "computwin_validate_machine") return;
    const rows = [
      { sequence: 0, check_name: "first", passed: true, severity: "info", stage: "structure", message: "A passing check.", occurrences: 2, source_refs: [] },
      { sequence: 1, check_name: "MACHINE_CHECK", passed: false, severity: "error", stage: "structure", message: "A native finding on a later page.", occurrences: 3, source_refs: refs },
      { sequence: 2, check_name: "last", passed: true, severity: "info", stage: "structure", message: "A final passing check.", occurrences: 1, source_refs: [] },
    ];
    const offset = Number(request.cursor ?? 0), items = rows.slice(offset, offset + request.page_size), end = offset + items.length;
    const page = { ...metadata, items, returned_count: items.length, next_cursor: end < rows.length ? String(end) : null,
      total_count: rows.length, verdict: "invalid", totals: { total: 6, passed: 3, failed_errors: 3, failed_warnings: 0, failed_informational: 0 } };
    if (state.validation === "checked" || (state.validation === "authority-changed" && offset > 0)) page.authority.evidence_level = "checked";
    if (state.validation === "unsupported") return { ...page, items: [], returned_count: 0, total_count: 0, next_cursor: null, verdict: "unsupported", reason: "No supported checks.", totals: { total: 0, passed: 0, failed_errors: 0, failed_warnings: 0, failed_informational: 0 } };
    if (state.validation === "cursor" && offset === 1) page.next_cursor = "1";
    if (state.validation === "identity" && offset > 0) page.coverage = { ...page.coverage, internal_topology: page.coverage.internal_topology === "modeled" ? "not_modeled" : "modeled" };
    if (state.validation === "snapshot" && offset > 0) page.snapshot = { ...page.snapshot, session_id: "another-session" };
    if (state.validation === "policy" && offset > 0) page.authority.policy = "require_checked";
    if (state.validation === "report-digest") page.report_sha256 = `sha256:${(offset === 0 ? "1" : "2").repeat(64)}`;
    if (state.validation === "totals" && offset > 0) { page.totals.total++; page.totals.passed++; }
    if (state.validation === "incomplete") page.next_cursor = null;
    if (state.validation === "occurrences" && offset === 0) { page.items[0].occurrences = 1; }
    if (state.validation === "sequence" && offset === 1) page.items[0].sequence = 2;
    if (state.validation === "report-capacity") {
      page.totals.passed = 1; page.totals.failed_errors = 5;
      page.items.forEach(item => { if (item.sequence < 2) { item.passed = false; item.severity = "error"; item.message = "x".repeat(140000); } });
    }
    if (state.validation === "external") { page.items.forEach(item => { if (!item.passed) item.source_refs = [{ ...refs[0], uri: "file:///outside/diagnostic.yaml" }]; }); }
    if (state.validation === "native-error") return { contract_version: 1, status: "error", request: { snapshot: machine.snapshot },
      error: { code: "CAPABILITY_UNSUPPORTED", capability: "validation", message: "Controlled validation failure.", retryable: false, diagnostics: [{ code: "NATIVE_FAILURE", message: "Native error detail.", severity: "error", source: refs[0] }] } };
    return page;
  } });
  sources = new SourcePublications(h.vscode, h.targets, h.machines, { extract: (capture, signal) => state.extract ? state.extract(capture, signal) : extracted(capture) });
  controller = new DiagnosticController(h.vscode, h.targets, h.machines, sources, { pageSize: 1, ...options.validationLimits });
  if (options.start !== false) {
    for (const p of projects) { await h.select(p); await h.resolve(p); }
    await controller.settled();
  }
  return { ...h, projects, p: projects[0], state, sources, controller,
    gate() { const gate = h.gate(); gates.push(gate); return gate; },
    refresh(p = projects[0]) { return controller.refreshSource({ folderUri: p.uri, sourceUri: p.sourceUri, language: "c" }); },
    machine(p = projects[0]) { return controller.refreshMachine(p.uri); },
  };
}

test("automatic diagnostics reuse explicitly resolved sessions and collect every validation page", async t => {
  const h = await fixture(t, { start: false });
  await h.select(h.p);
  const doc = await h.vscode.workspace.openTextDocument(Uri.file(h.p.sourcePath));
  await h.controller.settled(); assert.equal(h.launches.length, 0); assert.equal((await h.refresh()).status, "unavailable");
  await h.resolve(h.p); await h.controller.settled();
  assert.equal(h.launches.length, 1); assert.equal(code(h, "MACHINE_CHECK").length, 1); assert.equal(code(h, "SOURCE_WARNING").length, 1);
  assert.deepEqual(JSON.parse(JSON.stringify(code(h, "MACHINE_CHECK")[0].range)), { start: { line: 0, character: 0 }, end: { line: 0, character: 10 } });
  assert.ok(reports(h).some(text => text.includes("3 rows, 6 occurrences")));
  doc.text += "// unsaved\n"; h.change(doc, true);
  assert.equal(code(h, "SOURCE_WARNING").length, 0);
  await h.controller.settled(); assert.equal(code(h, "SOURCE_WARNING").length, 1); assert.equal(h.launches.length, 1);
  h.close(doc); await h.controller.settled(); assert.equal(code(h, "SOURCE_WARNING").length, 1);
});

test("checked validation can strengthen the resolution evidence across every page", async t => {
  const h = await fixture(t); h.state.validation = "checked";
  assert.equal(h.machines.current(h.p.uri).machine.authority.evidence_level, "diagnostic_only");
  assert.equal((await h.machine()).status, "published");
  assert.equal(code(h, "VALIDATION_UNAVAILABLE").length, 0);
  assert.equal(code(h, "MACHINE_CHECK").length, 1);
  assert.ok(reports(h).some(text => text.includes("evidence checked")));
});

for (const mode of ["cursor", "identity", "snapshot", "policy", "report-digest", "authority-changed", "totals", "incomplete", "occurrences", "sequence", "unsupported", "native-error"]) {
  test(`validation ${mode} is unavailable, never a clean result or a published prefix`, async t => {
    const h = await fixture(t); h.state.validation = mode;
    assert.equal((await h.machine()).status, "published");
    assert.equal(code(h, "VALIDATION_UNAVAILABLE").length, 1);
    assert.equal(code(h, "MACHINE_CHECK").length, 0);
    if (mode === "native-error") assert.equal(code(h, "NATIVE_FAILURE").length, 1);
    if (mode === "report-capacity") assert.ok(reports(h).some(text => text.includes("complete report exceeds its display limit")), reports(h).join("\n"));
  });
}
for (const limits of [{ maxPages: 1 }, { maxRows: 1 }, { maxBytes: 1 }]) test(`validation completes without ${Object.keys(limits)[0]} budgets`, async t => {
  const h = await fixture(t, { validationLimits: limits }); assert.equal(code(h, "VALIDATION_UNAVAILABLE").length, 0);
  assert.equal(code(h, "MACHINE_CHECK").length, 1);
});

test("parse failure replaces only its source owner, recovers, and does not schedule itself", async t => {
  const h = await fixture(t); await h.refresh();
  const second = join(h.p.path, "second.c"); await writeFile(second, "second source\n");
  await h.controller.refreshSource({ folderUri: h.p.uri, sourceUri: Uri.file(second).toString(), language: "c" });
  let parsed = 0;
  h.state.extract = capture => { parsed++; return extracted(capture, capture.source.uri === h.p.sourceUri); };
  const result = await h.refresh(); assert.equal(result.status, "published");
  await h.controller.settled(); assert.equal(parsed, 1);
  assert.equal(code(h, "SOURCE_PARSE_ERROR").length, 1); assert.equal(code(h, "SOURCE_WARNING").length, 1);
  assert.equal(code(h, "SOURCE_WARNING")[0].uri, Uri.file(second).toString()); assert.equal(code(h, "MACHINE_CHECK").length, 1);
  h.state.extract = undefined; await h.refresh(); assert.equal(code(h, "SOURCE_PARSE_ERROR").length, 0);
  assert.equal(code(h, "SOURCE_WARNING").length, 2);
});

test("conflicting declarations retain both exact source origins in current Problems", async t => {
  const scope = { kind: "symbol", symbol: "main", span: { unit: "utf16_code_units", start: 0, end: 27 } };
  const h = await fixture(t, { extract: capture => ({ ...extracted(capture), scopes: [scope], declarations: ["random", "sequential"].map((access, index) => ({
    id: `conflicting:${index}`, scope, intent: { access }, origin: { kind: "annotation", adapter,
      location: { uri: capture.source.uri, sha256: capture.source.sha256, span: { unit: "utf16_code_units", start: index * 4, end: index * 4 + 1 } } },
  })) }) });
  assert.equal((await h.controller.refreshSource({ folderUri: h.p.uri, sourceUri: h.p.sourceUri, language: "c", scope })).status, "published");
  const [finding] = code(h, "INTENT_CONFLICT"); assert.ok(finding); assert.equal(finding.uri, h.p.sourceUri);
  assert.ok(finding.relatedInformation.some(item => item.location.uri.toString() === h.p.sourceUri && item.location.range.start.character === 4));
});

test("native work has four active slots and queued cancellation does not start more requests", async t => {
  const h = await fixture(t, { roots: 6 }), release = h.gate(); let entered = 0;
  h.state.beforeReply = async (_client, name) => { if (name === "computwin_validate_machine") { entered++; await release.promise; } };
  const requests = h.projects.map(p => h.machine(p)); await until(() => entered === 4);
  assert.equal(h.controller.pending, 6);
  const closing = h.controller.close(); release.resolve(); await closing;
  assert.equal(entered, 4); assert.ok((await Promise.all(requests)).every(result => result.status === "superseded"));
});

for (const settings of [{ missingRole: true }, { wrongKind: true }]) test(`current ${Object.keys(settings)[0]} role findings survive projection`, async t => {
  const h = await fixture(t, settings); assert.equal((await h.refresh()).status, "published");
  const findings = allDiagnostics(h).filter(item => item.code.startsWith("ROLE_"));
  assert.equal(findings.length, 1); assert.equal(findings[0].severity, h.vscode.DiagnosticSeverity.Error);
  assert.ok(reports(h).some(text => text.includes('Selector: "bindings"[0]') && text.includes("memdev.json")));
});

for (const lateFailure of [false, true]) test(`cancelled late extraction ${lateFailure ? "failure" : "success"} cannot replace newer Problems`, async t => {
  const h = await fixture(t), entered = h.gate(), release = h.gate(); let calls = 0;
  h.state.extract = async capture => { if (++calls === 1) { entered.resolve(); await release.promise; if (lateFailure) throw new Error("old extraction failed"); } return extracted(capture); };
  const first = h.refresh(); await entered.promise;
  const second = h.refresh(); assert.equal(code(h, "SOURCE_WARNING").length, 0);
  release.resolve(); assert.equal((await first).status, "superseded"); assert.equal((await second).status, "published");
  assert.equal(code(h, "SOURCE_WARNING").length, 1);
});

test("a refresh created by an abort callback stays newer than the request cancelling its predecessor", async t => {
  const h = await fixture(t), entered = h.gate(), release = h.gate(); let calls = 0, replacement;
  h.state.extract = async (capture, signal) => {
    if (++calls === 1) {
      signal.addEventListener("abort", () => { replacement = h.refresh(); }, { once: true });
      entered.resolve(); await release.promise;
    }
    return extracted(capture);
  };
  const first = h.refresh(); await entered.promise; const middle = h.refresh(); release.resolve();
  assert.equal((await first).status, "superseded"); assert.equal((await middle).status, "superseded");
  assert.equal((await replacement).status, "published"); assert.equal(code(h, "SOURCE_WARNING").length, 1);
});

for (const mutation of ["source", "version", "model", "manifest"]) test(`missed ${mutation} edit during final verification cannot publish`, async t => {
  const h = await fixture(t), doc = await h.vscode.workspace.openTextDocument(Uri.file(h.p.sourcePath)); await h.controller.settled();
  let armed = true;
  h.state.beforeReply = async (_client, name) => {
    if (!armed || name !== "computwin_list_dependencies") return; armed = false;
    if (mutation === "source") doc.text += "// missed event\n";
    if (mutation === "version") doc.version++;
    if (mutation === "model") await writeFile(join(h.p.path, "machine.yaml"), "different model\n");
    if (mutation === "manifest") { h.p.manifest.bindings[0].intent.access = "random"; await writeFile(join(h.p.path, "memdev.json"), JSON.stringify(h.p.manifest)); }
  };
  assert.notEqual((await h.refresh()).status, "published"); assert.equal(code(h, "SOURCE_WARNING").length, 0);
  assert.equal(code(h, "MACHINE_CHECK").length, 0);
});

test("native display rejects a missed editor text edit after source capture", async t => {
  const h = await fixture(t), doc = await h.vscode.workspace.openTextDocument(Uri.file(join(h.p.path, "machine.yaml"))); await h.controller.settled();
  let armed = true;
  h.state.beforeReply = (_client, name) => { if (armed && name === "computwin_list_dependencies") { armed = false; doc.text += "# missed editor event"; } };
  assert.notEqual((await h.machine()).status, "published"); assert.equal(code(h, "MACHINE_CHECK").length, 0);
});

test("native source metadata is checked again after asynchronous target verification", async t => {
  const h = await fixture(t), path = join(h.p.path, "machine.yaml"), contents = await readFile(path);
  const verify = h.targets.verifySelected.bind(h.targets);
  h.targets.verifySelected = async (...args) => { await verify(...args); await writeFile(path, contents); };
  assert.notEqual((await h.machine()).status, "published"); assert.equal(code(h, "MACHINE_CHECK").length, 0);
});

test("external references remain report evidence and never open an editor", async t => {
  const h = await fixture(t); h.state.validation = "external";
  const result = await h.machine(); assert.equal(result.status, "published");
  assert.equal(code(h, "MACHINE_CHECK")[0].uri, result.reportUri);
  assert.equal(h.opened.length, 0); assert.ok(reports(h).some(text => text.includes("file:///outside/diagnostic.yaml")));
});

test("dirty dependency and target switch clear only their workspace, then recover with a new session", async t => {
  const h = await fixture(t, { roots: 2 }), [a, b] = h.projects;
  await h.refresh(a); await h.refresh(b);
  const doc = await h.vscode.workspace.openTextDocument(Uri.file(join(a.path, "machine.yaml"))); await h.controller.settled();
  doc.text += "# dirty model"; h.change(doc, true);
  assert.ok(allDiagnostics(h).every(item => !item.uri.startsWith(a.uri)));
  assert.equal(code(h, "SOURCE_WARNING").filter(item => item.uri === b.sourceUri).length, 1);
  h.close(doc); await h.targets.settled(); await h.controller.settled();
  await h.select(a, "secondary"); await h.resolve(a); await h.controller.settled();
  assert.equal(h.machines.current(a.uri).target.selection.profile, "secondary");
  assert.equal(code(h, "SOURCE_WARNING").filter(item => item.uri === b.sourceUri).length, 1);
});

test("disconnect, root removal and reopening revoke old reports without restarting automatically", async t => {
  const h = await fixture(t), result = await h.refresh(), client = h.clients[0];
  await client.close(); assert.equal(allDiagnostics(h).length, 0);
  assert.match(h.contentProviders.get("memdev-diagnostics").provideTextDocumentContent(Uri.parse(result.reportUri)), /no longer available/);
  await h.controller.settled(); assert.equal(h.launches.length, 1);
  h.folders([], [h.p.folder]); h.folders([h.p.folder], []); await h.targets.settled(); await h.controller.settled();
  assert.equal(h.launches.length, 1);
  await h.select(h.p); await h.resolve(h.p); await h.controller.settled(); assert.equal(code(h, "MACHINE_CHECK").length, 1);
});

test("deactivation waits for ignored cancellation and clears diagnostics before cleanup", async t => {
  const h = await fixture(t), entered = h.gate(), release = h.gate();
  h.state.extract = async capture => { entered.resolve(); await release.promise; return extracted(capture); };
  const work = h.refresh(); await entered.promise;
  let closed = false; const closing = h.controller.close().then(() => { closed = true; });
  assert.equal(allDiagnostics(h).length, 0); assert.equal(h.contentProviders.has("memdev-diagnostics"), false);
  await Promise.resolve(); assert.equal(closed, false); release.resolve(); await closing;
  assert.equal((await work).status, "superseded"); assert.equal(h.controller.pending, 0);
});

test("extension activation owns diagnostics and rolls back a failed diagnostic provider", async () => {
  const h = host(), targets = activate(h.vscode, h.context);
  assert.ok(targets.diagnostics); assert.ok(h.contentProviders.has("memdev-diagnostics"));
  for (const subscription of h.context.subscriptions.toReversed()) subscription.dispose(); await deactivate();
  assert.equal(h.contentProviders.size, 0);
  const broken = host([], { failContentProvider: "memdev-diagnostics" });
  assert.throws(() => activate(broken.vscode, broken.context), /deliberate content provider/); await deactivate();
  assert.equal(broken.commands.size, 0); assert.equal(broken.providers.size, 0);
});

 test("large validation reports publish their complete findings", async t => {
  const h = await fixture(t); h.state.validation = "report-capacity"; await h.machine();
  assert.equal(code(h, "VALIDATION_UNAVAILABLE").length, 0);
  assert.equal(code(h, "MACHINE_CHECK").length, 1);
  assert.ok(reports(h).some(report => report.includes("x".repeat(140000))));
});


test("retired evidence documents cannot erase current source diagnostics", async t => {
  const h = await fixture(t, { missingRole: true });
  await h.vscode.workspace.openTextDocument(Uri.file(h.p.sourcePath));
  const evidence = join(h.p.path, "retired-evidence.json");
  await writeFile(evidence, "{}\n");
  await h.vscode.workspace.openTextDocument(Uri.file(evidence));
  await h.controller.settled();
  assert.equal(code(h, "ROLE_MISSING").length, 1);
  await rm(evidence);
  h.file("remove", evidence);
  await h.controller.settled();
  assert.equal(code(h, "ROLE_MISSING").length, 1, "unavailable evidence must not cancel another source's current role diagnostics");
});

test("an open project manifest cannot erase current application role diagnostics", async t => {
  const h = await fixture(t, { missingRole: true });
  await h.vscode.workspace.openTextDocument(Uri.file(h.p.sourcePath));
  await h.vscode.workspace.openTextDocument(Uri.file(join(h.p.path, "memdev.json")));
  await h.controller.settled();
  assert.equal(code(h, "ROLE_MISSING").length, 1);
  const alias = join(h.p.path, "manifest-alias.json");
  await symlink(join(h.p.path, "memdev.json"), alias);
  await h.vscode.workspace.openTextDocument(Uri.file(alias));
  await h.targets.settled();
  await until(() => h.machines.current(h.p.uri));
  await h.controller.settled();
  assert.equal(code(h, "ROLE_MISSING").length, 1, "manifest aliases are configuration inputs too");
});
