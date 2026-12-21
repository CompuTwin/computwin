import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import test from "node:test";
import { DiagnosticCollections } from "../../../packages/extension/build/diagnostics/collections.js";
import { projectDiagnostics } from "../../../packages/extension/build/diagnostics/projection.js";
import { host, Uri } from "./editor-host.mjs";

const folderA = "file:///project/a", folderB = "file:///project/b", source = "file:///project/shared.py";
const text = "😀\r\nalpha\n", sha = createHash("sha256").update(text).digest("hex");
const owner = (folderUri = folderA, sourceUri = source) => ({ folderUri, channel: "source", sourceUri });
const machine = (folderUri = folderA) => ({ folderUri, channel: "machine" });
const finding = (message = "First problem", uri = source, severity = "error") => ({ id: message, code: "BINDING_PROBLEM", severity, message,
  locations: [{ uri, sha256: "sha256:" + sha, span: { unit: "utf16_code_units", start: 4, end: 9 } }] });
const projection = (ticket, findings = [finding()], documents = [{ uri: source, text }]) => projectDiagnostics({
  reportUri: ticket.reportUri, caption: "Current diagnostics", findings, documents,
});
const copy = value => JSON.parse(JSON.stringify(value));
function setup(t, limits = {}, options = {}) {
  const h = host([], options), sink = new DiagnosticCollections(h.vscode, limits);
  t.after(() => sink.dispose());
  return { h, sink, report: ticket => h.contentProviders.get("memdev-diagnostics").provideTextDocumentContent(Uri.parse(ticket.reportUri)) };
}
const messages = (collection, uri = source) => (collection.get(Uri.parse(uri)) ?? []).map(item => item.message);

test("source positions, severity and related locations are converted without losing E10 evidence", t => {
  const { h, sink, report } = setup(t), ticket = sink.begin(owner());
  const first = finding(); first.locations.push({ ...first.locations[0], span: { unit: "utf16_code_units", start: 0, end: 2 } });
  const projected = projection(ticket, [first, finding("Warning", source, "warning"), finding("Information", source, "info")]);
  assert.equal(sink.publish(ticket, projected), true);
  const items = h.diagnosticCollections[0].get(Uri.parse(source));
  assert.deepEqual(items.map(item => item.severity), [0, 1, 2]);
  assert.equal(items[0].source, "CompuTwin"); assert.equal(items[0].code, "BINDING_PROBLEM");
  assert.deepEqual(copy(items[0].range), { start: { line: 1, character: 0 }, end: { line: 1, character: 5 } });
  assert.deepEqual(copy(items[0].relatedInformation[0].location.range), { start: { line: 0, character: 0 }, end: { line: 0, character: 2 } });
  assert.equal(items[0].relatedInformation[1].location.uri.toString(), ticket.reportUri);
  assert.ok(items[0] instanceof h.vscode.Diagnostic); assert.ok(items[0].range.start instanceof h.vscode.Position);
  assert.equal(report(ticket), projected.report); assert.equal(h.opened.length, 0); assert.equal(h.watchers.length, 0);
});

test("selector-only Problems open the actual report line and invalidation updates its document", async t => {
  const { h, sink } = setup(t), ticket = sink.begin(machine());
  const item = finding(); item.locations = [{ uri: source, sha256: "sha256:" + sha, selector: { collection: "instances", index: 7 } }];
  const projected = projection(ticket, [item]); sink.publish(ticket, projected);
  const diagnostic = h.diagnosticCollections[0].get(Uri.parse(ticket.reportUri))[0];
  const document = await h.vscode.workspace.openTextDocument(Uri.parse(ticket.reportUri));
  const line = document.getText().split("\n")[diagnostic.range.start.line];
  assert.equal(line, '[error] "BINDING_PROBLEM": "First problem"'); assert.equal(diagnostic.range.end.character, line.length);
  assert.match(document.getText(), /"instances"\[7\]/);
  sink.clearOwner(machine());
  assert.match(document.getText(), /no longer available/); assert.doesNotMatch(document.getText(), /First problem/);
  assert.ok(h.contentChanges.some(uri => uri.toString() === ticket.reportUri));
});

test("independent roots diagnosing the same URI cannot clear each other", t => {
  const { h, sink } = setup(t), first = sink.begin(owner()), second = sink.begin(owner(folderB));
  sink.publish(first, projection(first)); sink.publish(second, projection(second, [finding("Second root")]));
  sink.clearRoot(folderA);
  assert.equal(h.diagnosticCollections[0].disposed, true);
  assert.deepEqual(messages(h.diagnosticCollections[1]), ["Second root"]);
  assert.equal(sink.publish(first, projection(first)), false);
});

test("source and machine buckets within a root survive another owner's refresh", t => {
  const { h, sink } = setup(t), other = owner(folderA, "file:///project/other.py");
  for (const [key, label] of [[owner(), "Source A"], [other, "Source B"], [machine(), "Machine"]]) {
    const ticket = sink.begin(key); sink.publish(ticket, projection(ticket, [finding(label)]));
  }
  assert.equal(h.diagnosticCollections.length, 1);
  sink.begin(owner()); assert.deepEqual(messages(h.diagnosticCollections[0]), ["Source B", "Machine"]);
  sink.clearOwner(other); assert.deepEqual(messages(h.diagnosticCollections[0]), ["Machine"]);
});

test("replacement removes omitted URI entries and can publish an empty finding set", t => {
  const { h, sink, report } = setup(t), initial = sink.begin(owner()); sink.publish(initial, projection(initial));
  const replacement = sink.begin(owner());
  assert.equal(h.diagnosticCollections[0].has(Uri.parse(source)), false);
  assert.match(report(initial), /no longer available/); assert.match(report(replacement), /pending/);
  const otherUri = "file:///project/other.py";
  sink.publish(replacement, projection(replacement, [finding("Replacement", otherUri)], [{ uri: otherUri, text }]));
  assert.equal(h.diagnosticCollections[0].has(Uri.parse(source)), false);
  const empty = sink.begin(owner()); sink.publish(empty, projection(empty, []));
  assert.equal(h.diagnosticCollections[0].size, 0); assert.match(report(empty), /CompuTwin diagnostics/);
});

test("tickets reject reverse completion, copied identities, repeats and cleared owners", t => {
  const { h, sink } = setup(t), old = sink.begin(owner()), current = sink.begin(owner());
  assert.equal(sink.publish(old, projection(old)), false);
  assert.equal(sink.publish({ ...current }, projection(current)), false);
  assert.equal(sink.publish(current, projection(current, [finding("Current")])), true);
  assert.equal(sink.publish(current, projection(current)), false);
  const pending = sink.begin(machine()); sink.clearOwner(machine());
  assert.equal(sink.publish(pending, projection(pending)), false);
  assert.deepEqual(messages(h.diagnosticCollections[0]), ["Current"]);
});

test("root removal and reopening cannot reuse an old ticket or collection", t => {
  const { h, sink } = setup(t), removed = sink.begin(owner()); sink.clearRoot(folderA);
  const current = sink.begin(owner()); sink.publish(current, projection(current));
  assert.notEqual(current.reportUri, removed.reportUri); assert.equal(h.diagnosticCollections.length, 2);
  assert.equal(h.diagnosticCollections[0].disposeCount, 1); assert.equal(sink.publish(removed, projection(removed)), false);
  assert.deepEqual(messages(h.diagnosticCollections[1]), ["First problem"]);
});

test("foreign report ownership and malformed ranges fail before any partial publication", t => {
  const { h, sink, report } = setup(t), ticket = sink.begin(owner()), foreign = sink.begin(machine());
  assert.throws(() => sink.publish(ticket, projection(foreign)), { code: "INVALID_INPUT" });
  const badRange = copy(projection(ticket)); badRange.diagnostics[0].range.start.character = 9;
  assert.throws(() => sink.publish(ticket, badRange), { code: "INVALID_INPUT" });
  const badReport = copy(projection(ticket)); badReport.diagnostics[0].uri = ticket.reportUri; badReport.diagnostics[0].range.start.line = badReport.diagnostics[0].range.end.line = 999;
  assert.throws(() => sink.publish(ticket, badReport), { code: "INVALID_INPUT" });
  const otherReport = copy(projection(ticket)); otherReport.diagnostics[0].related[0].uri = foreign.reportUri;
  assert.throws(() => sink.publish(ticket, otherReport), { name: "ContractError" });
  assert.equal(h.diagnosticCollections[0].size, 0); assert.match(report(ticket), /pending/);
  assert.equal(sink.publish(ticket, projection(ticket)), true);
});

test("captured producer data and earlier API diagnostic objects cannot mutate a root rebuild", t => {
  const { h, sink, report } = setup(t), ticket = sink.begin(owner()), input = copy(projection(ticket));
  sink.publish(ticket, input); const original = report(ticket);
  input.report = "changed"; input.diagnostics[0].message = "changed";
  h.diagnosticCollections[0].get(Uri.parse(source))[0].message = "changed through API object";
  sink.begin(machine());
  assert.equal(report(ticket), original); assert.deepEqual(messages(h.diagnosticCollections[0]), ["First problem"]);
});

test("root and owner capacities allow replacement and release on clearing", t => {
  const { h, sink } = setup(t, { maxRoots: 1, maxOwners: 2 });
  sink.begin(owner()); sink.begin(machine());
  assert.ok(sink.begin(owner(folderB)));
  assert.ok(sink.begin(owner(folderA, "file:///project/third.py")));
  assert.doesNotThrow(() => sink.begin(owner()));
  sink.clearOwner(owner()); sink.clearOwner(machine()); sink.clearOwner(owner(folderA, "file:///project/third.py"));
  assert.equal(h.diagnosticCollections[0].disposed, true);
  assert.doesNotThrow(() => sink.begin(owner(folderB)));
});

test("complete reports are retained without a byte budget", t => {
  const { h, sink, report } = setup(t, { maxReportBytes: 1 }), first = sink.begin(owner()), second = sink.begin(machine());
  assert.equal(sink.publish(first, projection(first)), true);
  assert.equal(sink.publish(second, projection(second)), true);
  assert.deepEqual(messages(h.diagnosticCollections[0]), ["First problem", "First problem"]);
  assert.ok(report(second).includes("First problem"));
});
test("invalid limits and per-projection ceilings cannot silently expand retention", t => {
  for (const limits of [{ maxOwners: 0 }, { maxReportBytes: -1 }, { unknown: 1 }, { toString: 1 }, []]) {
    assert.throws(() => new DiagnosticCollections(host().vscode, limits), TypeError);
  }
  const { sink } = setup(t), ticket = sink.begin(owner()), input = copy(projection(ticket));
  input.report += "x".repeat(262145); assert.equal(sink.publish(ticket, input), true);
  assert.throws(() => sink.begin({ ...machine(), sourceUri: source }), { code: "INVALID_INPUT" });
});

test("a report-change listener can replace the current request without an obsolete final write", t => {
  let sink, ticket, replaced = false;
  const setupResult = setup(t, {}, { contentChanged(uri) {
    if (uri.toString() !== ticket?.reportUri || replaced) return;
    replaced = true; const current = sink.begin(owner()); sink.publish(current, projection(current, [finding("Reentrant replacement")]));
  } });
  sink = setupResult.sink; ticket = sink.begin(owner());
  assert.equal(sink.publish(ticket, projection(ticket)), false);
  assert.deepEqual(messages(setupResult.h.diagnosticCollections[0]), ["Reentrant replacement"]);
  assert.match(setupResult.report(ticket), /no longer available/);
});

test("collection creation and publication failures release ownership without touching another root", t => {
  const options = { failDiagnosticCollection: true }, { h, sink, report } = setup(t, {}, options);
  assert.throws(() => sink.begin(owner()), /deliberate diagnostic collection failure/);
  options.failDiagnosticCollection = false;
  const first = sink.begin(owner()), second = sink.begin(owner(folderB)); sink.publish(second, projection(second));
  options.failDiagnosticSet = collection => collection === h.diagnosticCollections[0];
  assert.throws(() => sink.publish(first, projection(first)), /deliberate diagnostic set failure/);
  assert.equal(h.diagnosticCollections[0].disposed, true); assert.match(report(first), /no longer available/);
  assert.deepEqual(messages(h.diagnosticCollections[1]), ["First problem"]);
  options.failDiagnosticSet = undefined;
  assert.doesNotThrow(() => sink.begin(owner()));
});

test("missing diagnostic primitives fail explicitly and clean the failed root", t => {
  const { h, sink, report } = setup(t), ticket = sink.begin(owner()); delete h.vscode.Diagnostic;
  assert.throws(() => sink.publish(ticket, projection(ticket)), TypeError);
  assert.equal(h.diagnosticCollections[0].disposed, true); assert.match(report(ticket), /no longer available/);
});

test("dispose clears pending and published owners, updates reports and is idempotent", t => {
  const { h, sink } = setup(t), first = sink.begin(owner()), second = sink.begin(machine(folderB));
  sink.publish(first, projection(first)); const provider = h.contentProviders.get("memdev-diagnostics");
  sink.dispose(); sink.dispose();
  assert.equal(h.contentProviders.has("memdev-diagnostics"), false);
  assert.ok(h.diagnosticCollections.every(item => item.disposeCount === 1 && item.size === 0));
  assert.match(provider.provideTextDocumentContent(Uri.parse(first.reportUri)), /no longer available/);
  assert.equal(sink.publish(second, projection(second)), false); assert.throws(() => sink.begin(owner()), { code: "CLOSED" });
  assert.equal(h.watchers.length, 0); assert.equal(h.commands.size, 0);
});
