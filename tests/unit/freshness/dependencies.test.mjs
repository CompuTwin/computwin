import assert from "node:assert/strict";
import test from "node:test";
import { collectMachineDependencies, recheckMachineDependencies } from "@memdev/core";
import { dependencyFixture, digest } from "./dependency-fixture.mjs";
import { deferred } from "./helpers.mjs";

test("dependency collection walks the full resolve count and owns immutable complete records", async () => {
  const f = dependencyFixture(), result = await collectMachineDependencies(f.input);
  assert.equal(result.pages, 5); assert.equal(result.records.length, 5);
  assert.deepEqual([...result.files], ["file:///project/catalog/a.yaml", "file:///project/machine.yaml"]);
  assert.deepEqual([...result.directories], ["file:///project/catalog"]);
  assert.deepEqual(f.seen.map(call => call.request.cursor ?? null), [null, "page-1", "page-2", "page-3", "page-4"]);
  assert.ok(f.seen.every(call => call.request.snapshot === f.input.machine.snapshot));
  f.records[4].sha256 = digest("f"); assert.equal(result.records[4].sha256, digest("a"));
  assert.throws(() => { result.records[0].name = "changed"; }, TypeError);
});

test("unknown page totals still require the resolve count and a terminal page", async () => {
  const f = dependencyFixture(), list = f.input.queries.listDependencies;
  f.input.queries.listDependencies = async (...args) => { const value = await list(...args); delete value.total_count; return value; };
  assert.equal((await collectMachineDependencies(f.input)).records.length, 5);
  f.input.queries.listDependencies = async () => { const value = f.response([f.records[0]]); delete value.total_count; return value; };
  await assert.rejects(collectMachineDependencies(f.input), /terminal|omits|total|Terminal/);
});

test("metadata changes on individually valid pages cannot combine snapshots or authority", async () => {
  for (const change of [page => { page.source.sha256 = digest("f"); }, page => { page.snapshot.snapshot_id = "different"; },
    page => { page.coverage.internal_topology = "not_modeled"; }, page => { page.authority = { policy: "require_checked", evidence_level: "unchecked", policy_satisfied: false }; }]) {
    const f = dependencyFixture(), list = f.input.queries.listDependencies;
    f.input.queries.listDependencies = async (...args) => {
      const page = structuredClone(await list(...args)); if (args[0].cursor !== undefined) change(page); return page;
    };
    await assert.rejects(collectMachineDependencies(f.input));
  }
});

test("repeated and backwards identities are rejected across page boundaries", async () => {
  for (const index of [0, 1]) {
    const f = dependencyFixture(); f.records[2] = structuredClone(f.records[index]);
    await assert.rejects(collectMachineDependencies(f.input), { code: "ORDER" });
  }
});

test("repeated cursors and premature totals cannot produce a clipped success", async () => {
  const f = dependencyFixture(), list = f.input.queries.listDependencies;
  f.input.queries.listDependencies = async (...args) => {
    const page = await list(...args); if (args[0].cursor !== undefined) page.next_cursor = "page-1"; return page;
  };
  await assert.rejects(collectMachineDependencies(f.input), { code: "CURSOR" });
  const wrong = dependencyFixture(); wrong.input.machine.dependencies.count = 4;
  await assert.rejects(collectMachineDependencies(wrong.input), /count|total/);
});

test("directory summaries must cover every entry and agree on the membership identity", async () => {
  for (const change of [f => { f.records[2].entry_count = 1; }, f => { f.records[1].membership_sha256 = digest("e"); },
    f => { f.records[2].uri = "file:///project/other"; }]) {
    const f = dependencyFixture(); change(f);
    await assert.rejects(collectMachineDependencies(f.input), { code: "DIRECTORY_LEDGER" });
  }
});

test("the entry dependency must identify the resolved source revision and entry role", async () => {
  for (const change of [f => { f.records[4].sha256 = digest("e"); }, f => { f.records[4].roles = ["helper"]; },
    f => { f.records[4].uri = "file:///project/other.yaml"; }]) {
    const f = dependencyFixture(); change(f);
    await assert.rejects(collectMachineDependencies(f.input), { code: "ENTRY_MISMATCH" });
  }
});

test("dependency traversal enforces maxPages, maxRecords, and maxBytes limits", async () => {
  for (const limit of [{ maxPages: 1 }, { maxRecords: 1 }, { maxBytes: 1 }]) {
    const f = dependencyFixture(); Object.assign(f.input.limits, limit);
    await assert.rejects(collectMachineDependencies(f.input), { code: "LIMIT" });
  }
});
test("cancellation stops a late page and callback references are captured before suspension", async () => {
  const f = dependencyFixture(), wait = deferred(), controller = new AbortController();
  f.input.signal = controller.signal; f.input.queries.listDependencies = async () => wait.promise;
  const pending = collectMachineDependencies(f.input); controller.abort(new Error("cancelled collection"));
  wait.resolve(f.response([f.records[0]], "page-1")); await assert.rejects(pending, /cancelled collection/);
  const captured = dependencyFixture(), gate = deferred(), list = captured.input.queries.listDependencies;
  captured.input.queries.listDependencies = async (...args) => { if (!args[0].cursor) await gate.promise; return list(...args); };
  const collected = collectMachineDependencies(captured.input);
  captured.input.queries.listDependencies = () => { throw new Error("replacement callback"); };
  gate.resolve(); assert.equal((await collected).records.length, 5);
});

test("native domain failures retain their original error without a usable partial result", async () => {
  const f = dependencyFixture();
  f.input.queries.listDependencies = async () => ({ contract_version: 1, status: "error", error: { code: "STALE_SNAPSHOT", message: "changed", retryable: true, diagnostics: [],
    changed_sources: [{ uri: f.input.machine.source.uri, change: "modified", previous_sha256: digest("a"), current_sha256: digest("f") }] } });
  await assert.rejects(collectMachineDependencies(f.input), error => {
    assert.equal(error.code, "NATIVE_QUERY_FAILED"); assert.equal(error.native.error.code, "STALE_SNAPSHOT"); assert.ok(Object.isFrozen(error.native)); return true;
  });
});

test("the final native recheck uses one row and rejects copied collections", async () => {
  const f = dependencyFixture(), collection = await collectMachineDependencies(f.input);
  await recheckMachineDependencies(f.input, collection);
  assert.equal(f.seen.length, 6); assert.equal(f.seen.at(-1).request.page_size, 1); assert.equal(f.seen.at(-1).request.cursor, undefined);
  await assert.rejects(recheckMachineDependencies(f.input, structuredClone(collection)), { code: "UNOWNED_COLLECTION" });
});

test("the final recheck rejects changed contents under the same dependency identity", async () => {
  const f = dependencyFixture(), collection = await collectMachineDependencies(f.input);
  f.records[0].membership_sha256 = digest("e");
  await assert.rejects(recheckMachineDependencies(f.input, collection), /changed/);
});

test("the final recheck ignores additive output fields but requires a consistent continuation", async () => {
  const f = dependencyFixture(), collection = await collectMachineDependencies(f.input), list = f.input.queries.listDependencies;
  f.records[0].future_extension = { note: "additive" }; await recheckMachineDependencies(f.input, collection);
  f.input.queries.listDependencies = async (...args) => { const page = await list(...args); delete page.total_count; page.next_cursor = null; return page; };
  await assert.rejects(recheckMachineDependencies(f.input, collection), { code: "INCOMPLETE" });
});
