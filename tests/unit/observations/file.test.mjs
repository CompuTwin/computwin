import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fsPromises from "node:fs/promises";
import { syncBuiltinESMExports } from "node:module";
import { mkdtemp, writeFile, appendFile, readFile, rename, rm, symlink, truncate, stat, utimes } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { importObservationFile, ObservationFile, ObservationStore } from "../../../packages/core/build/index.js";
import { current, line, pair, rejects } from "./helpers.mjs";

async function setup(t, bytes = Buffer.alloc(0), options = {}) {
  const directory = await mkdtemp(join(tmpdir(), "memdev-observations-"));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const path = join(directory, "run.jsonl"), store = new ObservationStore();
  await writeFile(path, bytes);
  const file = await ObservationFile.open({ path, store, ...options });
  t.after(() => file.close().catch(() => {}));
  return { directory, path, store, file };
}

test("real append-only file tails across partial UTF-8 and JSON writes", async t => {
  const { path, store, file } = await setup(t), [layout, sample] = pair();
  layout.subject.label = "😀 packet";
  const bytes = line(layout), emoji = bytes.indexOf(Buffer.from("😀"));
  await appendFile(path, bytes.subarray(0, emoji + 1));
  const pending = await file.poll();
  assert.equal(pending.hasMore, false);
  assert.equal(store.stats.records, 0);
  assert.equal(pending.status.reader.pendingBytes, emoji + 1);
  await appendFile(path, bytes.subarray(emoji + 1)); await file.poll();
  assert.equal(store.stats.records, 1);
  const partial = Buffer.from(JSON.stringify(sample)); await appendFile(path, partial); await file.poll();
  assert.equal(store.stats.records, 1);
  await appendFile(path, "\n"); await file.poll();
  assert.equal(store.stats.records, 2);
  assert.equal(store.select(current(layout)).records[0].observation.record.subject.label, "😀 packet");
  const all = await readFile(path);
  assert.equal(file.status.prefixSha256, "sha256:" + createHash("sha256").update(all).digest("hex"));
  assert.equal(file.status.consumedBytes, all.length);
  const closed = await file.close({ finish: true });
  assert.equal(closed.closed, true);
  assert.equal(closed.reader.state, "finished");
});

test("finite import uses bounded reads, accepts final EOF and closes its handle", async t => {
  const [layout, sample] = pair(), bytes = Buffer.concat([line(layout), Buffer.from(JSON.stringify(sample))]);
  const { path, store, file } = await setup(t, bytes); await file.close();
  const result = await importObservationFile({ path, store, maxReadBytes: 17, limits: { maxChunkBytes: 5 } });
  assert.equal(result.closed, true);
  assert.equal(result.reader.state, "finished");
  assert.equal(result.consumedBytes, bytes.length);
  assert.equal(store.stats.records, 2);
  assert.equal(result.prefixSha256, "sha256:" + createHash("sha256").update(bytes).digest("hex"));
});

test("poll exposes bounded progress without starting a watcher or reading ahead", async t => {
  const [layout, sample] = pair(), bytes = Buffer.concat([line(layout), line(sample)]);
  const { file, store } = await setup(t, bytes, { maxReadBytes: 50 });
  let polls = 0, result;
  do {
    result = await file.poll(); polls += 1;
    assert.ok(result.bytesRead <= 50);
    assert.equal(result.status.consumedBytes, Math.min(polls * 50, bytes.length));
  } while (result.hasMore);
  assert.equal(store.stats.records, 2);
  assert.equal((await file.poll()).bytesRead, 0);
  await file.close();
  await rejects("FILE_CLOSED", () => file.poll());
});

test("concurrent polls are rejected, and close waits for the owned in-flight read", async t => {
  const [layout] = pair(), { file, store } = await setup(t, line(layout));
  const first = file.poll();
  await rejects("BUSY", () => file.poll());
  const closed = file.close();
  await rejects("FILE_CLOSED", () => file.poll());
  await first;
  assert.equal((await closed).closed, true);
  assert.equal(store.stats.records, 1);
  assert.equal((await file.close()).closed, true);
});

test("truncation closes the reader without deleting already accepted records", async t => {
  const [layout] = pair(), { file, path, store } = await setup(t, line(layout));
  await file.poll(); await truncate(path, 0);
  await rejects("FILE_CHANGED", () => file.poll());
  assert.equal(file.status.closed, true);
  assert.equal(store.stats.records, 1);
  await rejects("FILE_CHANGED", () => file.poll());
});

test("path replacement and symlink retargeting cannot combine two files", async t => {
  const [layout, sample] = pair();
  const first = await setup(t, line(layout)); await first.file.poll();
  await rename(first.path, first.path + ".old"); await writeFile(first.path, Buffer.concat([line(layout), line(sample)]));
  await rejects("FILE_CHANGED", () => first.file.poll());
  assert.equal(first.store.stats.records, 1);

  const second = await setup(t, line(layout)); await second.file.close();
  const alias = join(second.directory, "alias.jsonl"); await symlink(second.path, alias);
  const tail = await ObservationFile.open({ path: alias, store: second.store }); t.after(() => tail.close());
  await tail.poll();
  const replacement = join(second.directory, "other.jsonl"); await writeFile(replacement, line(sample));
  await rm(alias); await symlink(replacement, alias);
  await rejects("FILE_CHANGED", () => tail.poll());
  assert.equal(second.store.stats.records, 1);
});

test("in-place prefix rewriting is detected even when the file grows or the timestamp is restored", async t => {
  const [layout, sample] = pair();
  for (const grow of [false, true]) {
    const { file, path, store } = await setup(t, line(layout)); await file.poll();
    const previous = await stat(path), changed = structuredClone(layout); changed.subject.label = "Changed";
    // Same-length replacement makes size-only checks insufficient.
    changed.subject.label = "X".repeat(layout.subject.label.length);
    await writeFile(path, grow ? Buffer.concat([line(changed), line(sample)]) : line(changed));
    await utimes(path, previous.atime, previous.mtime);
    await rejects("FILE_CHANGED", () => file.poll());
    assert.equal(store.stats.records, 1);
    assert.equal(store.select(current(layout)).records[0].observation.record.subject.label, "Packet");
  }
});

test("ordinary append and metadata-only changes preserve the verified prefix", async t => {
  const [layout, sample] = pair(), { path, file, store } = await setup(t, line(layout));
  await file.poll();
  const earlier = new Date((await stat(path)).mtimeMs - 1000);
  await utimes(path, earlier, earlier); await file.poll();
  await appendFile(path, line(sample)); await file.poll();
  assert.equal(store.stats.records, 2);
});

test("a malformed later line closes the file and retains only the valid record prefix", async t => {
  const [layout, sample] = pair(), bytes = Buffer.concat([line(layout), Buffer.from("{}\n"), line(sample)]);
  const { file, store } = await setup(t, bytes);
  await rejects("INVALID_RECORD", () => file.poll());
  assert.equal(file.status.closed, true);
  assert.equal(store.stats.records, 1);
  assert.equal(file.status.reader.state, "failed");
  assert.equal(file.status.consumedBytes, bytes.length);
  assert.equal(file.status.prefixSha256, "sha256:" + createHash("sha256").update(bytes).digest("hex"));
});

test("explicit EOF never commits buffered data after a detected file failure", async t => {
  const [layout] = pair(), { path, file, store } = await setup(t, Buffer.from(JSON.stringify(layout)));
  await file.poll(); assert.equal(store.stats.records, 0);
  await truncate(path, 0);
  await rejects("FILE_CHANGED", () => file.poll());
  await rejects("FILE_CHANGED", () => file.close({ finish: true }));
  assert.equal(store.stats.records, 0);
});

test("explicit EOF checks for unread appended bytes and rewritten pending data", async t => {
  const [layout, sample] = pair();
  for (const rewrite of [false, true]) {
    const { path, file, store } = await setup(t, Buffer.from(JSON.stringify(layout)));
    await file.poll();
    if (rewrite) { const changed = structuredClone(layout); changed.subject.label = "XXXXXX"; await writeFile(path, JSON.stringify(changed)); }
    else await appendFile(path, Buffer.concat([Buffer.from("\n"), line(sample)]));
    await rejects("FILE_CHANGED", () => file.close({ finish: true }));
    assert.equal(file.status.closed, true);
    assert.equal(store.stats.records, 0);
  }
});

test("closing a tail without declaring EOF leaves an incomplete record uncommitted", async t => {
  const [layout] = pair(), { file, store } = await setup(t, Buffer.from(JSON.stringify(layout)));
  await file.poll(); const closed = await file.close();
  assert.equal(closed.closed, true);
  assert.ok(closed.reader.pendingBytes > 0);
  assert.equal(store.stats.records, 0);
});

test("invalid finite EOF rejects and the helper still closes its owned file", async t => {
  const [layout] = pair(), { path, file, store } = await setup(t, Buffer.concat([line(layout), Buffer.from('{"version":1') ]));
  await file.close();
  await rejects("INVALID_RECORD", () => importObservationFile({ path, store }));
  assert.equal(store.stats.records, 1);
  // No background reader can consume a later append after the helper returns.
  await appendFile(path, "}\n");
  assert.equal(store.stats.records, 1);
});

test("file resource limits enforce maxStreamBytes while invalid paths and settings remain rejected", async t => {
  const [layout] = pair(), { path, file, store, directory } = await setup(t, line(layout)); await file.close();
  const small = await ObservationFile.open({ path, store, limits: { maxStreamBytes: 1 } });
  await rejects("STREAM_TOO_LARGE", () => small.poll());
  await small.close();
  await rejects("NOT_A_FILE", () => ObservationFile.open({ path: directory, store }));
  await rejects("FILE_UNAVAILABLE", () => ObservationFile.open({ path: join(directory, "missing"), store }));
  await rejects("INVALID_OPTIONS", () => ObservationFile.open({ path: "relative.jsonl", store }));
  await rejects("INVALID_OPTIONS", () => ObservationFile.open({ path, store, maxReadBytes: 0 }));
  assert.equal(store.stats.records, 0);
  const tail = await ObservationFile.open({ path, store, limits: { maxStreamBytes: (await stat(path)).size } }); t.after(() => tail.close());
  await tail.poll(); await appendFile(path, " ");
  await rejects("STREAM_TOO_LARGE", () => tail.poll());
  assert.equal(tail.status.closed, true);
  assert.equal(store.stats.records, 1);
});

test("actual FileHandles close after successful import, record failure and EOF failure", async t => {
  const originalOpen = fsPromises.open, handles = [];
  t.mock.method(fsPromises, "open", async (...args) => {
    const handle = await originalOpen(...args); handles.push(handle); return handle;
  });
  syncBuiltinESMExports();
  t.after(() => { t.mock.restoreAll(); syncBuiltinESMExports(); });
  const directory = await mkdtemp(join(tmpdir(), "memdev-observation-handles-"));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const path = join(directory, "run.jsonl"), [layout] = pair();
  for (const bytes of [line(layout), Buffer.from("{}\n"), Buffer.from('{"version":')]) {
    await writeFile(path, bytes);
    try { await importObservationFile({ path, store: new ObservationStore() }); }
    catch (error) { assert.equal(error.code, "INVALID_RECORD"); }
    const handle = handles.at(-1);
    assert.ok(handle);
    await assert.rejects(() => handle.stat(), { code: "EBADF" });
  }
  assert.equal(handles.length, 3);
});
