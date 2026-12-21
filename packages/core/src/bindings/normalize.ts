import { createHash } from "node:crypto";
import {
  validateContract, type MemdevCodeContextResponseExtraction, type MemdevCommonDiagnostic,
  type MemdevCommonDocument, type MemdevCommonRevision, type MemdevCommonScope,
  type MemdevIntentDeclaration,
} from "@memdev/contracts";
import { matchSourceBindings, type WorkspaceManifest } from "../config/manifest.js";
import { IntentInputError, mergeIntent, type DeepReadonly } from "./merge.js";

export type SourceScope = Exclude<MemdevCommonScope, { kind: "file" }>;
/** The adapter supplies its full scope inventory, including unannotated symbols
 * which may be selected by a manifest binding. Failed/unavailable extraction
 * supplies no scopes or declarations, and parse errors carry a current diagnostic.
 */
export interface SourceExtraction {
  source: DeepReadonly<MemdevCommonDocument>;
  extraction: DeepReadonly<MemdevCodeContextResponseExtraction>;
  scopes: readonly DeepReadonly<SourceScope>[];
  declarations: readonly DeepReadonly<MemdevIntentDeclaration>[];
  diagnostics: readonly DeepReadonly<MemdevCommonDiagnostic>[];
}

export interface NormalizeBindingsInput {
  configuration: WorkspaceManifest;
  source: DeepReadonly<MemdevCommonDocument>;
  extraction: SourceExtraction;
}

/** A complete declaration collection for mergeIntent, not a published CodeContext. */
export type NormalizedBindings = DeepReadonly<{
  workspace_uri: string;
  manifest: MemdevCommonRevision;
  source: MemdevCommonDocument;
  canonical_source_uri: string;
  extraction: MemdevCodeContextResponseExtraction;
  scopes: SourceScope[];
  declarations: MemdevIntentDeclaration[];
  diagnostics: MemdevCommonDiagnostic[];
}>;

export type BindingNormalizationErrorCode =
  | "EXTRACTION_REVISION_MISMATCH" | "INVALID_EXTRACTION" | "INVALID_SCOPE_INVENTORY"
  | "ANNOTATION_SCOPE_MISMATCH" | "ANNOTATION_ADAPTER_MISMATCH" | "INVALID_DIAGNOSTIC";

export class BindingNormalizationError extends Error {
  constructor(public readonly code: BindingNormalizationErrorCode, message: string) {
    super(message);
    this.name = "BindingNormalizationError";
  }
}

const common = "https://computwin.invalid/contracts/memdev/v1/common.schema.json#/$defs/";
const intent = "https://computwin.invalid/contracts/memdev/v1/intent.schema.json#/$defs/";
const extractionSchema = "https://computwin.invalid/contracts/memdev/v1/code-context.response.schema.json#/$defs/Extraction";
const rank = { file: 0, symbol: 1, parameter: 2 };
const textOrder = (a: string, b: string): number => Buffer.compare(Buffer.from(a), Buffer.from(b)) || (a < b ? -1 : a > b ? 1 : 0);
const key = (scope: SourceScope): string => JSON.stringify([scope.kind, scope.symbol, scope.kind === "parameter" ? scope.parameter : null]);
const revisionFields = ["uri", "sha256", "buffer_origin", "document_version", "utf16_length", "language"] as const;

function freeze<T>(value: T): DeepReadonly<T> {
  if (value !== null && typeof value === "object") {
    for (const child of Object.values(value)) freeze(child);
    Object.freeze(value);
  }
  return value as DeepReadonly<T>;
}

function fail(code: BindingNormalizationErrorCode, message: string): never {
  throw new BindingNormalizationError(code, message);
}

/** Match canonical files, normalize manifest declarations, and retain only a
 * current adapter extraction. The source document and all adapter data are copied
 * and validated before the first await. No source program is executed or parsed here.
 */
export async function normalizeBindings(input: NormalizeBindingsInput): Promise<NormalizedBindings> {
  const configuration = input.configuration;
  const source = validateContract(`${common}Document`, input.source);
  const extractedSource = validateContract(`${common}Document`, input.extraction.source);
  if (revisionFields.some(field => source[field] !== extractedSource[field])) {
    fail("EXTRACTION_REVISION_MISMATCH", "Extraction does not belong to the exact source revision, buffer version and language.");
  }
  const extraction = validateContract(extractionSchema, input.extraction.extraction);
  if (![input.extraction.scopes, input.extraction.declarations, input.extraction.diagnostics].every(Array.isArray)) {
    fail("INVALID_EXTRACTION", "Extraction scopes, declarations and diagnostics must be arrays.");
  }
  if (extraction.state !== "supported" && (input.extraction.scopes.length || input.extraction.declarations.length)) {
    fail("INVALID_EXTRACTION", "Failed or unavailable extraction cannot retain scopes or declarations.");
  }
  const scopes: SourceScope[] = [];
  const byScope = new Map<string, SourceScope>();
  const bySymbol = new Map<string, Extract<SourceScope, { kind: "symbol" }>>();
  for (const item of input.extraction.scopes) {
    const scope = validateContract(`${common}Scope`, item);
    if (scope.kind === "file" || scope.span.end > source.utf16_length) {
      fail("INVALID_SCOPE_INVENTORY", "Adapter scopes must be non-file scopes within the captured UTF-16 length.");
    }
    if (byScope.has(key(scope))) fail("INVALID_SCOPE_INVENTORY", "Adapter scope identities must be unique.");
    byScope.set(key(scope), scope);
    if (scope.kind === "symbol") bySymbol.set(scope.symbol, scope);
    scopes.push(scope);
  }
  for (const scope of scopes) if (scope.kind === "parameter") {
    const parent = bySymbol.get(scope.symbol);
    if (parent && (parent.span.start > scope.span.start || scope.span.end > parent.span.end)) {
      fail("INVALID_SCOPE_INVENTORY", "A parameter is outside its exact symbol's span.");
    }
  }
  const declarations: MemdevIntentDeclaration[] = [];
  const annotationIds = new Set<string>();
  for (const item of input.extraction.declarations) {
    const declaration = validateContract(`${intent}Declaration`, item);
    const origin = declaration.origin;
    if (origin.kind !== "annotation" || extraction.state !== "supported"
        || origin.adapter.name !== extraction.adapter.name || origin.adapter.version !== extraction.adapter.version) {
      fail("ANNOTATION_ADAPTER_MISMATCH", "Only declarations from the current extraction adapter may be supplied.");
    }
    const scope = declaration.scope.kind === "file" ? undefined : byScope.get(key(declaration.scope));
    if (!scope || declaration.scope.kind === "file" || scope.span.start !== declaration.scope.span.start || scope.span.end !== declaration.scope.span.end) {
      fail("ANNOTATION_SCOPE_MISMATCH", "Annotation scope is absent from or inconsistent with the adapter inventory.");
    }
    annotationIds.add(declaration.id);
    declarations.push(declaration);
  }
  const diagnostics: MemdevCommonDiagnostic[] = [];
  const diagnosticIds = new Set<string>();
  function addDiagnostic(diagnostic: MemdevCommonDiagnostic): void {
    if (diagnosticIds.has(diagnostic.id)) fail("INVALID_DIAGNOSTIC", "Duplicate normalization diagnostic IDs.");
    diagnosticIds.add(diagnostic.id);
    diagnostics.push(diagnostic);
  }
  for (const item of input.extraction.diagnostics) {
    const diagnostic = validateContract(`${common}Diagnostic`, item), location = diagnostic.location;
    if (!location || location.uri !== source.uri || location.sha256 !== source.sha256
        || !location.span || location.selector !== undefined || location.span.end > source.utf16_length
        || diagnostic.declaration_ids?.some(id => !annotationIds.has(id))) {
      fail("INVALID_DIAGNOSTIC", "Adapter diagnostics must refer to the captured source and existing annotations.");
    }
    addDiagnostic(diagnostic);
  }
  if (extraction.state === "parse_error" && !diagnostics.some(item => item.code === "SOURCE_PARSE_ERROR")) {
    fail("INVALID_DIAGNOSTIC", "A parse error requires a current SOURCE_PARSE_ERROR diagnostic.");
  }
  // Validate all annotation IDs, revisions, origins and bounds before any I/O.
  mergeIntent({ source, manifest: configuration.manifest.revision, scope: { kind: "file" }, declarations });
  const matched = await matchSourceBindings(configuration, source.uri);
  if (matched.canonical_source_uri === configuration.manifest.revision.uri) {
    throw new IntentInputError("SOURCE_MANIFEST_COLLISION", "Source and manifest resolve to the same canonical file.");
  }
  for (const item of matched.diagnostics) addDiagnostic(validateContract(`${common}Diagnostic`, item));
  for (const resolved of matched.bindings) {
    const { binding } = resolved;
    let scope: MemdevCommonScope = { kind: "file" };
    let problem: { code: string; message: string } | undefined;
    if (binding.source.symbol !== undefined) {
      if (binding.source.language !== source.language) {
        problem = { code: "BINDING_LANGUAGE_MISMATCH", message: "Manifest symbol language differs from the captured source language." };
      } else if (extraction.state !== "supported") {
        problem = { code: "BINDING_SYMBOL_UNAVAILABLE", message: "Symbol binding requires a successful current language extraction." };
      } else {
        const symbol = bySymbol.get(binding.source.symbol);
        if (!symbol) problem = { code: "BINDING_SYMBOL_NOT_FOUND", message: "The exact lexical symbol is absent from the captured adapter inventory." };
        else scope = symbol;
      }
    }
    if (problem) {
      const id = createHash("sha256").update(JSON.stringify([
        configuration.manifest.revision.uri, configuration.manifest.revision.sha256,
        source.uri, source.sha256, binding.id, problem.code,
      ])).digest("hex");
      addDiagnostic({ id: `manifest-symbol:${id}`, ...problem, severity: "warning", location: resolved.location });
    } else {
      declarations.push(validateContract(`${intent}Declaration`, {
        id: `manifest:${binding.id}`, scope, intent: binding.intent,
        origin: { kind: "manifest", binding_id: binding.id, location: resolved.location },
      }));
    }
  }
  // Catch adapter IDs colliding with manifest IDs and validate the final complete
  // collection. Conflicts are evaluated later for each requested scope by mergeIntent.
  mergeIntent({ source, manifest: configuration.manifest.revision, scope: { kind: "file" }, declarations });
  declarations.sort((a, b) => rank[a.scope.kind] - rank[b.scope.kind] || textOrder(a.id, b.id));
  scopes.sort((a, b) => a.span.start - b.span.start || a.span.end - b.span.end
    || rank[a.kind] - rank[b.kind] || textOrder(a.symbol, b.symbol)
    || textOrder(a.kind === "parameter" ? a.parameter : "", b.kind === "parameter" ? b.parameter : ""));
  return freeze({
    workspace_uri: configuration.workspace_uri, manifest: configuration.manifest.revision,
    source, canonical_source_uri: matched.canonical_source_uri, extraction, scopes, declarations, diagnostics,
  });
}
