import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fs from "node:fs";
import { mkdir, mkdtemp, readFile, realpath, rm, symlink, writeFile } from "node:fs/promises";
import { syncBuiltinESMExports } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { pathToFileURL } from "node:url";
import test from "node:test";
import { RunnerBuildVerifier } from "../../../packages/extension/build/observations/runnerBuild.js";
import { pair } from "../observations/helpers.mjs";

const sha = bytes => "sha256:" + createHash("sha256").update(bytes).digest("hex");
const uri = path => pathToFileURL(path).href;
const names = ["native/memdev_observe/include/memdev_observe.h", "native/memdev_observe/src/layout.c", "native/memdev_observe/src/writer.c",
  "native/memdev_observe/src/writer.h", "native/memdev_observe/src/capture.c", "examples/workloads/c-layout/src/packet.h", "examples/workloads/c-layout/src/capture.c"];
const json = (path, value) => writeFile(path, JSON.stringify(value, null, 2) + "\n");
const fingerprint = value => { const keys = new Set(); JSON.stringify(value, (key, item) => { if (key) keys.add(key); return item; }); return sha(JSON.stringify(value, [...keys].sort())); };
const gate = () => { let resolve; const promise = new Promise(done => { resolve = done; }); return { promise, resolve }; };

async function fixture(t) {
  const root = await realpath(await mkdtemp(join(tmpdir(), "memdev-runner-build-"))), directory = join(root, "run"), project = join(root, "project"), compiler = join(root, "compiler");
  await mkdir(directory); await writeFile(compiler, "controlled compiler bytes; never executed\n");
  const inputs = {};
  for (const name of names) {
    const path = join(project, name), copy = join(directory, "inputs", name), bytes = Buffer.from((name + "\n").repeat(3));
    await mkdir(dirname(path), { recursive: true }); await mkdir(dirname(copy), { recursive: true }); await writeFile(path, bytes); await writeFile(copy, bytes);
    inputs[name] = { uri: uri(path), sha256: sha(bytes), bytes: bytes.length };
  }
  const binary = Buffer.from("controlled binary bytes; never executed\n"); await writeFile(join(directory, "capture-demo"), binary);
  const recipe = { compilerUri: uri(compiler), variant: "baseline", sanitizers: false, flags: ["-std=c11", "-O2"], environment: {} };
  const build = { version: 1, variant: recipe.variant, sanitizers: recipe.sanitizers,
    compiler: { path: compiler, sha256: sha(await readFile(compiler)), version: "controlled clang", compiled_identity: "controlled clang", target_triple: "controlled-target", resource_directory: root },
    flags: recipe.flags, inputs, environment: recipe.environment, binary_sha256: sha(binary) };
  const buildHash = fingerprint(build), source = { uri: inputs[names[6]].uri, sha256: inputs[names[6]].sha256 };
  const context = { version: 1, state: "unbound", source, machine_fingerprint: null, runtime_binding: null };
  const [layout, sample] = pair("controlled-build"), records = [layout, sample, structuredClone(sample)];
  for (const [index, record] of records.entries()) {
    record.sequence = String(index); record.adapter = { name: "memdev-c-capture", version: "0.1.0" }; record.process = { pid: 123 };
    record.subject.source_uri = source.uri; record.subject.source_sha256 = source.sha256;
    record.build = { fingerprint: buildHash, compiler: "controlled clang", target_triple: "controlled-target" };
    if (record.payload.kind === "c_layout") {
      record.payload.build_fingerprint = buildHash;
      for (const field of record.payload.fields) if (field.source_ref) { field.source_ref.uri = inputs[names[5]].uri; field.source_ref.sha256 = inputs[names[5]].sha256; }
    }
  }
  await json(join(directory, "build.json"), { fingerprint: buildHash, inputs: build }); await json(join(directory, "inputs.json"), inputs); await json(join(directory, "context.json"), context);
  const run = { version: 1, status: "completed", run_id: "controlled-build", variant: recipe.variant, sanitizers: recipe.sanitizers,
    build_fingerprint: buildHash, source, context_sha256: sha(await readFile(join(directory, "context.json"))), binding_state: "unbound",
    records: 3, producer_pid: 123, producer_reaped: true };
  const writeRecords = async () => {
    const wire = records.map(JSON.stringify).join("\n") + "\n"; await writeFile(join(directory, "observations.jsonl"), wire);
    run.observations_sha256 = sha(wire); run.validation = { version: 1, status: "validated", run_id: run.run_id, records: 3,
      receipt: { closed: true, consumedBytes: Buffer.byteLength(wire), prefixSha256: sha(wire), reader: { state: "finished", records: 3, pendingBytes: 0, inputBytes: Buffer.byteLength(wire) } } };
    await json(join(directory, "run.json"), run);
  };
  await writeRecords();
  const verifier = new RunnerBuildVerifier(); t.after(async () => { await verifier.close(); await rm(root, { recursive: true, force: true }); });
  return { root, directory, project, compiler, build, run, records, inputs, source, recipe, verifier, writeRecords,
    request: { directoryUri: uri(directory), sourceUri: source.uri, allowedInputRoots: [uri(project)], recipe } };
}

test("bounded runner verification preserves exact identity and checks the supplied saved recipe", async t => {
  const h = await fixture(t), delivered = [], proof = await h.verifier.verify(h.request, { consume(value) { delivered.push(value); } });
  assert.equal(delivered[0], proof); assert.equal(proof.data.fingerprint, h.run.build_fingerprint); assert.equal(proof.data.bindingState, "unbound");
  assert.deepEqual(JSON.parse(JSON.stringify(proof.data.source)), h.source); assert.equal(Object.keys(proof.data.inputs).length, 7); assert.equal(proof.data.evidence.length, 21);
  assert.ok(Object.isFrozen(proof.data) && Object.isFrozen(proof.data.inputs)); assert.equal(proof.filesCurrent(h.recipe), true);
  assert.equal(proof.filesCurrent({ ...h.recipe, flags: ["-O0"] }), false); assert.equal(proof.filesCurrent({ ...h.recipe, unexpected: true }), false);
  await h.verifier.close(); assert.equal(proof.filesCurrent(h.recipe), false);
});

for (const [label, target] of [["source", h => join(h.project, names[6])], ["header", h => join(h.project, names[5])],
  ["captured input", h => join(h.directory, "inputs", names[5])], ["binary", h => join(h.directory, "capture-demo")], ["compiler", h => h.compiler],
  ["recipe file", h => join(h.directory, "build.json")]]) {
  test(`changed ${label} invalidates saved-file proof and fails the next capture`, async t => {
    const h = await fixture(t), proof = await h.verifier.verify(h.request); await writeFile(target(h), "changed bytes\n");
    assert.equal(proof.filesCurrent(h.recipe), false); await assert.rejects(h.verifier.verify(h.request)); assert.equal(h.verifier.pending, 0);
  });
}

test("runner receipt, build, context and validation version 1 is read and any other is rejected with the common message", async t => {
  const contextPath = h => join(h.directory, "context.json");
  for (const [what, edit] of [
    ["runner receipt", async h => { h.run.version = 2; await json(join(h.directory, "run.json"), h.run); }],
    ["runner build", async h => { await json(join(h.directory, "build.json"), { fingerprint: h.run.build_fingerprint, inputs: { ...h.build, version: 2 } }); }],
    ["runner context", async h => { await json(contextPath(h), { ...JSON.parse(await readFile(contextPath(h), "utf8")), version: 2 }); }],
    ["runner validation", async h => { h.run.validation.version = 2; await json(join(h.directory, "run.json"), h.run); }],
  ]) {
    const h = await fixture(t); await edit(h);
    await assert.rejects(h.verifier.verify(h.request), new Error(`unsupported ${what} format: found 2, accepted 1`), what);
  }
});

test("explicit source, compiler and flags mismatches cannot authorize a build", async t => {
  const h = await fixture(t);
  await assert.rejects(h.verifier.verify({ ...h.request, sourceUri: uri(join(h.project, "other.c")) }), /selected source/);
  await assert.rejects(h.verifier.verify({ ...h.request, recipe: { ...h.recipe, flags: ["-O0"] } }), /recipe differs/);
  const other = join(h.root, "other-compiler"); await writeFile(other, await readFile(h.compiler));
  await assert.rejects(h.verifier.verify({ ...h.request, recipe: { ...h.recipe, compilerUri: uri(other) } }), /Selected compiler differs/);
});

for (const label of ["duplicate keys", "rounded number", "invented fingerprint", "incomplete receipt", "input inventory", "observation bytes", "field source", "field span", "pending marker"]) {
  test(`${label} is rejected without publishing a partial build`, async t => {
    const h = await fixture(t), delivered = [];
    if (label === "duplicate keys") await writeFile(join(h.directory, "run.json"), (await readFile(join(h.directory, "run.json"), "utf8")).replace('{', '{"version":1,'));
    if (label === "rounded number") await writeFile(join(h.directory, "run.json"), (await readFile(join(h.directory, "run.json"), "utf8")).replace('"records": 3', '"records": 3.0'));
    if (label === "invented fingerprint") await json(join(h.directory, "build.json"), { fingerprint: h.run.build_fingerprint.replace(/.$/, last => last === "0" ? "1" : "0"), inputs: h.build });
    if (label === "incomplete receipt") { h.run.producer_reaped = false; await json(join(h.directory, "run.json"), h.run); }
    if (label === "input inventory") await json(join(h.directory, "inputs.json"), {});
    if (label === "observation bytes") await writeFile(join(h.directory, "observations.jsonl"), "\n");
    if (label === "field source") { h.records[0].payload.fields[0].source_ref.uri = "file:///never-read/foreign.h"; await h.writeRecords(); }
    if (label === "field span") { h.records[0].payload.fields[0].source_ref.span.end = 999999; await h.writeRecords(); }
    if (label === "pending marker") await writeFile(join(h.directory, "observations.pending.jsonl"), "");
    await assert.rejects(h.verifier.verify(h.request, { consume(value) { delivered.push(value); } })); assert.deepEqual(delivered, []);
  });
}

test("allowed input roots and artifact confinement reject unapproved references", async t => {
  const h = await fixture(t), other = join(h.root, "elsewhere"); await mkdir(other);
  await assert.rejects(h.verifier.verify({ ...h.request, allowedInputRoots: [uri(other)] }), /authorized roots/);
  const copy = join(other, "build.json"); await writeFile(copy, await readFile(join(h.directory, "build.json"))); await rm(join(h.directory, "build.json"));
  await symlink(copy, join(h.directory, "build.json")); await assert.rejects(h.verifier.verify(h.request), /authorized roots/);
});

test("oversized files and directories fail bounded reads with no live descriptor", async t => {
  const h = await fixture(t), path = join(h.project, names[5]); await writeFile(path, Buffer.alloc(1048577));
  await assert.rejects(h.verifier.verify(h.request), /bounded regular file/);
  await rm(path); await mkdir(path); await assert.rejects(h.verifier.verify(h.request), /bounded regular file/);
});

test("caller mutation cannot change captured request fields and final ownership guards reject late work", async t => {
  const h = await fixture(t), request = structuredClone(h.request), work = h.verifier.verify(request);
  request.recipe.flags[0] = "mutated"; request.sourceUri = "file:///mutated.c";
  assert.equal((await work).data.fingerprint, h.run.build_fingerprint);
  await assert.rejects(h.verifier.verify(h.request, { current: () => Promise.resolve(true) }), /no longer current/);
  let proof; await assert.rejects(h.verifier.verify(h.request, { consume(value) { proof = value; return Promise.resolve(); } }), /synchronous/);
  assert.equal(proof.filesCurrent(h.recipe), false);
});

test("a missed header edit during the final artifact read is withheld from the consumer", async t => {
  const h = await fixture(t), originalOpen = fs.promises.open, handles = [], delivered = []; let changed = false;
  fs.promises.open = async (...args) => {
    const handle = await originalOpen(...args); handles.push(handle);
    if (String(args[0]).endsWith("observations.jsonl")) { changed = true; await writeFile(join(h.project, names[5]), "missed header edit\n"); }
    return handle;
  }; syncBuiltinESMExports();
  try {
    await assert.rejects(h.verifier.verify(h.request, { consume(value) { delivered.push(value); } }), /changed before verification/);
    assert.equal(changed, true); assert.deepEqual(delivered, []);
    for (const handle of handles) await assert.rejects(handle.stat(), { code: "EBADF" });
  } finally { fs.promises.open = originalOpen; syncBuiltinESMExports(); }
});

test("cancellation and shutdown retain admission until delayed owned opens actually close", async t => {
  const h = await fixture(t), originalOpen = fs.promises.open, entered = gate(), release = gate(), handles = [], abort = new AbortController();
  fs.promises.open = async (...args) => { const handle = await originalOpen(...args); handles.push(handle); entered.resolve(); await release.promise; return handle; }; syncBuiltinESMExports();
  try {
    const outcome = assert.rejects(h.verifier.verify(h.request, { signal: abort.signal })); await entered.promise;
    abort.abort(); assert.equal(h.verifier.pending, 1); let closed = false; const closing = h.verifier.close().then(() => { closed = true; });
    await Promise.resolve(); assert.equal(closed, false); release.resolve(); await outcome; await closing;
    assert.equal(h.verifier.pending, 0); for (const handle of handles) await assert.rejects(handle.stat(), { code: "EBADF" });
  } finally { release.resolve(); fs.promises.open = originalOpen; syncBuiltinESMExports(); }
});

test("four admitted requests bound parallel verification without evicting an existing request", async t => {
  const h = await fixture(t), originalOpen = fs.promises.open, entered = gate(), release = gate(); let opened = 0;
  fs.promises.open = async (...args) => { const handle = await originalOpen(...args); if (++opened === 4) entered.resolve(); await release.promise; return handle; }; syncBuiltinESMExports();
  const work = [];
  try {
    for (let index = 0; index < 4; index++) work.push(h.verifier.verify(h.request));
    await entered.promise; assert.equal(h.verifier.pending, 4); await assert.rejects(h.verifier.verify(h.request), /capacity is full/);
    release.resolve(); const results = await Promise.all(work); assert.equal(results.length, 4); assert.equal(h.verifier.pending, 0);
  } finally { release.resolve(); await Promise.allSettled(work); fs.promises.open = originalOpen; syncBuiltinESMExports(); }
});
