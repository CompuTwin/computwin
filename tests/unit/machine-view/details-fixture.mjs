import assert from "node:assert/strict";
import { MachineDetails } from "../../../packages/extension/build/machineDetails/documents.js";
import { setupTree, project, collect, until } from "./fixture.mjs";
export { MachineDetails, project, collect, until };

export function setupDetails(t, projects, options = {}) {
  const inspected = [];
  const h = setupTree(t, projects, { host: options.host, call: async (client, name, request, callOptions) => {
    if (name !== "computwin_inspect_component") return options.call?.(client, name, request, callOptions);
    assert.equal(request.snapshot, client.machine.snapshot, "details use the original owned handle");
    inspected.push({ client, request, callOptions });
    const m = client.machine, source_refs = [{ uri: m.source.uri, sha256: m.source.sha256, selector: { collection: "internal_topology.instances", index: 0 } }];
    const evidence = { category: "modeled", source_refs };
    const reply = { contract_version: 1, status: "ok", snapshot: m.snapshot, source: m.source,
      authority: { ...m.authority, policy_satisfied: m.authority.policy_satisfied ?? true }, coverage: m.coverage,
      detail: { entity: request.entity, label: "Native memory\nnot a header", evidence: [evidence, { category: "derived", method: "fixture declaration", source_refs }],
        properties: {
          capacity_bytes: { state: "unknown", reason: "not_modeled" },
          capacity_bytes_per_second: { state: "known", value: "18446744073709551615", unit: "bytes_per_second", evidence_index: 0 },
          enabled: { state: "known", value: false, evidence_index: 0 },
          zero_count: { state: "known", value: 0, evidence_index: 1 },
        }, related_counts: { relations: 1 } },
    };
    return await options.inspect?.(reply, client, request, callOptions) ?? reply;
  } });
  options.configureHost?.(h);
  const details = new MachineDetails(h.vscode, h.targets, h.machines, h.tree, options.limits, options.relationLimits);
  t.after(async () => { details.dispose(); await details.settled(); });
  return { ...h, details, inspected,
    async entity(index = 0, p = projects[0]) { return (await collect(h.tree, await h.group("Internal components", p)))[index].node; },
    open(node) { const command = h.tree.getTreeItem(node).command; assert.equal(command.command, "memdev.openMachineDetails"); return h.commands.get(command.command)(...command.arguments); },
    text(uri) { return h.contentProviders.get("memdev-machine").provideTextDocumentContent(uri); },
  };
}
