import { createHash } from "node:crypto";
import { constants, type BigIntStats } from "node:fs";
import { open, realpath, stat } from "node:fs/promises";
import { dirname, isAbsolute, relative, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import {
  decodeContract, validateContract, type JsonLimits, type MemdevCommonLocation,
  type MemdevCommonDiagnostic, type MemdevCommonRevision, type MemdevManifest,
} from "@memdev/contracts";
import type { DeepReadonly } from "../bindings/merge.js";

export type ManifestPathBase = "canonical" | "requested";
export type CapturedManifest = DeepReadonly<{ revision: MemdevCommonRevision; value: MemdevManifest }>;
export type WorkspaceManifest = Readonly<{
  workspace_uri: string;
  manifest: CapturedManifest;
  relative_path_base: ManifestPathBase;
  base_directory_uri: string;
  allowed_root_uris: readonly string[];
}>;
export type ProfileSelection = DeepReadonly<{
  workspace_uri: string;
  manifest: MemdevCommonRevision;
  profile: string;
  machine_path: string;
  roles: MemdevManifest["profiles"][string]["roles"];
}>;
type ManifestBinding = NonNullable<MemdevManifest["bindings"]>[number];
export type ResolvedBindingSource = DeepReadonly<{
  source_uri: string;
  binding: ManifestBinding;
  location: MemdevCommonLocation;
}>;
export type MatchedSourceBindings = Readonly<{
  canonical_source_uri: string;
  bindings: readonly ResolvedBindingSource[];
  diagnostics: readonly DeepReadonly<MemdevCommonDiagnostic>[];
}>;

export interface LoadManifestOptions {
  workspaceRoot: string;
  /** Absolute path. Defaults to workspaceRoot/memdev.json. */
  manifestPath?: string;
  /** Explicit host policy, never taken from the manifest. Defaults to the workspace root. */
  allowedRoots?: readonly string[];
  limits?: JsonLimits;
  /** Defaults to the canonical manifest directory; requested remains an explicit host override. */
  relativePathBase?: ManifestPathBase;
}

export type ConfigurationErrorCode =
  | "INVALID_CONFIGURATION" | "PATH_UNAVAILABLE" | "PATH_OUTSIDE_ROOTS" | "NOT_A_FILE"
  | "ROOT_CHANGED" | "FILE_CHANGED" | "MANIFEST_CHANGED" | "MANIFEST_TOO_LARGE"
  | "INVALID_UTF8" | "MANIFEST_BASE_REQUIRED" | "UNOWNED_MANIFEST"
  | "PROFILE_NOT_FOUND" | "SELECTION_MISMATCH" | "BINDING_NOT_FOUND";

export class ConfigurationError extends Error {
  constructor(public readonly code: ConfigurationErrorCode, message: string, options?: ErrorOptions) {
    super(message, options);
    this.name = "ConfigurationError";
  }
}

interface Directory { requested: string; canonical: string; info: BigIntStats }
interface FileCapture { canonical: string; bytes: Buffer }
interface WorkspaceState {
  workspace: Directory;
  roots: Directory[];
  base: Directory;
  manifestPath: string;
  manifestCanonical: string;
  maxBytes: number;
}
const manifests = new WeakSet<CapturedManifest>();
const workspaces = new WeakMap<WorkspaceManifest, WorkspaceState>();
const selections = new WeakMap<ProfileSelection, CapturedManifest>();
const common = "https://computwin.invalid/contracts/memdev/v1/common.schema.json#/$defs/";
const manifestSchema = "https://computwin.invalid/contracts/memdev/v1/manifest.schema.json";
const digest = (bytes: string | Buffer): string => `sha256:${createHash("sha256").update(bytes).digest("hex")}`;

function freeze<T>(value: T): DeepReadonly<T> {
  if (value !== null && typeof value === "object") {
    for (const child of Object.values(value)) freeze(child);
    Object.freeze(value);
  }
  return value as DeepReadonly<T>;
}

/** Pure strict decoding. This does not establish filesystem containment or freshness. */
export function parseManifest(json: string, uri: string, limits: JsonLimits = {}): CapturedManifest {
  validateContract(`${common}FileUri`, uri);
  const maxBytes = limits.maxBytes ?? 262_144;
  if (!Number.isSafeInteger(maxBytes) || maxBytes < 1) {
    throw new ConfigurationError("INVALID_CONFIGURATION", "Manifest byte limit must be a positive safe integer.");
  }
  if (Buffer.byteLength(json) > maxBytes) {
    throw new ConfigurationError("MANIFEST_TOO_LARGE", "Manifest exceeds the configured byte limit.");
  }
  const value = decodeContract(manifestSchema, json, { ...limits, maxBytes });
  // Text callers must supply a UTF-8-representable source. Escaped JSON surrogates
  // remain literal ASCII source bytes and retain the contract decoder's behavior.
  if (Buffer.from(json, "utf8").toString("utf8") !== json) {
    throw new ConfigurationError("INVALID_UTF8", "Manifest text is not losslessly representable as UTF-8.");
  }
  const captured = freeze({ revision: { uri, sha256: digest(json) }, value });
  manifests.add(captured);
  return captured;
}

/** Explicit per-root choice; no shared current profile or native entity cache. */
export function selectProfile(workspaceUri: string, manifest: CapturedManifest, name?: string): ProfileSelection {
  if (!manifests.has(manifest)) throw new ConfigurationError("UNOWNED_MANIFEST", "Use a captured manifest returned by parseManifest or loadManifest.");
  validateContract(`${common}FileUri`, workspaceUri);
  const profile = name === undefined ? manifest.value.default_profile : validateContract(`${common}Identifier`, name);
  const value = Object.hasOwn(manifest.value.profiles, profile) ? manifest.value.profiles[profile] : undefined;
  if (!value) throw new ConfigurationError("PROFILE_NOT_FOUND", `Profile ${JSON.stringify(profile)} is absent from this manifest.`);
  const selection = freeze({
    workspace_uri: workspaceUri, manifest: manifest.revision, profile,
    machine_path: value.machine, roles: value.roles,
  });
  selections.set(selection, manifest);
  return selection;
}

function absolutePath(path: string): string {
  if (typeof path !== "string" || !isAbsolute(path) || path.includes("\0")) {
    throw new ConfigurationError("INVALID_CONFIGURATION", "Host filesystem paths must be absolute and contain no NUL bytes.");
  }
  return path;
}

// Do not use path.join/resolve: lexical removal of '..' before realpath changes
// the meaning of a symlink/../file reference. Filename punctuation stays literal.
function append(base: string, file: string): string { return `${base}${sep}${file.split("/").join(sep)}`; }

async function io<T>(operation: () => Promise<T>): Promise<T> {
  try { return await operation(); }
  catch (cause) {
    if (cause instanceof ConfigurationError) throw cause;
    throw new ConfigurationError("PATH_UNAVAILABLE", "A configured filesystem path could not be accessed.", { cause });
  }
}

async function directory(path: string): Promise<Directory> {
  const canonical = await io(() => realpath(path));
  const info = await io(() => stat(canonical, { bigint: true }));
  if (!info.isDirectory()) throw new ConfigurationError("INVALID_CONFIGURATION", "Workspace roots and allowed roots must be directories.");
  return { requested: path, canonical, info };
}

async function unchangedDirectory(value: Directory): Promise<void> {
  await io(async () => {
    const canonical = await realpath(value.requested);
    const info = await stat(canonical, { bigint: true });
    if (canonical !== value.canonical || !info.isDirectory() || info.dev !== value.info.dev || info.ino !== value.info.ino) {
      throw new ConfigurationError("ROOT_CHANGED", "A captured workspace, base directory or allowed root changed identity.");
    }
  });
}

function confined(canonical: string, roots: Directory[]): void {
  if (!roots.some(root => {
    const path = relative(root.canonical, canonical);
    return path === "" || (!isAbsolute(path) && path !== ".." && !path.startsWith(`..${sep}`));
  })) throw new ConfigurationError("PATH_OUTSIDE_ROOTS", "The canonical file is outside the host's allowed roots.");
}

function sameFile(a: BigIntStats, b: BigIntStats): boolean {
  return a.isFile() && b.isFile() && a.dev === b.dev && a.ino === b.ino && a.size === b.size
    && a.mtimeNs === b.mtimeNs && a.ctimeNs === b.ctimeNs;
}

async function captureFile(path: string, roots: Directory[], maxBytes: number): Promise<FileCapture> {
  for (const root of roots) await unchangedDirectory(root);
  return io(async () => {
    const canonical = await realpath(path);
    confined(canonical, roots);
    const file = await open(canonical, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    try {
      const before = await file.stat({ bigint: true });
      if (!before.isFile()) throw new ConfigurationError("NOT_A_FILE", "The manifest must be a regular file.");
      if (before.size > BigInt(maxBytes)) throw new ConfigurationError("MANIFEST_TOO_LARGE", "Manifest exceeds the configured byte limit.");
      const parts: Buffer[] = [];
      const buffer = Buffer.alloc(65_536);
      let size = 0;
      while (true) {
        const { bytesRead } = await file.read(buffer, 0, buffer.length, null);
        if (!bytesRead) break;
        size += bytesRead;
        if (size > maxBytes) throw new ConfigurationError("MANIFEST_TOO_LARGE", "Manifest exceeds the configured byte limit.");
        parts.push(Buffer.from(buffer.subarray(0, bytesRead)));
      }
      const after = await file.stat({ bigint: true });
      if (!sameFile(before, after) || BigInt(size) !== after.size || await realpath(path) !== canonical
          || !sameFile(after, await stat(canonical, { bigint: true }))) {
        throw new ConfigurationError("FILE_CHANGED", "Manifest changed while it was being captured.");
      }
      for (const root of roots) await unchangedDirectory(root);
      return { canonical, bytes: Buffer.concat(parts, size) };
    } finally { await file.close(); }
  });
}

/** Capture one saved manifest. Inactive machine/source paths are resolved lazily. */
export async function loadManifest(options: LoadManifestOptions): Promise<WorkspaceManifest> {
  const workspaceRoot = absolutePath(options.workspaceRoot);
  const manifestPath = absolutePath(options.manifestPath ?? append(workspaceRoot, "memdev.json"));
  const rootPaths = options.allowedRoots === undefined ? [workspaceRoot] : Array.from(options.allowedRoots);
  if (!rootPaths.length) throw new ConfigurationError("INVALID_CONFIGURATION", "At least one allowed root is required.");
  for (const path of rootPaths) absolutePath(path);
  const maxBytes = options.limits?.maxBytes ?? 262_144, maxDepth = options.limits?.maxDepth ?? 128;
  if (![maxBytes, maxDepth].every(value => Number.isSafeInteger(value) && value > 0)) {
    throw new ConfigurationError("INVALID_CONFIGURATION", "Manifest byte and depth limits must be positive safe integers.");
  }
  const requestedBase = options.relativePathBase;
  if (requestedBase !== undefined && requestedBase !== "canonical" && requestedBase !== "requested") {
    throw new ConfigurationError("INVALID_CONFIGURATION", "Unknown manifest relative-path base.");
  }
  const workspace = await directory(workspaceRoot);
  const roots: Directory[] = [];
  for (const path of rootPaths) roots.push(await directory(path));
  const captured = await captureFile(manifestPath, roots, maxBytes);
  let text: string;
  try { text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(captured.bytes); }
  catch (cause) { throw new ConfigurationError("INVALID_UTF8", "Manifest contains invalid UTF-8 bytes.", { cause }); }
  const manifest = parseManifest(text, pathToFileURL(captured.canonical).href, { maxBytes, maxDepth });
  const requestedDirectory = await directory(dirname(manifestPath));
  const canonicalDirectory = await directory(dirname(captured.canonical));
  const relativePathBase = requestedBase ?? "canonical";
  const base = relativePathBase === "requested" ? requestedDirectory : canonicalDirectory;
  const result: WorkspaceManifest = freeze({
    workspace_uri: pathToFileURL(workspace.canonical).href, manifest,
    relative_path_base: relativePathBase, base_directory_uri: pathToFileURL(base.canonical).href,
    allowed_root_uris: roots.map(root => pathToFileURL(root.canonical).href),
  });
  workspaces.set(result, { workspace, roots, base, manifestPath, manifestCanonical: captured.canonical, maxBytes });
  await verifyManifest(result);
  return result;
}

function state(configuration: WorkspaceManifest): WorkspaceState {
  const value = workspaces.get(configuration);
  if (!value) throw new ConfigurationError("INVALID_CONFIGURATION", "Use the configuration returned by loadManifest.");
  return value;
}

/** Re-read the saved manifest and recheck captured root/base aliases before use. */
export async function verifyManifest(configuration: WorkspaceManifest): Promise<void> {
  const value = state(configuration);
  await unchangedDirectory(value.workspace);
  await unchangedDirectory(value.base);
  const current = await captureFile(value.manifestPath, value.roots, value.maxBytes);
  if (current.canonical !== value.manifestCanonical || digest(current.bytes) !== configuration.manifest.revision.sha256) {
    throw new ConfigurationError("MANIFEST_CHANGED", "The saved manifest differs from the captured revision; load it again.");
  }
}

async function inspectPath(value: WorkspaceState, path: string): Promise<string> {
  return io(async () => {
    const canonical = await realpath(path);
    confined(canonical, value.roots);
    const info = await stat(canonical, { bigint: true });
    if (!info.isFile()) throw new ConfigurationError("NOT_A_FILE", "The selected manifest reference must name a regular file.");
    if (await realpath(path) !== canonical || !sameFile(info, await stat(canonical, { bigint: true }))) {
      throw new ConfigurationError("FILE_CHANGED", "The selected manifest reference changed during resolution.");
    }
    return pathToFileURL(canonical).href;
  });
}

async function resolveFile(configuration: WorkspaceManifest, file: string): Promise<string> {
  const value = state(configuration);
  await verifyManifest(configuration);
  const uri = await inspectPath(value, append(value.base.canonical, file));
  await verifyManifest(configuration);
  return uri;
}

/** Resolve the selected path only; native parsing, entity membership and freshness remain native work. */
export async function resolveProfileMachine(configuration: WorkspaceManifest, selection: ProfileSelection): Promise<Readonly<{
  selection: ProfileSelection; source_uri: string;
}>> {
  state(configuration);
  if (selections.get(selection) !== configuration.manifest || selection.workspace_uri !== configuration.workspace_uri) {
    throw new ConfigurationError("SELECTION_MISMATCH", "The profile selection belongs to a different workspace or captured manifest.");
  }
  return Object.freeze({ selection, source_uri: await resolveFile(configuration, selection.machine_path) });
}

/** Exact declared file lookup with manifest-selector provenance, without a language adapter. */
export async function resolveBindingSource(configuration: WorkspaceManifest, id: string): Promise<ResolvedBindingSource> {
  state(configuration);
  const index = configuration.manifest.value.bindings?.findIndex(binding => binding.id === id) ?? -1;
  if (index < 0) throw new ConfigurationError("BINDING_NOT_FOUND", `Binding ${JSON.stringify(id)} is absent from this manifest.`);
  const binding = configuration.manifest.value.bindings![index]!;
  return freeze({
    source_uri: await resolveFile(configuration, binding.source.file), binding,
    location: { ...configuration.manifest.revision, selector: { collection: "bindings" as const, index } },
  });
}

/** Resolve a complete binding collection for one file, with one manifest check
 * around each end of the batch. Unavailable references are manifest diagnostics;
 * changes during the batch invalidate the whole result. This checks file identity,
 * not source contents, so editor buffers may differ from their saved file.
 */
export async function matchSourceBindings(configuration: WorkspaceManifest, sourceUri: string): Promise<MatchedSourceBindings> {
  const value = state(configuration);
  validateContract(`${common}FileUri`, sourceUri);
  const sourcePath = await io(async () => fileURLToPath(sourceUri));
  await verifyManifest(configuration);
  const canonicalSource = await inspectPath(value, sourcePath);
  type Lookup = { uri: string; error?: never } | { uri?: never; error: ConfigurationError };
  async function lookup(file: string): Promise<Lookup> {
    try { return { uri: await inspectPath(value, append(value.base.canonical, file)) }; }
    catch (error) {
      if (error instanceof ConfigurationError && ["PATH_UNAVAILABLE", "PATH_OUTSIDE_ROOTS", "NOT_A_FILE"].includes(error.code)) return { error };
      throw error;
    }
  }
  const paths = new Map<string, Lookup>();
  const bindings: ResolvedBindingSource[] = [];
  const diagnostics: MemdevCommonDiagnostic[] = [];
  const manifest = configuration.manifest;
  for (const [index, binding] of (manifest.value.bindings ?? []).entries()) {
    let result = paths.get(binding.source.file);
    if (!result) { result = await lookup(binding.source.file); paths.set(binding.source.file, result); }
    const location = { ...manifest.revision, selector: { collection: "bindings" as const, index } };
    if (result.error) {
      const code = result.error.code === "PATH_OUTSIDE_ROOTS" ? "BINDING_SOURCE_OUTSIDE_ROOTS" : "BINDING_SOURCE_UNAVAILABLE";
      diagnostics.push({
        id: `binding-source:${digest(JSON.stringify([manifest.revision.uri, manifest.revision.sha256, binding.id, code])).slice(7)}`,
        code, severity: "error", location, reason: result.error.code,
        message: `Cannot resolve source for binding ${JSON.stringify(binding.id)}: ${result.error.message}`,
      });
    } else if (result.uri === canonicalSource) {
      bindings.push(freeze({ source_uri: result.uri, binding, location }));
    }
  }
  // An alias can change without editing memdev.json. Check all lookup outcomes,
  // including absent files that may have appeared while the batch was running.
  for (const [file, previous] of paths) {
    const current = await lookup(file);
    if (current.uri !== previous.uri || current.error?.code !== previous.error?.code) {
      throw new ConfigurationError("FILE_CHANGED", "A binding source changed identity or availability during matching.");
    }
  }
  if (await inspectPath(value, sourcePath) !== canonicalSource) {
    throw new ConfigurationError("FILE_CHANGED", "The requested source changed identity during matching.");
  }
  await verifyManifest(configuration);
  return freeze({ canonical_source_uri: canonicalSource, bindings, diagnostics });
}
