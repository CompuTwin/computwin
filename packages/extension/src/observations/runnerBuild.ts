import { createHash } from "node:crypto";
import { constants, lstatSync, realpathSync, type BigIntStats } from "node:fs";
import { lstat, open, realpath } from "node:fs/promises";
import { isAbsolute, join, relative, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { encodeJson, parseJson, unsupportedFormat, validateContract, type MemdevCommonRevision } from "@memdev/contracts";
import { ObservationJsonlReader, ObservationStore, type DeepReadonly } from "@memdev/core";

const common = "https://computwin.invalid/contracts/memdev/v1/common.schema.json#/$defs/";
const names = ["native/memdev_observe/include/memdev_observe.h", "native/memdev_observe/src/layout.c",
  "native/memdev_observe/src/writer.c", "native/memdev_observe/src/writer.h", "native/memdev_observe/src/capture.c",
  "examples/workloads/c-layout/src/packet.h", "examples/workloads/c-layout/src/capture.c"] as const;
const sourceName = "examples/workloads/c-layout/src/capture.c";
const environmentNames = ["SDKROOT", "MACOSX_DEPLOYMENT_TARGET", "CPATH", "C_INCLUDE_PATH", "LIBRARY_PATH", "DEVELOPER_DIR"];
const sha = (bytes: Uint8Array | string): string => `sha256:${createHash("sha256").update(bytes).digest("hex")}`;
const sameFile = (a: BigIntStats, b: BigIntStats): boolean => a.dev === b.dev && a.ino === b.ino;
const sameVersion = (a: BigIntStats, b: BigIntStats): boolean => sameFile(a, b) && a.size === b.size && a.mtimeNs === b.mtimeNs && a.ctimeNs === b.ctimeNs;
function requireValue(value: unknown, message: string): asserts value { if (!value) throw new Error(message); }
function requireVersion(what: string, value: unknown): void { if (value !== 1) throw new Error(unsupportedFormat(what, String(value), 1)); }
function object(value: unknown): Record<string, unknown> {
  requireValue(value && typeof value === "object" && !Array.isArray(value), "Runner evidence must contain JSON objects.");
  return value as Record<string, unknown>;
}
function keys(value: unknown, expected: readonly string[]): Record<string, unknown> {
  const result = object(value);
  requireValue(Object.keys(result).sort().join("\n") === [...expected].sort().join("\n"), "Runner evidence has an unsupported field inventory.");
  return result;
}
function string(value: unknown, maximum = 4096, allowEmpty = false): string {
  requireValue(typeof value === "string" && (allowEmpty || value.length > 0) && Buffer.byteLength(value) <= maximum
    && Buffer.from(value).toString("utf8") === value && !value.includes("\0"), "Runner evidence has an invalid bounded string.");
  return value;
}
function integer(value: unknown, maximum: number): number {
  requireValue(typeof value === "number" && Number.isSafeInteger(value) && value >= 0 && value <= maximum, "Runner evidence has an invalid integer."); return value;
}
const freeze = <T>(value: T): DeepReadonly<T> => {
  if (value && typeof value === "object") { for (const item of Object.values(value)) freeze(item); Object.freeze(value); }
  return value as DeepReadonly<T>;
};
// The v1 runner's object keys are ASCII; values retain exact UTF-8 strings.
const canonical = (value: unknown): string => Array.isArray(value) ? `[${value.map(canonical).join(",")}]`
  : value !== null && typeof value === "object" ? `{${Object.keys(value).sort().map(key => `${JSON.stringify(key)}:${canonical((value as Record<string, unknown>)[key])}`).join(",")}}`
    : encodeJson(value);
function json(bytes: Uint8Array): Record<string, unknown> {
  const text = new TextDecoder("utf8", { fatal: true, ignoreBOM: true }).decode(bytes), parsed = parseJson(text, { maxBytes: 262144, maxDepth: 24 });
  // These runner receipts use unsigned integer JSON fields, never rounded floats.
  for (const token of parsed.numbers.values()) requireValue(/^(0|[1-9][0-9]*)$/.test(token) && Number.isSafeInteger(Number(token)), "Runner integer lexeme is unsupported.");
  return object(parsed.value);
}

export interface RunnerBuildRecipe {
  compilerUri: string; variant: "baseline" | "reordered"; sanitizers: boolean;
  flags: readonly string[]; environment: Readonly<Record<string, string>>;
}
export interface RunnerBuildRequest {
  /** Explicit host-selected completed run directory. Never obtained from a record. */
  directoryUri: string;
  /** Independently selected source and allowed original input roots. */
  sourceUri: string; allowedInputRoots: readonly string[]; recipe: RunnerBuildRecipe;
}
interface FileIdentity { uri: string; sha256: string; bytes: number }
export interface CapturedRunnerBuild {
  readonly data: DeepReadonly<{
    directoryUri: string; runId: string; fingerprint: string; source: MemdevCommonRevision;
    recipe: RunnerBuildRecipe; compilerIdentity: string; targetTriple: string;
    bindingState: "declared" | "unbound"; inputs: Record<string, FileIdentity>; evidence: FileIdentity[];
  }>;
  /** Saved-file/recipe check only. The caller must also verify editor buffers and
   * its current workspace/build selection before publishing current observations.
   */
  filesCurrent(recipe: RunnerBuildRecipe): boolean;
}
interface CapturedFile { bytes: Buffer; identity: FileIdentity; current: () => boolean }
function recipe(value: unknown): RunnerBuildRecipe {
  const input = keys(value, ["compilerUri", "variant", "sanitizers", "flags", "environment"]);
  requireValue(input.variant === "baseline" || input.variant === "reordered", "Unsupported C runner variant.");
  requireValue(typeof input.sanitizers === "boolean", "Invalid C runner sanitizer mode.");
  requireValue(Array.isArray(input.flags) && input.flags.length > 0 && input.flags.length <= 64, "Invalid C runner flags.");
  const environment = object(input.environment);
  requireValue(Object.keys(environment).every(name => environmentNames.includes(name)), "Unsupported C build environment input.");
  return { compilerUri: validateContract(`${common}FileUri`, input.compilerUri), variant: input.variant, sanitizers: input.sanitizers,
    flags: input.flags.map(value => string(value, 2048)), environment: Object.fromEntries(Object.entries(environment).map(([name, value]) => [name, string(value, 4096, true)])) };
}
function request(value: RunnerBuildRequest): DeepReadonly<RunnerBuildRequest> {
  const input = keys(parseJson(encodeJson(value), { maxBytes: 262144, maxDepth: 24 }).value, ["directoryUri", "sourceUri", "allowedInputRoots", "recipe"]);
  requireValue(Array.isArray(input.allowedInputRoots) && input.allowedInputRoots.length > 0 && input.allowedInputRoots.length <= 32, "Select bounded allowed input roots.");
  return freeze({ directoryUri: validateContract(`${common}FileUri`, input.directoryUri), sourceUri: validateContract(`${common}FileUri`, input.sourceUri),
    allowedInputRoots: input.allowedInputRoots.map(value => validateContract(`${common}FileUri`, value)), recipe: recipe(input.recipe) });
}
const within = (root: string, path: string): boolean => {
  const part = relative(root, path); return part === "" || (!isAbsolute(part) && part !== ".." && !part.startsWith(`..${sep}`));
};
const fileCheck = (path: string, canonicalPath: string, version: BigIntStats, guard: () => void): (() => boolean) => () => {
  try { guard(); return realpathSync(path) === canonicalPath && sameVersion(version, lstatSync(canonicalPath, { bigint: true })); }
  catch { return false; }
};

/** Bounded, read-only verification of this repository's completed C runner format.
 * This checks artifact integrity and saved inputs, not producer honesty, physical
 * placement, a hermetic SDK closure or a running editor's unsaved buffers.
 */
export class RunnerBuildVerifier {
  readonly #jobs = new Map<AbortController, Promise<CapturedRunnerBuild>>();
  #closed = false;
  get pending(): number { return this.#jobs.size; }
  verify(input: RunnerBuildRequest, options: { signal?: AbortSignal; current?: () => boolean; consume?: (build: CapturedRunnerBuild) => void } = {}): Promise<CapturedRunnerBuild> {
    try {
      requireValue(!this.#closed, "Runner build verification is closed."); requireValue(this.#jobs.size < 4, "Runner build verification capacity is full.");
      const captured = request(input), controller = new AbortController(), external = options.signal, current = options.current, consume = options.consume;
      requireValue(current === undefined || typeof current === "function", "Current-input guard must be a function.");
      requireValue(consume === undefined || typeof consume === "function", "Build consumer must be a function.");
      const guard = (): void => {
        external?.throwIfAborted(); controller.signal.throwIfAborted();
        requireValue(!this.#closed && (current === undefined || current() === true), "Runner build request is no longer current.");
        external?.throwIfAborted(); controller.signal.throwIfAborted(); requireValue(!this.#closed, "Runner build verifier closed.");
      };
      const abort = (): void => controller.abort(external?.reason ?? new Error("Runner build verification cancelled."));
      const work = Promise.resolve().then(() => this.#verify(captured, guard)).then(build => {
        guard(); requireValue(build.filesCurrent(captured.recipe), "Runner build files changed before consumption.");
        if (consume) requireValue(consume(build) === undefined, "Build consumers must be synchronous and return undefined.");
        guard(); requireValue(build.filesCurrent(captured.recipe), "Runner build files changed during consumption."); return build;
      }).catch(error => { controller.abort(error); throw error; }).finally(() => { external?.removeEventListener("abort", abort); this.#jobs.delete(controller); });
      this.#jobs.set(controller, work); external?.addEventListener("abort", abort, { once: true }); if (external?.aborted) abort();
      return work;
    } catch (error) { return Promise.reject(error); }
  }
  async #verify(input: DeepReadonly<RunnerBuildRequest>, guard: () => void): Promise<CapturedRunnerBuild> {
    guard(); const checks: (() => boolean)[] = [], evidence: FileIdentity[] = []; let consumedBytes = 0;
    const directory = async (uri: string): Promise<string> => {
      const path = fileURLToPath(uri), canonicalPath = await realpath(path); guard(); const info = await lstat(canonicalPath, { bigint: true }); guard();
      requireValue(info.isDirectory(), "Runner roots must be directories.");
      checks.push(() => { try { guard(); const now = lstatSync(canonicalPath, { bigint: true }); return realpathSync(path) === canonicalPath && now.isDirectory() && sameFile(info, now); } catch { return false; } });
      return canonicalPath;
    };
    const root = await directory(input.directoryUri), allowed: string[] = [];
    for (const uri of input.allowedInputRoots) allowed.push(await directory(uri));
    const read = async (path: string, maximum: number, roots?: readonly string[]): Promise<CapturedFile> => {
      guard(); const canonicalPath = await realpath(path); guard();
      requireValue(!roots || roots.some(root => within(root, canonicalPath)), "Runner input is outside its authorized roots.");
      const handle = await open(canonicalPath, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
      try {
        guard(); const before = await handle.stat({ bigint: true }); guard();
        requireValue(before.isFile() && before.size <= BigInt(maximum), "Runner input must be a bounded regular file.");
        const bytes = Buffer.alloc(Number(before.size) + 1); let size = 0;
        while (size < bytes.length) {
          guard(); const result = await handle.read(bytes, size, Math.min(65536, bytes.length - size), null); guard();
          if (!result.bytesRead) break; size += result.bytesRead;
        }
        const after = await handle.stat({ bigint: true }); guard();
        requireValue(size <= maximum && BigInt(size) === after.size && sameVersion(before, after), "Runner input changed while reading.");
        const current = fileCheck(path, canonicalPath, after, guard); requireValue(current(), "Runner input alias or revision changed.");
        consumedBytes += size; requireValue(consumedBytes <= 67108864, "Runner verification exceeds its 64 MiB input budget.");
        const captured = Buffer.from(bytes.subarray(0, size)), identity = { uri: pathToFileURL(canonicalPath).href, sha256: sha(captured), bytes: size };
        checks.push(current); evidence.push(identity); return { bytes: captured, identity, current };
      } finally { await handle.close(); }
    };
    const artifact = (name: string, maximum = 262144): Promise<CapturedFile> => read(join(root, name), maximum, [root]);
    const noFailure = (): boolean => ["failure.json", "observations.pending.jsonl"].every(name => {
      try { lstatSync(join(root, name)); return false; } catch (error) { return (error as NodeJS.ErrnoException).code === "ENOENT"; }
    });
    requireValue(noFailure(), "A completed runner build cannot contain failure or pending markers."); checks.push(noFailure);
    const runFile = await artifact("run.json"), run = json(runFile.bytes), buildFile = await artifact("build.json"), envelope = keys(json(buildFile.bytes), ["fingerprint", "inputs"]);
    requireVersion("runner receipt", run.version);
    requireValue(run.status === "completed" && run.records === 3 && run.producer_reaped === true, "A completed three-record C runner receipt is required.");
    requireValue(integer(run.producer_pid, 2147483647) > 0, "Runner producer identity is invalid.");
    const runId = validateContract(`${common}Identifier`, run.run_id), source = validateContract(`${common}Revision`, run.source);
    requireValue(source.uri === input.sourceUri, "Runner source differs from the explicitly selected source.");
    const build = keys(envelope.inputs, ["version", "variant", "sanitizers", "compiler", "flags", "inputs", "environment", "binary_sha256"]);
    const fingerprint = sha(canonical(build)); requireVersion("runner build", build.version);
    requireValue(envelope.fingerprint === fingerprint && run.build_fingerprint === fingerprint, "Runner build fingerprint differs from its complete provenance.");
    const compiler = keys(build.compiler, ["path", "sha256", "version", "compiled_identity", "target_triple", "resource_directory"]);
    const compilerPath = string(compiler.path); requireValue(isAbsolute(compilerPath), "Runner compiler path must be absolute.");
    string(compiler.version, 16384); const compilerIdentity = string(compiler.compiled_identity), targetTriple = string(compiler.target_triple, 256); string(compiler.resource_directory);
    requireValue(String(compiler.version).includes(compilerIdentity), "Compiled compiler identity differs from the runner toolchain report.");
    const recordedRecipe = recipe({ compilerUri: pathToFileURL(compilerPath).href, variant: build.variant, sanitizers: build.sanitizers, flags: build.flags, environment: build.environment });
    const compilerFile = await read(fileURLToPath(input.recipe.compilerUri), 16777216);
    requireValue(compilerFile.identity.uri === recordedRecipe.compilerUri && compilerFile.identity.sha256 === compiler.sha256, "Selected compiler differs from the recorded build.");
    requireValue(canonical({ ...input.recipe, compilerUri: compilerFile.identity.uri }) === canonical(recordedRecipe)
      && run.variant === build.variant && run.sanitizers === build.sanitizers, "Selected build recipe differs from the recorded flags or configuration.");
    const identities = keys(build.inputs, names), inputFile = await artifact("inputs.json");
    requireValue(canonical(json(inputFile.bytes)) === canonical(identities), "Runner input inventory differs from build provenance.");
    const inputs: Record<string, FileIdentity> = {}, utf16Lengths = new Map<string, number>();
    for (const name of names) {
      const item = keys(identities[name], ["uri", "sha256", "bytes"]);
      const identity = { uri: validateContract(`${common}FileUri`, item.uri), sha256: validateContract(`${common}Sha256`, item.sha256), bytes: integer(item.bytes, 1048576) };
      const captured = await artifact(`inputs/${name}`, 1048576), current = await read(fileURLToPath(identity.uri), 1048576, allowed);
      requireValue(captured.identity.sha256 === identity.sha256 && captured.identity.bytes === identity.bytes, "Captured source/header differs from build provenance.");
      requireValue(canonical(current.identity) === canonical(identity), "Current saved source/header differs from the compiled input."); inputs[name] = identity;
      utf16Lengths.set(identity.uri, new TextDecoder("utf8", { fatal: true, ignoreBOM: true }).decode(captured.bytes).length);
    }
    requireValue(inputs[sourceName]!.uri === source.uri && inputs[sourceName]!.sha256 === source.sha256, "Runner subject differs from its captured C source.");
    const binary = await artifact("capture-demo", 16777216); requireValue(binary.identity.sha256 === build.binary_sha256, "Runner executable differs from build provenance.");
    const contextFile = await artifact("context.json"), context = json(contextFile.bytes);
    requireVersion("runner context", context.version);
    requireValue(run.context_sha256 === contextFile.identity.sha256 && context.state === run.binding_state
      && (context.state === "declared" || context.state === "unbound") && canonical(context.source) === canonical(source)
      && context.machine_fingerprint === null && context.runtime_binding === null, "Runner context differs from the completed receipt.");
    const bindingState: "declared" | "unbound" = context.state;
    if (context.state === "declared") {
      validateContract(`${common}Identifier`, context.binding_id);
      requireValue(context.entity_membership === "not_checked", "The C runner cannot establish native entity membership.");
      const manifest = await artifact("memdev.json", 1048576), machine = await artifact("machine.input", 8388608);
      requireValue(manifest.identity.sha256 === object(context.manifest).sha256 && machine.identity.sha256 === object(context.machine_source).sha256, "Declared runner sidecars changed.");
    }
    const observations = await artifact("observations.jsonl", 1048576), validation = object(run.validation), receipt = object(validation.receipt), readerState = object(receipt.reader);
    requireVersion("runner validation", validation.version);
    requireValue(run.observations_sha256 === observations.identity.sha256 && validation.status === "validated"
      && validation.run_id === runId && validation.records === 3 && receipt.closed === true && receipt.prefixSha256 === observations.identity.sha256
      && receipt.consumedBytes === observations.identity.bytes && readerState.state === "finished" && readerState.records === 3
      && readerState.pendingBytes === 0 && readerState.inputBytes === observations.identity.bytes, "Runner validation receipt differs from its observation file.");
    const store = new ObservationStore({ maxRecords: 3, maxRuns: 1, maxRetainedBytes: 1048576 }), reader = new ObservationJsonlReader(store, { maxStreamBytes: 1048576 });
    for (let start = 0; start < observations.bytes.length; start += 65536) { guard(); reader.append(observations.bytes.subarray(start, start + 65536)); }
    reader.finish(); const selected = store.select({ source, runId, buildFingerprint: fingerprint, machineFingerprint: null, includeHistorical: true });
    requireValue(selected.records.length === 3, "Runner observations do not identify the completed run and source.");
    for (const [index, item] of selected.records.entries()) {
      const record = item.observation.record;
      requireValue(record.sequence === String(index) && record.subject.source_sha256 === source.sha256 && record.build?.fingerprint === fingerprint
        && record.build.compiler === compilerIdentity && record.build.target_triple === targetTriple && record.process.pid === run.producer_pid
        && record.adapter.name === "memdev-c-capture" && record.adapter.version === "0.1.0" && record.machine_fingerprint === null && record.runtime_binding === null
        && record.payload.kind === (index === 0 ? "c_layout" : "c_field_bytes")
        && record.subject.binding_id === (context.state === "declared" ? context.binding_id : undefined), "Runner observation provenance differs from its verified build.");
      if (record.payload.kind === "c_layout") for (const field of record.payload.fields) if (field.source_ref) {
        const ref = field.source_ref;
        requireValue(Object.values(inputs).some(item => item.uri === ref.uri && item.sha256 === ref.sha256)
          && ref.span.end <= (utf16Lengths.get(ref.uri) ?? -1), "Layout field reference is outside the verified build inputs.");
      }
    }
    const data = freeze({ directoryUri: pathToFileURL(root).href, runId, fingerprint, source, recipe: input.recipe, compilerIdentity, targetTriple,
      bindingState, inputs, evidence });
    const recipeKey = canonical(input.recipe);
    const filesCurrent = (candidate: RunnerBuildRecipe): boolean => {
      try { guard(); return canonical(recipe(parseJson(encodeJson(candidate), { maxBytes: 262144 }).value)) === recipeKey && checks.every(check => check()); }
      catch { return false; }
    };
    requireValue(filesCurrent(input.recipe), "Runner inputs changed before verification completed.");
    return Object.freeze({ data, filesCurrent });
  }
  async settled(): Promise<void> { while (this.#jobs.size) await Promise.allSettled([...this.#jobs.values()]); }
  dispose(): void { if (!this.#closed) { this.#closed = true; for (const controller of this.#jobs.keys()) controller.abort(new Error("Runner build verifier closed.")); } }
  async close(): Promise<void> { this.dispose(); await this.settled(); }
}
