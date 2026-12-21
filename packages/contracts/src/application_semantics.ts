import { canonical, equal, own, records, sameSet, unique, utf8Compare, type RecordValue as Data, type SemanticContext } from "./semantic_helpers.js";

const fields = ["target_role", "memory_role", "access", "objective"];
const rank: Record<string, number> = { file: 0, symbol: 1, parameter: 2 };
const roleCodes: Record<string, string> = { missing_role: "ROLE_MISSING", missing_entity: "ENTITY_MISSING", wrong_kind: "ROLE_KIND_MISMATCH", not_modeled: "INTERNAL_TOPOLOGY_NOT_MODELED" };
const scopeKey = (scope: Data): unknown[] => [rank[scope.kind], scope.symbol ?? "", scope.parameter ?? ""];
const spanKey = (span?: Data | null): unknown => span ? [span.unit, span.start, span.end] : null;
const scopeOrder = (scope: Data): any[] => [scope.span?.start ?? 0, scope.span?.end ?? 0, ...scopeKey(scope)];
const order = (a: any[], b: any[]): number => {
  for (let i = 0; i < a.length; i += 1) {
    const result = typeof a[i] === "number" ? a[i] - b[i] : utf8Compare(a[i], b[i]);
    if (result) return result;
  }
  return 0;
};
function applicable(parent: Data, child: Data): boolean {
  if (parent.kind === "file") return true;
  if (child.kind === "file" || parent.symbol !== child.symbol) return false;
  if (parent.kind === "parameter" && !equal(scopeKey(parent), scopeKey(child))) return false;
  return parent.span.start <= child.span.start && child.span.end <= parent.span.end;
}
function intersects(span: Data, selection: Data): boolean {
  return selection.start === selection.end ? span.start <= selection.start && selection.start < span.end : span.start < selection.end && selection.start < span.end;
}
function declarationCore(d: Data): unknown {
  const origin = d.origin, location = origin.location;
  return [d.id, scopeKey(d.scope), spanKey(d.scope.span), origin.kind, origin.binding_id,
    origin.adapter?.name, origin.adapter?.version, location.uri, location.sha256,
    spanKey(location.span), location.selector?.collection, location.selector?.index,
    fields.map(field => d.intent[field])];
}

/** Validate intent and revision consistency after schema validation. */
export function applicationSemantics(value: Data, reference: string, context: SemanticContext = {}): string[] {
  const errors: string[] = [];
  const ensure = (condition: boolean, message: string): void => { if (!condition) errors.push(message); };
  const span = (item: Data, length?: number): void => {
    ensure(item.start <= item.end, "reversed UTF-16 span");
    if (length !== undefined) ensure(item.end <= length, "span exceeds source UTF-16 length");
  };
  const location = (item: Data, revision?: Data, length?: number): void => {
    if (revision) ensure(item.uri === revision.uri && item.sha256 === revision.sha256, "location differs from exact parent revision");
    if (item.span) span(item.span, length);
  };
  const diagnostics = (items: Data[], revisions?: Map<string, Data>): void => {
    ensure(unique(items.map(d => d.id)), "duplicate diagnostic IDs");
    for (const item of items) if (item.location) {
      const revision = revisions?.get(item.location.uri);
      if (revisions) ensure(revision !== undefined, "diagnostic location is outside manifest/source revisions");
      location(item.location, revision, revision?.utf16_length);
    }
  };
  const limits = (item: Data): void => ensure(item.default_page_size <= item.max_page_size, "default page exceeds maximum");
  const relativeFile = (path: string): void => {
    const parts = path.split("/");
    ensure(parts.every(Boolean) && ![".", ".."].includes(parts.at(-1)!), "relative file path has an empty or directory-only final segment");
  };
  const declaration = (item: Data, source?: Data, manifest?: Data): void => {
    const scope = item.scope, origin = item.origin;
    if (scope.span) {
      span(scope.span, source?.utf16_length);
      ensure(scope.span.start < scope.span.end, "symbol/parameter scope is empty");
    }
    if (origin.kind === "manifest") {
      ensure(scope.kind !== "parameter", "v1 manifest does not declare parameter scopes");
      location(origin.location, manifest);
    } else {
      ensure(scope.kind !== "file", "v1 annotations require a symbol or parameter");
      location(origin.location, source, source?.utf16_length);
    }
  };
  const scopeContext = (item: Data, source?: Data, manifest?: Data, revisions?: Map<string, Data>, coverage?: Data): void => {
    const scope = item.scope, declarations = records(item.declarations);
    if (scope.span) { span(scope.span, source?.utf16_length); ensure(scope.span.start < scope.span.end, "symbol/parameter scope is empty"); }
    const ids = declarations.map(d => d.id);
    ensure(unique(ids), "duplicate declaration IDs within scope");
    ensure(equal(declarations, [...declarations].sort((a, b) => order([rank[a.scope.kind], a.id], [rank[b.scope.kind], b.id]))), "declarations are not in specificity/UTF-8 ID order");
    for (const d of declarations) {
      declaration(d, source, manifest);
      ensure(applicable(d.scope, scope), "declaration does not apply to this exact scope");
      if (equal(scopeKey(d.scope), scopeKey(scope)) && scope.span) ensure(equal(spanKey(d.scope.span), spanKey(scope.span)), "same scope has conflicting span");
    }
    const diags = records(item.diagnostics);
    diagnostics(diags, revisions);
    const byDiagnostic = new Map(diags.map(d => [d.id, d]));
    for (const d of diags) ensure((d.declaration_ids ?? []).every((id: string) => ids.includes(id)), "diagnostic references an absent declaration");
    const conflicts = new Map<string, string[]>();
    for (const field of fields) {
      const candidates = declarations.filter(d => own(d.intent, field));
      const specificity = Math.max(-1, ...candidates.map(d => rank[d.scope.kind]!));
      const winners = candidates.filter(d => rank[d.scope.kind] === specificity);
      const values = [...new Set(winners.map(d => d.intent[field]))];
      if (values.length > 1) {
        conflicts.set(field, winners.map(d => d.id));
        ensure(!own(item.effective, field), "conflicting field must be omitted without falling back");
      } else if (values.length) {
        ensure(item.effective[field] === values[0], "effective intent differs from most-specific declaration");
        ensure(equal(item.field_sources[field], winners.map(d => d.id)), "effective field lacks exact winning declarations");
      } else ensure(!own(item.effective, field), "effective field has no declaration");
      if (values.length !== 1) ensure(!own(item.field_sources, field), "omitted field retains effective provenance");
    }
    const conflictDiags = diags.filter(d => d.code === "INTENT_CONFLICT");
    ensure(conflictDiags.length === conflicts.size, "missing/extra conflict diagnostic");
    for (const d of conflictDiags) {
      ensure(conflicts.has(d.field) && sameSet(d.declaration_ids ?? [], conflicts.get(d.field)!), "conflict diagnostic has wrong field/declarations");
      ensure(d.severity === "error", "intent conflict requires error severity");
    }
    for (const field of ["target_role", "memory_role"]) {
      const role = item.effective[field], binding = item.role_bindings[field];
      ensure((role === undefined) === (binding === undefined), "resolution must exist exactly for effective role fields");
      if (role === undefined || binding === undefined) continue;
      ensure(binding.role === role, "resolved role differs from effective declared role");
      if (binding.state === "unresolved") {
        const diagnostic = byDiagnostic.get(binding.diagnostic_id);
        ensure(diagnostic?.code === roleCodes[binding.reason] && diagnostic?.field === field, "unresolved role lacks its matching diagnostic");
      } else {
        const entity = binding.entity;
        const compatible = field === "target_role" ?
          ((entity.kind === "device" && binding.node_kind === "compute") || (entity.kind === "internal_component" && ["cpu", "gpu", "core", "cpu_package", "gpu_package"].includes(binding.component_kind))) :
          (entity.kind === "internal_component" && ["memory", "memory_module", "memory_chip"].includes(binding.component_kind));
        ensure(compatible, "resolved entity kind is incompatible with role use");
        if (coverage && entity.kind === "internal_component") ensure(coverage.internal_topology === "modeled", "resolved internal role contradicts absent internal topology");
        for (const ref of records(binding.source_refs)) if (ref.span) span(ref.span);
      }
    }
  };
  const [file, definition = ""] = reference.split("#/$defs/");
  if (file === "common.schema.json") {
    if (["Span", "InputSpan"].includes(definition)) span(value);
    else if (definition === "Location") location(value);
    else if (definition === "Diagnostic") diagnostics([value]);
    else if (definition === "Scope" && value.span) { span(value.span); ensure(value.span.start < value.span.end, "empty scope"); }
    else if (definition === "Limits") limits(value);
    else if (definition === "RelativeFilePath") relativeFile(value as unknown as string);
    return errors;
  }
  if (file === "manifest.schema.json") {
    ensure(own(value.profiles, value.default_profile), "default profile does not exist");
    const bindings = records(value.bindings ?? []);
    ensure(unique(bindings.map(b => b.id)), "binding IDs must be unique");
    for (const profile of Object.values(value.profiles) as Data[]) relativeFile(profile.machine);
    for (const binding of bindings) relativeFile(binding.source.file);
    return errors;
  }
  if (file === "intent.schema.json") {
    if (definition === "Declaration") declaration(value);
    else if (!definition || definition === "ScopeContext") scopeContext(value);
    else if (definition === "Origin") location(value.location);
    else if (definition === "RoleBinding" && value.state === "resolved") for (const ref of records(value.source_refs)) if (ref.span) span(ref.span);
    return errors;
  }
  if (file === "code-context.request.schema.json") {
    if (value.range) span(value.range);
    if (context.limits && own(value, "page_size")) ensure(value.page_size <= context.limits.max_page_size, "requested page exceeds configured maximum");
    return errors;
  }
  if (file !== "code-context.response.schema.json") throw new Error(`Unimplemented application semantics: ${reference}`);
  if (definition && !["Context", "Success", "Error"].includes(definition)) {
    if (definition === "Page") {
      ensure(value.total_count >= value.returned_count, "page total below returned count");
      if (value.next_cursor !== null) ensure(value.returned_count > 0 && value.total_count > value.returned_count, "continuation must make progress");
    }
    return errors;
  }
  const request = context.request ?? {};
  if (value.status === "error") {
    diagnostics(records(value.error.diagnostics));
    for (const field of ["source_uri", "profile"]) if (own(request, field) && own(value.error, field)) ensure(value.error[field] === request[field], "error has contradictory request provenance");
    return errors;
  }
  const data = definition === "Context" ? value : value.context;
  const page = definition === "Context" ? undefined : value.page;
  const responseLimits = definition === "Context" ? context.limits : value.limits;
  const source = data.source, manifest = data.manifest;
  const revisions = new Map<string, Data>([[manifest.uri, manifest], [source.uri, source]]);
  ensure(source.uri !== manifest.uri, "source and manifest must be different files");
  if (responseLimits) limits(responseLimits);
  if (context.limits && responseLimits) ensure(["default_page_size", "max_page_size", "max_payload_bytes"].every(key => responseLimits[key] === context.limits![key]), "response limits differ from configured limits");
  for (const [field, actual] of [["source_uri", source.uri], ["expected_source_sha256", source.sha256], ["profile", data.profile]]) if (own(request, field)) ensure(request[field] === actual, "response differs from requested source revision/profile");
  if (context.request) ensure(equal(spanKey(data.range), spanKey(request.range)), "response range differs from request");
  if (data.range !== null) span(data.range, source.utf16_length);
  if (data.machine_source.kind !== "intent") ensure(data.authority.evidence_level !== "checked", "raw machine inputs cannot claim checked intent authority");
  diagnostics(records(data.diagnostics), revisions);
  ensure(data.file_context.scope.kind === "file", "file context has non-file scope");
  const scopes = records(data.scopes), all = [data.file_context, ...scopes];
  ensure(scopes.every(item => item.scope.kind !== "file"), "file scope must not appear in paginated scopes");
  ensure(unique(scopes.map(item => scopeKey(item.scope))), "duplicate scope identity");
  ensure(equal(scopes, [...scopes].sort((a, b) => order(scopeOrder(a.scope), scopeOrder(b.scope)))), "scopes are not in source order");
  const declarations = new Map<string, Data>();
  const fileDeclarations = Object.fromEntries(records(data.file_context.declarations).map(d => [d.id, declarationCore(d)]));
  for (const item of all) {
    scopeContext(item, source, manifest, revisions, data.coverage);
    const fileInputs = Object.fromEntries(records(item.declarations).filter(d => d.scope.kind === "file").map(d => [d.id, declarationCore(d)]));
    ensure(equal(fileInputs, fileDeclarations), "scope omits/changes inherited file declarations");
    for (const d of records(item.declarations)) {
      const previous = declarations.get(d.id);
      ensure(!previous || equal(declarationCore(previous), declarationCore(d)), "same declaration ID has inconsistent contents");
      declarations.set(d.id, d);
      if (d.origin.kind === "annotation") {
        ensure(data.extraction.state === "supported", "unavailable/failed extraction leaks annotation declarations");
        ensure(["name", "version"].every(key => d.origin.adapter[key] === data.extraction.adapter?.[key]), "annotation adapter differs from extraction adapter");
      }
    }
    if (item !== data.file_context && data.range !== null) ensure(intersects(item.scope.span, data.range), "scope does not intersect requested selection");
  }
  for (const item of all) {
    const ids = new Set(records(item.declarations).map(d => d.id));
    ensure([...declarations.values()].filter(d => applicable(d.scope, item.scope)).every(d => ids.has(d.id)), "scope omits an applicable declaration present elsewhere in this page");
  }
  if (data.extraction.state !== "supported") ensure(scopes.length === 0, "unavailable/failed extraction must return only file context");
  if (data.extraction.state === "parse_error") ensure(records(data.diagnostics).some(d => d.code === "SOURCE_PARSE_ERROR" && d.location?.uri === source.uri), "parse error lacks a current source diagnostic");
  if (page) {
    ensure(page.returned_count === scopes.length, "page count differs from scope count");
    ensure(page.total_count >= scopes.length, "page total below returned count");
    const maximum = request.page_size ?? responseLimits.default_page_size;
    ensure(maximum <= responseLimits.max_page_size, "request exceeds advertised page maximum");
    ensure(scopes.length <= maximum, "response exceeds requested/default page size");
    if (page.next_cursor !== null) {
      ensure(scopes.length > 0 && page.total_count > scopes.length, "continuation must make progress and leave scopes");
      ensure(page.next_cursor !== request.cursor, "continuation cursor did not advance");
    } else if (!request.cursor) ensure(page.total_count === scopes.length, "first terminal page hides scopes");
  }
  return errors;
}
