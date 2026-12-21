import { readFileSync } from "node:fs";

const cases = JSON.parse(readFileSync(new URL("../../../contracts/development/v1/fixtures/cases.json", import.meta.url)));
const messages = JSON.parse(readFileSync(new URL("../../../contracts/development/v1/fixtures/machine-tools.json", import.meta.url)));
export const digest = char => "sha256:" + char.repeat(64);
export function dependencyFixture(base = "file:///project") {
  const machine = structuredClone(cases.find(item => item.id === "resolve-success").value);
  machine.source.uri = base + "/machine.yaml"; machine.source.sha256 = digest("a");
  const directory = base + "/catalog";
  // Hand-enumerated v1 canonical order: directory_uri keys sort before kind keys.
  const records = [
    { kind: "directory_entry", directory_uri: directory, membership_sha256: digest("b"), name: "a.yaml", entry_kind: "file" },
    { kind: "directory_entry", directory_uri: directory, membership_sha256: digest("b"), name: "b.yaml", entry_kind: "file" },
    { kind: "directory", uri: directory, membership_sha256: digest("b"), entry_count: 2 },
    { kind: "file", uri: directory + "/a.yaml", sha256: digest("c"), bytes: "10", roles: ["catalog"] },
    { kind: "file", uri: machine.source.uri, sha256: machine.source.sha256, bytes: "20", roles: ["entry"] },
  ];
  machine.dependencies.count = records.length;
  const nativeLimits = structuredClone(messages.find(item => item.id === "capabilities-response-valid").value.limits);
  const seen = [];
  const response = (items, cursor = null, total = machine.dependencies.count) => ({
    contract_version: 1, status: "ok", snapshot: machine.snapshot, source: machine.source,
    authority: { ...machine.authority, policy_satisfied: machine.authority.policy_satisfied ?? true }, coverage: machine.coverage, items, returned_count: items.length, next_cursor: cursor,
    ...(total === undefined ? {} : { total_count: total }),
  });
  const input = { machine, nativeLimits, queries: { async listDependencies(request, options) {
    seen.push({ request, options });
    const offset = request.cursor === undefined ? 0 : Number(request.cursor.slice("page-".length));
    const items = records.slice(offset, offset + request.page_size), end = offset + items.length;
    return response(items, end < records.length ? "page-" + end : null);
  } }, limits: { pageSize: 1 } };
  return { input, records, response, seen, directory };
}
