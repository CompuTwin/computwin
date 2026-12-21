import assert from "node:assert/strict";
import { machineEntityKey, compareMachinePageKeys } from "../../../packages/contracts/build/index.js";
import { MachineTree } from "../../../packages/extension/build/machineTree/tree.js";
import { setup, project, until } from "../freshness/machine-fixture.mjs";
export { project, until, MachineTree };

export const entities = [
  { kind: "device", path: "alpha.host" }, { kind: "device", path: "alpha.host.shadow" },
  { kind: "fabric_port", device_path: "alpha.host", bank: "ports", path: "unrelated.nic" },
  { kind: "internal_component", owner_path: "alpha.host", component_id: "memory" },
  { kind: "internal_component", owner_path: "alpha.host.shadow", component_id: "memory" },
  { kind: "internal_component", owner_path: "alpha.host", component_id: "nic" },
  { kind: "internal_port", owner_path: "alpha.host", component_id: "memory", port: "bus" },
  { kind: "cable", id: "hand-wired" },
  { kind: "service_resource", scope: { kind: "fabric" }, id: "shared" },
  { kind: "service_resource", scope: { kind: "internal", owner_path: "alpha.host" }, id: "shared" },
];
export function setupTree(t, projects, options = {}) {
  const listed = [], h = setup(t, projects, { host: options.host, call: async (client, name, request, callOptions) => {
    if (name !== "computwin_list_components") return options.call?.(client, name, request, callOptions);
    assert.equal(request.snapshot, client.machine.snapshot, "tree preserves the owned snapshot object");
    assert.equal(Object.hasOwn(request, "owner_path"), false, "catalog does not infer owner scope");
    listed.push({ client, request, callOptions });
    const all = (options.entities ?? entities).filter(entity => request.kinds.includes(entity.kind)).toSorted((a, b) => compareMachinePageKeys(machineEntityKey(a), machineEntityKey(b)));
    const offset = request.cursor ? Number(request.cursor.slice(5)) : 0;
    const chosen = all.slice(offset, offset + request.page_size), m = client.machine;
    const response = { contract_version: 1, status: "ok", snapshot: m.snapshot, source: m.source, authority: { ...m.authority, policy_satisfied: m.authority.policy_satisfied ?? true }, coverage: m.coverage,
      items: chosen.map(entity => ({ entity, label: "same display name", source_refs: [{ uri: m.source.uri, sha256: m.source.sha256, selector: { collection: "synthetic", index: all.indexOf(entity) } }] })),
      returned_count: chosen.length, total_count: all.length, next_cursor: offset + chosen.length < all.length ? "page-" + (offset + chosen.length) : null };
    return await options.list?.(response, client, request, callOptions) ?? response;
  } });
  const tree = new MachineTree(h.vscode, h.targets, h.machines, { pageSize: 2, ...options.limits });
  t.after(async () => { tree.dispose(); await tree.settled(); });
  return { ...h, tree, listed,
    async root(p = projects[0]) { return (await tree.getChildren()).find(node => tree.getTreeItem(node).id.includes(p.uri)); },
    async group(label, p = projects[0]) { const roots = await tree.getChildren(); const root = roots.find(node => tree.getTreeItem(node).id.includes(p.uri)); return (await tree.getChildren(root)).find(node => tree.getTreeItem(node).label === label); },
    async ready(p = projects[0]) { await h.select(p); return h.resolve(p); },
  };
}
export async function collect(tree, node) {
  const result = [];
  for (const child of await tree.getChildren(node)) {
    const item = tree.getTreeItem(child);
    if (item.label.startsWith("Next page")) result.push(...await collect(tree, child));
    else result.push({ node: child, item });
  }
  return result;
}
