import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { isAbsolute, join } from "node:path";
import test from "node:test";
import { ObservationStore, importObservationFile } from "../../../packages/core/build/index.js";
import { renderObservationHistory } from "../../../packages/extension/build/nativeLayout/report.js";
import { createNativeLayoutView } from "../../../packages/extension/build/nativeLayout/layout.js";

const root = process.env.MEMDEV_C_DEMO_RUNS;
const sha = bytes => "sha256:" + createHash("sha256").update(bytes).digest("hex");
async function load(name) {
  assert.ok(root && isAbsolute(root), "Set MEMDEV_C_DEMO_RUNS to a completed real runner-check directory");
  const path = join(root, name), wire = await readFile(join(path, "observations.jsonl"));
  const receipt = JSON.parse(await readFile(join(path, "run.json"), "utf8"));
  assert.equal(receipt.status, "completed"); assert.equal(receipt.observations_sha256, sha(wire));
  const records = wire.toString("utf8").trimEnd().split("\n").map(JSON.parse), store = new ObservationStore();
  await importObservationFile({ path: join(path, "observations.jsonl"), store });
  return { records, store, receipt, text: sequence => renderObservationHistory(store, receipt.run_id, receipt.source.uri, sequence) };
}

test("actual selected C captures render initialized values while count and padding stay unavailable", async () => {
  const item = await load("baseline"), selected = item.text("1"), complete = item.text("2");
  assert.ok(selected.includes("0 | 1 | tag (u8) | a5 | 165"));
  assert.ok(selected.includes("4 | 4 | count (u32) | ?? ?? ?? ?? | unavailable"));
  assert.ok(selected.includes("8 | 2 | delta (i16) | 2e fb | -1234"));
  assert.ok(selected.includes("1 | 3 | padding | unavailable | unavailable"));
  assert.ok(selected.includes("10 | 2 | padding | unavailable | unavailable"));
  assert.ok(complete.includes("4 | 4 | count (u32) | 78 56 34 12 | 305419896"));
  assert.ok(complete.includes("Historical capture")); assert.ok(complete.includes("declared \"packet-capture\""));
});

test("actual source/header/reordered variants preserve their own values and layout without cross-build mixing", async () => {
  const baseline = await load("baseline"), source = await load("source-edit"), header = await load("header-edit"), reordered = await load("reordered");
  const original = baseline.text("2");
  assert.ok(source.text("2").includes("a6 | 166"));
  assert.ok(header.text("2").includes("8 | 4 | delta (i32) | 2e fb ff ff | -1234"));
  assert.ok(reordered.text("2").includes("4 | 2 | delta (i16) | 2e fb | -1234"));
  assert.ok(reordered.text("2").includes("6 | 1 | tag (u8) | a5 | 165"));
  assert.equal(baseline.text("2"), original);
  for (const other of [source, header, reordered]) {
    assert.throws(() => createNativeLayoutView(baseline.records[0], other.records[2]));
    assert.ok(other.text("2").includes(other.receipt.build_fingerprint));
  }
});

test("actual unbound captures stay unbound in the report", async () => {
  const item = await load("unbound");
  assert.ok(item.text("2").includes("Hardware binding: unbound"));
  assert.ok(item.text("2").includes("Modeled machine fingerprint: unavailable"));
});
