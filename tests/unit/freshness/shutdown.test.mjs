import assert from "node:assert/strict";
import test from "node:test";
import { rm } from "node:fs/promises";
import { activate, deactivate } from "../../../packages/extension/build/extension.js";
import { WorkspaceMachines } from "../../../packages/extension/build/machines.js";
import { ObservationStore } from "../../../packages/core/build/index.js";
import { host } from "./editor-host.mjs";
import { project } from "./machine-fixture.mjs";
import { pair } from "../observations/helpers.mjs";

function gate() {
  let resolve;
  const promise = new Promise(done => { resolve = done; });
  return { promise, resolve };
}

test("deactivation settles pending observation writes before surfacing a machine close failure", async t => {
  const p = await project(), writing = gate(), release = gate(), failedClose = gate();
  const failure = new Error("deliberate machine close failure"), originalClose = WorkspaceMachines.prototype.close;
  const close = t.mock.method(WorkspaceMachines.prototype, "close", async function () {
    await originalClose.call(this);
    failedClose.resolve();
    throw failure;
  });
  let persisted = false;
  const h = host([p.folder], { async persist() { writing.resolve(); await release.promise; persisted = true; } });
  const targets = activate(h.vscode, h.context), selected = targets.observationSelections;
  t.after(async () => {
    release.resolve(); close.mock.restore();
    for (const item of h.context.subscriptions.toReversed()) item.dispose();
    await deactivate();
    await rm(p.path, { recursive: true, force: true });
  });
  const records = pair(), store = new ObservationStore();
  for (const record of records) store.appendJson(JSON.stringify(record));
  selected.attach(p.uri, p.uri + "/observations.jsonl", store);
  const selecting = assert.rejects(selected.select(p.uri, {
    runId: records[1].run_id, sourceUri: records[1].subject.source_uri, sequence: records[1].sequence,
  }), /superseded/);
  await writing.promise;
  let finished = false;
  const closing = deactivate().then(() => { finished = true; return undefined; }, error => { finished = true; return error; });
  await failedClose.promise;
  // Drain the rejected close's continuations while the actual persistence
  // promise remains deliberately unresolved; no wall-clock delay is needed.
  await new Promise(resolve => setImmediate(resolve));
  const returnedBeforePersistence = finished;
  const pendingBeforeRelease = selected.pending;
  release.resolve(); await selecting;
  const error = await closing;
  await selected.settled();
  assert.equal(returnedBeforePersistence, false, "deactivation must not settle while another owner still has a pending write");
  assert.equal(pendingBeforeRelease, 1);
  assert.equal(persisted, true);
  assert.equal(selected.pending, 0);
  assert.equal(error, failure, "the original cleanup failure still reaches the host");
});
