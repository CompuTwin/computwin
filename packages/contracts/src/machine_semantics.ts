import { equal, identity, own, records, unique, type RecordValue as Data, type SemanticContext } from "./semantic_helpers.js";
import { machinePageItemKey, compareMachinePageKeys, type MachinePageItems } from "./page_order.js";

function endpointMatches(endpoint: Data, subject: Data): boolean {
  if (equal(identity(endpoint), identity(subject))) return true;
  if (subject.kind === "internal_component" && endpoint.kind === "internal_port") return endpoint.owner_path === subject.owner_path && endpoint.component_id === subject.component_id;
  if (subject.kind === "panel" && endpoint.kind === "panel_port") return endpoint.panel_path === subject.path;
  if (subject.kind === "device") {
    if (endpoint.kind === "fabric_port") return endpoint.device_path === subject.path;
    if (["internal_component", "internal_port"].includes(endpoint.kind)) return endpoint.owner_path === subject.path;
  }
  return false;
}

function resolvedPortPath(port: Data | null, path: unknown): boolean {
  if (port === null || port.kind !== "internal_port") return port === null || port.path === path;
  const owner = port.component_id === "." ? port.owner_path : port.owner_path + "/" + port.component_id;
  const escaped = Array.from(new TextEncoder().encode(port.port), byte => {
    const char = String.fromCharCode(byte);
    return /[A-Za-z0-9_$-]/.test(char) ? char : "%" + byte.toString(16).toUpperCase().padStart(2, "0");
  }).join("");
  return owner + "/" + escaped === path;
}

/** Every resolved port of a cable_assembly's terminals. */
function assemblyPorts(item: Data): Data[] {
  return records(item.terminals).flatMap(terminal => [terminal.bind_port, ...(terminal.lane_ports ?? [])]).filter(port => port !== null && port !== undefined);
}

/** The assembly cable, its member cables and its splice segments. */
function assemblyCables(item: Data): string[] {
  return [item.id, ...item.member_cable_ids, ...records(item.terminals).filter(terminal => own(terminal, "segment_cable_id")).map(terminal => terminal.segment_cable_id)];
}

function incident(item: Data, subject: Data, direction: string): boolean {
  if (subject.kind === "cable") return (item.kind === "physical_cable" && item.id === subject.id) || (item.kind === "fabric_link" && item.segment_cable_ids.includes(subject.id)) || (item.kind === "cable_assembly" && assemblyCables(item).includes(subject.id));
  if (subject.kind === "service_resource") return records(item.resources).some(resource => equal(identity(resource), identity(subject)));
  if (item.kind === "fabric_binding") return [item.internal, item.fabric_port].some(endpoint => endpointMatches(endpoint, subject));
  if (item.kind === "physical_cable") return [item.connector_a, item.connector_b].some(connector => connector.port !== null && endpointMatches(connector.port, subject));
  if (item.kind === "cable_assembly") return assemblyPorts(item).some(port => endpointMatches(port, subject));
  const incoming = endpointMatches(item.to, subject), outgoing = endpointMatches(item.from, subject);
  return item.direction === "directed" ? ((direction !== "outgoing" && incoming) || (direction !== "incoming" && outgoing)) : incoming || outgoing;
}

/** Cross-field consistency only; native membership and freshness are separate. */
export function machineSemantics(value: Data, reference: string, context: SemanticContext = {}): string[] {
  const errors: string[] = [];
  const ensure = (condition: boolean, message: string): void => { if (!condition) errors.push(message); };
  const [file, definition = ""] = reference.split("#/$defs/");
  const request = context.request;
  // The advertised page ceiling binds only under the enforced policy, as in Rust.
  const ceilingBinds = (context.resourcePolicy ?? "enforced") === "enforced";
  const span = (item: Data): void => ensure(item.end >= item.start, "source span end precedes its start");
  const source = (item: Data): void => { if (own(item, "span")) span(item.span); };
  const evidence = (item: Data): void => records(item.source_refs).forEach(source);
  const evidenceIndex = (item: Data, entries: unknown): void => ensure(item.evidence_index < records(entries).length, "evidence index is outside the record's evidence");
  const property = (item: Data, entries: unknown): void => { if (item.state === "known" || item.state === "stand_in") evidenceIndex(item, entries); };
  const entity = (item: Data, detail = false): void => {
    if (!detail) { records(item.source_refs).forEach(source); return; }
    records(item.evidence).forEach(evidence);
    records(Object.values(item.properties)).forEach(entry => property(entry, item.evidence));
    if (own(item, "producer_origin")) evidenceIndex(item.producer_origin, item.evidence);
  };
  const limits = (item: Data): void => ensure(item.default_page_size <= item.max_page_size, "default page size exceeds its ceiling");
  const dependency = (item: Data): void => {
    if (item.kind === "directory_entry") ensure(![".", ".."].includes(item.name) && !item.name.includes("/") && !item.name.includes("\0"), "directory member name is not a single entry");
  };
  const relation = (item: Data): void => {
    evidence(item.evidence);
    if (item.kind === "internal_link") {
      ensure([item.from, item.to].every(endpoint => endpoint.owner_path === item.owner_path), "internal link endpoints have a different owner");
      ensure(records(item.resources).every(resource => resource.scope.owner_path === item.owner_path), "internal resource scope differs from link owner");
    }
    if (item.kind === "fabric_binding") ensure(item.internal.owner_path === item.owner_path, "binding internal endpoint has a different owner");
    if (["internal_link", "fabric_link", "fabric_transit", "logical_internal_link"].includes(item.kind)) ensure(!equal(identity(item.from), identity(item.to)), "relation joins an endpoint to itself");
    if (item.kind === "fabric_transit") ensure(item.from.device_path === item.to.device_path, "transit endpoints are on different devices");
    if (item.kind === "physical_cable") ensure(item.connector_a.id !== item.connector_b.id, "physical cable repeats one connector");
    if (item.kind === "cable_assembly") {
      ensure(unique(records(item.terminals).map(terminal => terminal.id)), "cable assembly repeats a terminal ID");
      // A branch's common lane names the common terminal's lane at that index.
      const common = records(item.terminals).find(terminal => terminal.role === "common" && terminal.state === "mated");
      const commonPaths: unknown[] | undefined = common?.lane_port_paths;
      for (const terminal of records(item.terminals).filter(terminal => own(terminal, "common_lane"))) {
        const lane = terminal.common_lane, index = lane.index, path = lane.lane_port_path;
        ensure(commonPaths === undefined ? path === null
          : Number.isInteger(index) && index >= 0 && index < commonPaths.length && (path === null || equal(commonPaths[index], path)),
          "cable assembly branch names a common lane that the common terminal does not have");
      }
      for (const terminal of records(item.terminals).filter(terminal => terminal.state === "mated")) {
        const lanes = records(terminal.lane_ports), paths: unknown[] = terminal.lane_port_paths;
        ensure(lanes.length === paths.length, "cable assembly terminal lane port paths differ in length from its lane ports");
        // A resolved port is the port at its authored path.
          ensure(resolvedPortPath(terminal.bind_port, terminal.bind_port_path) && lanes.every((port, i) => resolvedPortPath(port, paths[i])), "cable assembly terminal resolves a port other than its authored path");
      }
    }
    ensure(unique(records(item.resources).map(identity)), "duplicate resource identity");
  };

  if (file === "common.schema.json") {
    if (definition === "SourceSpan") span(value);
    else if (["SourceReference", "DiagnosticLocation"].includes(definition)) source(value);
    else if (definition === "Limits") limits(value);
    // A property names an entry of its record's evidence; the record's check
    // (EntityDetail) proves the index, so none exists alone.
    else if (definition.endsWith("Property")) return errors;
    else if (definition === "Evidence") evidence(value);
    else if (definition === "Diagnostic" && own(value, "source")) source(value.source);
    else if (definition === "ErrorResult") return machineSemantics(value, "resolve.response.schema.json", context);
    return errors;
  }
  // Target documents have no cross-field rules beyond their schemas.
  if (file === "entity-ref.schema.json" || file!.startsWith("target-")) return errors;
  if (file === "entity.schema.json") {
    if (!definition || ["EntitySummary", "EntityDetail"].includes(definition)) entity(value, definition !== "EntitySummary");
    return errors;
  }
  if (file === "relation.schema.json") { relation(value); return errors; }
  if (file === "dependency.schema.json") { dependency(value); return errors; }
  if (file!.endsWith(".request.schema.json")) {
    if (own(value, "page_size") && context.limits && ceilingBinds) ensure(value.page_size <= context.limits.max_page_size, "requested page exceeds advertised limit");
    return errors;
  }
  if (value.status === "error") {
    for (const diagnostic of records(value.error.diagnostics)) if (own(diagnostic, "source")) source(diagnostic.source);
    for (const changed of records(value.error.changed_sources ?? [])) {
      ensure(!(changed.change === "removed" && own(changed, "current_sha256")), "removed source has a current digest");
      ensure(!(changed.change === "added" && own(changed, "previous_sha256")), "added source has a previous digest");
    }
    if (request?.snapshot && value.request?.snapshot) ensure(["session_id", "snapshot_id", "fingerprint"].every(key => value.request.snapshot[key] === request.snapshot[key]), "error provenance identifies another snapshot");
    return errors;
  }
  if (file === "capabilities.response.schema.json") {
    limits(value.limits);
    ensure(records(value.input_formats).some(item => item.kind === "system_model") === value.features.native_system_model, "native system-model capability disagrees with supported formats");
    return errors;
  }
  if (request?.snapshot) ensure(["session_id", "snapshot_id", "fingerprint"].every(key => value.snapshot[key] === request.snapshot[key]), "reply identifies another snapshot");
  if (value.authority.evidence_level === "checked") ensure(value.source.kind === "system_model", "raw source cannot claim checked intent authority");
  if (file === "resolve.response.schema.json") {
    if (request?.expected_source_sha256) ensure(value.source.sha256 === request.expected_source_sha256, "resolve ignored expected source digest");
    if (value.coverage.internal_topology === "not_modeled") ensure(value.summary.internal_components === 0, "unmodeled internals cannot contain indexed components");
    return errors;
  }
  if (file === "inspect.response.schema.json") {
    entity(value.detail, true);
    if (request) ensure(equal(identity(value.detail.entity), identity(request.entity)), "inspect returned a different entity");
    return errors;
  }
  if (file === "release.response.schema.json") return errors;
  const items = records(value.items);
  ensure(value.returned_count === items.length, "returned count does not match page length");
  if (value.next_cursor !== null) ensure(items.length > 0, "continuation cursor makes no progress");
  if (own(value, "total_count")) {
    ensure(value.total_count >= items.length, "total count is smaller than the page");
    if (value.next_cursor !== null) ensure(value.total_count > items.length, "continuation exceeds total count");
    if (request && !own(request, "cursor") && value.next_cursor === null) ensure(value.total_count === items.length, "first terminal page silently truncates results");
  }
  if (request?.page_size !== undefined) ensure(items.length <= request.page_size, "reply exceeds requested page size");
  if (context.limits) {
    ensure(items.length <= (request?.page_size ?? context.limits.default_page_size), "reply exceeds effective page size");
    if (ceilingBinds) ensure(items.length <= context.limits.max_page_size, "reply exceeds advertised page ceiling");
  }
  let keys: (string | number)[];
  if (file === "list-components.response.schema.json") {
    for (const item of items) {
      entity(item);
      if (request) ensure((request.kinds ?? [request.no_connect === true ? "internal_port" : "device"]).includes(item.entity.kind), "entity kind falls outside the requested filter");
    }
    keys = items.map(item => machinePageItemKey("components", item as MachinePageItems["components"]));
  } else if (file === "list-dependencies.response.schema.json") {
    items.forEach(dependency);
    keys = items.map(item => machinePageItemKey("dependencies", item as MachinePageItems["dependencies"]));
  } else if (file === "connections.response.schema.json") {
    if (request) ensure(equal(identity(value.entity), identity(request.entity)), "connections returned a different subject");
    for (const item of items) {
      relation(item);
      ensure(incident(item, value.entity, request?.direction ?? "both"), "relation is not incident in the requested direction");
    }
    keys = items.map(item => machinePageItemKey("connections", item as MachinePageItems["connections"]));
  } else if (file === "validate.response.schema.json") {
    const totals = value.totals;
    const buckets = ["passed", "failed_errors", "failed_warnings", "failed_informational"];
    ensure(BigInt(totals.total) === buckets.reduce((sum, key) => sum + BigInt(totals[key]), 0n), "validation totals do not reconcile");
    if (value.authority.policy === "require_checked" && value.source.kind !== "system_model") ensure(value.verdict === "unsupported", "raw non-intent input has unsupported checked-proof scope");
    if (request) ensure(value.authority.policy === request.policy, "validation used a different authority policy");
    if (value.verdict === "valid") ensure(totals.failed_errors === 0 && value.authority.policy_satisfied, "valid verdict conflicts with errors or authority");
    else if (value.verdict === "invalid") ensure(totals.failed_errors > 0 || !value.authority.policy_satisfied, "invalid verdict has no failing errors or authority");
    else ensure(Boolean(value.reason), "unsupported verdict lacks a reason");
    const visible = new Map(buckets.map(key => [key, 0n]));
    const failed: Record<string, string> = { error: "failed_errors", warning: "failed_warnings", info: "failed_informational" };
    for (const item of items) {
      const bucket = item.passed ? "passed" : failed[item.severity]!;
      visible.set(bucket, visible.get(bucket)! + BigInt(item.occurrences));
      if (item.passed) ensure(item.severity === "info", "passed check has a failing severity");
      records(item.source_refs).forEach(source);
      for (const origin of records(item.producer_origins ?? [])) {
        records(origin.evidence).forEach(evidence);
        evidenceIndex(origin.origin, origin.evidence);
      }
    }
    ensure(buckets.every(key => visible.get(key)! <= BigInt(totals[key])), "visible findings exceed the exact ledger");
    if (own(value, "total_count")) ensure(value.total_count <= totals.total, "finding rows exceed logical checks");
    keys = items.map(item => machinePageItemKey("validate", item as MachinePageItems["validate"]));
  } else throw new Error(`Unimplemented machine semantics: ${reference}`);
  const sorted = [...keys].sort(compareMachinePageKeys);
  ensure(equal(keys, sorted), "page does not preserve canonical ordering");
  ensure(unique(keys), "page repeats a canonical identity");
  return errors;
}
