import { equal, own, type RecordValue as Data, type SemanticContext } from "./semantic_helpers.js";
import { observationSemantics } from "./observation_semantics.js";

/** Imported evidence and page consistency only; no files, collectors or cursors are opened. */
export function observationToolSemantics(value: Data, reference: string, context: SemanticContext = {}, wireBytes?: number): string[] {
  const errors: string[] = [], [file, definition = ""] = reference.split("#/$defs/");
  const ensure = (condition: boolean, message: string): void => { if (!condition) errors.push(message); };
  const limits = (item: Data): void => ensure(item.default_page_size <= item.max_page_size, "default observation page exceeds maximum");
  const page = (item: Data): void => {
    ensure(item.offset + item.returned_count <= item.total_count, "observation page exceeds its total");
    ensure((item.next_cursor !== null) === (item.offset + item.returned_count < item.total_count), "observation continuation contradicts its exact total");
    ensure(item.returned_count > 0 || (item.offset === 0 && item.total_count === 0), "empty observation page cannot skip records");
  };
  const view = (item: Data, current?: Data, layout?: Data): void => {
    const record = item.record;
    errors.push(...observationSemantics(record, "envelope.schema.json", layout));
    ensure(new TextEncoder().encode(JSON.stringify(record)).length <= item.json_bytes, "record byte receipt is smaller than its complete content");
    const expected: Data = record.runtime_binding ? { state: "unverified", assertion: record.runtime_binding }
      : record.subject.binding_id === undefined ? { state: "unbound" } : { state: "declared", binding_id: record.subject.binding_id };
    if (record.runtime_binding && record.subject.binding_id !== undefined) expected.binding_id = record.subject.binding_id;
    ensure(equal(item.binding, expected), "binding projection differs from original evidence");
    ensure((item.freshness === "current") === (item.stale_reasons.length === 0), "freshness contradicts stale reasons");
    ensure(!(item.stale_reasons.includes("build_changed") && item.stale_reasons.includes("build_unknown")), "build cannot be both changed and unknown");
    if (current) {
      ensure(record.subject.source_uri === current.source_uri, "observation has a different source URI");
      const reasons = [];
      if (record.subject.source_sha256 !== current.source_sha256) reasons.push("source_changed");
      if (current.build_fingerprint === null) reasons.push("build_unknown");
      else if (record.build?.fingerprint !== current.build_fingerprint) reasons.push("build_changed");
      if (record.machine_fingerprint !== null && record.machine_fingerprint !== current.machine_fingerprint) reasons.push("machine_changed");
      ensure(equal(item.stale_reasons, reasons), "classification differs from independently supplied current identities");
    }
  };
  const selection = (item: Data): void => {
    for (const key of ["created_at", "expires_at"]) errors.push(...observationSemantics(item[key], "common.schema.json#/$defs/Timestamp"));
    ensure(Date.parse(item.created_at) < Date.parse(item.expires_at), "selection expiry must follow creation");
    ensure(Date.parse(item.expires_at) - Date.parse(item.created_at) <= 900000, "selection exceeds the absolute cursor lifetime");
    ensure(item.current.source_uri === item.query.source_uri, "selection query and current source disagree");
  };
  if (file === "get-observations.request.schema.json") {
    if (context.limits && own(value, "page_size")) ensure(value.page_size <= context.limits.max_page_size, "requested observation page exceeds configured maximum");
    return errors;
  }
  if (definition && !["Success", "Error"].includes(definition)) {
    if (definition === "Limits") limits(value);
    if (definition === "Page") page(value);
    if (definition === "View") view(value);
    if (definition === "Context") selection(value);
    return errors;
  }
  limits(value.limits);
  if (wireBytes !== undefined) ensure(wireBytes <= value.limits.max_payload_bytes, "observation response exceeds its advertised byte limit");
  if (context.limits) for (const key of ["default_page_size", "max_page_size", "max_payload_bytes", "max_record_bytes", "cursor_ttl_ms"]) {
    ensure(value.limits[key] === context.limits[key], "observation response limits differ from configured limits");
  }
  const request = context.request;
  if (value.status === "error") {
    if (request) for (const key of ["source_uri", "run_id"]) if (own(value.error, key) && own(request, key)) ensure(value.error[key] === request[key], "error has contradictory request provenance");
    return errors;
  }
  const data = value.context, query = data.query, current = data.current;
  selection(data); page(value.page);
  ensure(Date.parse(data.expires_at) - Date.parse(data.created_at) <= value.limits.cursor_ttl_ms, "selection exceeds advertised cursor lifetime");
  ensure(query.page_size <= value.limits.max_page_size && value.items.length <= query.page_size, "observation page exceeds requested or configured count");
  ensure(value.page.returned_count === value.items.length, "page count differs from complete record count");
  if (request) {
    ensure(query.source_uri === request.source_uri && query.run_id === (request.run_id ?? null)
      && query.include_historical === (request.include_historical ?? false)
      && query.page_size === (request.page_size ?? value.limits.default_page_size), "selection differs from normalized request");
    if (request.expected_source_sha256 !== undefined) ensure(request.expected_source_sha256 === current.source_sha256, "current source differs from expected revision");
    if (request.cursor === undefined) ensure(value.page.offset === 0, "first page must start at zero");
    else {
      ensure(value.page.offset > 0, "continuation must advance its record offset");
      ensure(value.page.next_cursor !== request.cursor, "continuation repeats its input cursor");
    }
  }
  if (value.state === "empty") {
    ensure(value.layout === null && value.run_id === null && value.items.length === 0 && value.page.total_count === 0 && value.empty_reason !== null, "empty result contains observations or lacks a reason");
    ensure(value.empty_reason !== "no_current_observations" || !query.include_historical, "history-enabled query cannot hide historical observations");
    ensure(value.empty_reason !== "no_observations" || query.run_id === null, "an unavailable explicit run requires RUN_NOT_FOUND");
    return errors;
  }
  ensure(value.empty_reason === null && value.run_id !== null && value.layout !== null && value.items.length > 0, "available page needs complete records and layout");
  if (value.layout === null) return errors;
  const layout = value.layout.record;
  ensure(layout.payload.kind === "c_layout", "page layout is not a layout record");
  view(value.layout, current);
  ensure(value.layout.json_bytes <= value.limits.max_record_bytes, "layout exceeds advertised record limit");
  ensure(layout.run_id === value.run_id && (query.run_id === null || query.run_id === value.run_id), "selected run differs from page or explicit request");
  if (!query.include_historical) ensure(value.layout.freshness === "current", "historical layout requires explicit inclusion");
  if (layout.payload.kind !== "c_layout") return errors;
  if (value.page.offset === 0) ensure(value.items[0]?.record.payload.kind === "c_layout", "first page omits its first layout record");
  let prior = -1n;
  for (const item of value.items as Data[]) {
    view(item, current, item.record.payload.kind === "c_field_bytes" ? layout : undefined);
    ensure(item.json_bytes <= value.limits.max_record_bytes, "record exceeds advertised byte limit");
    ensure(item.record.run_id === value.run_id, "page mixes runs");
    ensure(BigInt(item.record.sequence) > prior, "page records are not in strictly increasing sequence order"); prior = BigInt(item.record.sequence);
    if (item.record.payload.kind === "c_layout") ensure(equal(item, value.layout), "page mixes layouts or changes repeated layout evidence");
    if (!query.include_historical) ensure(item.freshness === "current", "historical records require explicit inclusion");
  }
  return errors;
}
