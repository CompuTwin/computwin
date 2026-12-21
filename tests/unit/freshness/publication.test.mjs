import assert from "node:assert/strict";
import test from "node:test";
import { ScopePublicationCoordinator, PublicationError, capturePublicationIdentity } from "../../../packages/extension/build/requests/publication.js";
import { fixture, deferred, start } from "./helpers.mjs";

test("publication retains frozen original revisions and requires the current identity on lookup", async () => {
  const c = new ScopePublicationCoordinator(), f = fixture();
  const outcome = await start(c, f);
  assert.equal(outcome.status, "published"); assert.equal(outcome.publication.generation, 1);
  assert.equal(c.current(f.identity, f.scope), outcome.publication);
  assert.throws(() => { outcome.publication.result.source.document_version++; }, TypeError);
  f.identity.source.document_version++; f.result.context.effective.access = "random";
  assert.equal(c.current(f.identity, f.scope), undefined);
  assert.equal(outcome.publication.result.context.effective.access, "sequential");
  assert.equal(c.stats.pending, 0); await c.close(); assert.equal(c.stats.retainedBytes, 0);
});

test("out-of-order work cannot overwrite a later request even when it ignores abort", async () => {
  const c = new ScopePublicationCoordinator(), old = fixture(), newer = fixture(), wait = deferred(), entered = deferred();
  let signal;
  const first = start(c, old, { resolve: async s => { signal = s; entered.resolve(); return wait.promise; } });
  await entered.promise;
  newer.identity.source.document_version = newer.result.source.document_version = 8;
  const second = await start(c, newer);
  assert.equal(second.status, "published"); assert.equal(signal.aborted, true);
  wait.resolve(old.result);
  assert.deepEqual(await first, { status: "superseded" });
  assert.equal(c.current(newer.identity, newer.scope), second.publication);
  assert.equal(c.current(old.identity, old.scope), undefined); await c.close();
});

test("every revision event clears current state immediately and rejects pending results", async () => {
  for (const reason of ["source", "manifest", "profile", "machine", "workspace", "parse_error", "unapplied_machine_changes"]) {
    const c = new ScopePublicationCoordinator(), f = fixture();
    await start(c, f);
    const history = c.current(f.identity, f.scope), wait = deferred(), entered = deferred();
    const task = start(c, f, { resolve: async signal => { entered.resolve(signal); return wait.promise; }, verify: async () => { throw new Error("obsolete work reached verification"); } });
    const signal = await entered.promise;
    c.invalidate(f.identity.workspace_uri, reason);
    assert.equal(signal.aborted, true); assert.equal(c.current(f.identity, f.scope), undefined);
    assert.equal(c.stats.entries, 0); assert.equal(c.stats.pending, 1);
    wait.resolve(f.result); assert.equal((await task).status, "superseded");
    assert.equal(history.result.source.document_version, 7);
    const next = await start(c, f); assert.equal(next.status, "published"); assert.ok(next.publication.generation > history.generation);
    await c.close();
  }
});

test("late errors cannot clear the newer context, while a current failure leaves no current result", async () => {
  const c = new ScopePublicationCoordinator(), f = fixture(), old = deferred(), entered = deferred();
  const task = start(c, f, { resolve: async () => { entered.resolve(); return old.promise; } });
  await entered.promise;
  const newer = await start(c, f); old.reject(new Error("obsolete failure"));
  assert.equal((await task).status, "superseded"); assert.equal(c.current(f.identity, f.scope), newer.publication);
  const error = new Error("current parser failed");
  const failed = await start(c, f, { resolve: async () => { throw error; } });
  assert.equal(failed.status, "failed"); assert.equal(failed.error, error);
  assert.equal(c.current(f.identity, f.scope), undefined); await c.close();
});

test("the final async revision check cannot publish across an invalidation", async () => {
  const c = new ScopePublicationCoordinator(), f = fixture(), verification = deferred(), entered = deferred();
  const task = start(c, f, { verify: async signal => { entered.resolve(signal); return verification.promise; } });
  const signal = await entered.promise; c.invalidate(f.identity.workspace_uri, "source");
  verification.resolve(f.identity);
  assert.equal(signal.aborted, true); assert.equal((await task).status, "superseded");
  assert.equal(c.stats.entries, 0); await c.close();
});

test("final verification compares every source/profile/manifest/model identity field", async () => {
  const changes = [x => x.workspace_uri += "/other", x => x.profile = "other",
    x => x.manifest.sha256 = "sha256:" + "9".repeat(64), x => x.manifest.uri += ".other",
    x => x.source.sha256 = "sha256:" + "8".repeat(64), x => x.source.uri += ".other", x => x.source.document_version++,
    x => { x.source.buffer_origin = "disk"; x.source.document_version = null; }, x => x.source.language = "c", x => x.source.utf16_length++,
    x => x.machine.snapshot.fingerprint = "sha256:" + "7".repeat(64), x => x.machine.snapshot.session_id = "new-session",
    x => x.machine.snapshot.snapshot_id = "new-snapshot", x => x.machine.source.uri += ".other",
    x => x.machine.source.sha256 = "sha256:" + "6".repeat(64)];
  for (const change of changes) {
    const c = new ScopePublicationCoordinator(), f = fixture(), actual = structuredClone(f.identity); change(actual);
    assert.equal((await start(c, f, { verify: async () => actual })).status, "superseded");
    assert.equal(c.stats.entries, 0); await c.close();
  }
});

test("final verification rejects retired source kinds and unsupported model versions", async () => {
  for (const change of [x => x.machine.source.kind = "materialized", x => x.machine.source.version = "2"]) {
    const c = new ScopePublicationCoordinator(), f = fixture(), actual = structuredClone(f.identity);
    change(actual);
    const outcome = await start(c, f, { verify: async () => actual });
    assert.equal(outcome.status, "failed"); assert.equal(outcome.error.stage, "schema");
    assert.equal(c.stats.entries, 0); await c.close();
  }
});

test("returned context must match its request, and identity copies retain no client handle", async () => {
  const c = new ScopePublicationCoordinator(), f = fixture();
  const copy = capturePublicationIdentity(f.identity);
  assert.notEqual(copy.machine.snapshot, f.identity.machine.snapshot); assert.ok(Object.isFrozen(copy.source));
  f.result.source.document_version++;
  const outcome = await start(c, f);
  assert.equal(outcome.status, "failed"); assert.equal(outcome.error.code, "IDENTITY_MISMATCH");
  assert.equal(c.stats.entries, 0); await c.close();
});

test("independent roots survive invalidation and remove/reopen cannot revive old requests", async () => {
  const c = new ScopePublicationCoordinator(), a = fixture(), b = fixture(), wait = deferred(), entered = deferred();
  b.identity.workspace_uri = b.result.workspace_uri = "file:///other-root";
  const ready = await start(c, b);
  const old = start(c, a, { resolve: async () => { entered.resolve(); return wait.promise; } }); await entered.promise;
  c.removeRoot(a.identity.workspace_uri);
  const next = await start(c, a); wait.resolve(a.result);
  assert.equal((await old).status, "superseded"); assert.equal(c.current(a.identity, a.scope), next.publication);
  assert.equal(c.current(b.identity, b.scope), ready.publication); await c.close();
});

test("close waits for real callback cleanup, is idempotent and rejects new work", async () => {
  const c = new ScopePublicationCoordinator(), f = fixture(), entered = deferred(), finish = deferred();
  let cleaned = false;
  const task = start(c, f, { resolve: async signal => {
    entered.resolve();
    try { await new Promise(resolve => signal.addEventListener("abort", resolve, { once: true })); return f.result; }
    finally { await finish.promise; cleaned = true; }
  } });
  await entered.promise;
  const closing = c.close(); assert.equal(c.close(), closing);
  let closed = false; void closing.then(() => { closed = true; }); await Promise.resolve();
  assert.equal(closed, false); assert.equal(cleaned, false); assert.equal(c.stats.pending, 1);
  assert.throws(() => start(c, f), error => error instanceof PublicationError && error.code === "CLOSED");
  finish.resolve(); assert.equal((await task).status, "superseded"); await closing;
  assert.equal(cleaned, true); assert.equal(c.stats.pending, 0); assert.equal(c.stats.entries, 0);
});

test("requests superseded or cancelled before execution release admission without running callbacks", async () => {
  const c = new ScopePublicationCoordinator(), f = fixture(); let calls = 0;
  const old = start(c, f, { resolve: async () => { calls++; return f.result; } });
  const newer = start(c, f);
  assert.equal((await old).status, "superseded"); assert.equal((await newer).status, "published");
  const cancellation = new AbortController(); cancellation.abort();
  assert.equal((await start(c, f, { signal: cancellation.signal, resolve: async () => { calls++; return f.result; } })).status, "superseded");
  assert.equal(calls, 0); assert.equal(c.stats.pending, 0); await c.close();
});


test("configuration rejects inherited-property names and invalid bounds", () => {
  for (const value of [{ toString: 1 }, { maxRoots: 0 }, { maxEntries: 1.5 }]) {
    assert.throws(() => new ScopePublicationCoordinator(value));
  }
});

test("synchronous abort listeners may start a replacement without it being aborted by the old invalidation", async () => {
  for (const remove of [false, true]) {
    const c = new ScopePublicationCoordinator(), f = fixture(), entered = deferred(); let replacement;
    const old = start(c, f, { resolve: async signal => {
      entered.resolve();
      await new Promise(resolve => signal.addEventListener("abort", () => { replacement = start(c, f); resolve(); }, { once: true }));
      return f.result;
    } });
    await entered.promise;
    remove ? c.removeRoot(f.identity.workspace_uri) : c.invalidate(f.identity.workspace_uri, "source");
    assert.equal((await old).status, "superseded");
    const next = await replacement; assert.equal(next.status, "published");
    assert.equal(c.current(f.identity, f.scope), next.publication); assert.equal(c.stats.pending, 0); await c.close();
  }
});

test("the synchronous consumer sees a verified retained publication before the promise settles", async () => {
  const c = new ScopePublicationCoordinator(), f = fixture(); let verified = false, consumed;
  const outcome = await start(c, f, { verify: async () => { verified = true; return f.identity; }, consume(publication) {
    assert.equal(verified, true); assert.equal(c.current(f.identity, f.scope), publication); consumed = publication;
  } });
  assert.equal(outcome.status, "published"); assert.equal(outcome.publication, consumed); await c.close();
});

test("consumer failure drops only its own entry and reentrant replacement survives", async () => {
  for (const replace of [false, true]) {
    const c = new ScopePublicationCoordinator(), f = fixture(); let replacement;
    const outcome = await start(c, f, { consume() {
      if (replace) replacement = start(c, f);
      throw new Error("consumer failed");
    } });
    assert.equal(outcome.status, replace ? "superseded" : "failed");
    if (replace) { const next = await replacement; assert.equal(next.status, "published"); assert.equal(c.current(f.identity, f.scope), next.publication); }
    else assert.equal(c.stats.entries, 0);
    await c.close();
  }
});

test("view clearing occurs after cache clearing and before old abort callbacks", async () => {
  const c = new ScopePublicationCoordinator(), f = fixture(), entered = deferred(); let cleared = false, replacement;
  const old = start(c, f, { resolve: async signal => {
    entered.resolve(); await new Promise(resolve => signal.addEventListener("abort", () => { assert.equal(cleared, true); resolve(); }, { once: true })); return f.result;
  } });
  await entered.promise;
  c.invalidate(f.identity.workspace_uri, "source", () => {
    assert.equal(c.stats.entries, 0); cleared = true; replacement = start(c, f);
  });
  assert.equal((await old).status, "superseded"); assert.equal((await replacement).status, "published"); await c.close();
  let emptyCalled = false;
  const empty = new ScopePublicationCoordinator(); empty.invalidate(f.identity.workspace_uri, "parse_error", () => { emptyCalled = true; });
  assert.equal(emptyCalled, true); await empty.close();
});

test("a failed clearing observer still aborts old work", async () => {
  const c = new ScopePublicationCoordinator(), f = fixture(), entered = deferred();
  const old = start(c, f, { resolve: async signal => {
    entered.resolve(signal); await new Promise(resolve => signal.addEventListener("abort", resolve, { once: true })); return f.result;
  } });
  const signal = await entered.promise;
  assert.throws(() => c.invalidate(f.identity.workspace_uri, "source", () => { throw new Error("view failure"); }), /view failure/);
  assert.equal(signal.aborted, true); assert.equal((await old).status, "superseded"); await c.close();
});
