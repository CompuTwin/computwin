import { createHash } from "node:crypto";
import { developmentContractBase,
  encodeJson, parseJson, validateContract,
  type MemdevCommonDiagnostic, type MemdevIntentDeclaration, type RtCommonDiagnostic,
  type RtCommonDiagnosticLocation, type RtCommonSourceReference, type RtValidateResponse,
} from "@memdev/contracts";
import type { DeepReadonly } from "@memdev/core";

type FindingLocation = {
  uri: string;
  sha256: string;
  span?: NonNullable<RtCommonDiagnosticLocation["span"]>;
  selector?: RtCommonSourceReference["selector"];
};

export interface DiagnosticFinding {
  readonly id: string; readonly code: string; readonly message: string;
  readonly severity: "error" | "warning" | "info";
  readonly locations: readonly DeepReadonly<FindingLocation>[];
  readonly details?: readonly string[];
}
export interface DiagnosticDocument { readonly uri: string; readonly text: string }
export interface DiagnosticPosition { readonly line: number; readonly character: number }
export interface DiagnosticRange { readonly start: DiagnosticPosition; readonly end: DiagnosticPosition }
export interface DiagnosticTarget { readonly uri: string; readonly range: DiagnosticRange }
export interface ProjectedDiagnostic extends DiagnosticTarget {
  readonly id: string; readonly code: string; readonly message: string;
  readonly severity: DiagnosticFinding["severity"];
  readonly related: readonly (DiagnosticTarget & { readonly message: string })[];
}
export interface DiagnosticProjection {
  readonly reportUri: string; readonly report: string; readonly diagnostics: readonly ProjectedDiagnostic[];
}
export interface DiagnosticProjectionLimits {
  maxFindings: number; maxDocuments: number; maxDocumentBytes: number; maxSourceBytes: number; maxReportBytes: number;
}
export class DiagnosticProjectionError extends Error {
  constructor(public readonly code: "CAPACITY" | "INVALID_INPUT" | "UNAVAILABLE", message: string) { super(message); this.name = "DiagnosticProjectionError"; }
}
const app = "https://computwin.invalid/contracts/memdev/v1/", native = developmentContractBase;
const sha = (text: string): string => `sha256:${createHash("sha256").update(text, "utf8").digest("hex")}`;
const freeze = <T>(value: T): DeepReadonly<T> => {
  if (value !== null && typeof value === "object") { for (const child of Object.values(value)) freeze(child); Object.freeze(value); }
  return value as DeepReadonly<T>;
};
const uniqueLocations = (locations: readonly DeepReadonly<FindingLocation>[]): readonly DeepReadonly<FindingLocation>[] => {
  const byKey = new Map<string, DeepReadonly<FindingLocation>>();
  for (const input of locations) {
    const checked = typeof input.selector?.index === "string"
      ? validateContract(`${native}common.schema.json#/$defs/SourceReference`, input)
      : validateContract(`${native}common.schema.json#/$defs/DiagnosticLocation`, input);
    if (typeof checked.uri !== "string") throw new DiagnosticProjectionError("INVALID_INPUT", "Diagnostic source has no file URI.");
    // Only contracted location fields participate; additive fields are not navigation instructions.
    const value = { uri: checked.uri, sha256: checked.sha256,
      ...(checked.span ? { span: { unit: checked.span.unit, start: checked.span.start, end: checked.span.end } } : {}),
      ...(checked.selector ? { selector: { collection: checked.selector.collection, index: checked.selector.index,
        ...(typeof checked.selector.path === "string" ? { path: checked.selector.path } : {}) } } : {}) };
    byKey.set(encodeJson(value), value);
  }
  return [...byKey.values()];
};

/** Preserve every available declaration origin for conflicts and role diagnostics. */
export function bindingDiagnosticFindings(diagnostics: readonly DeepReadonly<MemdevCommonDiagnostic>[],
  declarations: readonly DeepReadonly<MemdevIntentDeclaration>[] = []): readonly DeepReadonly<DiagnosticFinding>[] {
  const origins = new Map<string, MemdevIntentDeclaration["origin"]["location"]>();
  for (const input of declarations) {
    const declaration = validateContract(`${app}intent.schema.json#/$defs/Declaration`, input);
    if (origins.has(declaration.id)) throw new DiagnosticProjectionError("INVALID_INPUT", "Duplicate diagnostic declaration identity.");
    origins.set(declaration.id, declaration.origin.location);
  }
  return freeze(diagnostics.map(input => {
    const diagnostic = validateContract(`${app}common.schema.json#/$defs/Diagnostic`, input);
    const locations = diagnostic.location ? [diagnostic.location] : [];
    for (const id of diagnostic.declaration_ids ?? []) {
      const location = origins.get(id);
      if (!location) throw new DiagnosticProjectionError("INVALID_INPUT", "A diagnostic names an unavailable declaration.");
      locations.push(location);
    }
    return { id: diagnostic.id, code: diagnostic.code, message: diagnostic.message, severity: diagnostic.severity,
      locations: uniqueLocations(locations), details: diagnostic.field ? [`Intent field: ${diagnostic.field}`] : [] };
  }));
}

export function nativeDiagnosticFindings(diagnostics: readonly DeepReadonly<RtCommonDiagnostic>[]): readonly DeepReadonly<DiagnosticFinding>[] {
  return freeze(diagnostics.map(input => {
    const diagnostic = validateContract(`${native}common.schema.json#/$defs/Diagnostic`, input);
    const locations = uniqueLocations(diagnostic.source ? [diagnostic.source] : []);
    return { id: `native-diagnostic:${sha(encodeJson([diagnostic.code, diagnostic.severity, diagnostic.message, locations])).slice(7)}`,
      code: diagnostic.code, message: diagnostic.message, severity: diagnostic.severity, locations };
  }));
}

/** This maps one validated page; it does not establish complete traversal or freshness. */
export function validationDiagnosticFindings(input: DeepReadonly<RtValidateResponse>): readonly DeepReadonly<DiagnosticFinding>[] {
  const reply = validateContract(`${native}validate.response.schema.json`, input, { maxBytes: Buffer.byteLength(encodeJson(input)) });
  if (reply.status !== "ok" || reply.verdict === "unsupported") throw new DiagnosticProjectionError("UNAVAILABLE", "Native validation is unavailable; do not display this as an empty successful check.");
  return freeze(reply.items.filter(item => !item.passed).map(item => ({
    id: `native-finding:${sha(encodeJson([reply.snapshot.session_id, reply.snapshot.snapshot_id, reply.snapshot.fingerprint, item.sequence])).slice(7)}`,
    code: item.check_name, severity: item.severity, message: item.message,
    // Location-free materialized references name no file to navigate to.
    locations: uniqueLocations(item.source_refs.filter((ref): ref is typeof ref & { uri: string } => typeof ref.uri === "string")), details: [`Stage: ${item.stage}`, `Occurrences: ${item.occurrences}`],
  })));
}

interface CapturedDocument { uri: string; hash: string; text: string; starts: number[]; ends: number[] }
function capture(document: DiagnosticDocument): CapturedDocument {
  const uri = validateContract(`${app}common.schema.json#/$defs/FileUri`, document.uri), text = document.text;
  if (typeof text !== "string") throw new DiagnosticProjectionError("INVALID_INPUT", "Diagnostic source text must be a string.");
  if (Buffer.from(text, "utf8").toString("utf8") !== text) throw new DiagnosticProjectionError("INVALID_INPUT", "Diagnostic source text has no lossless UTF-8 identity.");
  const starts = [0], ends: number[] = [];
  for (const match of text.matchAll(/\r\n|\r|\n/g)) { ends.push(match.index); starts.push(match.index + match[0].length); }
  ends.push(text.length);
  return { uri, text, hash: sha(text), starts, ends };
}
function position(document: CapturedDocument, offset: number): DiagnosticPosition | undefined {
  if (offset > document.text.length) return;
  let low = 0, high = document.starts.length;
  while (low + 1 < high) { const mid = Math.floor((low + high) / 2); if (document.starts[mid]! <= offset) low = mid; else high = mid; }
  // An offset between CR and LF has no distinct editor position. Do not clamp it.
  if (offset > document.ends[low]!) return;
  return { line: low, character: offset - document.starts[low]! };
}

/** Pure projection of a captured batch. The controller must establish current
 * source/model identity and allowed-root policy before publishing these DTOs.
 * Missing text, changed hashes and unusable spans only acquire report ranges.
 */
export function projectDiagnostics(input: { reportUri: string; caption: string; findings: readonly DeepReadonly<DiagnosticFinding>[];
  documents?: readonly DiagnosticDocument[] }, requested: Partial<DiagnosticProjectionLimits> = {}): DeepReadonly<DiagnosticProjection> {
  const defaults: DiagnosticProjectionLimits = { maxFindings: 512, maxDocuments: 128, maxDocumentBytes: 1048576, maxSourceBytes: 4194304, maxReportBytes: 262144 };
  const checkedLimits = parseJson(encodeJson(requested)).value as Partial<DiagnosticProjectionLimits>;
  if (!checkedLimits || typeof checkedLimits !== "object" || Array.isArray(checkedLimits)) throw new TypeError("Diagnostic projection limits must be an object.");
  for (const [key, value] of Object.entries(checkedLimits)) if (!Object.hasOwn(defaults, key) || !Number.isSafeInteger(value)
    || value < 1) throw new TypeError("Invalid diagnostic projection limit.");
  const limits = { ...defaults, ...checkedLimits };
  const reportUri = new URL(input.reportUri);
  if (reportUri.protocol !== "memdev-diagnostics:" || reportUri.href !== input.reportUri || reportUri.search || reportUri.hash
    || input.reportUri.length > 4096) throw new DiagnosticProjectionError("INVALID_INPUT", "Use an owned CompuTwin diagnostics report URI.");
  const caption = validateContract(`${app}common.schema.json#/$defs/Identifier`, input.caption);
  if (!Array.isArray(input.findings)) throw new DiagnosticProjectionError("INVALID_INPUT", "Diagnostic findings must be an array.");
  const documents = input.documents ?? [];
  if (!Array.isArray(documents)) throw new DiagnosticProjectionError("INVALID_INPUT", "Diagnostic documents must be an array.");
  const captured = new Map<string, CapturedDocument>(); let sourceBytes = 0;
  for (const document of documents) {
    const value = capture(document); sourceBytes += Buffer.byteLength(value.text);
    if (captured.has(value.uri)) throw new DiagnosticProjectionError("INVALID_INPUT", "Only one captured buffer per source URI is allowed.");
    captured.set(value.uri, value);
  }
  const findings = new Map<string, DiagnosticFinding>();
  for (const inputFinding of input.findings) {
    const checked = validateContract(`${app}common.schema.json#/$defs/Diagnostic`, inputFinding);
    if (inputFinding.details !== undefined && !Array.isArray(inputFinding.details)) throw new DiagnosticProjectionError("INVALID_INPUT", "Diagnostic details must be an array.");
    if (!Array.isArray(inputFinding.locations)) throw new DiagnosticProjectionError("INVALID_INPUT", "Diagnostic locations must be an array.");
    const value: DiagnosticFinding = { id: checked.id, code: checked.code, severity: checked.severity, message: checked.message,
      locations: uniqueLocations(inputFinding.locations), details: (inputFinding.details ?? []).map((value: unknown) => validateContract(`${app}common.schema.json#/$defs/Identifier`, value)) };
    const previous = findings.get(value.id);
    if (previous && encodeJson(previous) !== encodeJson(value)) throw new DiagnosticProjectionError("INVALID_INPUT", "Conflicting diagnostics share an identity.");
    findings.set(value.id, value);
  }
  const lines = ["CompuTwin diagnostics", JSON.stringify(caption), "", "Locations refer to captured revisions. Unlocated findings point to this report.", ""];
  const diagnostics: ProjectedDiagnostic[] = [];
  let bytes = Buffer.byteLength(lines.join("\n") + "\n");
  const append = (line: string): void => {
    bytes += Buffer.byteLength(line) + 1;
    lines.push(line);
  };
  for (const finding of findings.values()) {
    const line = lines.length, summary = `[${finding.severity}] ${JSON.stringify(finding.code)}: ${JSON.stringify(finding.message)}`;
    append(summary);
    const reportTarget = { uri: input.reportUri, range: { start: { line, character: 0 }, end: { line, character: summary.length } } };
    const targets: DiagnosticTarget[] = [];
    for (const location of finding.locations) {
      append(`  Source: ${JSON.stringify(location.uri)}`); append(`  Revision: ${location.sha256}`);
      if (location.selector) append(`  Selector: ${JSON.stringify(location.selector.collection)}[${JSON.stringify(location.selector.index)}]${typeof location.selector.path === "string" ? ` at ${JSON.stringify(location.selector.path)}` : ""}`);
      if (location.span) append(`  UTF-16 span: [${location.span.start}, ${location.span.end})`);
      const document = captured.get(location.uri);
      const start = document && location.span ? position(document, location.span.start) : undefined;
      const end = document && location.span ? position(document, location.span.end) : undefined;
      if (document && document.hash === location.sha256 && start && end) targets.push({ uri: location.uri, range: { start, end } });
      else append(!location.span ? "  Source range unavailable: only a record selector is supplied."
        : !document ? "  Source range unavailable: no verified displayed text is supplied."
        : document.hash !== location.sha256 ? "  Source range unavailable: displayed text differs from the finding revision."
        : "  Source range unavailable: span is out of bounds or splits a CRLF line ending.");
    }
    if (!finding.locations.length) append("  Source range unavailable: the finding supplies no source location.");
    for (const detail of finding.details ?? []) append(`  ${JSON.stringify(detail)}`);
    const primary = targets[0] ?? reportTarget;
    diagnostics.push({ ...primary, id: finding.id, code: finding.code, severity: finding.severity, message: finding.message,
      related: [...targets.slice(1).map(target => ({ ...target, message: "Another declared source for this finding." })),
        ...(targets.length ? [{ ...reportTarget, message: "Captured finding details and source selectors." }] : [])] });
    append("");
  }
  return freeze({ reportUri: input.reportUri, report: lines.join("\n") + "\n", diagnostics });
}
