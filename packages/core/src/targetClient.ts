import { spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { lstat, realpath } from "node:fs/promises";
import { dirname, isAbsolute, join, relative, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import {
  developmentContractBase,
  developmentContractVersion,
  encodeJson,
  parseJson,
  validateContract,
  type RtCommonSnapshotRef,
  type RtCapabilitiesRequest,
  type RtCapabilitiesResponse,
  type RtCommonEntityKind,
  type RtConnectionsRequest,
  type RtConnectionsResponse,
  type RtInspectRequest,
  type RtInspectResponse,
  type RtListComponentsRequest,
  type RtListComponentsResponse,
  type RtListDependenciesRequest,
  type RtListDependenciesResponse,
  type RtReleaseRequest,
  type RtReleaseResponse,
  type RtResolveRequest,
  type RtResolveResponse,
  type RtValidateRequest,
  type RtValidateResponse,
} from "@memdev/contracts";

export const machineTools = {
  computwin_capabilities: "capabilities",
  computwin_resolve_machine: "resolve",
  computwin_list_components: "list-components",
  computwin_list_dependencies: "list-dependencies",
  computwin_inspect_component: "inspect",
  computwin_query_connections: "connections",
  computwin_validate_machine: "validate",
  computwin_release_machine: "release",
} as const;

export type MachineTool = keyof typeof machineTools;

interface MachineRequestMap {
  computwin_capabilities: RtCapabilitiesRequest;
  computwin_resolve_machine: RtResolveRequest;
  computwin_list_components: RtListComponentsRequest;
  computwin_list_dependencies: RtListDependenciesRequest;
  computwin_inspect_component: RtInspectRequest;
  computwin_query_connections: RtConnectionsRequest;
  computwin_validate_machine: RtValidateRequest;
  computwin_release_machine: RtReleaseRequest;
}

interface MachineResponseMap {
  computwin_capabilities: RtCapabilitiesResponse;
  computwin_resolve_machine: RtResolveResponse;
  computwin_list_components: RtListComponentsResponse;
  computwin_list_dependencies: RtListDependenciesResponse;
  computwin_inspect_component: RtInspectResponse;
  computwin_query_connections: RtConnectionsResponse;
  computwin_validate_machine: RtValidateResponse;
  computwin_release_machine: RtReleaseResponse;
}

export type MachineRequest<T extends MachineTool> = MachineRequestMap[T];
export type MachineResponse<T extends MachineTool> = MachineResponseMap[T];
export type CapabilitiesOk = Extract<RtCapabilitiesResponse, { status: "ok" }>;
type ResolvedTarget = Extract<RtResolveResponse, { status: "ok" }>;

export interface ClientOptions {
  readonly command: string;
  readonly args?: readonly string[];
  readonly cwd?: string;
  readonly roots?: readonly string[];
  readonly env?: Readonly<Record<string, string>>;
  readonly onWireFrame?: (frame: WireFrame) => void;
}

export interface WireFrame {
  direction: "send" | "receive";
  pid: number;
  dataBase64: string;
  byteLength: number;
  complete: boolean;
}

export interface CallOptions {
  readonly signal?: AbortSignal;
  readonly timeoutMs?: number;
}

const sessionOperations: Partial<Record<MachineTool, string>> = {
  computwin_list_components: "list",
  computwin_list_dependencies: "dependencies",
  computwin_inspect_component: "inspect",
  computwin_query_connections: "connections",
  computwin_validate_machine: "validate",
};

const cliCapabilities: CapabilitiesOk = Object.freeze<CapabilitiesOk>({
  contract_version: developmentContractVersion,
  contract_versions: [1] as [unknown],
  status: "ok",
  engine: { version: "0.1.0", build_id: "computwin-cli" },
  input_formats: [{ kind: "system_model", version: "1" }],
  protocol_versions: ["1"],
  entity_kinds: [
    "device", "panel", "rack_equipment", "rack", "panel_port",
    "internal_component", "fabric_port", "internal_port", "cable",
    "service_resource", "reachability_domain",
  ] as [RtCommonEntityKind, ...RtCommonEntityKind[]],
  limits: {
    active_workers: 1,
    deadline_ms: 60_000,
    default_page_size: 100,
    idle_expiry_ms: 300_000,
    max_cache_bytes: 67_108_864,
    max_cached_snapshots: 1,
    max_indexed_records: 1_000_000,
    max_input_bytes: 67_108_864,
    max_page_size: 1000,
    max_payload_bytes: 262_144,
    queue_size: 1,
  },
  features: {
    checked_validation: true,
    native_system_model: true,
    tracked_imports: true,
  },
  tools: [
    "computwin_capabilities",
    "computwin_resolve_machine",
    "computwin_list_components",
    "computwin_list_dependencies",
    "computwin_inspect_component",
    "computwin_query_connections",
    "computwin_validate_machine",
    "computwin_release_machine",
  ],
  worker_memory_ceiling: "unsupported",
});

const MAX_FRAME = 16 * 1024 * 1024;
const asObject = (value: unknown): Record<string, unknown> => {
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("Invalid target session envelope.");
  return value as Record<string, unknown>;
};
class TargetStartupError extends Error {
  constructor(readonly fields: Record<string, unknown>, message: string) { super(message); }
}
function processFailure(stderr: string): Error {
  const message = stderr.trim();
  // A failure before ready is reported by the ordinary native CLI on stderr.
  // Match the versioned error document and ignore unrelated log lines.
  for (const line of message.split("\n").reverse()) {
    if (!line.startsWith("{")) continue;
    try {
      const envelope = asObject(parseJson(line).value);
      if (envelope.format !== "computwin.target-error.v1" || envelope.version !== 1 || envelope.status !== "error") continue;
      const fields = asObject(envelope.error);
      if (typeof fields.code === "string" && typeof fields.message === "string") return new TargetStartupError(fields, fields.message);
    } catch { /* A cut-off or unrelated line does not define a native error. */ }
  }
  return new Error(message || "Target session exited.");
}
const sameSnapshot = (a: RtCommonSnapshotRef, b: RtCommonSnapshotRef): boolean =>
  a.session_id === b.session_id && a.snapshot_id === b.snapshot_id && a.fingerprint === b.fingerprint;

const trustSidecars = ["model.sqlite.json", "authority.json", "native-design.json"] as const;
const pathErrorMessage = (code: string | undefined): string =>
  code === "EACCES" || code === "EPERM" ? "Target model path is not accessible."
    : code === "ELOOP" ? "Target model path contains a symbolic link loop."
    : "Target model path could not be resolved.";

const missingPath = (error: unknown): boolean =>
  ["ENOENT", "ENOTDIR"].includes((error as NodeJS.ErrnoException).code ?? "");

/** Owns one local CLI child and the snapshot identified by its ready reply. */
export class TargetSessionClient {
  readonly #options: ClientOptions;
  readonly #closeListeners = new Set<() => void>();
  #child: ChildProcessWithoutNullStreams | undefined;
  #exited: Promise<void> | undefined;
  #pending: { resolve(line: Record<string, unknown>): void; reject(error: unknown): void } | undefined;
  #chunks: Buffer[] = [];
  #bytes = 0;
  #stderr = "";
  #failure: unknown;
  #resolved: Pick<ResolvedTarget, "snapshot" | "source" | "authority" | "coverage"> | undefined;
  #sidecars: { uri: string; sha256: string }[] = [];
  #released = false;
  #closed = false;
  #closing: Promise<void> | undefined;
  #nextId = 1;
  #queue: Promise<unknown> = Promise.resolve();

  readonly capabilities: CapabilitiesOk = cliCapabilities;
  readonly serverInfo = Object.freeze({ name: "computwin-cli", version: "0.1.0" });

  private constructor(options: ClientOptions) {
    this.#options = {
      ...options,
      ...(options.args === undefined ? {} : { args: [...options.args] }),
      ...(options.roots === undefined ? {} : { roots: [...options.roots] }),
      ...(options.env === undefined ? {} : { env: { ...options.env } }),
    };
  }

  static async connect(options: ClientOptions, callOptions: CallOptions = {}): Promise<TargetSessionClient> {
    callOptions.signal?.throwIfAborted();
    return new TargetSessionClient(options);
  }

  get closed(): boolean { return this.#closed; }
  get pid(): number | undefined { return this.#child?.pid; }

  onDidClose(listener: () => void): () => void {
    if (this.#closed) {
      queueMicrotask(listener);
      return () => {};
    }
    this.#closeListeners.add(listener);
    return () => { this.#closeListeners.delete(listener); };
  }

  #markClosed(error: unknown): void {
    if (this.#closed) return;
    this.#closed = true;
    this.#failure = error;
    const pending = this.#pending;
    this.#pending = undefined;
    pending?.reject(error);
    this.#chunks = [];
    this.#bytes = 0;
    for (const listener of this.#closeListeners) {
      try { listener(); } catch { /* a listener cannot retain process ownership */ }
    }
    this.#closeListeners.clear();
  }

  #fail(error: unknown): void {
    this.#markClosed(error);
    void this.close();
  }

  #record(direction: WireFrame["direction"], bytes: Buffer): void {
    if (this.#child?.pid !== undefined) this.#options.onWireFrame?.({
      direction, pid: this.#child.pid, dataBase64: bytes.toString("base64"), byteLength: bytes.length, complete: true,
    });
  }

  #receive(chunk: Buffer): void {
    if (this.#closed) return;
    try {
      let offset = 0;
      while (offset < chunk.length) {
        const end = chunk.indexOf(10, offset);
        const part = chunk.subarray(offset, end < 0 ? chunk.length : end);
        this.#bytes += part.length;
        if (this.#bytes > MAX_FRAME) throw new Error("Target session reply exceeds the frame limit.");
        this.#chunks.push(part);
        if (end < 0) return;
        const line = Buffer.concat(this.#chunks, this.#bytes);
        this.#chunks = [];
        this.#bytes = 0;
        const pending = this.#pending;
        if (!pending) throw new Error("Unexpected target session reply.");
        if (this.#options.onWireFrame) this.#record("receive", Buffer.concat([line, Buffer.from("\n")]));
        const raw = new TextDecoder("utf-8", { fatal: true }).decode(line);
        const value = asObject(parseJson(raw, { maxBytes: MAX_FRAME }).value);
        this.#pending = undefined;
        pending.resolve(value);
        offset = end + 1;
      }
    } catch (error) { this.#fail(error); }
  }

  #read(signal: AbortSignal): Promise<Record<string, unknown>> {
    signal.throwIfAborted();
    if (this.#closed) throw this.#failure;
    return new Promise((resolve, reject) => {
      const aborted = (): void => { this.#fail(signal.reason); };
      const cleanup = (): void => { signal.removeEventListener("abort", aborted); };
      this.#pending = {
        resolve(value) { cleanup(); resolve(value); },
        reject(error) { cleanup(); reject(error); },
      };
      signal.addEventListener("abort", aborted, { once: true });
    });
  }

  async #resolvePath(uri: string): Promise<{ path: string } | { code: "ROOT_DENIED" | "SOURCE_NOT_FOUND" | "INVALID_ARGUMENT" | "RESOLUTION_FAILED"; message?: string }> {
    let rawPath: string;
    try { rawPath = fileURLToPath(uri); }
    catch { return { code: "INVALID_ARGUMENT", message: "Target source_uri must be a valid local file URI." }; }
    let requested: string;
    try { requested = await realpath(rawPath); }
    catch (error) {
      if (missingPath(error)) return { code: "SOURCE_NOT_FOUND" };
      return { code: "RESOLUTION_FAILED", message: pathErrorMessage((error as NodeJS.ErrnoException).code) };
    }
    let roots: string[] | undefined;
    if (this.#options.roots) {
      roots = [];
      for (const root of this.#options.roots) {
        try { roots.push(await realpath(root)); }
        catch (error) {
          if (missingPath(error)) continue;
          return { code: "RESOLUTION_FAILED", message: pathErrorMessage((error as NodeJS.ErrnoException).code) };
        }
      }
    }
    const allowed = (path: string): boolean => roots === undefined || roots.some(root => {
      const tail = relative(root, path);
      return !isAbsolute(tail) && tail !== ".." && !tail.startsWith(`..${sep}`);
    });
    if (!allowed(requested)) return { code: "ROOT_DENIED" };

    let model = requested;
    try {
      if ((await lstat(requested)).isDirectory()) {
        model = await realpath(join(requested, "model.sqlite"));
      }
    } catch (error) {
      if (missingPath(error)) return { code: "SOURCE_NOT_FOUND" };
      return { code: "RESOLUTION_FAILED", message: pathErrorMessage((error as NodeJS.ErrnoException).code) };
    }
    return allowed(model) ? { path: model } : { code: "ROOT_DENIED" };
  }

  async #spawn(modelPath: string, signal: AbortSignal): Promise<Record<string, unknown>> {
    if (this.#child) throw new Error("Target session is already bound to a model.");
    signal.throwIfAborted();
    const child = spawn(this.#options.command, [...(this.#options.args ?? []), "target", "session", modelPath], {
      cwd: this.#options.cwd, env: { ...process.env, ...this.#options.env }, stdio: ["pipe", "pipe", "pipe"], shell: false,
    });
    this.#child = child;
    this.#exited = new Promise(resolve => {
      child.once("exit", () => resolve());
      child.once("close", () => resolve());
    });
    child.stdout.on("data", (chunk: Buffer) => this.#receive(chunk));
    child.stderr.on("data", (chunk: Buffer) => { this.#stderr = (this.#stderr + chunk.toString("utf8")).slice(-4096); });
    child.once("error", error => this.#fail(error));
    child.stdin.on("error", error => { if (!this.#closed) this.#fail(error); });
    child.stdout.on("error", error => { if (!this.#closed) this.#fail(error); });
    child.once("close", () => this.#markClosed(processFailure(this.#stderr)));

    const ready = await this.#read(signal);
    if (ready.protocol_version !== 1 || ready.status !== "ready" || ready.snapshot_mode !== "strict") {
      throw new Error("Invalid target session ready message.");
    }
    return asObject(ready.target);
  }

  async #send(operation: string, args: unknown, signal: AbortSignal): Promise<Record<string, unknown>> {
    if (!this.#child || this.#closed) throw new Error("Target session is not open.");
    const id = this.#nextId++;
    const payload = encodeJson({ protocol_version: 1, id, operation, arguments: args }) + "\n";
    const replyPromise = this.#read(signal);
    try {
      if (this.#options.onWireFrame) this.#record("send", Buffer.from(payload));
      this.#child.stdin.write(payload);
    } catch (error) { this.#fail(error); }
    const reply = await replyPromise;
    if (reply.protocol_version !== 1 || reply.id !== id) throw new Error("Target session reply envelope mismatch.");
    if (reply.status === "ok") return asObject(reply.result);
    if (reply.status !== "error") throw new Error("Invalid target session reply status.");
    const error = asObject(reply.error);
    const snapshot = asObject(args).snapshot;
    if (error.code === "CAPABILITY_UNSUPPORTED" && error.capability === undefined) error.capability = operation;
    if (error.code === "RESULT_TOO_LARGE" && error.suggestion === undefined) error.suggestion = "Select a narrower target scope.";
    if (error.code === "STALE_SNAPSHOT" && error.changed_sources === undefined) {
      const changed = await this.#changedSources(signal);
      if (changed.length > 0) error.changed_sources = changed;
      else { error.native_code = error.code; error.code = "SNAPSHOT_EXPIRED"; }
    }
    return {
      contract_version: developmentContractVersion, status: "error", request: { snapshot },
      error: { retryable: false, diagnostics: [], ...error },
    };
  }

  async #hashFile(path: string, signal: AbortSignal): Promise<string | undefined> {
    try {
      const hash = createHash("sha256");
      for await (const bytes of createReadStream(path, { signal })) hash.update(bytes);
      return `sha256:${hash.digest("hex")}`;
    } catch (error) {
      signal.throwIfAborted();
      if (missingPath(error)) return undefined;
      throw error;
    }
  }

  async #captureSidecars(modelPath: string, signal: AbortSignal): Promise<{ uri: string; sha256: string }[]> {
    const trustDir = join(dirname(modelPath), "trust");
    const sidecars: { uri: string; sha256: string }[] = [];
    for (const name of trustSidecars) {
      const sidecarPath = join(trustDir, name);
      try {
        const digest = await this.#hashFile(sidecarPath, signal);
        if (digest !== undefined) sidecars.push({ uri: pathToFileURL(sidecarPath).href, sha256: digest });
      } catch (error) {
        signal.throwIfAborted();
        // Ignore unreadable optional sidecars at capture time; native startup checks them.
        if ((error as NodeJS.ErrnoException).code === undefined) throw error;
      }
    }
    return sidecars;
  }

  async #changedSources(signal: AbortSignal): Promise<Record<string, string>[]> {
    const source = this.#resolved?.source;
    if (!source) return [];
    const watched = [{ uri: source.uri, sha256: source.sha256 }, ...this.#sidecars];
    const changed: Record<string, string>[] = [];
    for (const entry of watched) {
      const previous = { uri: entry.uri, previous_sha256: entry.sha256 };
      try {
        const current = await this.#hashFile(fileURLToPath(entry.uri), signal);
        if (current === undefined) changed.push({ ...previous, change: "removed" });
        else if (current !== entry.sha256) changed.push({ ...previous, change: "modified", current_sha256: current });
      } catch (error) {
        signal.throwIfAborted();
        changed.push({ ...previous, change: "modified" });
      }
    }
    return changed;
  }

  call<T extends MachineTool>(tool: T, request: MachineRequest<T>, options: CallOptions = {}): Promise<MachineResponse<T>> {
    const run = async (): Promise<MachineResponse<T>> => {
      options.signal?.throwIfAborted();
      const repeatedRelease = tool === "computwin_release_machine" && this.#released;
      if (!repeatedRelease && this.#closed) throw this.#failure;
      if (!repeatedRelease && this.#closing) throw new Error("Target session is closing.");
      const timeoutMs = options.timeoutMs ?? this.capabilities.limits.deadline_ms;
      if (!Number.isSafeInteger(timeoutMs) || timeoutMs < 1 || timeoutMs > 2_147_483_647) throw new TypeError("Invalid target session deadline.");
      const timeout = AbortSignal.timeout(timeoutMs);
      const signal = options.signal ? AbortSignal.any([options.signal, timeout]) : timeout;
      const schema = machineTools[tool];
      const context = { limits: this.capabilities.limits, maxBytes: MAX_FRAME };
      const checked = validateContract(`${developmentContractBase}${schema}.request.schema.json`, request, context);
      const respond = (value: unknown, original: unknown = checked): MachineResponse<T> =>
        validateContract(`${developmentContractBase}${schema}.response.schema.json`, value, { ...context, request: original }) as MachineResponse<T>;
      if (tool === "computwin_capabilities") return respond(this.capabilities);
      if (tool === "computwin_resolve_machine") {
        const req = checked as RtResolveRequest;
        const location = await this.#resolvePath(req.source_uri);
        signal.throwIfAborted();
        if (this.#closed) throw this.#failure;
        if (this.#child) throw new Error("Target session is already bound to a model.");
        if ("code" in location) return respond({
          contract_version: developmentContractVersion, status: "error", error: {
            code: location.code,
            message: location.message ?? (location.code === "ROOT_DENIED" ? "Target model is outside the configured roots." : "Target model was not found."),
            retryable: false, diagnostics: [],
          },
        });
        const { path } = location;
        try {
          const sidecars = await this.#captureSidecars(path, signal);
          const reply = await this.#spawn(path, signal);
          const target = validateContract(`${developmentContractBase}resolve.response.schema.json`, reply, context);
          if (target.status !== "ok") { await this.close(); return respond(target); }
          const expected = { ...req, source_uri: pathToFileURL(path).href };
          if (target.source.uri !== expected.source_uri || (req.expected_source_sha256 !== undefined && target.source.sha256 !== req.expected_source_sha256)) {
            await this.close();
            return respond({ contract_version: developmentContractVersion, status: "error", error: {
              code: "INPUT_CHANGED", message: "Target resolved a different source or digest.", retryable: false, diagnostics: [],
            } });
          }
          const resolved = respond(target, expected);
          this.#resolved = structuredClone({ snapshot: target.snapshot, source: target.source,
            authority: target.authority, coverage: target.coverage });
          this.#sidecars = sidecars;
          return resolved;
        } catch (error) {
          this.#fail(error);
          await this.close();
          if (error instanceof TargetStartupError) {
            const fields: Record<string, unknown> = { retryable: false, diagnostics: [], ...error.fields };
            if (fields.code === "CAPABILITY_UNSUPPORTED" && fields.capability === undefined) {
              fields.capability = tool;
            }
            if (fields.code === "RESULT_TOO_LARGE" && fields.suggestion === undefined) {
              fields.suggestion = "Select a narrower target scope.";
            }
            if (fields.code === "STALE_SNAPSHOT" && (!Array.isArray(fields.changed_sources) || fields.changed_sources.length === 0)) {
              fields.changed_sources = [{ uri: pathToFileURL(path).href, change: "modified" }];
            }
            return respond({ contract_version: developmentContractVersion, status: "error", error: fields });
          }
          throw error;
        }
      }
      if (tool === "computwin_release_machine") {
        if (!this.#resolved || !sameSnapshot((checked as RtReleaseRequest).snapshot, this.#resolved.snapshot)) {
          return respond({ contract_version: developmentContractVersion, status: "error", request: { snapshot: (checked as RtReleaseRequest).snapshot },
            error: { code: "SNAPSHOT_EXPIRED", message: "Target session owns a different snapshot.", retryable: false, diagnostics: [] } });
        }
        await this.close();
        this.#released = true;
        return respond({ contract_version: developmentContractVersion, status: "ok", ...this.#resolved,
          release_state: repeatedRelease ? "already_released" : "released" });
      }
      if (!this.#resolved) throw new Error("Target session is not open.");
      const ownedRequest = checked as RtValidateRequest;
      if (!sameSnapshot(ownedRequest.snapshot, this.#resolved.snapshot)) return respond({
        contract_version: developmentContractVersion, status: "error", request: { snapshot: ownedRequest.snapshot },
        error: { code: "SNAPSHOT_EXPIRED", message: "Target session owns a different snapshot.", retryable: false, diagnostics: [] },
      });
      try {
        return respond(await this.#send(sessionOperations[tool]!, checked, signal));
      } catch (error) {
        this.#fail(error);
        await this.close();
        throw error;
      }
    };
    const next = this.#queue.then(run);
    this.#queue = next.then(() => {}, () => {});
    return next;
  }

  close(): Promise<void> {
    if (this.#closing) return this.#closing;
    this.#closing = Promise.resolve().then(async () => {
      const child = this.#child;
      const graceful = !this.#closed && !this.#pending;
      this.#markClosed(this.#failure ?? new Error("Target session is closed."));
      if (!child) return;
      if (graceful && !child.stdin.destroyed) {
        const payload = encodeJson({ protocol_version: 1, id: this.#nextId++, operation: "close" }) + "\n";
        child.stdin.end(payload);
      } else {
        child.stdin.destroy();
        child.kill("SIGTERM");
      }
      const term = setTimeout(() => child.kill("SIGTERM"), 250);
      const kill = setTimeout(() => child.kill("SIGKILL"), 2000);
      try { await this.#exited; }
      finally { clearTimeout(term); clearTimeout(kill); }
    });
    return this.#closing;
  }
}
