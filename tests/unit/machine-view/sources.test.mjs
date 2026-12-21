import assert from "node:assert/strict";
import test from "node:test";
import { mkdir, readFile, rename, symlink, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { activate, deactivate } from "../../../packages/extension/build/extension.js";
import { host, Uri } from "../freshness/editor-host.mjs";
import { sha } from "../freshness/machine-fixture.mjs";
import { setupDetails, project, until } from "./details-fixture.mjs";

const span = (start, end) => ({ unit: "utf16_code_units", start, end });
const openedFiles = h => h.opened.filter(document => document.uri.scheme === "file");
const shownFiles = h => h.shown.filter(item => item.document.uri.scheme === "file");
const navigate = (h, ...args) => h.commands.get("memdev.openMachineSource")(...args);
async function ready(h) { await h.ready(); return h.open(await h.entity()); }
function extraReference(reply, uri, bytes, index = 1) {
  const ref = { uri, sha256: sha(bytes), selector: { collection: "generated.records", index } };
  reply.detail.evidence[1] = { category: "modeled", source_refs: [ref] };
  return ref;
}

test("activation registers source navigation and the detail-editor menu contribution", async () => {
  const h = host();
  try { activate(h.vscode, h.context); assert.ok(h.commands.has("memdev.openMachineSource")); }
  finally { for (const d of h.context.subscriptions.toReversed()) d.dispose(); await deactivate(); }
  assert.equal(h.commands.has("memdev.openMachineSource"), false);
  const manifest = JSON.parse(await readFile(new URL("../../../packages/extension/package.json", import.meta.url)));
  assert.ok(manifest.contributes.menus["editor/title"].some(item => item.command === "memdev.openMachineSource" && item.when === "resourceScheme == memdev-machine || resourceScheme == memdev-relations"));
});

test("a retained detail command opens the hash-verified file without inventing a record range", async t => {
  const p = await project(), h = setupDetails(t, [p]), uri = await ready(h);
  const original = await readFile(join(p.path, "machine.yaml"));
  const source = await navigate(h); // Command palette uses the active detail editor.
  assert.equal(source.toString(), Uri.file(join(p.path, "machine.yaml")).toString());
  assert.equal(shownFiles(h).length, 1); assert.equal(Object.hasOwn(shownFiles(h)[0].options, "selection"), false);
  assert.equal(openedFiles(h)[0].getText(), original.toString()); assert.equal(h.picks.length, 0, "repeated property references are deduplicated");
  assert.match(h.information[0], /internal_topology.instances.*\[0\].*does not provide a source range/);
  assert.deepEqual(await readFile(join(p.path, "machine.yaml")), original); assert.match(h.text(uri), /Open Source Reference/);
  assert.equal(h.inspected.length, 1, "navigation reuses the current native references");
});

test("native UTF-16 offsets select exact emoji text after a CRLF", async t => {
  const p = await project(); await writeFile(join(p.path, "machine.yaml"), "😀\r\nmemory: A😀B\r\n");
  const h = setupDetails(t, [p], { inspect(reply) { reply.detail.evidence[0].source_refs[0].span = span(12, 16); } });
  const uri = await ready(h); await navigate(h, uri);
  assert.deepEqual(shownFiles(h)[0].options.selection.start, { line: 1, character: 8 });
  assert.deepEqual(shownFiles(h)[0].options.selection.end, { line: 1, character: 12 });
  assert.equal(h.information.length, 0);
});

for (const [name, contents, sourceSpan] of [
  ["a span beyond EOF", "text\n", span(0, 99)],
  ["a clamped position inside CRLF", "a\r\nb", span(2, 3)],
  ["a BOM removed by the editor", "\uFEFFtext\r\n", span(1, 5)],
]) test(`${name} opens the verified file with no fabricated selection`, async t => {
  const p = await project(); await writeFile(join(p.path, "machine.yaml"), contents);
  const h = setupDetails(t, [p], { inspect(reply) { reply.detail.evidence[0].source_refs[0].span = sourceSpan; } });
  await navigate(h, await ready(h));
  assert.equal(Object.hasOwn(shownFiles(h)[0].options, "selection"), false); assert.match(h.information[0], /range cannot be applied/);
});

test("an empty native span selects the exact current editor position", async t => {
  const h = setupDetails(t, [await project()], { inspect(reply) { reply.detail.evidence[0].source_refs[0].span = span(0, 0); } });
  await navigate(h, await ready(h));
  assert.deepEqual(shownFiles(h)[0].options.selection.start, { line: 0, character: 0 });
  assert.deepEqual(shownFiles(h)[0].options.selection.end, { line: 0, character: 0 });
});

test("arbitrary files, forged arguments, closed and obsolete detail documents cannot authorize navigation", async t => {
  const p = await project(), h = setupDetails(t, [p]), uri = await ready(h);
  for (const invalid of [null, {}, uri.toString(), Uri.file(join(p.path, "machine.yaml")), Uri.parse("memdev-machine:/foreign/entity.txt")]) await assert.rejects(navigate(h, invalid), /current CompuTwin entity/);
  h.vscode.workspace.isTrusted = false; await assert.rejects(navigate(h, uri), /current CompuTwin entity/); h.vscode.workspace.isTrusted = true;
  h.close(h.opened[0]); await assert.rejects(navigate(h, uri), /current CompuTwin entity/);
  const other = await h.open(await h.entity()); await h.resolve(p); await assert.rejects(navigate(h, other), /current CompuTwin entity/);
  assert.equal(openedFiles(h).length, 0);
});

test("a report loading placeholder does not authorize source navigation", async t => {
  let h, checked = false;
  h = setupDetails(t, [await project()], { host: { async openDocument(document) {
    if (document.uri.scheme === "memdev-machine") { await assert.rejects(navigate(h, document.uri), /current CompuTwin entity/); checked = true; }
  } } });
  await ready(h); assert.equal(checked, true); assert.equal(openedFiles(h).length, 0);
});

test("property references include generated in-root files absent from the dependency ledger", async t => {
  const p = await project(), artifact = join(p.path, "generated [file] # %.yaml"), bytes = "generated: record\n";
  await writeFile(artifact, bytes);
  const h = setupDetails(t, [p], { inspect(reply) { extraReference(reply, Uri.file(artifact).toString(), bytes); }, host: { pick: items => items[1] } });
  await navigate(h, await ready(h));
  assert.equal(h.picks[0].items.length, 2); assert.equal(shownFiles(h)[0].document.uri.fsPath, artifact);
  assert.match(h.information[0], /generated.records.*\[1\]/); assert.equal(h.clients[0].machine.dependencies.count, 1);
});

test("picker cancellation and unknown picker results cannot read or open a source file", async t => {
  let forged = false;
  const h = setupDetails(t, [await project()], { inspect(reply) { reply.detail.evidence[0].source_refs.push({ ...reply.detail.evidence[0].source_refs[0], selector: { collection: "other.records", index: 0 } }); }, host: { pick: items => forged ? { ...items[0] } : undefined } });
  const uri = await ready(h); assert.equal(await navigate(h, uri), undefined);
  forged = true; await assert.rejects(navigate(h, uri), /unknown reference/); assert.equal(openedFiles(h).length, 0);
});


for (const problem of ["dirty", "closed", "changed-version"]) test(`${problem} editor text cannot receive native navigation`, async t => {
  let document;
  const h = setupDetails(t, [await project()], { host: { openDocument(opened) {
    if (opened.uri.scheme !== "file") return; document = opened;
    if (problem === "dirty") opened.isDirty = true;
    if (problem === "closed") opened.isClosed = true;
  } }, call(client, name) { if (name === "computwin_list_dependencies" && document && problem === "changed-version") document.version++; } });
  await navigate(h, await ready(h)); assert.equal(shownFiles(h).length, 1);
});





test("approved roots-only policy rejects external references even with matching hashes", async t => {
  const [p, external] = await Promise.all([project(), project()]), path = join(external.path, "machine.yaml"), bytes = await readFile(path);
  const h = setupDetails(t, [p, external], { inspect(reply) { extraReference(reply, Uri.file(path).toString(), bytes); }, host: { pick: items => items[1] } });
  const report = await ready(h);
  await assert.rejects(navigate(h, report), /outside the selected allowed roots/);
  assert.equal(openedFiles(h).length, 0);
  assert.equal(h.picks[0].items[1].label, '"generated.records"[1]', "unavailable references retain their exact native selector");
  assert.ok(h.text(report), "the originating report remains available after rejected navigation");
});

for (const kind of ["directory"]) test(`${kind} sources fail bounded reads before editor opening`, async t => {
  const p = await project(), artifact = join(p.path, "artifact");
  const bytes = kind === "too-large" ? Buffer.alloc(8 * 1024 * 1024 + 1, 97) : kind === "invalid-utf8" ? Buffer.from([0xff]) : Buffer.alloc(0);
  if (kind === "directory") await mkdir(artifact); else await writeFile(artifact, bytes);
  const h = setupDetails(t, [p], { inspect(reply) { extraReference(reply, Uri.file(artifact).toString(), bytes); }, host: { pick: items => items[1] } });
  await assert.rejects(navigate(h, await ready(h)), /directory|EISDIR/);
  assert.equal(openedFiles(h).length, 0);
});

test("source reference pickers are not constrained by a record budget", async t => {
  const h = setupDetails(t, [await project()], { inspect(reply) {
    const ref = reply.detail.evidence[0].source_refs[0]; reply.detail.evidence[0].source_refs = Array.from({ length: 257 }, (_, index) => ({ ...ref, selector: { collection: "many.records", index } }));
  }, host: { pick: items => items[0] } });
  await navigate(h, await ready(h)); assert.equal(h.picks[0].items.length, 258); assert.equal(shownFiles(h).length, 1);
});
test("cancelled picker work retains admission until settlement and fresh details can then navigate", async t => {
  let gate, blocking = true;
  const p = await project(), h = setupDetails(t, [p], { inspect(reply) { reply.detail.evidence[0].source_refs.push({ ...reply.detail.evidence[0].source_refs[0], selector: { collection: "other", index: 0 } }); }, host: { pick: items => blocking ? gate.promise : items[0] } });
  const uri = await ready(h); gate = h.gate();
  const work = Array.from({ length: 8 }, () => assert.rejects(navigate(h, uri), /superseded|current/));
  await until(() => h.picks.length === 8); await h.resolve(p); const fresh = await h.open(await h.entity());
  assert.ok(h.picks.every(pick => pick.token.isCancellationRequested));
  blocking = false; gate.resolve(undefined); await Promise.all(work);
  await navigate(h, fresh); assert.equal(shownFiles(h).length, 1);
});

test("detail disposal cancels the picker and waits for its actual settlement", async t => {
  let gate;
  const h = setupDetails(t, [await project()], { inspect(reply) { reply.detail.evidence[0].source_refs.push({ ...reply.detail.evidence[0].source_refs[0], selector: { collection: "other", index: 0 } }); }, host: { pick: () => gate.promise } });
  const uri = await ready(h); gate = h.gate(); const rejected = assert.rejects(navigate(h, uri), /closed|current|superseded/);
  await until(() => h.picks.length === 1); h.details.dispose(); let settled = false; const closing = h.details.settled().then(() => { settled = true; });
  await Promise.resolve(); assert.equal(settled, false); assert.equal(h.picks[0].token.isCancellationRequested, true);
  assert.equal(h.commands.has("memdev.openMachineSource"), false); gate.resolve(undefined); await rejected; await closing;
  assert.equal(shownFiles(h).length, 0);
});

test("target invalidation during show rejects an obsolete navigation receipt", async t => {
  const p = await project(); let h;
  h = setupDetails(t, [p], { host: { showDocument(document) { if (document.uri.scheme === "file") h.document(join(p.path, "machine.yaml"), true, "yaml"); } } });
  await assert.rejects(navigate(h, await ready(h)), /superseded|current/); assert.equal(shownFiles(h).length, 1);
});

test("source editor failures release pending admission for a retry", async t => {
  let fail = true;
  const h = setupDetails(t, [await project()], { host: { showDocument(document) { if (fail && document.uri.scheme === "file") throw new Error("deliberate source show failure"); } } });
  const uri = await ready(h); await assert.rejects(navigate(h, uri), /deliberate source show/);
  fail = false; await navigate(h, uri); assert.equal(shownFiles(h).length, 2);
});

test("source navigation preserves its originating report when preview editors would be replaced", async t => {
  let h, report;
  h = setupDetails(t, [await project()], { host: { showDocument(document) {
    if (document.uri.scheme === "memdev-machine") report = document;
    if (document.uri.scheme === "file" && h.shown.at(-1).options.preview) h.close(report);
  } } });
  const uri = await ready(h); await navigate(h, uri);
  assert.equal(shownFiles(h)[0].options.preview, false); assert.equal(report.isClosed, false);
});

test("opening a changed source does not require its snapshot hash or a model reload", async t => {
  const p = await project(), h = setupDetails(t, [p]), report = await ready(h);
  await writeFile(join(p.path, "machine.yaml"), "current file content\n");
  await navigate(h, report);
  assert.equal(shownFiles(h).at(-1).document.getText(), "current file content\n");
  assert.equal(h.inspected.length, 1);
});

test("source navigation opens files beyond the former 8 MiB threshold", async t => {
  const p = await project(), artifact = join(p.path, "large-source.yaml"), bytes = "x".repeat(8 * 1024 * 1024 + 1);
  await writeFile(artifact, bytes);
  const h = setupDetails(t, [p], { inspect(reply) { extraReference(reply, Uri.file(artifact).toString(), Buffer.from(bytes)); }, host: { pick: items => items[1] } });
  await navigate(h, await ready(h)); assert.equal(shownFiles(h).at(-1).document.getText(), bytes);
});


test("source navigation uses the file editor when VS Code cannot synchronize its text", async t => {
  const p = await project(), h = setupDetails(t, [p]);
  const uri = await ready(h), openDocument = h.vscode.workspace.openTextDocument;
  h.vscode.workspace.openTextDocument = async value => {
    if (value.scheme === "file") throw new Error("Files above 50MB cannot be synchronized with extensions.");
    return openDocument(value);
  };
  let opened;
  h.vscode.commands.executeCommand = async (command, source, options) => {
    assert.equal(command, "vscode.open"); assert.deepEqual(options, { preview: false }); opened = source;
  };
  assert.equal((await navigate(h, uri)).toString(), opened.toString());
  assert.equal(opened.toString(), Uri.file(join(p.path, "machine.yaml")).toString());
  assert.match(h.information.at(-1), /does not expose this file's text/);
});

test("a sealed term record opens the binary file without requesting a text document or range", async t => {
  const p = await project(), artifact = join(p.path, "model.sqlite");
  const bytes = Buffer.from("SQLite format 3\0");
  await writeFile(artifact, bytes);
  const h = setupDetails(t, [p], { inspect(reply) {
    const ref = extraReference(reply, Uri.file(artifact).toString(), bytes);
    ref.selector = { collection: "term.devices", index: "device-key", path: "alpha/host" };
  }, host: { pick: items => items[1] } });
  const uri = await ready(h);
  const openDocument = h.vscode.workspace.openTextDocument;
  h.vscode.workspace.openTextDocument = async value => {
    assert.notEqual(value.fsPath, artifact, "binary model is never read as an editor text document");
    return openDocument(value);
  };
  const opened = [];
  h.vscode.commands.executeCommand = async (...args) => { opened.push(args); };
  assert.equal((await navigate(h, uri))?.toString(), Uri.file(artifact).toString());
  assert.deepEqual(opened.map(([command, source, options]) => [command, source.fsPath, options]), [
    ["vscode.open", artifact, { preview: false }],
  ]);
  assert.match(h.information.at(-1), /"term\.devices"\["device-key"\] at "alpha\/host"/);
});
