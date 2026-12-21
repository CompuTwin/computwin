import { createHash, randomUUID } from "node:crypto";
import { encodeJson, parseJson, validateContract, type MemdevCodeContextRequest, type MemdevCodeContextResponse, type MemdevCommonLimits } from "@memdev/contracts";
import type { DeepReadonly } from "@memdev/core";

type Success = Extract<MemdevCodeContextResponse, { status: "ok" }>;
export type CompleteCodeContext = Pick<Success["context"], "workspace_uri" | "manifest" | "profile" | "snapshot" | "machine_source"
  | "authority" | "coverage" | "source" | "generation" | "extraction" | "file_context" | "scopes" | "diagnostics">;
export type CodeContextErrorCode = Extract<MemdevCodeContextResponse, { status: "error" }>["error"]["code"];
export class CodeContextError extends Error {
  constructor(readonly code: CodeContextErrorCode, message: string) { super(message); this.name = "CodeContextError"; }
}
export interface CodeContextPageLimits extends Pick<MemdevCommonLimits, "default_page_size" | "max_page_size" | "max_payload_bytes"> {
  maxScopes: number; maxPages: number; maxContexts: number; maxCursors: number; maxContextBytes: number; maxRetainedBytes: number;
}
const base = "https://computwin.invalid/contracts/memdev/v1/";
const ceilings: CodeContextPageLimits = { default_page_size: 16, max_page_size: 64, max_payload_bytes: 262144,
  maxScopes: 256, maxPages: 64, maxContexts: 16, maxCursors: 256, maxContextBytes: 4194304, maxRetainedBytes: 8388608 };
const freeze = <T>(value: T): DeepReadonly<T> => {
  if (value !== null && typeof value === "object") { for (const item of Object.values(value)) freeze(item); Object.freeze(value); }
  return value as DeepReadonly<T>;
};
const digest = (value: unknown): string => createHash("sha256").update(encodeJson(value)).digest("hex");
const tooLarge = (message: string): never => { throw new CodeContextError("RESULT_TOO_LARGE", message); };
function invalidCursor(): never { throw new CodeContextError("INVALID_CURSOR", "The code-context cursor no longer belongs to this exact request and current context."); }
interface Entry {
  context: DeepReadonly<Success["context"]>; query: string; fingerprint: string; ends: number[]; cursors: string[]; bytes: number;
}

/** Format a bounded application error without retaining a partial context. */
export function codeContextError(error: unknown): DeepReadonly<MemdevCodeContextResponse> {
  const code = error instanceof CodeContextError ? error.code : "INVALID_ARGUMENT";
  const message = Buffer.from(String(error instanceof Error ? error.message : error).replace(/[\u0000-\u001f\u007f]/g, " ")).toString("utf8").slice(0, 160) || "Code context is unavailable.";
  const result = { contract_version: 1, status: "error", error: {
    code, message, retryable: ["SOURCE_CHANGED", "STALE_SNAPSHOT", "SNAPSHOT_EXPIRED", "CANCELLED", "TIMEOUT"].includes(code), diagnostics: [],
    ...(code === "RESULT_TOO_LARGE" ? { suggestion: "Request a narrower UTF-16 range or a larger page size; indivisible context cannot be clipped." } : {}),
  } };
  return freeze(validateContract(`${base}code-context.response.schema.json`, result));
}

/** Pure bounded pagination. publish must run in the caller's final verified
 * synchronous consumer. A cursor or a retained result is never freshness proof.
 */
export class CodeContextPages {
  readonly limits: Readonly<CodeContextPageLimits>;
  readonly responseLimits: DeepReadonly<MemdevCommonLimits>;
  readonly #entries = new Set<Entry>();
  readonly #cursors = new Map<string, { entry: Entry; page: number }>();
  #bytes = 0;
  #closed = false;
  constructor(input: Partial<CodeContextPageLimits> = {}) {
    const requested = parseJson(encodeJson(input)).value as Partial<CodeContextPageLimits>;
    if (!requested || typeof requested !== "object" || Array.isArray(requested)) throw new TypeError("Code-context limits must be an object.");
    for (const [key, value] of Object.entries(requested)) if (!Object.hasOwn(ceilings, key) || !Number.isSafeInteger(value)
      || typeof value !== "number" || value < 1) throw new TypeError("Invalid code-context page limit.");
    const limits = { ...ceilings, ...requested };
    if (limits.default_page_size > limits.max_page_size) throw new TypeError("Code-context page limits cannot fit the default page or a bounded error.");
    this.limits = Object.freeze(limits);
    this.responseLimits = Object.freeze({ default_page_size: limits.default_page_size, max_page_size: limits.max_page_size, max_payload_bytes: limits.max_payload_bytes });
  }
  get stats(): Readonly<{ contexts: number; cursors: number; retainedBytes: number; closed: boolean }> {
    return Object.freeze({ contexts: this.#entries.size, cursors: this.#cursors.size, retainedBytes: this.#bytes, closed: this.#closed });
  }
  request(input: MemdevCodeContextRequest): DeepReadonly<MemdevCodeContextRequest> {
    const request = freeze(validateContract(`${base}code-context.request.schema.json`, input, { limits: this.responseLimits }));
    if (request.cursor !== undefined) {
      const owned = this.#cursors.get(request.cursor);
      if (!owned || owned.entry.query !== this.#query(request)) invalidCursor();
    }
    return request;
  }
  #query(request: DeepReadonly<MemdevCodeContextRequest>): string {
    return encodeJson([request.source_uri, request.expected_source_sha256 ?? null, request.profile ?? null, request.range ?? null,
      request.page_size ?? this.responseLimits.default_page_size]);
  }
  #drop(entry: Entry): void {
    if (!this.#entries.delete(entry)) return;
    this.#bytes -= entry.bytes; for (const cursor of entry.cursors) this.#cursors.delete(cursor);
  }
  invalidate(workspaceUri: string, sourceUri?: string): void {
    for (const entry of this.#entries) if (entry.context.workspace_uri === workspaceUri
      && (sourceUri === undefined || entry.context.source.uri === sourceUri)) this.#drop(entry);
  }
  #response(context: DeepReadonly<Success["context"]>, start: number, end: number, cursor: string | null): Success {
    return { contract_version: 1, status: "ok", context: { ...context, scopes: context.scopes.slice(start, end) },
      page: { returned_count: end - start, total_count: context.scopes.length, next_cursor: cursor }, limits: this.responseLimits } as Success;
  }
  #page(entry: Entry, page: number, request: DeepReadonly<MemdevCodeContextRequest>): DeepReadonly<Success> {
    const start = page ? entry.ends[page - 1]! : 0, end = entry.ends[page]!;
    const result = this.#response(entry.context, start, end, entry.cursors[page] ?? null);
    const checked = validateContract(`${base}code-context.response.schema.json`, result,
      { request, limits: this.responseLimits, maxBytes: Buffer.byteLength(encodeJson(result)) });
    if (checked.status !== "ok") throw new Error("Expected a successful context page.");
    return freeze(checked);
  }
  publish(input: DeepReadonly<CompleteCodeContext>, rawRequest: MemdevCodeContextRequest): DeepReadonly<Success> {
    if (this.#closed) throw new CodeContextError("CANCELLED", "Code-context pages are closed.");
    const request = this.request(rawRequest), query = this.#query(request);
    if (request.expected_source_sha256 !== undefined && request.expected_source_sha256 !== input.source.sha256) {
      this.invalidate(input.workspace_uri, input.source.uri);
      throw new CodeContextError("SOURCE_CHANGED", "The captured source does not match the expected revision.");
    }
    if (request.source_uri !== input.source.uri || (request.profile !== undefined && request.profile !== input.profile)) {
      if (request.cursor) invalidCursor();
      throw new CodeContextError("INVALID_ARGUMENT", "The supplied context does not match the requested source and profile.");
    }
    if (request.range && request.range.end > input.source.utf16_length) throw new CodeContextError("INVALID_ARGUMENT", "The requested range exceeds the current source length.");
    if (!Array.isArray(input.scopes)) throw new CodeContextError("INVALID_ARGUMENT", "Code-context scopes must be an array.");
    const raw = encodeJson({ ...input, range: null });
    const rawBytes = Buffer.byteLength(raw);
    if (rawBytes > this.limits.maxContextBytes) tooLarge("Code-context exceeds maxContextBytes.");
    const complete = validateContract(`${base}code-context.response.schema.json#/$defs/Context`, parseJson(raw, { maxBytes: rawBytes }).value,
      { maxBytes: rawBytes });
    const fingerprint = digest(complete);
    const context = freeze({ ...complete, range: request.range ?? null, scopes: complete.scopes.filter(item => {
      if (!request.range || item.scope.kind === "file") return true;
      const { start, end } = request.range, span = item.scope.span;
      return start === end ? span.start <= start && start < span.end : span.start < end && start < span.end;
    }) });
    if (context.scopes.length > this.limits.maxScopes) tooLarge("Code-context exceeds maxScopes.");
    if (request.cursor !== undefined) {
      const owned = this.#cursors.get(request.cursor);
      if (!owned || owned.entry.query !== query) invalidCursor();
      if (owned.entry.fingerprint !== fingerprint) { this.#drop(owned.entry); invalidCursor(); }
      this.#entries.delete(owned.entry); this.#entries.add(owned.entry);
      return this.#page(owned.entry, owned.page, request);
    }
    const previous = [...this.#entries].filter(entry => entry.query === query && entry.context.workspace_uri === context.workspace_uri);
    const matching = previous.find(entry => entry.fingerprint === fingerprint);
    if (matching) {
      this.#entries.delete(matching); this.#entries.add(matching);
      return this.#page(matching, 0, request);
    }
    const ends: number[] = [], cursors: string[] = [];
    const size = request.page_size ?? this.responseLimits.default_page_size, total = context.scopes.length;
    let start = 0;
    do {
      const token = `memdev-context:${randomUUID()}`; let end = start;
      while (end < total && end - start < size) {
        const candidate = end + 1, next = candidate < total ? token : null;
        if (Buffer.byteLength(encodeJson(this.#response(context, start, candidate, next))) > this.responseLimits.max_payload_bytes) {
          if (end === start) tooLarge("Code-context scope exceeds max_payload_bytes.");
          break;
        }
        end = candidate;
      }
      if (end === start && total === 0
        && Buffer.byteLength(encodeJson(this.#response(context, 0, 0, null))) > this.responseLimits.max_payload_bytes) {
        tooLarge("Code-context response exceeds max_payload_bytes.");
      }
      ends.push(end); if (end < total) cursors.push(token); start = end;
      if (ends.length > this.limits.maxPages) tooLarge("Code-context exceeds maxPages.");
    } while (start < total);
    const entry: Entry = { context, query, fingerprint, ends, cursors,
      bytes: Buffer.byteLength(encodeJson([context, query, fingerprint, ends, cursors])) };
    if (cursors.length) {
      if (cursors.length > this.limits.maxCursors) tooLarge("Code-context exceeds maxCursors.");
      if (entry.bytes > this.limits.maxRetainedBytes) tooLarge("Code-context exceeds maxRetainedBytes.");
    }
    const first = this.#page(entry, 0, request);
    for (const old of previous) this.#drop(old);
    if (cursors.length) {
      while (this.#entries.size >= this.limits.maxContexts
        || this.#cursors.size + cursors.length > this.limits.maxCursors
        || this.#bytes + entry.bytes > this.limits.maxRetainedBytes) {
        const oldest = this.#entries.values().next().value;
        if (!oldest) break;
        this.#drop(oldest);
      }
      this.#entries.add(entry); this.#bytes += entry.bytes;
      cursors.forEach((cursor, index) => this.#cursors.set(cursor, { entry, page: index + 1 }));
    }
    return first;
  }
  dispose(): void {
    if (this.#closed) return;
    this.#closed = true; for (const entry of this.#entries) this.#drop(entry);
  }
}
