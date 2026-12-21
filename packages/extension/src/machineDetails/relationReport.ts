import { developmentContractBase, encodeJson, machineEntityKey, machinePageItemKey, validateContract, type RtConnectionsResponse, type RtEntityRef, type RtRelation } from "@memdev/contracts";

export type RelationPage = Extract<RtConnectionsResponse, { status: "ok" }>;
/** Follow only explicit endpoint/resource/segment identities supplied by native. */
export function relatedEntities(page: RelationPage): RtEntityRef[] {
  const values: RtEntityRef[] = [];
  for (const item of page.items) {
    if (item.kind === "fabric_binding") values.push(item.internal, item.fabric_port);
    else if (item.kind === "physical_cable") {
      values.push({ kind: "cable", id: item.id });
      for (const connector of [item.connector_a, item.connector_b]) if (connector.port) values.push(connector.port);
    } else if (item.kind === "cable_assembly") {
      values.push({ kind: "cable", id: item.id }, ...item.member_cable_ids.map(id => ({ kind: "cable" as const, id })));
      for (const terminal of item.terminals) {
        if (terminal.state === "mated") for (const port of [terminal.bind_port, ...terminal.lane_ports]) { if (port) values.push(port); }
        else if (terminal.state === "spliced") values.push({ kind: "cable", id: terminal.segment_cable_id });
      }
    } else {
      values.push(item.from, item.to, ...item.resources);
      if (item.kind === "fabric_link") values.push(...item.segment_cable_ids.map(id => ({ kind: "cable" as const, id })));
    }
  }
  const unique = new Map<string, RtEntityRef>(), subject = machineEntityKey(page.entity);
  for (const value of values) {
    const key = machineEntityKey(value);
    if (key !== subject) unique.set(key, validateContract(`${developmentContractBase}entity-ref.schema.json`, JSON.parse(key)));
  }
  return [...unique.values()];
}

function renderRelation(item: RtRelation, index: number): string[] {
  const lines = [`[${index}] ${item.kind}`, `  Identity: ${machinePageItemKey("connections", item)}`, `  Direction: ${item.direction}`];
  if (item.kind === "internal_link" || item.kind === "fabric_binding") lines.push(`  Owner: ${encodeJson(item.owner_path)}`);
  if (item.kind === "fabric_binding") lines.push(`  Internal: ${machineEntityKey(item.internal)}`, `  Fabric port: ${machineEntityKey(item.fabric_port)}`);
  else if (item.kind === "physical_cable") {
    for (const [name, connector] of [["A", item.connector_a], ["B", item.connector_b]] as const) {
      lines.push(`  Connector ${name}: ${encodeJson(connector.id)}; port: ${connector.port ? machineEntityKey(connector.port) : "unmapped"}`);
    }
  } else if (item.kind === "cable_assembly") {
    for (const terminal of item.terminals) {
      const detail = terminal.state === "mated"
        ? `; bind port: ${terminal.bind_port ? machineEntityKey(terminal.bind_port) : `unmapped at ${encodeJson(terminal.bind_port_path)}`}; lane ports: ${terminal.lane_ports.map((port, i) => port ? machineEntityKey(port) : `unmapped at ${encodeJson(terminal.lane_port_paths[i] ?? null)}`).join(", ")}`
        : terminal.state === "spliced" ? `; segment cable: ${encodeJson(terminal.segment_cable_id)}` : "";
      lines.push(`  Terminal ${encodeJson(terminal.id)} (${terminal.role}): ${terminal.state}${detail}`);
    }
    lines.push(`  Member cable IDs: ${encodeJson(item.member_cable_ids)}`);
  } else lines.push(`  From: ${machineEntityKey(item.from)}`, `  To: ${machineEntityKey(item.to)}`);
  if (item.kind === "internal_link" || item.kind === "fabric_link" || item.kind === "physical_cable" || item.kind === "cable_assembly") lines.push(`  Medium: ${encodeJson(item.medium)}`);
  if (item.kind === "fabric_link") lines.push(`  Physical segment cable IDs: ${encodeJson(item.segment_cable_ids)}`);
  lines.push(`  Service resources: ${encodeJson(item.resources)}`, `  Evidence: ${item.evidence.category}`);
  if (item.evidence.category === "derived") lines.push(`  Derivation: ${encodeJson(item.evidence.method)}`);
  for (const ref of item.evidence.source_refs) lines.push(`  Source reference: ${encodeJson(ref)}`);
  return lines;
}

export function renderRelationPage(page: RelationPage, pageNumber: number, offset: number, expected: number): string {
  const lines = ["CompuTwin incident relations", "", `Subject: ${machineEntityKey(page.entity)}`, "Direction filter: both",
    `Page: ${pageNumber}; records ${page.items.length ? offset + 1 : 0}-${offset + page.items.length} of ${expected}`,
    `More pages: ${page.next_cursor === null ? "no" : "yes"}`, `Evidence: ${page.authority.evidence_level}`,
    `Policy: ${page.authority.policy}; satisfied: ${page.authority.policy_satisfied}`,
    `Internal topology: ${page.coverage.internal_topology}; runtime: ${page.coverage.runtime}`,
    `Source: ${encodeJson(page.source.uri)}`, `Source revision: ${page.source.sha256}`,
    `Session: ${encodeJson(page.snapshot.session_id)}`, `Snapshot: ${encodeJson(page.snapshot.snapshot_id)}`,
    `Fingerprint: ${page.snapshot.fingerprint}`, "",
    "Explicit incident relations do not establish a forwarding path or measured bandwidth.", ""];
  if (!page.items.length) lines.push("No explicit incident relations in the native model.");
  page.items.forEach((item, index) => lines.push(...renderRelation(item, offset + index + 1), ""));
  lines.push("Use CompuTwin: Next Relation Page or Open Related Entity for this page.",
    "Use CompuTwin: Open Source Reference for the native evidence references.",
    "Native model evidence checked for this request. Runtime placement is not observed.");
  return lines.join("\n") + "\n";
}
