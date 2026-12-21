import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtemp, realpath, rm, symlink, unlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import test from "node:test";
import { machineEntityKey, validateContract } from "@memdev/contracts";
import { loadManifest, selectProfile, resolveScopeRoles } from "@memdev/core";

const uri = path => pathToFileURL(path).href;
const sha = text => `sha256:${createHash("sha256").update(text).digest("hex")}`;
const plain = value => JSON.parse(JSON.stringify(value));
const byCode = code => error => error instanceof Error && error.code === code;
const device = { kind: "device", path: "host" };
const memory = { kind: "internal_component", owner_path: "host", component_id: "memory" };
const cpu = { kind: "internal_component", owner_path: "host", component_id: "cpu" };
const gpu = { kind: "internal_component", owner_path: "host", component_id: "gpu" };
const refs = [device, memory, cpu, gpu];

async function project(t, options = {}) {
  const root = await realpath(await mkdtemp(join(tmpdir(), "memdev-role-unit-")));
  t.after(() => rm(root, { recursive: true, force: true }));
  const manifest = {
    version: 1, default_profile: "local",
    bindings: [{ id: "defaults", source: { file: "source.c" }, intent: options.intent ?? { target_role: "worker", memory_role: "memory" } }],
    profiles: {
      local: { machine: "machine.yaml", roles: { worker: device, memory, cpu, gpu, ...(options.roles ?? {}) } },
      alternate: { machine: "machine.yaml", roles: { worker: cpu, memory } },
      other: { machine: "other.yaml", roles: { worker: device } },
    },
  };
  const manifestPath = join(root, "memdev.json"), machinePath = join(root, "machine.yaml");
  const machineText = "unit test model, not native input\n", sourceText = "int main(void) { return 0; }\n";
  await writeFile(manifestPath, JSON.stringify(manifest));
  await writeFile(machinePath, machineText);
  await writeFile(join(root, "other.yaml"), "different machine\n");
  await writeFile(join(root, "source.c"), sourceText);
  const configuration = await loadManifest({ workspaceRoot: root });
  const selection = selectProfile(configuration.workspace_uri, configuration.manifest);
  const intent = {
    source: { uri: uri(join(root, "source.c")), sha256: sha(sourceText), buffer_origin: "disk", document_version: null, utf16_length: sourceText.length, language: "c" },
    manifest: configuration.manifest.revision, scope: { kind: "file" }, declarations: [{
      id: "manifest:defaults", scope: { kind: "file" }, intent: options.intent ?? { target_role: "worker", memory_role: "memory" },
      origin: { kind: "manifest", binding_id: "defaults", location: { ...configuration.manifest.revision, selector: { collection: "bindings", index: 0 } } },
    }],
  };
  const machine = {
    contract_version: 1, status: "ok", snapshot: { session_id: "unit-session", snapshot_id: "snapshot", fingerprint: sha("model"), future_metadata: { accepted: true } },
    source: { uri: uri(machinePath), sha256: sha(machineText), kind: "system_model", version: "1" },
    authority: { policy: "diagnostic_review", evidence_level: "diagnostic_only", policy_satisfied: true },
    coverage: { internal_topology: options.notModeled ? "not_modeled" : "modeled", runtime: "not_observed" },
    engine: { version: "unit", build_id: "unit-provider" },
    dependencies: { count: 1, query_tool: "computwin_list_dependencies" },
    summary: { devices: 1, internal_components: options.notModeled ? 0 : 3 },
    validation: { decode: "passed", identities: "passed", full_report: "not_run" },
  };
  const sourceRefs = [{ uri: machine.source.uri, sha256: machine.source.sha256, selector: { collection: "components", index: 0 } }];
  const known = value => ({ state: "known", value, evidence_index: 0 });
  const details = new Map(refs.map(entity => [machineEntityKey(entity), {
    entity: structuredClone(entity), label: "Same misleading CPU label", evidence: [{ category: "modeled", source_refs: structuredClone(sourceRefs) }], related_counts: { relations: 0 },
    properties: entity.kind === "device" ? { node_kind: known("compute") } : { component_kind: known(entity.component_id) },
  }]));
  const envelope = () => ({
    contract_version: 1, status: "ok", snapshot: plain(machine.snapshot), source: plain(machine.source),
    authority: plain(machine.authority), coverage: plain(machine.coverage),
  });
  const calls = [];
  function requestCheck(request) {
    assert.equal(request.snapshot, machine.snapshot, "preserve the owned snapshot object, including additive output metadata");
  }
  const queries = {
    async inspect(request) {
      requestCheck(request); calls.push(["inspect", plain(request.entity)]);
      const detail = details.get(machineEntityKey(request.entity));
      return detail ? { ...envelope(), detail: plain(detail) } : missing(request);
    },
    async listComponents(request) {
      requestCheck(request); calls.push(["guard", plain(request)]);
      assert.equal(request.page_size, 1);
      // A partial page deliberately contains no requested internal component.
      return { ...envelope(), items: [{ entity: plain(device), label: "host", source_refs: plain(sourceRefs) }], returned_count: 1, total_count: 2, next_cursor: "unit-next" };
    },
  };
  function missing(request) {
    return { contract_version: 1, status: "error", error: { code: "ENTITY_NOT_FOUND", message: "Exact entity absent", retryable: false, diagnostics: [] }, request: { snapshot: plain(machine.snapshot), entity: plain(request.entity) } };
  }
  return { configuration, selection, intent, machine, queries, details, calls, sourceRefs, manifestPath, machinePath, root, missing };
}

test("exact compute and memory kinds produce a validated context with native provenance", async t => {
  const input = await project(t);
  const result = await resolveScopeRoles(input);
  assert.deepEqual(plain(result.context.role_bindings), {
    target_role: { state: "resolved", role: "worker", entity: device, node_kind: "compute", source_refs: input.sourceRefs },
    memory_role: { state: "resolved", role: "memory", entity: memory, component_kind: "memory", source_refs: input.sourceRefs },
  });
  assert.deepEqual(input.calls.map(call => call[0]), ["inspect", "inspect", "guard"]);
  assert.equal(result.workspace_uri, input.configuration.workspace_uri);
  assert.equal(result.profile, "local");
  assert.equal(result.machine.authority.evidence_level, "diagnostic_only");
  assert.equal(result.machine.coverage.runtime, "not_observed");
  assert.equal(result.source.language, "c");
  validateContract("https://computwin.invalid/contracts/memdev/v1/intent.schema.json#/$defs/ScopeContext", result.context);
});

test("CPU and GPU are valid targets without a device label heuristic", async t => {
  const input = await project(t);
  for (const role of ["cpu", "gpu"]) {
    input.intent.declarations[0].intent.target_role = role;
    const result = await resolveScopeRoles(input);
    assert.equal(result.context.role_bindings.target_role.component_kind, role);
  }
});

test("missing mappings and exact missing entities retain matching diagnostics and winning origins", async t => {
  const absent = { kind: "internal_component", owner_path: "host.shadow", component_id: "memory" };
  const input = await project(t, { roles: { memory: absent }, intent: { target_role: "unmapped", memory_role: "memory" } });
  const result = await resolveScopeRoles(input);
  assert.deepEqual(result.context.diagnostics.map(d => d.code), ["ROLE_MISSING", "ENTITY_MISSING"]);
  for (const field of ["target_role", "memory_role"]) {
    const binding = result.context.role_bindings[field], diagnostic = result.context.diagnostics.find(d => d.id === binding.diagnostic_id);
    assert.equal(binding.state, "unresolved");
    assert.equal(Object.hasOwn(binding, "entity"), false);
    assert.equal(diagnostic.field, field);
    assert.deepEqual(plain(diagnostic.declaration_ids), ["manifest:defaults"]);
    assert.deepEqual(plain(diagnostic.location), input.intent.declarations[0].origin.location);
  }
  assert.deepEqual(input.calls[0], ["inspect", absent]);
});

test("incompatible exact kinds never resolve; the same entity is inspected once per call", async t => {
  const input = await project(t, { intent: { target_role: "memory", memory_role: "memory" } });
  const result = await resolveScopeRoles(input);
  assert.equal(result.context.role_bindings.target_role.reason, "wrong_kind");
  assert.equal(result.context.role_bindings.memory_role.state, "resolved");
  assert.equal(result.context.diagnostics[0].code, "ROLE_KIND_MISMATCH");
  assert.deepEqual(input.calls.map(call => call[0]), ["inspect", "guard"]);
  input.intent.declarations[0].intent = { memory_role: "worker" };
  assert.equal((await resolveScopeRoles(input)).context.role_bindings.memory_role.reason, "wrong_kind");
});

test("unmodeled internal topology remains unknown instead of missing or empty", async t => {
  const input = await project(t, { notModeled: true });
  const result = await resolveScopeRoles(input);
  assert.equal(result.context.role_bindings.target_role.state, "resolved");
  assert.equal(result.context.role_bindings.memory_role.reason, "not_modeled");
  assert.equal(result.context.diagnostics[0].code, "INTERNAL_TOPOLOGY_NOT_MODELED");
  assert.deepEqual(input.calls.map(call => call[0]), ["inspect", "guard"]);
});

test("conflicting role hints are omitted and never queried", async t => {
  const input = await project(t);
  input.intent.declarations.push({ ...plain(input.intent.declarations[0]), id: "manifest:conflict", intent: { target_role: "gpu" } });
  const result = await resolveScopeRoles(input);
  assert.equal(Object.hasOwn(result.context.role_bindings, "target_role"), false);
  assert.equal(result.context.diagnostics[0].code, "INTENT_CONFLICT");
  assert.deepEqual(input.calls.map(call => call[0]), ["inspect", "guard"]);
  assert.deepEqual(input.calls[0][1], memory);
});

test("unknown or absent kind properties do not manufacture incompatibility", async t => {
  const input = await project(t);
  const detail = input.details.get(machineEntityKey(device));
  const standIn = { node_kind: { state: "stand_in", value: "compute", evidence_index: 0, stand_in: { selector: "", fact: "", actual: "fixture board", reason: "no part" } } };
  for (const properties of [{}, { node_kind: { state: "unknown", reason: "unsupported" } }, standIn]) {
    detail.properties = properties;
    // A stand-in kind substitutes for a real part, so it cannot establish role compatibility either.
    await assert.rejects(resolveScopeRoles(input), byCode("KIND_UNAVAILABLE"));
  }
});

test("structured operational errors and thrown transport failures cannot become missing entities", async t => {
  const input = await project(t);
  for (const code of ["TIMEOUT", "CANCELLED", "CAPABILITY_UNSUPPORTED", "SNAPSHOT_EXPIRED", "STALE_SNAPSHOT"]) {
    input.queries.inspect = async request => {
      const reply = input.missing(request);
      reply.error.code = code;
      if (code === "CAPABILITY_UNSUPPORTED") reply.error.capability = "inspect";
      if (code === "STALE_SNAPSHOT") reply.error.changed_sources = [{ uri: input.machine.source.uri, change: "modified", previous_sha256: input.machine.source.sha256, current_sha256: sha("changed") }];
      return reply;
    };
    await assert.rejects(resolveScopeRoles(input), error => error.code === "NATIVE_QUERY_FAILED" && error.native.error.code === code && Object.isFrozen(error.native));
  }
  const error = new Error("transport disconnected");
  input.queries.inspect = async () => { throw error; };
  await assert.rejects(resolveScopeRoles(input), actual => actual === error);
});

test("success metadata must agree on snapshot, source, authority, and coverage", async t => {
  const input = await project(t);
  const original = input.queries.inspect;
  const mutations = [
    result => { result.snapshot.snapshot_id = "foreign"; },
    result => { result.source.uri = uri(join(input.root, "other.yaml")); },
    result => { result.source.sha256 = sha("foreign"); },
    result => { result.source.kind = "structure"; result.source.version = "2"; },
    result => { result.authority.evidence_level = "unchecked"; },
    result => { result.coverage.internal_topology = "not_modeled"; },
  ];
  for (const mutate of mutations) {
    input.queries.inspect = async request => { const reply = await original(request); mutate(reply); return reply; };
    await assert.rejects(resolveScopeRoles(input), error => error.code === "QUERY_MISMATCH" || error.name === "ContractError");
  }
});

test("both success and missing-entity errors must identify the exact requested entity", async t => {
  const input = await project(t);
  const original = input.queries.inspect;
  input.queries.inspect = async request => { const reply = await original(request); reply.detail.entity = plain(cpu); return reply; };
  await assert.rejects(resolveScopeRoles(input), { name: "ContractError" });
  input.queries.inspect = async request => { const reply = input.missing(request); reply.request.entity = plain(cpu); return reply; };
  await assert.rejects(resolveScopeRoles(input), byCode("QUERY_MISMATCH"));
});

test("missing-entity error provenance cannot identify a different native source", async t => {
  const input = await project(t);
  for (const changed of [{ source_uri: uri(join(input.root, "other.yaml")) }, { source_uri: input.machine.source.uri, source_sha256: sha("other bytes") }]) {
    input.queries.inspect = async request => { const reply = input.missing(request); Object.assign(reply.request, changed); return reply; };
    await assert.rejects(resolveScopeRoles(input), byCode("QUERY_MISMATCH"));
  }
});

test("a final bounded query rejects expired or changed snapshots even when nothing is inspectable", async t => {
  const input = await project(t, { intent: { target_role: "unmapped" } });
  input.queries.listComponents = async () => ({ contract_version: 1, status: "error", error: { code: "SNAPSHOT_EXPIRED", message: "Expired", retryable: true, diagnostics: [] } });
  await assert.rejects(resolveScopeRoles(input), error => error.native?.error.code === "SNAPSHOT_EXPIRED");
  assert.equal(input.calls.length, 0);
});

test("final guard rejects metadata drift and transport failure after successful inspections", async t => {
  const input = await project(t), original = input.queries.listComponents;
  input.queries.listComponents = async request => { const reply = await original(request); reply.source.sha256 = sha("changed"); return reply; };
  await assert.rejects(resolveScopeRoles(input), byCode("QUERY_MISMATCH"));
  const error = new Error("guard transport failure");
  input.queries.listComponents = async () => { throw error; };
  await assert.rejects(resolveScopeRoles(input), actual => actual === error);
});

test("profile changes recompute roles without retaining a cross-call entity cache", async t => {
  const input = await project(t);
  assert.deepEqual(plain((await resolveScopeRoles(input)).context.role_bindings.target_role.entity), device);
  const selection = selectProfile(input.configuration.workspace_uri, input.configuration.manifest, "alternate");
  const next = await resolveScopeRoles({ ...input, selection });
  assert.equal(next.profile, "alternate");
  assert.deepEqual(plain(next.context.role_bindings.target_role.entity), cpu);
  assert.equal(input.calls.filter(call => call[0] === "inspect").length, 4);
  const other = selectProfile(input.configuration.workspace_uri, input.configuration.manifest, "other");
  await assert.rejects(resolveScopeRoles({ ...input, selection: other }), byCode("MACHINE_MISMATCH"));
});

test("manifest revisions and selection ownership cannot be transplanted", async t => {
  const input = await project(t);
  await assert.rejects(resolveScopeRoles({ ...input, intent: { ...input.intent, declarations: [], manifest: { ...input.intent.manifest, sha256: sha("wrong") } } }), byCode("REVISION_MISMATCH"));
  await assert.rejects(resolveScopeRoles({ ...input, selection: plain(input.selection) }), byCode("SELECTION_MISMATCH"));
  const configuration = await loadManifest({ workspaceRoot: input.root });
  await assert.rejects(resolveScopeRoles({ ...input, configuration }), byCode("SELECTION_MISMATCH"));
  assert.equal(input.calls.length, 0);
});

test("manifest edits and machine alias retargeting during queries discard the whole result", async t => {
  const input = await project(t), original = input.queries.listComponents;
  input.queries.listComponents = async request => {
    const reply = await original(request);
    await writeFile(input.manifestPath, "{}");
    return reply;
  };
  await assert.rejects(resolveScopeRoles(input), byCode("MANIFEST_CHANGED"));
  const alias = await project(t), guard = alias.queries.listComponents;
  alias.queries.listComponents = async request => {
    const reply = await guard(request);
    await unlink(alias.machinePath);
    await symlink(join(alias.root, "other.yaml"), alias.machinePath);
    return reply;
  };
  await assert.rejects(resolveScopeRoles(alias), byCode("MACHINE_MISMATCH"));
});

test("caller mutations cannot change captured intent, callbacks or returned metadata", async t => {
  const input = await project(t);
  const pending = resolveScopeRoles(input);
  input.intent.declarations[0].intent.target_role = "gpu";
  input.queries.inspect = async () => { throw new Error("late callback replacement"); };
  const result = await pending;
  assert.equal(result.context.effective.target_role, "worker");
  assert.ok(Object.isFrozen(result.context.role_bindings.memory_role.source_refs[0].selector));
  assert.notEqual(result.machine.snapshot, input.machine.snapshot, "returned snapshot metadata is detached, not a client capability");
  input.machine.source.uri = uri(join(input.root, "changed"));
  input.machine.snapshot.future_metadata.accepted = false;
  assert.equal(result.machine.snapshot.future_metadata.accepted, true);
  assert.notEqual(result.machine.source.uri, input.machine.source.uri);
});

test("a mutable provider cannot change the original snapshot identity while querying", async t => {
  const input = await project(t), original = input.queries.inspect;
  input.queries.inspect = async request => { const reply = await original(request); input.machine.snapshot.fingerprint = sha("changed"); return reply; };
  await assert.rejects(resolveScopeRoles(input), byCode("QUERY_MISMATCH"));
});

test("a provider cannot mutate the expected exact request identity to validate another entity", async t => {
  const input = await project(t, { intent: { target_role: "worker" } });
  const original = input.queries.inspect;
  input.queries.inspect = async request => {
    const reply = await original(request);
    request.entity.path = "host.shadow";
    reply.detail.entity.path = "host.shadow";
    return reply;
  };
  await assert.rejects(resolveScopeRoles(input), error => error instanceof TypeError || error.name === "ContractError");
});

test("cancellation is propagated before work and after a callback that ignores its signal", async t => {
  const input = await project(t), controller = new AbortController(), reason = new Error("cancelled by test");
  controller.abort(reason);
  await assert.rejects(resolveScopeRoles({ ...input, signal: controller.signal }), actual => actual === reason);
  assert.equal(input.calls.length, 0);
  const active = new AbortController(), original = input.queries.inspect;
  input.queries.inspect = async (request, options) => {
    assert.equal(options.signal, active.signal);
    const reply = await original(request); active.abort(reason); return reply;
  };
  await assert.rejects(resolveScopeRoles({ ...input, signal: active.signal }), actual => actual === reason);
  assert.equal(input.calls.length, 1);
});

test("diagnostic identities are stable within a revision and differ between profiles", async t => {
  const input = await project(t, { intent: { target_role: "unmapped" } });
  const first = await resolveScopeRoles(input), second = await resolveScopeRoles(input);
  assert.equal(first.context.diagnostics[0].id, second.context.diagnostics[0].id);
  const reordered = { ...input.intent, source: Object.fromEntries(Object.entries(input.intent.source).reverse()) };
  assert.equal((await resolveScopeRoles({ ...input, intent: reordered })).context.diagnostics[0].id, first.context.diagnostics[0].id);
  const selection = selectProfile(input.configuration.workspace_uri, input.configuration.manifest, "alternate");
  const other = await resolveScopeRoles({ ...input, selection });
  assert.notEqual(first.context.diagnostics[0].id, other.context.diagnostics[0].id);
});

test("a scope with no role intent still receives a freshness check", async t => {
  const input = await project(t, { intent: { access: "random" } });
  const result = await resolveScopeRoles(input);
  assert.deepEqual(plain(result.context.role_bindings), {});
  assert.deepEqual(input.calls.map(call => call[0]), ["guard"]);
});

test("exact fabric ports, internal ports, cables and service resources are incompatible role targets", async t => {
  const entities = [
    { kind: "fabric_port", device_path: "host", bank: "ports", path: "nic.0" },
    { kind: "fabric_port", device_path: "host", bank: "nvlink_ports", path: "nic.0" },
    { kind: "internal_port", owner_path: "host", component_id: "memory", port: "bus" },
    { kind: "cable", id: "wire" },
    { kind: "service_resource", scope: { kind: "fabric" }, id: "bus" },
  ];
  for (const entity of entities) {
    const input = await project(t, { roles: { worker: entity }, intent: { target_role: "worker" } });
    input.details.set(machineEntityKey(entity), { entity, label: "compute", properties: {}, evidence: [{ category: "modeled", source_refs: input.sourceRefs }], related_counts: { relations: 0 } });
    const result = await resolveScopeRoles(input);
    assert.equal(result.context.role_bindings.target_role.reason, "wrong_kind");
    assert.deepEqual(input.calls[0], ["inspect", entity]);
  }
});

test("chip component kinds resolve only compatible compute and memory roles", async t => {
  const input = await project(t, { intent: { target_role: "cpu", memory_role: "memory" } });
  const cpuDetail = input.details.get(machineEntityKey(cpu));
  const memoryDetail = input.details.get(machineEntityKey(memory));
  for (const kind of ["core", "cpu_package", "gpu_package"]) {
    cpuDetail.properties.component_kind.value = kind;
    memoryDetail.properties.component_kind.value = "memory_module";
    const result = await resolveScopeRoles(input);
    assert.equal(result.context.role_bindings.target_role.state, "resolved");
    assert.equal(result.context.role_bindings.target_role.component_kind, kind);
    assert.equal(result.context.role_bindings.memory_role.state, "resolved");
    assert.equal(result.context.role_bindings.memory_role.component_kind, "memory_module");
  }
  memoryDetail.properties.component_kind.value = "memory_chip";
  assert.equal((await resolveScopeRoles(input)).context.role_bindings.memory_role.state, "resolved");
  cpuDetail.properties.component_kind.value = "nic_controller";
  assert.equal((await resolveScopeRoles(input)).context.role_bindings.target_role.reason, "wrong_kind");
});
