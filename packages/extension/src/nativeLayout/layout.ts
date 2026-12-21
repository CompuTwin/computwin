import { validateContract, type MemdevObservationEnvelope } from "@memdev/contracts";
import type { DeepReadonly } from "@memdev/core";

const schema = "https://computwin.invalid/contracts/memdev/observations/v1/envelope.schema.json";
export type LayoutSegment = DeepReadonly<
  | { kind: "padding" | "unregistered"; offset: string; byteWidth: string }
  | { kind: "field"; offset: string; byteWidth: string; name: string; scalar: string;
      bytes: (string | null)[]; coverage: "complete" | "partial" | "unavailable"; decimal: string | null }
>;
export type NativeLayoutView = DeepReadonly<{
  layout: MemdevObservationEnvelope;
  sample: MemdevObservationEnvelope | null;
  capturedBytes: string;
  segments: LayoutSegment[];
}>;

function freeze<T>(value: T): DeepReadonly<T> {
  if (value !== null && typeof value === "object") {
    for (const child of Object.values(value)) freeze(child);
    Object.freeze(value);
  }
  return value as DeepReadonly<T>;
}

/** Validate full envelope membership before interpreting any captured scalar.
 * Work scales with registered fields and captured bytes, never struct extent.
 */
export function createNativeLayoutView(layoutInput: unknown, sampleInput?: unknown): NativeLayoutView {
  const layout = validateContract(schema, layoutInput);
  if (layout.payload.kind !== "c_layout") throw new Error("A native layout envelope is required.");
  const sample = sampleInput === undefined ? null : validateContract(schema, sampleInput, { observationLayout: layout });
  if (sample !== null && sample.payload.kind !== "c_field_bytes") throw new Error("A field-byte sample is required.");
  const payload = layout.payload;
  const ranges = sample?.payload.kind === "c_field_bytes" ? sample.payload.ranges : [];
  const byField = new Map(ranges.map(part => [part.field, part]));
  const segments: LayoutSegment[] = [];
  let end = 0n;
  const gap = (next: bigint): void => {
    if (next > end) segments.push({ kind: payload.field_coverage === "complete" ? "padding" : "unregistered",
      offset: end.toString(), byteWidth: (next - end).toString() });
  };
  for (const field of payload.fields) {
    const offset = BigInt(field.offset), width = Number(field.byte_width); // Validated exact-width scalar: at most eight bytes.
    gap(offset);
    const bytes: (string | null)[] = Array.from({ length: width }, () => null);
    const part = byField.get(field.name);
    if (part) {
      const start = Number(BigInt(part.offset) - offset);
      for (let index = 0; index < part.hex.length / 2; index++) bytes[start + index] = part.hex.slice(index * 2, index * 2 + 2);
    }
    const complete = bytes.every(byte => byte !== null);
    let decimal: string | null = null;
    if (complete) {
      const ordered = payload.endianness === "little" ? [...bytes].reverse() : bytes;
      let value = BigInt("0x" + ordered.join(""));
      const bits = BigInt(field.scalar.bit_width);
      if (field.scalar.signedness === "signed" && value >= 1n << (bits - 1n)) value -= 1n << bits;
      decimal = value.toString();
    }
    segments.push({ kind: "field", offset: field.offset, byteWidth: field.byte_width, name: field.name,
      scalar: (field.scalar.signedness === "signed" ? "i" : "u") + field.scalar.bit_width,
      bytes, coverage: complete ? "complete" : part ? "partial" : "unavailable", decimal });
    end = offset + BigInt(field.byte_width);
  }
  gap(BigInt(payload.byte_size));
  return freeze({ layout, sample, segments,
    capturedBytes: ranges.reduce((total, part) => total + BigInt(part.byte_width), 0n).toString() });
}
