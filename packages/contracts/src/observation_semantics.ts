import { equal, type RecordValue as Data } from "./semantic_helpers.js";

const u64Maximum = (1n << 64n) - 1n;
const sampleMaximum = 65536n;

/** Record invariants only. No memory, source, evidence, process or machine I/O. */
export function observationSemantics(value: Data, reference: string, layoutEnvelope?: Data): string[] {
  const errors: string[] = [];
  const ensure = (condition: boolean, message: string): void => { if (!condition) errors.push(message); };
  const timestamp = (text: string): void => {
    const date = new Date(text);
    ensure(Number.isFinite(date.getTime()) && date.toISOString() === text, "invalid UTC millisecond timestamp");
  };
  const sourceRef = (item: Data): void => ensure(item.span.start < item.span.end, "source reference requires a nonempty forward UTF-16 span");
  const field = (item: Data): void => {
    ensure(BigInt(item.byte_width) * 8n === BigInt(item.scalar.bit_width), "field byte width differs from its exact integer width");
    ensure(BigInt(item.offset) + BigInt(item.byte_width) <= u64Maximum, "field end exceeds unsigned 64-bit range");
    if (item.source_ref) sourceRef(item.source_ref);
  };
  const range = (item: Data): void => {
    ensure(BigInt(item.byte_width) === BigInt(item.hex.length / 2), "captured byte count differs from hexadecimal length");
    ensure(BigInt(item.offset) + BigInt(item.byte_width) <= u64Maximum, "capture end exceeds unsigned 64-bit range");
  };
  const ordered = (items: Data[], name: "name" | "field"): void => {
    const names = new Set<string>();
    let end = 0n;
    for (const item of items) {
      ensure(!names.has(item[name]), "duplicate field name");
      names.add(item[name]);
      ensure(BigInt(item.offset) >= end, "ranges must be ordered and nonoverlapping");
      end = BigInt(item.offset) + BigInt(item.byte_width);
    }
  };
  const layout = (item: Data, subject?: Data): void => {
    const size = BigInt(item.byte_size), alignment = BigInt(item.alignment);
    ensure(size > 0n, "struct size must be positive");
    ensure(alignment > 0n && (alignment & (alignment - 1n)) === 0n, "alignment must be a positive power of two");
    ensure(alignment > 0n && size % alignment === 0n, "struct size must be a multiple of its alignment");
    ordered(item.fields, "name");
    const revisions = new Map<string, string>();
    if (subject) revisions.set(subject.source_uri, subject.source_sha256);
    for (const member of item.fields as Data[]) {
      field(member);
      ensure(BigInt(member.offset) + BigInt(member.byte_width) <= size, "field exceeds struct storage");
      if (member.source_ref) {
        const previous = revisions.get(member.source_ref.uri);
        ensure(previous === undefined || previous === member.source_ref.sha256, "one source URI has conflicting captured revisions");
        revisions.set(member.source_ref.uri, member.source_ref.sha256);
      }
    }
    if (item.field_coverage === "complete") ensure(item.fields[0].offset === "0", "complete non-bitfield struct must start with its first member");
  };
  const capture = (item: Data): void => {
    ordered(item.ranges, "field");
    let total = 0n;
    for (const part of item.ranges as Data[]) { range(part); total += BigInt(part.byte_width); }
    ensure(total <= sampleMaximum, "capture exceeds 64 KiB sample limit");
  };
  const [file, definition = ""] = reference.split("#/$defs/");
  if (file === "common.schema.json") {
    if (definition === "Timestamp") timestamp(value as unknown as string);
    if (definition === "SourceReference") sourceRef(value);
  } else if (file === "c-layout.schema.json") {
    if (!definition) layout(value);
    if (definition === "Field") field(value);
  } else if (file === "c-field-bytes.schema.json") {
    if (!definition) capture(value);
    if (definition === "Range") range(value);
  } else if (file === "envelope.schema.json") {
    timestamp(value.timestamp);
    ensure(value.build !== null && typeof value.build.compiler === "string" && typeof value.build.target_triple === "string", "C observations require compiler, target triple and build fingerprint");
    ensure(value.runtime_binding === null || value.machine_fingerprint !== null, "runtime binding requires the modeled machine fingerprint");
    if (value.payload.kind === "c_layout") {
      layout(value.payload, value.subject);
      ensure(value.build?.fingerprint === value.payload.build_fingerprint, "layout fingerprint differs from envelope build");
    } else {
      capture(value.payload);
      if (layoutEnvelope) {
        ensure(value.run_id === layoutEnvelope.run_id, "capture references a different run");
        ensure(BigInt(value.sequence) > BigInt(layoutEnvelope.sequence), "capture sequence must follow its layout");
        ensure(equal(value.adapter, layoutEnvelope.adapter), "capture references a different adapter");
        ensure(equal(value.process, layoutEnvelope.process), "capture references a different process context");
        ensure(equal(value.build, layoutEnvelope.build), "capture references a different build");
        ensure(value.subject.source_uri === layoutEnvelope.subject.source_uri && value.subject.source_sha256 === layoutEnvelope.subject.source_sha256, "capture references a different source revision");
        ensure(value.machine_fingerprint === layoutEnvelope.machine_fingerprint, "capture references a different machine context");
        const declared = layoutEnvelope.payload;
        ensure(value.payload.layout_id === declared.layout_id, "capture references a different layout ID");
        const fields = new Map<string, Data>(declared.fields.map((member: Data) => [member.name, member]));
        for (const part of value.payload.ranges as Data[]) {
          const member = fields.get(part.field);
          ensure(member !== undefined, "capture references an unregistered field");
          if (member) {
            ensure(BigInt(part.offset) >= BigInt(member.offset) && BigInt(part.offset) + BigInt(part.byte_width) <= BigInt(member.offset) + BigInt(member.byte_width), "capture crosses its registered field boundary");
          }
        }
      }
    }
  }
  return errors;
}
