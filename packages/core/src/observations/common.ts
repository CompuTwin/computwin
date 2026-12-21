import type { DeepReadonly } from "../bindings/merge.js";

export type ObservationErrorCode =
  | "INVALID_OPTIONS" | "INVALID_RECORD" | "INVALID_UTF8" | "INVALID_CHUNK"
  | "RECORD_TOO_LARGE" | "STREAM_TOO_LARGE" | "STORE_FULL" | "SEQUENCE_ORDER"
  | "RUN_IDENTITY_MISMATCH" | "SOURCE_REVISION_MISMATCH" | "MISSING_LAYOUT" | "LAYOUT_REDEFINED"
  | "READER_FINISHED" | "FILE_UNAVAILABLE" | "NOT_A_FILE" | "FILE_CHANGED" | "FILE_CLOSED" | "BUSY";

export class ObservationError extends Error {
  constructor(public readonly code: ObservationErrorCode, message: string, options?: ErrorOptions) {
    super(message, options);
    this.name = "ObservationError";
  }
}

export function freeze<T>(value: T): DeepReadonly<T> {
  if (value !== null && typeof value === "object") {
    for (const child of Object.values(value)) freeze(child);
    Object.freeze(value);
  }
  return value as DeepReadonly<T>;
}

export function bounded(value: number, maximum: number, name: string): number {
  if (!Number.isSafeInteger(value) || value < 1 || value > maximum) {
    throw new ObservationError("INVALID_OPTIONS", `${name} must be an integer from 1 through ${maximum}.`);
  }
  return value;
}

export function optionsRecord(value: unknown, names: readonly string[]): void {
  if (value === null || typeof value !== "object" || Array.isArray(value) || ![null, Object.prototype].includes(Object.getPrototypeOf(value)) || Object.getOwnPropertySymbols(value).length) throw new ObservationError("INVALID_OPTIONS", "Observation options must be a plain object.");
  for (const [name, descriptor] of Object.entries(Object.getOwnPropertyDescriptors(value))) {
    if (!names.includes(name) || !("value" in descriptor) || descriptor.value === null) throw new ObservationError("INVALID_OPTIONS", "Unknown, null or accessor-based observation option.");
  }
}

export const envelopeSchema = "https://computwin.invalid/contracts/memdev/observations/v1/envelope.schema.json";
export const commonSchema = "https://computwin.invalid/contracts/memdev/observations/v1/common.schema.json#/$defs/";
