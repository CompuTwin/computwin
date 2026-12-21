import { readFileSync } from "node:fs";

const cases = JSON.parse(readFileSync(new URL("../../../contracts/memdev/v1/fixtures/cases.json", import.meta.url), "utf8"));
export function fixture() {
  const c = structuredClone(cases.find(item => item.id === "context-complete").value.context);
  // Application v2 is the current manifest contract. Publication consumes the
  // current machine protocol, so use the independent v5 source fixture here.
  const machineCases = JSON.parse(readFileSync(new URL("../../../contracts/development/v1/fixtures/cases.json", import.meta.url), "utf8"));
  c.machine_source = structuredClone(machineCases.find(item => item.valid && item.schema === "resolve.response.schema.json" && item.value?.status === "ok").value.source);
  const result = { workspace_uri: c.workspace_uri, profile: c.profile, manifest: c.manifest, source: c.source,
    machine: { source: c.machine_source, snapshot: c.snapshot, authority: c.authority, coverage: c.coverage }, context: c.file_context };
  const identity = structuredClone({ workspace_uri: result.workspace_uri, profile: result.profile, manifest: result.manifest,
    source: result.source, machine: { source: result.machine.source, snapshot: result.machine.snapshot } });
  return { identity, result, scope: { kind: "file" } };
}
export function deferred() {
  let resolve, reject;
  const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}
export const start = (coordinator, f, options = {}) => coordinator.run({ ...f,
  resolve: async () => f.result, verify: async () => f.identity, ...options });
