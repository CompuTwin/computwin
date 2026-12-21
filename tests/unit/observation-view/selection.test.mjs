import assert from "node:assert/strict";
import test from "node:test";
import { mkdtemp, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ObservationStore } from "../../../packages/core/build/index.js";
import { ObservationSelections } from "../../../packages/extension/build/observations/selection.js";
import { pair, current, sha } from "../observations/helpers.mjs";
import { renderObservationHistory } from "../../../packages/extension/build/nativeLayout/report.js";
import { activate, deactivate } from "../../../packages/extension/build/extension.js";
import { host, Uri } from "../freshness/editor-host.mjs";

const root = "file:///workspace/", file = "file:///workspace/observations.jsonl";
const preference = uri => `memdev.observationSelection:${uri}`;
const storeOf = (records = pair(), pretty = false) => {
  const store = new ObservationStore(); for (const record of records) store.appendJson(JSON.stringify(record, null, pretty ? 2 : undefined)); return store;
};
const key = records => ({ runId: records[1].run_id, sourceUri: records[1].subject.source_uri, sequence: records[1].sequence });
const gate = () => { let resolve; const promise = new Promise(done => { resolve = done; }); return { promise, resolve }; };
function storage(values = new Map(), update) {
  return { values, writes: [], get: name => values.get(name), async update(name, value) {
    this.writes.push([name, value]); await update?.(name, value);
    if (value === undefined) values.delete(name); else values.set(name, value);
  } };
}
function controller(t, persisted = storage()) {
  const selected = new ObservationSelections(persisted); selected.addWorkspace(root); t.after(() => selected.close());
  return selected;
}

test("exact selections survive explicit reimport and reload without restoring live evidence", async t => {
  const records = pair(), persisted = storage(), first = controller(t, persisted), store = storeOf(records);
  assert.equal(first.attach(root, file, store).state, "unselected");
  const choice = await first.select(root, key(records));
  assert.deepEqual(Object.keys(persisted.values.get(preference(root))).sort(), ["fileUri", "recordSha256", "runId", "sequence", "sourceUri", "version"]);
  assert.equal(choice.recordSha256, first.state(root).observation.jsonSha256); assert.ok(Object.isFrozen(choice));
  await first.close(); const reopened = controller(t, persisted);
  assert.deepEqual(reopened.state(root), { state: "unavailable", choice, reason: "not_imported" });
  assert.equal(reopened.attach(root, file, storeOf(records)).state, "selected");
  const restored = reopened.classify(root, current(records[1], { buildFingerprint: null }));
  assert.equal(restored.selected.freshness, "historical"); assert.deepEqual(restored.selected.staleReasons, ["build_unknown"]);
  assert.equal(restored.selected.observation.jsonSha256, choice.recordSha256);
});

for (const [kind, make, uri] of [
  ["run_missing", () => storeOf(pair("unrelated")), file],
  ["record_missing", () => storeOf([pair()[0]]), file],
  ["record_changed", () => storeOf(pair(), true), file],
  ["different_file", () => storeOf(pair()), "file:///workspace/other.jsonl"],
]) test(`${kind} never silently chooses an unrelated available run or sample`, async t => {
  const selections = controller(t), records = pair(); selections.attach(root, file, storeOf(records));
  const choice = await selections.select(root, key(records));
  assert.deepEqual(selections.attach(root, uri, make()), { state: "unavailable", choice, reason: kind });
  assert.throws(() => selections.classify(root, current(records[1])), /unavailable/);
  assert.equal(selections.remembered(root), choice);
});

test("importing newer runs preserves the explicit older choice and original history text", async t => {
  const selected = controller(t), records = pair("older"), original = storeOf(records);
  selected.attach(root, file, original); await selected.select(root, key(records));
  const text = renderObservationHistory(original, records[1].run_id, records[1].subject.source_uri, records[1].sequence);
  const newer = pair("newer"); for (const record of newer) record.timestamp = "2030-01-01T00:00:00.000Z";
  const imported = storeOf([...newer, ...records]); selected.attach(root, file, imported);
  const view = selected.classify(root, current(records[1]));
  assert.equal(view.selection.run.runId, "older"); assert.equal(view.selected.observation.record.run_id, "older");
  assert.equal(renderObservationHistory(imported, records[1].run_id, records[1].subject.source_uri, records[1].sequence), text);
});

for (const [change, expected] of [
  [{ buildFingerprint: null }, ["build_unknown"]],
  [{ source: { uri: pair()[1].subject.source_uri, sha256: sha("e") } }, ["source_changed"]],
  [{ buildFingerprint: sha("e") }, ["build_changed"]],
  [{ machineFingerprint: sha("e") }, ["machine_changed"]],
]) test(`independently supplied ${expected[0]} keeps selected records historical`, async t => {
  const selected = controller(t), records = pair(); for (const item of records) item.machine_fingerprint = sha("a");
  selected.attach(root, file, storeOf(records)); await selected.select(root, key(records));
  const before = selected.state(root).observation, view = selected.classify(root, current(records[1], change));
  assert.equal(view.selected.freshness, "historical"); assert.deepEqual(view.selected.staleReasons, expected);
  assert.equal(view.selected.observation, before); assert.equal(view.selection.run.runId, records[1].run_id);
  assert.ok(Object.isFrozen(view) && Object.isFrozen(view.selected));
});

test("an unbound sample stays unbound across machine changes and a foreign source is rejected", async t => {
  const selected = controller(t), records = pair(); selected.attach(root, file, storeOf(records)); await selected.select(root, key(records));
  const result = selected.classify(root, current(records[1], { machineFingerprint: sha("f") }));
  assert.equal(result.selected.freshness, "current"); assert.deepEqual(result.selected.binding, { state: "unbound" });
  assert.equal(result.selected.observation.record.machine_fingerprint, null);
  assert.throws(() => selected.classify(root, current(records[1], { source: { uri: "file:///foreign.c", sha256: sha("b") } })), /source does not match/);
});

test("workspace choices stay independent and removal releases the imported store", async t => {
  const persisted = storage(), selected = controller(t, persisted), other = "file:///other/", a = pair("a"), b = pair("b");
  selected.addWorkspace(other); selected.attach(root, file, storeOf(a)); selected.attach(other, "file:///other/capture.jsonl", storeOf(b));
  await selected.select(root, key(a)); const choice = await selected.select(other, key(b));
  assert.equal(selected.stats.stores, 2); selected.removeWorkspace(root); await selected.settled();
  assert.equal(selected.stats.stores, 1); assert.equal(persisted.values.has(preference(root)), false);
  assert.equal(selected.remembered(other), choice); assert.throws(() => selected.state(root), /workspace is unavailable/);
  selected.addWorkspace(root); assert.equal(selected.state(root).state, "unselected");
});

for (const stored of [null, {}, { version: 2 }, { version: 1, snapshot: { session_id: "inert" } }, "x".repeat(9000)]) {
  test(`malformed or oversized persisted selection is inert (${JSON.stringify(stored).slice(0, 45)})`, async t => {
    const persisted = storage(new Map([[preference(root), stored]])), selected = controller(t, persisted);
    assert.equal(selected.state(root).state, "unselected"); assert.equal(selected.stats.stores, 0); assert.deepEqual(persisted.writes, []);
  });
}

test("choice fields are captured before delayed persistence and replacement keeps the newest choice", async t => {
  const entered = gate(), release = gate(), persisted = storage(new Map(), async () => { entered.resolve(); await release.promise; });
  t.after(() => release.resolve()); const selected = controller(t, persisted), records = pair(); selected.attach(root, file, storeOf(records));
  const input = key(records), old = selected.select(root, input); const oldOutcome = assert.rejects(old, /superseded/);
  input.sequence = "99"; await entered.promise;
  const latest = selected.select(root, { ...key(records), sequence: records[0].sequence });
  release.resolve(); await oldOutcome; const choice = await latest;
  assert.equal(choice.sequence, records[0].sequence); assert.equal(persisted.writes[0][1].sequence, records[1].sequence);
  assert.equal(persisted.values.get(preference(root)), choice);
});

test("removal during delayed persistence cannot resurrect its selection after re-adding the root", async t => {
  const entered = gate(), release = gate(), persisted = storage(new Map(), async () => { entered.resolve(); await release.promise; });
  t.after(() => release.resolve()); const selected = controller(t, persisted), records = pair(); selected.attach(root, file, storeOf(records));
  const pending = assert.rejects(selected.select(root, key(records)), /superseded/); await entered.promise;
  selected.removeWorkspace(root); selected.addWorkspace(root); assert.equal(selected.state(root).state, "unselected");
  release.resolve(); await pending; await selected.settled(); assert.equal(persisted.values.has(preference(root)), false);
  assert.equal(selected.state(root).state, "unselected");
});

test("an older queued workspace clear cannot erase a newer removal guard", async t => {
  const first = gate(), second = gate(), enteredSecond = gate(); let clears = 0;
  t.after(() => { first.resolve(); second.resolve(); });
  const persisted = storage(new Map(), async (_name, value) => {
    if (value === undefined && ++clears === 1) await first.promise;
    else if (value === undefined && clears === 2) { enteredSecond.resolve(); await second.promise; }
  });
  const selected = controller(t, persisted), records = pair(); selected.attach(root, file, storeOf(records));
  await selected.select(root, key(records)); selected.removeWorkspace(root);
  selected.addWorkspace(root); selected.attach(root, file, storeOf(records));
  const pending = assert.rejects(selected.select(root, key(records)), /superseded/);
  selected.removeWorkspace(root); first.resolve(); await enteredSecond.promise;
  assert.ok(persisted.values.has(preference(root)), "the newer selection write reached storage before its pending clear");
  selected.addWorkspace(root); assert.equal(selected.state(root).state, "unselected");
  second.resolve(); await pending; await selected.settled();
});

test("persistence failures are surfaced and close awaits actual cleanup", async t => {
  const selected = controller(t, storage(new Map(), () => { throw new Error("storage unavailable"); })), records = pair();
  selected.attach(root, file, storeOf(records)); await assert.rejects(selected.select(root, key(records)), /storage unavailable/);
  const entered = gate(), release = gate(); t.after(() => release.resolve());
  const delayed = controller(t, storage(new Map(), async () => { entered.resolve(); await release.promise; }));
  delayed.attach(root, file, storeOf(records));
  const pending = assert.rejects(delayed.select(root, key(records)), /superseded/); await entered.promise;
  let closed = false; const closing = delayed.close().then(() => { closed = true; }); await Promise.resolve(); assert.equal(closed, false);
  release.resolve(); await pending; await closing; assert.equal(delayed.pending, 0); assert.equal(delayed.stats.stores, 0);
  assert.throws(() => delayed.state(root), /closed/);
});

test("workspace and pending persistence resource settings do not reject new admission", async t => {
  const selected = controller(t), records = pair();
  for (let index = 1; index < 32; index++) selected.addWorkspace(`file:///root-${index}/`);
  selected.addWorkspace("file:///overflow/");
  selected.attach(root, file, new ObservationStore({ maxRecords: 10001 }));
  const entered = gate(), release = gate(); t.after(() => release.resolve());
  const delayed = controller(t, storage(new Map(), async () => { entered.resolve(); await release.promise; }));
  delayed.attach(root, file, storeOf(records));
  const jobs = Array.from({ length: 64 }, () => delayed.select(root, key(records))); const outcomes = Promise.allSettled(jobs);
  await entered.promise; const latest = delayed.remembered(root); assert.equal(delayed.pending, 64);
  const additional = delayed.select(root, key(records)); const additionalOutcome = Promise.allSettled([additional]); assert.equal(delayed.pending, 65);
  release.resolve(); const results = [...await outcomes, ...await additionalOutcome]; assert.equal(results.filter(item => item.status === "fulfilled").length, 1);
  await delayed.settled(); assert.equal(delayed.pending, 0);
});

async function editor(t, options = {}) {
  const directory = await mkdtemp(join(tmpdir(), "memdev-selected-observation-"));
  const folder = { uri: Uri.file(directory), name: "observations", index: 0 }, filePath = join(directory, "observations.jsonl");
  const records = pair(); for (const record of records) record.subject.source_uri = Uri.file(join(directory, "recorded.c")).toString();
  await writeFile(filePath, records.map(JSON.stringify).join("\n") + "\n");
  const h = host([folder], options); const extension = activate(h.vscode, h.context);
  t.after(async () => { for (const item of h.context.subscriptions.toReversed()) item.dispose(); await deactivate(); await rm(directory, { recursive: true, force: true }); });
  return { ...h, extension, folder, records, filePath, request: { file: Uri.file(filePath), ...key(records) } };
}

test("activated history command retains its exact per-workspace choice and prioritizes it in later pickers", async t => {
  const h = await editor(t), command = h.commands.get("memdev.openObservationHistory"), uri = await command(h.request);
  const workspace = h.folder.uri.toString(), choice = h.extension.observationSelections.remembered(workspace);
  assert.equal(choice.sequence, h.request.sequence); assert.equal(h.storage.get(preference(workspace)), choice);
  assert.equal(h.extension.observationSelections.state(workspace).state, "selected");
  assert.ok(h.contentProviders.get(uri.scheme).provideTextDocumentContent(uri).includes("Historical capture"));
  h.vscode.window.showOpenDialog = async () => [h.request.file];
  await command(); assert.equal(h.picks.at(-1).items[0].sequence, choice.sequence);
  assert.equal(h.extension.observationSelections.remembered(workspace).recordSha256, choice.recordSha256);
});

for (const outcome of ["cancelled sample picker", "unavailable explicit sequence"]) {
  test(`${outcome} preserves the previously selected observation and its imported store`, async t => {
    const h = await editor(t), command = h.commands.get("memdev.openObservationHistory");
    const uri = await command(h.request), workspace = h.folder.uri.toString();
    const selections = h.extension.observationSelections, before = selections.state(workspace);
    const history = h.contentProviders.get(uri.scheme).provideTextDocumentContent(uri);
    const stats = selections.stats, writes = h.writes.length;
    const candidate = pair("another-run"), otherFile = join(h.folder.uri.fsPath, "another.jsonl");
    for (const record of candidate) record.subject.source_uri = h.request.sourceUri;
    await writeFile(otherFile, candidate.map(JSON.stringify).join("\n") + "\n");
    if (outcome === "cancelled sample picker") {
      h.vscode.window.showOpenDialog = async () => [Uri.file(otherFile)];
      const titles = [];
      h.vscode.window.showQuickPick = async (items, options) => {
        titles.push(options.title);
        return options.title === "Select layout or captured sample" ? undefined : items[0];
      };
      assert.equal(await command(), undefined);
      assert.deepEqual(titles, ["Select recorded run and source", "Select layout or captured sample"]);
    } else {
      await assert.rejects(command({ file: Uri.file(otherFile), ...key(candidate), sequence: "99" }), /sequence is unavailable/);
    }
    assert.deepEqual(selections.state(workspace), before, "a discarded candidate must not replace the selected capture");
    assert.equal(selections.classify(workspace, current(h.records[1])).selected.observation, before.observation);
    assert.equal(h.storage.get(preference(workspace)), before.choice);
    assert.deepEqual(selections.stats, stats);
    assert.equal(h.writes.length, writes);
    assert.equal(h.shown.length, 1);
    assert.equal(h.contentProviders.get(uri.scheme).provideTextDocumentContent(uri), history);
  });
}

test("workspace removal while a report is opening withholds the late display", async t => {
  let h;
  h = await editor(t, { openDocument(document) { if (document.uri.scheme === "memdev-observation") h.folders([], [h.folder]); } });
  await assert.rejects(h.commands.get("memdev.openObservationHistory")(h.request), /workspace is unavailable/);
  assert.equal(h.shown.length, 0); await h.extension.observationSelections.settled();
  assert.equal(h.extension.observationSelections.stats.stores, 0); assert.equal(h.storage.get(preference(h.folder.uri.toString())), undefined);
});
