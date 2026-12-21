import { ObservationStore } from "./store.js";
import { bounded, ObservationError, optionsRecord } from "./common.js";

export interface ObservationReaderLimits { maxStreamBytes: number; maxChunkBytes: number }
export type ObservationReaderStatus = Readonly<{
  state: "open" | "finished" | "failed";
  inputBytes: number;
  records: number;
  pendingBytes: number;
}>;

/** Incremental UTF-8 JSON Lines ingestion. Successful records commit individually. */
export class ObservationJsonlReader {
  #limits: Readonly<ObservationReaderLimits>;
  #store: ObservationStore;
  #buffer: Buffer;
  #used = 0;
  #inputBytes = 0;
  #records = 0;
  #finished = false;
  #failure: ObservationError | undefined;
  #decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

  constructor(store: ObservationStore, limits: Partial<ObservationReaderLimits> = {}) {
    if (!(store instanceof ObservationStore)) throw new ObservationError("INVALID_OPTIONS", "Reader requires an observation store.");
    optionsRecord(limits, ["maxStreamBytes", "maxChunkBytes"]);
    this.#store = store;
    this.#limits = Object.freeze({
      maxStreamBytes: bounded(limits.maxStreamBytes ?? 67108864, 1073741824, "maxStreamBytes"),
      maxChunkBytes: bounded(limits.maxChunkBytes ?? 65536, 1048576, "maxChunkBytes"),
    });
    this.#buffer = Buffer.alloc(bounded(store.limits.maxRecordBytes, 262144, "maxRecordBytes"));
  }

  get limits(): Readonly<ObservationReaderLimits> { return this.#limits; }

  get status(): ObservationReaderStatus {
    return Object.freeze({ state: this.#failure ? "failed" : this.#finished ? "finished" : "open", inputBytes: this.#inputBytes, records: this.#records, pendingBytes: this.#used });
  }

  #ensureOpen(): void {
    if (this.#failure) throw this.#failure;
    if (this.#finished) throw new ObservationError("READER_FINISHED", "The observation reader is finished.");
  }
  #record(): void {
    let json: string;
    try { json = this.#decoder.decode(this.#buffer.subarray(0, this.#used)); }
    catch (cause) { throw new ObservationError("INVALID_UTF8", "Completed observation record is not valid UTF-8.", { cause }); }
    this.#store.appendJson(json);
    this.#records += 1;
    this.#used = 0;
  }

  append(chunk: Uint8Array): ObservationReaderStatus {
    this.#ensureOpen();
    try {
      if (!(chunk instanceof Uint8Array)) throw new ObservationError("INVALID_CHUNK", "Reader input must be a bounded byte chunk.");
      if (chunk.byteLength > this.#limits.maxChunkBytes) throw new ObservationError("STREAM_TOO_LARGE", "Observation chunk exceeds maxChunkBytes.");
      if (this.#inputBytes + chunk.byteLength > this.#limits.maxStreamBytes) throw new ObservationError("STREAM_TOO_LARGE", "Observation stream exceeds maxStreamBytes.");
      this.#inputBytes += chunk.byteLength;
      let offset = 0;
      while (offset < chunk.byteLength) {
        const newline = chunk.indexOf(10, offset), end = newline < 0 ? chunk.byteLength : newline;
        const length = end - offset;
        if (this.#used + length > this.#buffer.length) {
          throw new ObservationError("RECORD_TOO_LARGE", "Observation record exceeds maxRecordBytes.");
        }
        this.#buffer.set(chunk.subarray(offset, end), this.#used);
        this.#used += length;
        if (newline >= 0) this.#record();
        offset = newline < 0 ? end : end + 1;
      }
      return this.status;
    } catch (error) {
      this.#failure = error instanceof ObservationError ? error : new ObservationError("INVALID_RECORD", "Observation ingestion failed.", { cause: error });
      throw this.#failure;
    }
  }

  /** Explicit end-of-stream: a valid final record may omit LF; partial JSON fails. */
  finish(): ObservationReaderStatus {
    if (this.#finished) return this.status;
    this.#ensureOpen();
    try {
      if (this.#used) this.#record();
      this.#finished = true;
      return this.status;
    } catch (error) {
      this.#failure = error instanceof ObservationError ? error : new ObservationError("INVALID_RECORD", "Final observation record is invalid.", { cause: error });
      throw this.#failure;
    }
  }
}
