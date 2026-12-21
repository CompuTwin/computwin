import assert from "node:assert/strict";
import { machineEntityKey, machinePageItemKey, compareMachinePageKeys } from "../../../packages/contracts/build/index.js";
import { setupDetails, project, until, collect } from "./details-fixture.mjs";
export { project, until };

export const subject = { kind: "device", path: "alpha.host" };
export const memory = { kind: "internal_component", owner_path: "alpha.host", component_id: "memory" };
export const nic = { kind: "internal_component", owner_path: "alpha.host", component_id: "nic" };
export const internal = { kind: "internal_port", owner_path: "alpha.host", component_id: "nic", port: "fabric" };
export const fabric = { kind: "fabric_port", device_path: "alpha.host", bank: "ports", path: "unrelated.nic" };
export const other = { kind: "fabric_port", device_path: "switch.S", bank: "ports", path: "other.end" };
export const resource = { kind: "service_resource", scope: { kind: "fabric" }, id: "shared" };
export const facts = [
  { kind: "fabric_binding", owner_path: "alpha.host", internal, fabric_port: fabric, direction: "association", resources: [] },
  { kind: "fabric_link", id: "a-link", from: fabric, to: other, direction: "bidirectional", medium: "fiber", resources: [resource], segment_cable_ids: ["explicit-segment"] },
  { kind: "fabric_transit", id: "b-transit", from: fabric, to: { ...fabric, bank: "nvlink_ports", path: "separate.bank" }, direction: "directed", resources: [resource] },
  { kind: "internal_link", owner_path: "alpha.host", id: "c-internal", from: memory, to: nic, direction: "directed", medium: "memory", resources: [{ kind: "service_resource", scope: { kind: "internal", owner_path: "alpha.host" }, id: "shared" }] },
  { kind: "physical_cable", id: "d-cable", connector_a: { id: "opaque", port: fabric }, connector_b: { id: "other.end", port: null }, direction: "association", medium: "fiber", resources: [] },
];

export function setupRelations(t, projects, options = {}) {
  const queried = [], all = structuredClone(options.facts ?? facts).sort((a, b) => compareMachinePageKeys(machinePageItemKey("connections", a), machinePageItemKey("connections", b)));
  const h = setupDetails(t, projects, { host: options.host, limits: options.detailLimits, relationLimits: { pageSize: 2, ...options.limits }, inspect: async (reply, client, request, callOptions) => {
    reply.detail.related_counts.relations = machineEntityKey(request.entity) === machineEntityKey(subject) ? all.length : 0;
    return await options.inspect?.(reply, client, request, callOptions) ?? reply;
  }, call: async (client, name, request, callOptions) => {
    if (name !== "computwin_query_connections") return options.call?.(client, name, request, callOptions);
    assert.equal(request.snapshot, client.machine.snapshot); assert.equal(request.direction, "both");
    queried.push({ client, request, callOptions });
    const items = machineEntityKey(request.entity) === machineEntityKey(subject) ? all : [];
    const offset = request.cursor ? Number(request.cursor.slice(5)) : 0, chosen = items.slice(offset, offset + request.page_size), m = client.machine;
    const evidence = { category: "modeled", source_refs: [{ uri: m.source.uri, sha256: m.source.sha256, selector: { collection: "explicit.relations", index: 0 } }] };
    const reply = { contract_version: 1, status: "ok", snapshot: m.snapshot, source: m.source,
      authority: { ...m.authority, policy_satisfied: m.authority.policy_satisfied ?? true }, coverage: m.coverage, entity: request.entity,
      items: chosen.map(item => ({ ...structuredClone(item), evidence })), returned_count: chosen.length, total_count: items.length,
      next_cursor: offset + chosen.length < items.length ? "page-" + (offset + chosen.length) : null };
    return await options.page?.(reply, client, request, callOptions) ?? reply;
  } });
  return { ...h, queried,
    async start(p = projects[0]) {
      await h.ready(p); const node = (await collect(h.tree, await h.group("Devices", p))).find(item => item.item.description === machineEntityKey(subject)).node;
      return h.open(node);
    },
    relations: uri => h.commands.get("memdev.openMachineRelations")(uri),
    next: uri => h.commands.get("memdev.nextMachineRelations")(uri),
    related: uri => h.commands.get("memdev.openRelatedMachineEntity")(uri),
    relationText: uri => h.contentProviders.get("memdev-relations").provideTextDocumentContent(uri),
  };
}
