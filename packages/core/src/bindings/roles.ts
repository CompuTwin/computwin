import { createHash } from "node:crypto";
import { developmentContractBase, developmentContractVersion,
  machineEntityKey, validateContract,
  type MemdevCommonDiagnostic, type MemdevIntentRoleBinding, type MemdevIntentScopeContext,
  type RtCommonAuthority, type RtCommonCoverage, type RtCommonErrorResult, type RtCommonSourceReference,
  type RtCommonSnapshotRefOutput, type RtCommonSource, type RtEntityRef,
  type RtInspectRequest, type RtInspectResponse, type RtListComponentsRequest,
  type RtListComponentsResponse, type RtResolveResponse, type RtCommonComponentKind,
} from "@memdev/contracts";
import { resolveProfileMachine, type ProfileSelection, type WorkspaceManifest } from "../config/manifest.js";
import { mergeIntent, type DeepReadonly, type MergeIntentInput, type MergedIntent } from "./merge.js";

/** Role bindings are an application (memdev v1) contract over the machine component kinds below. */
const targetRoleKinds = ["cpu", "gpu", "core", "cpu_package", "gpu_package"] as const satisfies readonly RtCommonComponentKind[];
const memoryRoleKinds = ["memory", "memory_module", "memory_chip"] as const satisfies readonly RtCommonComponentKind[];
/** Every other component kind cannot satisfy any role, so it is not role-compatible. */
function roleKindOf(kind: RtCommonComponentKind, field: "target_role" | "memory_role"): RtCommonComponentKind | undefined {
  const allowed: readonly RtCommonComponentKind[] = field === "target_role" ? targetRoleKinds : memoryRoleKinds;
  return allowed.find(candidate => candidate === kind);
}
export type ResolvedMachine = Extract<RtResolveResponse, { status: "ok" }>;
export interface NativeRoleQueries {
  inspect(request: RtInspectRequest, options: { signal?: AbortSignal }): Promise<DeepReadonly<RtInspectResponse>>;
  /** A bounded final query verifies freshness, including when no role needs inspection. */
  listComponents(request: RtListComponentsRequest, options: { signal?: AbortSignal }): Promise<DeepReadonly<RtListComponentsResponse>>;
}
export interface ResolveScopeRolesInput {
  configuration: WorkspaceManifest;
  selection: ProfileSelection;
  intent: MergeIntentInput;
  /** Keep the original client-owned snapshot object: copying it revokes client ownership. */
  machine: DeepReadonly<ResolvedMachine>;
  queries: NativeRoleQueries;
  signal?: AbortSignal;
}
/** A scope plus the identities used to derive it, not a paged editor CodeContext. */
export type ResolvedScopeRoles = DeepReadonly<{
  workspace_uri: string;
  profile: string;
  source: MergedIntent["source"];
  manifest: MergedIntent["manifest"];
  machine: {
    snapshot: RtCommonSnapshotRefOutput;
    source: RtCommonSource;
    authority: RtCommonAuthority;
    coverage: RtCommonCoverage;
  };
  context: MemdevIntentScopeContext;
}>;
export type RoleResolutionErrorCode = "REVISION_MISMATCH" | "MACHINE_MISMATCH" | "QUERY_MISMATCH" | "KIND_UNAVAILABLE" | "NATIVE_QUERY_FAILED";
export class RoleResolutionError extends Error {
  constructor(public readonly code: RoleResolutionErrorCode, message: string, public readonly native?: DeepReadonly<RtCommonErrorResult>) {
    super(message);
    this.name = "RoleResolutionError";
  }
}

/** MCP inspect replies name a file in every source reference. A
 * location-free one (`"evidence": "materialized"`, a one-shot CLI or export
 * form) cannot back a workspace role binding. */
function locatedReferences(refs: MemdevIntentRoleBindingSourceRefs | DeepReadonly<RtCommonSourceReference[]>): MemdevIntentRoleBindingSourceRefs {
  if (refs.length === 0 || !refs.every(ref => typeof ref.uri === "string")) {
    throw new RoleResolutionError("QUERY_MISMATCH", "Native source reference names no file; a role binding needs located evidence.");
  }
  return refs as MemdevIntentRoleBindingSourceRefs;
}
type MemdevIntentRoleBindingSourceRefs = Extract<MemdevIntentRoleBinding, { state: "resolved" }>["source_refs"];

const base = developmentContractBase;
const app = "https://computwin.invalid/contracts/memdev/v1/";
const roleFields = ["target_role", "memory_role"] as const;
type RoleField = typeof roleFields[number];
type UnresolvedReason = Extract<MemdevIntentRoleBinding, { state: "unresolved" }>["reason"];
const codes = {
  missing_role: "ROLE_MISSING", missing_entity: "ENTITY_MISSING",
  wrong_kind: "ROLE_KIND_MISMATCH", not_modeled: "INTERNAL_TOPOLOGY_NOT_MODELED",
} as const;

function freeze<T>(value: T): DeepReadonly<T> {
  if (value !== null && typeof value === "object") {
    for (const child of Object.values(value)) freeze(child);
    Object.freeze(value);
  }
  return value as DeepReadonly<T>;
}
function sameFields(actual: object, expected: object, keys: readonly string[]): boolean {
  const a = actual as Record<string, unknown>, b = expected as Record<string, unknown>;
  return keys.every(key => a[key] === b[key]);
}
function internal(entity: RtEntityRef): boolean {
  return entity.kind === "internal_component" || entity.kind === "internal_port"
    || (entity.kind === "service_resource" && entity.scope.kind === "internal");
}

/**
 * Resolve at most two effective role fields by exact native inspection. No page
 * membership, labels or path prefixes infer existence or kind. Callbacks own
 * transport timeouts/cancellation; core owns no native handles or cross-call cache.
 */
export async function resolveScopeRoles(input: ResolveScopeRolesInput): Promise<ResolvedScopeRoles> {
  // Capture mutable caller data and callback references before the first await.
  const { configuration, selection, signal } = input;
  const inspect = input.queries.inspect.bind(input.queries);
  const listComponents = input.queries.listComponents.bind(input.queries);
  const merged = mergeIntent(input.intent);
  const originalSnapshot = input.machine.snapshot;
  const checkedMachine = validateContract(`${base}resolve.response.schema.json`, input.machine);
  if (checkedMachine.status !== "ok") throw new RoleResolutionError("NATIVE_QUERY_FAILED", "A successful native resolution is required.", freeze(checkedMachine));
  const machine = checkedMachine;
  if (!sameFields(merged.manifest, selection.manifest, ["uri", "sha256"])) {
    throw new RoleResolutionError("REVISION_MISMATCH", "Source intent and selected profile use different manifest revisions.");
  }
  const authority = validateContract(`${base}common.schema.json#/$defs/Authority`, {
    ...machine.authority, policy_satisfied: machine.authority.policy_satisfied ?? true,
  });
  const options = signal ? { signal } : {};
  function checkSignal(): void { signal?.throwIfAborted(); }
  function checkSnapshotObject(): void {
    checkSignal();
    // Client snapshots are frozen. A custom provider must not mutate an input
    // handle after validation while retaining its JavaScript object identity.
    if (!sameFields(originalSnapshot, machine.snapshot, ["session_id", "snapshot_id", "fingerprint"])) {
      throw new RoleResolutionError("QUERY_MISMATCH", "The supplied snapshot changed during role resolution.");
    }
  }
  function checkReply(reply: Extract<RtInspectResponse | RtListComponentsResponse, { status: "ok" }>): void {
    if (!sameFields(reply.snapshot, machine.snapshot, ["session_id", "snapshot_id", "fingerprint"])
        || !sameFields(reply.source, machine.source, ["uri", "sha256", "kind", "version"])
        || !sameFields(reply.authority, authority, ["policy", "evidence_level", "policy_satisfied"])
        || !sameFields(reply.coverage, machine.coverage, ["internal_topology", "runtime"])) {
      throw new RoleResolutionError("QUERY_MISMATCH", "Native query metadata differs from the selected machine snapshot.");
    }
  }
  function failed(reply: RtCommonErrorResult): never {
    throw new RoleResolutionError("NATIVE_QUERY_FAILED", `Native query failed: ${reply.error.code}.`, freeze(reply));
  }
  async function checkProfile(): Promise<void> {
    checkSignal();
    const resolved = await resolveProfileMachine(configuration, selection);
    checkSignal();
    if (resolved.source_uri !== machine.source.uri) {
      throw new RoleResolutionError("MACHINE_MISMATCH", "The native source does not match the selected profile's canonical machine path.");
    }
  }
  await checkProfile();
  const role_bindings: Partial<Record<RoleField, MemdevIntentRoleBinding>> = {};
  const diagnostics: MemdevCommonDiagnostic[] = [];
  const inspected = new Map<string, RtInspectResponse>();
  function unresolved(field: RoleField, role: string, reason: UnresolvedReason): void {
    const declarationIds: [string, ...string[]] = [...merged.field_sources[field]!];
    const key = JSON.stringify([
      selection.workspace_uri, selection.profile,
      [merged.source.uri, merged.source.sha256, merged.source.buffer_origin, merged.source.document_version, merged.source.language, merged.source.utf16_length],
      [merged.manifest.uri, merged.manifest.sha256],
      merged.scope.kind === "file" ? ["file"] : [merged.scope.kind, merged.scope.symbol,
        merged.scope.kind === "parameter" ? merged.scope.parameter : null, merged.scope.span.start, merged.scope.span.end],
      machine.snapshot.session_id, machine.snapshot.snapshot_id, machine.snapshot.fingerprint,
      field, role, reason, declarationIds,
    ]);
    const id = `role:${createHash("sha256").update(key).digest("hex")}`;
    role_bindings[field] = { state: "unresolved", role, reason, diagnostic_id: id };
    diagnostics.push({
      id, code: codes[reason], severity: "error", field, declaration_ids: declarationIds,
      message: `Cannot resolve ${field} ${JSON.stringify(role)} in profile ${JSON.stringify(selection.profile)}: ${reason}.`,
      location: validateContract(`${app}common.schema.json#/$defs/Location`,
        merged.declarations.find(item => item.id === declarationIds[0])!.origin.location),
    });
  }
  for (const field of roleFields) {
    const role = merged.effective[field];
    if (role === undefined) continue;
    const entity = Object.hasOwn(selection.roles, role) ? selection.roles[role] : undefined;
    if (!entity) { unresolved(field, role, "missing_role"); continue; }
    if (machine.coverage.internal_topology === "not_modeled" && internal(entity)) {
      unresolved(field, role, "not_modeled"); continue;
    }
    const key = machineEntityKey(entity);
    let reply = inspected.get(key);
    if (!reply) {
      checkSnapshotObject();
      // Validate against the closed input shape, but send the original handle
      // to the client so its ownership check is preserved.
      const request = validateContract(`${base}inspect.request.schema.json`, {
        contract_version: developmentContractVersion, snapshot: {
          session_id: machine.snapshot.session_id, snapshot_id: machine.snapshot.snapshot_id, fingerprint: machine.snapshot.fingerprint,
        }, entity,
      });
      // The callback receives a separate request object, but nested fields are
      // shared. Freeze them so it cannot change our expected response identity.
      freeze(request);
      const raw = await inspect({ ...request, snapshot: originalSnapshot }, options);
      checkSnapshotObject();
      reply = validateContract(`${base}inspect.response.schema.json`, raw, { request });
      if (reply.status === "ok") checkReply(reply);
      else if ((reply.request?.entity && machineEntityKey(reply.request.entity) !== key)
          || (reply.request?.source_uri !== undefined && reply.request.source_uri !== machine.source.uri)
          || (reply.request?.source_sha256 !== undefined && reply.request.source_sha256 !== machine.source.sha256)) {
        throw new RoleResolutionError("QUERY_MISMATCH", "Native error identifies a different entity or source revision.");
      }
      inspected.set(key, reply);
    }
    if (reply.status === "error") {
      if (reply.error.code !== "ENTITY_NOT_FOUND") failed(reply);
      unresolved(field, role, "missing_entity"); continue;
    }
    const { detail } = reply;
    if (detail.entity.kind === "device" && field === "target_role") {
      const property = detail.properties.node_kind;
      if (!property || property.state !== "known") throw new RoleResolutionError("KIND_UNAVAILABLE", "Native node kind is absent, unknown or a stand-in; a label cannot establish role compatibility.");
      if (property.value === "compute") {
        role_bindings[field] = { state: "resolved", role, entity: detail.entity, node_kind: property.value, source_refs: locatedReferences(detail.evidence[0].source_refs) };
        continue;
      }
    } else if (detail.entity.kind === "internal_component") {
      const property = detail.properties.component_kind;
      if (!property || property.state !== "known") throw new RoleResolutionError("KIND_UNAVAILABLE", "Native component kind is absent, unknown or a stand-in; a label cannot establish role compatibility.");
      const component_kind = roleKindOf(property.value, field);
      if (component_kind !== undefined) {
        role_bindings[field] = { state: "resolved", role, entity: detail.entity, component_kind, source_refs: locatedReferences(detail.evidence[0].source_refs) };
        continue;
      }
    }
    unresolved(field, role, "wrong_kind");
  }
  checkSnapshotObject();
  const request: RtListComponentsRequest = { contract_version: developmentContractVersion, snapshot: {
    session_id: machine.snapshot.session_id, snapshot_id: machine.snapshot.snapshot_id, fingerprint: machine.snapshot.fingerprint,
  }, kinds: ["device"], page_size: 1 };
  freeze(request);
  const guard = validateContract(`${base}list-components.response.schema.json`,
    await listComponents({ ...request, snapshot: originalSnapshot }, options), { request });
  checkSnapshotObject();
  if (guard.status === "error") failed(guard);
  checkReply(guard);
  // Guard items are intentionally unused: an incomplete page proves no absence.
  await checkProfile();
  checkSnapshotObject();
  const context = validateContract(`${app}intent.schema.json#/$defs/ScopeContext`, {
    scope: merged.scope, declarations: merged.declarations, effective: merged.effective,
    field_sources: merged.field_sources, role_bindings, diagnostics: [...merged.diagnostics, ...diagnostics],
  });
  return freeze({
    workspace_uri: selection.workspace_uri, profile: selection.profile,
    source: merged.source, manifest: merged.manifest,
    machine: { snapshot: machine.snapshot, source: machine.source, authority, coverage: machine.coverage }, context,
  });
}
