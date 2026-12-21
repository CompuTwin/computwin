import { createHash } from "node:crypto";
import { validateContract, type MemdevCommonDocument, type MemdevCommonSpan } from "@memdev/contracts";
import type { DeepReadonly } from "@memdev/core";

export type SourceCoordinateUnit = "utf8_bytes" | "utf16_code_units";
export interface SourcePoint { row: number; column: number }
export type PythonSourceInput = { uri: string; text: string } & (
  | { buffer_origin: "disk"; document_version: null }
  | { buffer_origin: "editor"; document_version: number }
);
export interface PythonSourceLimits { maxBytes?: number }
export type PythonSourceErrorCode = "INVALID_LIMIT" | "INVALID_TEXT" | "SOURCE_TOO_LARGE" | "INVALID_UNICODE" | "INVALID_COORDINATE";
export class PythonSourceError extends Error {
  constructor(public readonly code: PythonSourceErrorCode, message: string) {
    super(message);
    this.name = "PythonSourceError";
  }
}

/** Source capture only: no parser, extraction state or declaration is implied. */
export interface PythonSourceSnapshot {
  readonly text: string;
  readonly source: DeepReadonly<MemdevCommonDocument>;
  readonly utf8Length: number;
  /** UTF-8 offsets must address code-point boundaries. UTF-16 offsets may split a pair. */
  toUtf16(offset: number, unit: SourceCoordinateUnit): number;
  /** Rejects the interior of a UTF-16 surrogate pair, which has no UTF-8 boundary. */
  toUtf8(utf16Offset: number): number;
  span(start: number, end: number, unit: SourceCoordinateUnit): Readonly<MemdevCommonSpan>;
  /** LF increments the row. CR is preserved as a column, including in CRLF. */
  offsetAt(point: SourcePoint, unit: SourceCoordinateUnit): number;
  pointAt(utf16Offset: number, unit: SourceCoordinateUnit): Readonly<SourcePoint>;
}

function fail(code: PythonSourceErrorCode, message: string): never { throw new PythonSourceError(code, message); }
function bounded(value: number, maximum: number): void {
  if (!Number.isSafeInteger(value) || value < 0 || value > maximum) {
    fail("INVALID_COORDINATE", "Source coordinates must be safe integers within this captured revision.");
  }
}
function coordinateUnit(value: SourceCoordinateUnit): void {
  if (value !== "utf8_bytes" && value !== "utf16_code_units") fail("INVALID_COORDINATE", "An explicit UTF-8 or UTF-16 coordinate unit is required.");
}
function lowerBound(values: Uint32Array, count: number, target: number): number {
  let low = 0, high = count;
  while (low < high) {
    const middle = Math.floor((low + high) / 2);
    if (values[middle]! < target) low = middle + 1;
    else high = middle;
  }
  return low;
}

/**
 * Capture the caller's exact decoded text without file reads, newline conversion
 * or Unicode normalization. This is shared groundwork for the static parser;
 * a new edit produces a new immutable snapshot, never an in-place revision change.
 */
export function capturePythonSource(input: PythonSourceInput, limits: PythonSourceLimits = {}): PythonSourceSnapshot {
  // Legacy resource options remain accepted for compatibility; capture does not
  // impose provisional admission limits or issue resource advisories.
  const text = input.text;
  if (typeof text !== "string") fail("INVALID_TEXT", "Source text must be a string.");
  const utf8Length = Buffer.byteLength(text, "utf8");
  const byteOffsets = new Uint32Array(text.length + 1);
  const utf16Offsets = new Uint32Array(text.length + 1);
  const lines: number[] = [0];
  let count = 1, bytes = 0;
  for (let i = 0; i < text.length;) {
    const first = text.charCodeAt(i);
    let width = 1, encoded = first < 0x80 ? 1 : first < 0x800 ? 2 : 3;
    if (first >= 0xd800 && first <= 0xdbff) {
      const second = text.charCodeAt(i + 1);
      if (!(second >= 0xdc00 && second <= 0xdfff)) fail("INVALID_UNICODE", "An unpaired high surrogate has no lossless UTF-8 source identity.");
      width = 2; encoded = 4;
    } else if (first >= 0xdc00 && first <= 0xdfff) {
      fail("INVALID_UNICODE", "An unpaired low surrogate has no lossless UTF-8 source identity.");
    }
    bytes += encoded; i += width;
    byteOffsets[count] = bytes; utf16Offsets[count] = i; count += 1;
    if (first === 0x0a) lines.push(i);
  }
  const source = Object.freeze(validateContract("https://computwin.invalid/contracts/memdev/v1/common.schema.json#/$defs/Document", {
    uri: input.uri, sha256: `sha256:${createHash("sha256").update(text, "utf8").digest("hex")}`,
    buffer_origin: input.buffer_origin, document_version: input.document_version,
    utf16_length: text.length, language: "python",
  }));
  function toUtf16(offset: number, unit: SourceCoordinateUnit): number {
    coordinateUnit(unit);
    bounded(offset, unit === "utf8_bytes" ? utf8Length : text.length);
    if (unit === "utf16_code_units") return offset;
    const index = lowerBound(byteOffsets, count, offset);
    if (index === count || byteOffsets[index] !== offset) fail("INVALID_COORDINATE", "A UTF-8 offset splits an encoded code point.");
    return utf16Offsets[index]!;
  }
  function toUtf8(offset: number): number {
    bounded(offset, text.length);
    const index = lowerBound(utf16Offsets, count, offset);
    if (index === count || utf16Offsets[index] !== offset) fail("INVALID_COORDINATE", "A UTF-16 offset splits a surrogate pair.");
    return byteOffsets[index]!;
  }
  function span(start: number, end: number, unit: SourceCoordinateUnit): Readonly<MemdevCommonSpan> {
    const first = toUtf16(start, unit), last = toUtf16(end, unit);
    if (last < first) fail("INVALID_COORDINATE", "Source span end precedes its start.");
    return Object.freeze({ unit: "utf16_code_units", start: first, end: last });
  }
  function offsetAt(point: SourcePoint, unit: SourceCoordinateUnit): number {
    coordinateUnit(unit); bounded(point.row, lines.length - 1);
    const start = lines[point.row]!, end = point.row + 1 < lines.length ? lines[point.row + 1]! - 1 : text.length;
    const base = unit === "utf8_bytes" ? toUtf8(start) : start;
    const bound = unit === "utf8_bytes" ? toUtf8(end) : end;
    bounded(point.column, bound - base);
    return toUtf16(base + point.column, unit);
  }
  function pointAt(offset: number, unit: SourceCoordinateUnit): Readonly<SourcePoint> {
    coordinateUnit(unit); bounded(offset, text.length);
    let low = 0, high = lines.length;
    while (low < high) {
      const middle = Math.floor((low + high) / 2);
      if (lines[middle]! <= offset) low = middle + 1;
      else high = middle;
    }
    const row = low - 1, start = lines[row]!;
    return Object.freeze({ row, column: unit === "utf8_bytes" ? toUtf8(offset) - toUtf8(start) : offset - start });
  }
  return Object.freeze({ text, source, utf8Length, toUtf16, toUtf8, span, offsetAt, pointAt });
}
