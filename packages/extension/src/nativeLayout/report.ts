import type { ObservationStore, ObservationView } from "@memdev/core";
import { createNativeLayoutView } from "./layout.js";

const quoted = (value: string): string => JSON.stringify(value);

/** Explicit history view: never infers current source/build identity from a record. */
export function renderObservationHistory(store: ObservationStore, runId: string, sourceUri: string, sequence: string): string {
  const run = store.listRuns(sourceUri).find(item => item.runId === runId);
  const source = run?.subjects.find(item => item.uri === sourceUri);
  if (!source) throw new Error("The requested recorded source/run is unavailable.");
  const selection = store.select({ source, runId, buildFingerprint: null, machineFingerprint: null, includeHistorical: true });
  const selected = selection.records.find(item => item.observation.record.sequence === sequence);
  if (!selected) throw new Error("The requested observation sequence is unavailable.");
  const record = selected.observation.record;
  const layout = record.payload.kind === "c_layout" ? record : selection.records.find(item => {
    const prior = item.observation.record;
    return prior.payload.kind === "c_layout" && prior.payload.layout_id === record.payload.layout_id
      && BigInt(prior.sequence) < BigInt(record.sequence);
  })?.observation.record;
  if (!layout) throw new Error("The sample's original layout is unavailable.");
  const view = createNativeLayoutView(layout, record.payload.kind === "c_field_bytes" ? record : undefined);
  if (view.layout.payload.kind !== "c_layout") throw new Error("Invalid projected layout.");
  const description = view.layout.payload;
  const lines = [
    `C observation: ${description.struct_name}`,
    "Historical capture — current source, build and machine are not verified.",
    "Captured bytes are read from this record; no process memory is read.", "",
    `Run: ${quoted(record.run_id)}`, `Sequence: ${record.sequence}; layout sequence: ${layout.sequence}`,
    `Timestamp: ${record.timestamp}`, `Source: ${quoted(record.subject.source_uri)}`,
    `Source SHA-256: ${record.subject.source_sha256}`, `Build: ${record.build!.fingerprint}`,
    `Compiler: ${quoted(record.build!.compiler!)}`, `Target: ${quoted(record.build!.target_triple!)}`,
    `Adapter: ${quoted(record.adapter.name)} ${quoted(record.adapter.version)}`,
    `Modeled machine fingerprint: ${record.machine_fingerprint ?? "unavailable"}`,
    bindingText(selected), `Process ID at capture: ${record.process.pid}`,
    `Record JSON SHA-256: ${selected.observation.jsonSha256}`,
  ];
  if (record.payload.kind === "c_field_bytes") {
    lines.push(`Object: ${quoted(record.payload.object_label)}`);
    if (record.payload.process_address) lines.push(`Process virtual address at capture: ${record.payload.process_address.hex}`);
  }
  lines.push("", `Layout: ${quoted(description.layout_id)}; size ${description.byte_size}; alignment ${description.alignment}; ${description.endianness} endian`,
    `Registered fields: ${description.field_coverage}; captured bytes: ${view.capturedBytes}`,
    "Offsets and widths are decimal byte counts. ?? means unavailable, never zero.",
    "A decimal value appears only when every byte of that scalar was captured.", "",
    "Offset | Width | Field or storage | Captured bytes | Decimal value");
  for (const part of view.segments) {
    lines.push(part.kind === "field"
      ? `${part.offset} | ${part.byteWidth} | ${part.name} (${part.scalar}) | ${part.bytes.map(byte => byte ?? "??").join(" ")} | ${part.decimal ?? "unavailable"}`
      : `${part.offset} | ${part.byteWidth} | ${part.kind === "padding" ? "padding" : "unregistered storage"} | unavailable | unavailable`);
  }
  const text = lines.join("\n") + "\n";
  if (Buffer.byteLength(text, "utf8") > 1048576) throw new Error("Observation report exceeds 1 MiB.");
  return text;
}

function bindingText(view: ObservationView): string {
  const binding = view.binding;
  if (binding.state === "declared") return `Hardware binding: declared ${quoted(binding.bindingId)}; runtime placement not observed`;
  if (binding.state === "unverified") return `Hardware binding: unverified producer assertion ${JSON.stringify(binding.assertion)}`;
  return "Hardware binding: unbound";
}
