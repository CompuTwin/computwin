import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { ObservationError } from "../../../packages/core/build/index.js";

const cases = JSON.parse(readFileSync(new URL("../../../contracts/memdev/observations-v1/fixtures/cases.json", import.meta.url), "utf8"));
export const fixture = id => structuredClone(cases.find(item => item.id === id).value);
export const sha = character => "sha256:" + character.repeat(64);
export function pair(runId = "run") {
  const layout = fixture("unbound-layout"), sample = fixture("matched-capture");
  layout.run_id = sample.run_id = runId;
  return [layout, sample];
}
export const current = (record, extra = {}) => ({
  source: { uri: record.subject.source_uri, sha256: record.subject.source_sha256 },
  buildFingerprint: record.build.fingerprint, machineFingerprint: record.machine_fingerprint, ...extra,
});
export const append = (store, record) => store.appendJson(JSON.stringify(record));
export const line = record => Buffer.from(JSON.stringify(record) + "\n");
export const fails = (code, action) => assert.throws(action, error => error instanceof ObservationError && error.code === code);
export const rejects = (code, action) => assert.rejects(action, error => error instanceof ObservationError && error.code === code);
