import { createHash } from "node:crypto";
import {
  validateContract,
  type MemdevCommonDiagnostic, type MemdevCommonDocument, type MemdevCommonIntentField,
  type MemdevCommonIntentInput, type MemdevCommonRevision, type MemdevCommonScope,
  type MemdevIntentDeclaration,
} from "@memdev/contracts";

export type DeepReadonly<T> = T extends object ? { readonly [P in keyof T]: DeepReadonly<T[P]> } : T;

export interface MergeIntentInput {
  /** Captured by the caller; this pure function does not read or rehash files. */
  source: DeepReadonly<MemdevCommonDocument>;
  manifest: DeepReadonly<MemdevCommonRevision>;
  scope: DeepReadonly<MemdevCommonScope>;
  /** All declarations for this source revision, including unrelated scopes. */
  declarations: readonly DeepReadonly<MemdevIntentDeclaration>[];
}

/** Intent only. Native role bindings must be supplied before publishing a ScopeContext. */
export type MergedIntent = DeepReadonly<{
  source: MemdevCommonDocument;
  manifest: MemdevCommonRevision;
  scope: MemdevCommonScope;
  declarations: MemdevIntentDeclaration[];
  effective: MemdevCommonIntentInput;
  field_sources: Partial<Record<MemdevCommonIntentField, [string, ...string[]]>>;
  diagnostics: MemdevCommonDiagnostic[];
}>;

export type IntentInputErrorCode =
  | "INVALID_DECLARATIONS" | "DUPLICATE_DECLARATION_ID" | "REVISION_MISMATCH"
  | "SOURCE_MANIFEST_COLLISION" | "SPAN_OUT_OF_BOUNDS" | "SCOPE_MISMATCH";

/** Invalid producer input is distinct from a valid, diagnosable intent conflict. */
export class IntentInputError extends Error {
  constructor(public readonly code: IntentInputErrorCode, message: string) {
    super(message);
    this.name = "IntentInputError";
  }
}

const common = "https://computwin.invalid/contracts/memdev/v1/common.schema.json#/$defs/";
const declarationSchema = "https://computwin.invalid/contracts/memdev/v1/intent.schema.json#/$defs/Declaration";
const fields = ["target_role", "memory_role", "access", "objective"] as const;
const specificity = { file: 0, symbol: 1, parameter: 2 } as const;

function freeze<T>(value: T): DeepReadonly<T> {
  if (value !== null && typeof value === "object") {
    for (const child of Object.values(value)) freeze(child);
    Object.freeze(value);
  }
  return value as DeepReadonly<T>;
}

function identity(scope: MemdevCommonScope): string {
  switch (scope.kind) {
    case "file": return JSON.stringify(["file"]);
    case "symbol": return JSON.stringify(["symbol", scope.symbol]);
    case "parameter": return JSON.stringify(["parameter", scope.symbol, scope.parameter]);
  }
}

function withinDocument(scope: MemdevCommonScope, length: number): void {
  if (scope.kind !== "file" && scope.span.end > length) {
    throw new IntentInputError("SPAN_OUT_OF_BOUNDS", "Scope exceeds the captured source's UTF-16 length.");
  }
}

function sameRevision(actual: MemdevCommonRevision, expected: MemdevCommonRevision): void {
  if (actual.uri !== expected.uri || actual.sha256 !== expected.sha256) {
    throw new IntentInputError("REVISION_MISMATCH", "Declaration location differs from its captured source or manifest revision.");
  }
}

function applies(declaration: MemdevIntentDeclaration, scope: MemdevCommonScope): boolean {
  const parent = declaration.scope;
  if (parent.kind === "file") return true;
  if (scope.kind === "file" || parent.symbol !== scope.symbol) return false;
  return parent.kind === "symbol" || (scope.kind === "parameter" && parent.parameter === scope.parameter);
}

/**
 * Merge known v1 fields independently, retaining every winning declaration.
 * Shapes are validated and copied before use; all origins must refer to these
 * exact revisions. Filesystem freshness and extraction completeness are caller
 * responsibilities. No parser, profile cache, machine service or VS Code API is used.
 */
export function mergeIntent(input: MergeIntentInput): MergedIntent {
  const source = validateContract(`${common}Document`, input.source);
  const manifest = validateContract(`${common}Revision`, input.manifest);
  const scope = validateContract(`${common}Scope`, input.scope);
  if (source.uri === manifest.uri) {
    throw new IntentInputError("SOURCE_MANIFEST_COLLISION", "Source and manifest must be different files.");
  }
  if (!Array.isArray(input.declarations)) {
    throw new IntentInputError("INVALID_DECLARATIONS", "Declarations must be an array.");
  }
  const declarations: MemdevIntentDeclaration[] = [];
  const ids = new Set<string>();
  const scopes = new Map<string, MemdevCommonScope>();
  function recordScope(item: MemdevCommonScope): void {
    withinDocument(item, source.utf16_length);
    const key = identity(item), previous = scopes.get(key);
    if (previous && previous.kind !== "file" && item.kind !== "file" &&
        (previous.span.start !== item.span.start || previous.span.end !== item.span.end)) {
      throw new IntentInputError("SCOPE_MISMATCH", "One lexical scope identity has conflicting source spans.");
    }
    scopes.set(key, item);
  }
  recordScope(scope);
  for (const item of input.declarations) {
    const declaration = validateContract(declarationSchema, item);
    if (ids.has(declaration.id)) {
      throw new IntentInputError("DUPLICATE_DECLARATION_ID", "Declaration IDs must be unique within the source revision.");
    }
    ids.add(declaration.id);
    recordScope(declaration.scope);
    const { origin } = declaration;
    sameRevision(origin.location, origin.kind === "annotation" ? source : manifest);
    if (origin.kind === "annotation" && origin.location.span!.end > source.utf16_length) {
      throw new IntentInputError("SPAN_OUT_OF_BOUNDS", "Annotation location exceeds the captured source's UTF-16 length.");
    }
    declarations.push(declaration);
  }
  // Check even non-selected scopes: malformed extraction cannot silently lose
  // a symbol default by placing its parameter outside the symbol's span.
  for (const item of scopes.values()) {
    if (item.kind !== "parameter") continue;
    const parent = scopes.get(JSON.stringify(["symbol", item.symbol]));
    if (parent?.kind === "symbol" &&
        (parent.span.start > item.span.start || item.span.end > parent.span.end)) {
      throw new IntentInputError("SCOPE_MISMATCH", "Parameter span is outside its lexical symbol's span.");
    }
  }
  const applicable = declarations.filter(item => applies(item, scope));
  applicable.sort((a, b) => specificity[a.scope.kind] - specificity[b.scope.kind]
    || Buffer.compare(Buffer.from(a.id, "utf8"), Buffer.from(b.id, "utf8"))
    || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
  const effective: MemdevCommonIntentInput = {};
  const field_sources: Partial<Record<MemdevCommonIntentField, [string, ...string[]]>> = {};
  const diagnostics: MemdevCommonDiagnostic[] = [];
  function mergeField<F extends MemdevCommonIntentField>(field: F): void {
    let rank = -1;
    let winners: MemdevIntentDeclaration[] = [];
    for (const item of applicable) {
      if (!Object.hasOwn(item.intent, field)) continue;
      const next = specificity[item.scope.kind];
      if (next > rank) { rank = next; winners = []; }
      winners.push(item);
    }
    const first = winners[0];
    if (!first) return;
    const winningIds: [string, ...string[]] = [first.id, ...winners.slice(1).map(item => item.id)];
    if (winners.some(item => item.intent[field] !== first.intent[field])) {
      const key = JSON.stringify([source.uri, source.sha256, manifest.uri, manifest.sha256, identity(scope), field, winningIds]);
      diagnostics.push({
        id: `intent-conflict:${createHash("sha256").update(key).digest("hex")}`,
        code: "INTENT_CONFLICT", severity: "error",
        message: `Conflicting ${field} values at ${first.scope.kind} specificity.`,
        field, declaration_ids: winningIds,
      });
      return;
    }
    effective[field] = first.intent[field]!;
    field_sources[field] = winningIds;
  }
  for (const field of fields) mergeField(field);
  return freeze({ source, manifest, scope, declarations: applicable, effective, field_sources, diagnostics });
}
