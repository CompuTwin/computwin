import { encodeJson, machineEntityKey, type RtInspectResponse } from "@memdev/contracts";

export type MachineDetail = Extract<RtInspectResponse, { status: "ok" }>;
/** Format an already validated native reply. The controller owns freshness and
 * selection checks; this pure renderer does not establish either by itself.
 */
export function renderMachineDetail(reply: MachineDetail): string {
  const detail = reply.detail;
  const lines = [
    "CompuTwin entity details", "",
    `Label: ${encodeJson(detail.label)}`,
    `Entity: ${machineEntityKey(detail.entity)}`,
    `Evidence: ${reply.authority.evidence_level}`,
    `Policy: ${reply.authority.policy}; satisfied: ${reply.authority.policy_satisfied}`,
    `Internal topology: ${reply.coverage.internal_topology}`,
    `Runtime: ${reply.coverage.runtime}`, "",
    `Source: ${encodeJson(reply.source.uri)}`,
    `Source revision: ${reply.source.sha256}`,
    `Source format: ${encodeJson(reply.source.kind)} version ${encodeJson(reply.source.version)}`,
    `Session: ${encodeJson(reply.snapshot.session_id)}`,
    `Snapshot: ${encodeJson(reply.snapshot.snapshot_id)}`,
    `Fingerprint: ${reply.snapshot.fingerprint}`, "", "Properties",
  ];
  const properties = Object.entries(detail.properties).sort(([left], [right]) => left < right ? -1 : left > right ? 1 : 0);
  if (!properties.length) lines.push("  No properties reported.");
  for (const [name, property] of properties) {
    if (property === undefined) throw new Error("A native detail property is missing its value.");
    if (property.state === "unknown") lines.push(`  ${encodeJson(name)}: unknown (${property.reason})`);
    else {
      const standIn = property.state === "stand_in" ? ` (stand-in for ${encodeJson(property.stand_in.actual)}: ${encodeJson(property.stand_in.reason)})` : "";
      lines.push(`  ${encodeJson(name)}: ${encodeJson(property.value)}${property.unit ? " " + encodeJson(property.unit) : ""}${standIn}`);
      const evidence = detail.evidence[property.evidence_index];
      if (evidence === undefined) throw new Error("A native detail property names evidence the record does not have.");
      lines.push(`    Evidence: ${evidence.category}${evidence.category === "derived" ? "; method: " + encodeJson(evidence.method) : ""}`);
      for (const reference of evidence.source_refs) lines.push(`    Source reference: ${encodeJson(reference)}`);
    }
  }
  lines.push("", `Related relations: ${detail.related_counts.relations} (not loaded)`, "", "Entity source references");
  for (const reference of detail.evidence[0].source_refs) lines.push(`  ${encodeJson(reference)}`);
  lines.push("", "Use CompuTwin: Open Source Reference to open a verified referenced file.",
    "Use CompuTwin: Browse Relations to page through explicit incident records.",
    "Native model evidence checked for this request. Runtime placement is not observed.");
  return lines.join("\n") + "\n";
}
