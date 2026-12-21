import { createHash, type Hash } from "node:crypto";
import { constants, type BigIntStats } from "node:fs";
import { open, realpath, stat, type FileHandle } from "node:fs/promises";
import { isAbsolute } from "node:path";
import { pathToFileURL } from "node:url";
import { bounded, ObservationError, optionsRecord } from "./common.js";
import { ObservationJsonlReader, type ObservationReaderLimits, type ObservationReaderStatus } from "./jsonl.js";
import { ObservationStore } from "./store.js";

export interface OpenObservationFileOptions {
  /** Explicit absolute input path, supplied by the host, never by a record. */
  path: string;
  store: ObservationStore;
  limits?: Partial<ObservationReaderLimits>;
  /** Newly consumed bytes per poll; verification also reads the bounded prior prefix. */
  maxReadBytes?: number;
}
export type ObservationFileStatus = Readonly<{
  uri: string;
  closed: boolean;
  consumedBytes: number;
  prefixSha256: string;
  reader: ObservationReaderStatus;
}>;
export type ObservationFilePoll = Readonly<{ status: ObservationFileStatus; bytesRead: number; hasMore: boolean }>;

// The open descriptor keeps the original inode owned. Birth time is metadata:
// on this macOS filesystem, utimes with earlier timestamps changes birth time.
const sameFile = (a: BigIntStats, b: BigIntStats): boolean => a.dev === b.dev && a.ino === b.ino;
const sameVersion = (a: BigIntStats, b: BigIntStats): boolean => sameFile(a, b) && a.size === b.size && a.mtimeNs === b.mtimeNs && a.ctimeNs === b.ctimeNs;

/** Owned, explicitly polled file handle. No watcher, subprocess or background task. */
export class ObservationFile {
  #requested: string;
  #canonical: string;
  #handle: FileHandle;
  #identity: BigIntStats;
  #last: BigIntStats;
  #reader: ObservationJsonlReader;
  #maxRead: number;
  #offset = 0;
  #hash: Hash = createHash("sha256");
  #pending: Promise<ObservationFilePoll> | undefined;
  #release: Promise<void> | undefined;
  #closing = false;
  #closed = false;
  #failure: ObservationError | undefined;
  #closePromise: Promise<ObservationFileStatus> | undefined;

  private constructor(path: string, canonical: string, handle: FileHandle, info: BigIntStats, reader: ObservationJsonlReader, maxRead: number) {
    this.#requested = path;
    this.#canonical = canonical;
    this.#handle = handle;
    this.#identity = this.#last = info;
    this.#reader = reader;
    this.#maxRead = maxRead;
  }

  static async open(options: OpenObservationFileOptions): Promise<ObservationFile> {
    optionsRecord(options, ["path", "store", "limits", "maxReadBytes"]);
    const path = options.path;
    if (typeof path !== "string" || !isAbsolute(path) || path.includes("\0")) throw new ObservationError("INVALID_OPTIONS", "Observation file path must be an absolute literal path.");
    const maxRead = bounded(options.maxReadBytes ?? 262144, 1048576, "maxReadBytes");
    const reader = new ObservationJsonlReader(options.store, options.limits);
    let handle: FileHandle | undefined;
    try {
      const canonical = await realpath(path);
      // Nonblocking open prevents a FIFO replacement from waiting for a writer.
      const before = await stat(canonical, { bigint: true });
      if (!before.isFile()) throw new ObservationError("NOT_A_FILE", "Observation input must be a regular file.");
      handle = await open(canonical, constants.O_RDONLY | constants.O_NONBLOCK);
      const info = await handle.stat({ bigint: true });
      if (!info.isFile()) throw new ObservationError("NOT_A_FILE", "Observation input must be a regular file.");
      if (!sameFile(before, info) || await realpath(path) !== canonical || !sameFile(info, await stat(canonical, { bigint: true }))) throw new ObservationError("FILE_CHANGED", "Observation path changed while opening.");
      return new ObservationFile(path, canonical, handle, info, reader, maxRead);
    } catch (cause) {
      await handle?.close();
      if (cause instanceof ObservationError) throw cause;
      throw new ObservationError("FILE_UNAVAILABLE", "Observation input could not be opened.", { cause });
    }
  }

  get status(): ObservationFileStatus {
    return Object.freeze({ uri: pathToFileURL(this.#canonical).href, closed: this.#closed, consumedBytes: this.#offset, prefixSha256: `sha256:${this.#hash.copy().digest("hex")}`, reader: this.#reader.status });
  }

  #releaseHandle(): Promise<void> {
    this.#closed = true;
    return this.#release ??= this.#handle.close();
  }
  async #inspect(): Promise<BigIntStats> {
    if (await realpath(this.#requested) !== this.#canonical) throw new ObservationError("FILE_CHANGED", "Observation alias changed its target.");
    const info = await this.#handle.stat({ bigint: true });
    const named = await stat(this.#canonical, { bigint: true });
    if (!info.isFile() || !named.isFile() || !sameFile(this.#identity, info) || !sameFile(info, named) || info.size < BigInt(this.#offset)) throw new ObservationError("FILE_CHANGED", "Observation file was replaced or truncated.");
    return info;
  }
  async #readExact(buffer: Buffer, position: number): Promise<void> {
    let offset = 0;
    while (offset < buffer.length) {
      const { bytesRead } = await this.#handle.read(buffer, offset, buffer.length - offset, position + offset);
      if (!bytesRead) throw new ObservationError("FILE_CHANGED", "Observation file ended during a bounded read.");
      offset += bytesRead;
    }
  }
  async #verifyPrefix(length: number, expected: string): Promise<void> {
    const hash = createHash("sha256"), buffer = Buffer.alloc(Math.min(65536, length));
    for (let offset = 0; offset < length; offset += buffer.length) {
      const part = buffer.subarray(0, Math.min(buffer.length, length - offset));
      await this.#readExact(part, offset);
      hash.update(part);
    }
    if (hash.digest("hex") !== expected) throw new ObservationError("FILE_CHANGED", "Previously consumed observation bytes were rewritten.");
  }

  async #poll(): Promise<ObservationFilePoll> {
    try {
      const before = await this.#inspect();
      const count = Math.min(Number(before.size) - this.#offset, this.#maxRead);
      const chunk = Buffer.alloc(count);
      await this.#readExact(chunk, this.#offset);
      const nextHash = this.#hash.copy().update(chunk), end = this.#offset + count;
      if (count || !sameVersion(before, this.#last)) await this.#verifyPrefix(end, nextHash.copy().digest("hex"));
      const after = await this.#inspect();
      if (after.size < BigInt(end)) throw new ObservationError("FILE_CHANGED", "Observation file was truncated during a poll.");
      this.#offset = end;
      this.#hash = nextHash;
      this.#last = before;
      // Only verified captured bytes enter the store. Earlier valid records may
      // remain committed if a later record in this bounded batch is malformed.
      for (let offset = 0; offset < chunk.length; offset += this.#reader.limits.maxChunkBytes) this.#reader.append(chunk.subarray(offset, offset + this.#reader.limits.maxChunkBytes));
      return Object.freeze({ status: this.status, bytesRead: count, hasMore: after.size > BigInt(end) });
    } catch (cause) {
      this.#failure = cause instanceof ObservationError ? cause : new ObservationError("FILE_CHANGED", "Observation file became unavailable while reading.", { cause });
      await this.#releaseHandle();
      throw this.#failure;
    }
  }

  poll(): Promise<ObservationFilePoll> {
    if (this.#failure) return Promise.reject(this.#failure);
    if (this.#closed || this.#closing) return Promise.reject(new ObservationError("FILE_CLOSED", "Observation file is closed."));
    if (this.#pending) return Promise.reject(new ObservationError("BUSY", "Only one poll may read this observation file at a time."));
    const pending = this.#poll();
    this.#pending = pending;
    return pending.finally(() => { this.#pending = undefined; });
  }

  /** Close waits for an active poll. finish=true explicitly declares end-of-stream. */
  close(options: { finish?: boolean } = {}): Promise<ObservationFileStatus> {
    if (this.#closePromise) return this.#closePromise;
    try { optionsRecord(options, ["finish"]); }
    catch (error) { return Promise.reject(error); }
    const finish = options.finish === undefined ? false : options.finish;
    if (typeof finish !== "boolean") return Promise.reject(new ObservationError("INVALID_OPTIONS", "finish must be a boolean."));
    this.#closing = true;
    this.#closePromise = (async () => {
      try {
        await this.#pending?.catch(() => {});
        if (finish) {
          if (this.#failure) throw this.#failure;
          const info = await this.#inspect();
          if (info.size !== BigInt(this.#offset)) throw new ObservationError("FILE_CHANGED", "Observation file has unread bytes at explicit EOF.");
          await this.#verifyPrefix(this.#offset, this.#hash.copy().digest("hex"));
          const after = await this.#inspect();
          if (after.size !== BigInt(this.#offset)) throw new ObservationError("FILE_CHANGED", "Observation file grew while checking explicit EOF.");
          this.#reader.finish();
        }
        return this.status;
      } catch (cause) {
        this.#failure = cause instanceof ObservationError ? cause : new ObservationError("FILE_CHANGED", "Observation input changed while closing.", { cause });
        throw this.#failure;
      } finally { await this.#releaseHandle(); }
    })().then(() => this.status);
    return this.#closePromise;
  }
}

/** Import a finite file prefix through the same bounded reader, then close it. */
export async function importObservationFile(options: OpenObservationFileOptions): Promise<ObservationFileStatus> {
  const file = await ObservationFile.open(options);
  try {
    while ((await file.poll()).hasMore) { /* Each poll consumes a bounded chunk. */ }
    return await file.close({ finish: true });
  } finally { await file.close(); }
}
