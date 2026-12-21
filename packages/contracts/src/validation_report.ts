/**
 * Strict decoder for the lossless validation-report wire contract
 * (`computwin.validation-report/v1`).
 *
 * Every Rust `u64` count, sequence and group identity arrives as a canonical
 * decimal string and is decoded to `bigint`; no field is ever read through an
 * IEEE-754 `number`. The checks mirror `fabric_validate::report_wire` in the
 * same order, and both implementations run the shared corpus in
 * `contracts/validation-report/v1/fixtures/cases.json`.
 * `passed` is the run's one verdict: `checks_passed` (no Error findings), the
 * authority policy and any warning denial all hold.
 * Exactly one schema identity is accepted; any other is rejected with the common
 * `unsupported validation report format` message.
 */
import { ContractError } from "./errors.js";
import { unsupportedFormat } from "./format_id.js";
import { parseJson, type JsonLimits } from "./json.js";

export const VALIDATION_REPORT_WIRE_SCHEMA = "computwin.validation-report/v1";
export const U64_MAX = (1n << 64n) - 1n;

export type ValidationSeverity = "error" | "warning" | "info";
export type FindingGroupEvidence =
  | { kind: "under_subscribed"; source: "exact_switch_ordinal"; parameters: "reconstructed_per_instance" }
  | { kind: "cable_length_exceeded"; source: "exact_connection_ordinal" | "exact_connector_ordinal" };

export interface ValidationReportSummary {
  total: bigint; passed: bigint; failed_errors: bigint; failed_warnings: bigint;
  failed_informational: bigint; grouped_findings: bigint; owned_findings: bigint;
}
export interface FindingCategory { check_name: string; severity: ValidationSeverity; count: bigint; first_sequence: bigint }
export interface FindingGroup {
  group_id: bigint; check_name: string; severity: ValidationSeverity; count: bigint;
  first_sequence: bigint; evidence: FindingGroupEvidence;
}
export type AuthorityPolicy = "diagnostic_review" | "require_checked";
export type EvidenceLevel = "checked" | "diagnostic_only" | "unchecked" | "unclassified";
export const authorityPolicies = ["diagnostic_review", "require_checked"] as const satisfies readonly AuthorityPolicy[];
export const evidenceLevels = ["checked", "diagnostic_only", "unchecked", "unclassified"] as const satisfies readonly EvidenceLevel[];

/** The acceptance table: diagnostic review accepts any evidence; require-checked only checked evidence. */
export function policyAccepts(policy: AuthorityPolicy, evidenceLevel: EvidenceLevel): boolean {
  return policy === "diagnostic_review" || evidenceLevel === "checked";
}

export interface ValidationAuthority { policy: AuthorityPolicy; evidence_level: EvidenceLevel; policy_satisfied: boolean }
export interface DeniedWarning { check_name: string; count: bigint }
export interface WarningDenial { denied_check_names: string[]; violations: DeniedWarning[]; policy_satisfied: boolean }

/** The exact ledger of a report. */
interface ValidationLedger {
  passed: boolean;
  duration_ms: bigint;
  summary: ValidationReportSummary;
  display_filter: string[] | null;
  omitted_findings: bigint;
  finding_categories: FindingCategory[];
  finding_groups: FindingGroup[];
}
export interface ValidationReport extends ValidationLedger {
  schema: typeof VALIDATION_REPORT_WIRE_SCHEMA;
  /** The one verdict: checks_passed, the authority policy and any warning denial all hold. */
  passed: boolean;
  /** No Error findings. */
  checks_passed: boolean;
  authority: ValidationAuthority;
  /** `null` when no warning was denied. */
  warning_denial: WarningDenial | null;
}

/** Field sets checked against `report.schema.json` by the contract test. */
export const validationReportFields = {
  report: [
    "schema", "passed", "checks_passed", "authority", "warning_denial", "duration_ms", "summary", "display_filter",
    "omitted_findings", "finding_categories", "finding_groups",
  ],
  authority: ["policy", "evidence_level", "policy_satisfied"],
  warningDenial: ["denied_check_names", "violations", "policy_satisfied"],
  deniedWarning: ["check_name", "count"],
  summary: ["total", "passed", "failed_errors", "failed_warnings", "failed_informational", "grouped_findings", "owned_findings"],
  category: ["check_name", "severity", "count", "first_sequence"],
  group: ["group_id", "check_name", "severity", "count", "first_sequence", "evidence"],
  evidence: {
    under_subscribed: ["kind", "source", "parameters"],
    cable_length_exceeded: ["kind", "source"],
  },
} as const;

/** Bound check identity and severity for each evidence kind. */
export const evidenceBinding = {
  under_subscribed: ["verify.OversubRatio", "info"],
  cable_length_exceeded: ["verify.CableLengthFeasibility", "warning"],
} as const satisfies Record<FindingGroupEvidence["kind"], readonly [string, ValidationSeverity]>;

export type ValidationReportErrorCode =
  | "structure" | "u64" | "unknown_schema" | "summary_classification" | "summary_representation"
  | "verdict" | "checks_verdict" | "authority" | "warning_denial" | "omitted" | "empty_category" | "duplicate_category" | "category_sequence"
  | "category_severity_total" | "empty_group" | "duplicate_group" | "group_sequence" | "group_total"
  | "evidence_binding" | "group_category";

export class ValidationReportWireError extends Error {
  constructor(public readonly code: ValidationReportErrorCode, detail: string) {
    // An unknown schema is the common unsupported-format message, with no code prefix.
    super(code === "unknown_schema" ? detail : `${code}: ${detail}`);
    this.name = "ValidationReportWireError";
  }
}

const fail = (code: ValidationReportErrorCode, detail: string): never => {
  throw new ValidationReportWireError(code, detail);
};

const failUnknownSchema = (found: unknown): never =>
  fail("unknown_schema", unsupportedFormat("validation report", found, VALIDATION_REPORT_WIRE_SCHEMA));

const CANONICAL_U64 = /^(?:0|[1-9][0-9]{0,19})$/;

/** Decode one canonical u64 decimal string, rejecting every lossy spelling. */
export function decodeU64(value: unknown, path = ""): bigint {
  if (typeof value !== "string") return fail("u64", `${path} is not a canonical u64 decimal string`);
  if (!CANONICAL_U64.test(value)) return fail("u64", `${path} is not canonical: ${JSON.stringify(value)}`);
  const decoded = BigInt(value);
  if (decoded > U64_MAX) return fail("u64", `${path} exceeds u64::MAX`);
  return decoded;
}

/** Encode an exact u64 for the wire. */
export function encodeU64(value: bigint): string {
  if (value < 0n || value > U64_MAX) throw new RangeError("value is outside the u64 domain");
  return value.toString(10);
}

type Json = Record<string, unknown>;

function record(value: unknown, path: string, fields: readonly string[]): Json {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return fail("structure", `${path} is not an object`);
  const object = value as Json;
  for (const key of Object.keys(object)) {
    if (!fields.includes(key)) fail("structure", `unknown field ${path}/${key}`);
  }
  for (const key of fields) {
    if (!Object.hasOwn(object, key)) fail("structure", `missing field ${path}/${key}`);
  }
  return object;
}

function text(value: unknown, path: string): string {
  return typeof value === "string" ? value : fail("structure", `${path} is not a string`);
}

function array(value: unknown, path: string): unknown[] {
  return Array.isArray(value) ? value : fail("structure", `${path} is not an array`);
}

function severity(value: unknown, path: string): ValidationSeverity {
  return value === "error" || value === "warning" || value === "info" ? value : fail("structure", `${path} is not a severity`);
}

function evidence(value: unknown, path: string): FindingGroupEvidence {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return fail("structure", `${path} is not an object`);
  const kind = (value as Json).kind;
  if (kind === "under_subscribed") {
    const object = record(value, path, validationReportFields.evidence.under_subscribed);
    if (object.source !== "exact_switch_ordinal") fail("structure", `${path}/source is not exact_switch_ordinal`);
    if (object.parameters !== "reconstructed_per_instance") fail("structure", `${path}/parameters is invalid`);
    return { kind, source: "exact_switch_ordinal", parameters: "reconstructed_per_instance" };
  }
  if (kind === "cable_length_exceeded") {
    const object = record(value, path, validationReportFields.evidence.cable_length_exceeded);
    const source = object.source;
    if (source !== "exact_connection_ordinal" && source !== "exact_connector_ordinal") {
      return fail("structure", `${path}/source is not a cable-length ordinal domain`);
    }
    return { kind, source };
  }
  return fail("structure", `${path}/kind is not a known evidence tag`);
}

const rank = (value: ValidationSeverity): 0 | 1 | 2 => (value === "error" ? 0 : value === "warning" ? 1 : 2);

function boolean(value: unknown, path: string): boolean {
  return typeof value === "boolean" ? value : fail("structure", `${path} is not a boolean`);
}

function authority(value: unknown): ValidationAuthority {
  const object = record(value, "/authority", validationReportFields.authority);
  const policy = object.policy;
  if (!authorityPolicies.includes(policy as AuthorityPolicy)) fail("structure", "/authority/policy is not a known policy");
  const evidenceLevel = object.evidence_level;
  if (!evidenceLevels.includes(evidenceLevel as EvidenceLevel)) fail("structure", "/authority/evidence_level is not a known level");
  return {
    policy: policy as AuthorityPolicy,
    evidence_level: evidenceLevel as EvidenceLevel,
    policy_satisfied: boolean(object.policy_satisfied, "/authority/policy_satisfied"),
  };
}

function warningDenial(value: unknown): WarningDenial | null {
  if (value === null) return null;
  const object = record(value, "/warning_denial", validationReportFields.warningDenial);
  const names = array(object.denied_check_names, "/warning_denial/denied_check_names")
    .map((item, i) => text(item, `/warning_denial/denied_check_names/${i}`));
  const violations = array(object.violations, "/warning_denial/violations").map((item, i) => {
    const path = `/warning_denial/violations/${i}`;
    const violation = record(item, path, validationReportFields.deniedWarning);
    return { check_name: text(violation.check_name, `${path}/check_name`), count: decodeU64(violation.count, `${path}/count`) };
  });
  return {
    denied_check_names: names,
    violations,
    policy_satisfied: boolean(object.policy_satisfied, "/warning_denial/policy_satisfied"),
  };
}

/** Structural decode of the ledger fields, matching serde's strict derive. */
function ledger(report: Json): ValidationLedger {
  if (typeof report.passed !== "boolean") fail("structure", "/passed is not a boolean");
  const duration = decodeU64(report.duration_ms, "/duration_ms");
  const rawSummary = record(report.summary, "/summary", validationReportFields.summary);
  const summary = Object.fromEntries(
    validationReportFields.summary.map(key => [key, decodeU64(rawSummary[key], `/summary/${key}`)]),
  ) as unknown as ValidationReportSummary;
  let displayFilter: string[] | null = null;
  if (report.display_filter !== null) {
    displayFilter = array(report.display_filter, "/display_filter").map((item, i) => text(item, `/display_filter/${i}`));
  }
  const omitted = decodeU64(report.omitted_findings, "/omitted_findings");
  const categories = array(report.finding_categories, "/finding_categories").map((item, i) => {
    const path = `/finding_categories/${i}`;
    const c = record(item, path, validationReportFields.category);
    return {
      check_name: text(c.check_name, `${path}/check_name`),
      severity: severity(c.severity, `${path}/severity`),
      count: decodeU64(c.count, `${path}/count`),
      first_sequence: decodeU64(c.first_sequence, `${path}/first_sequence`),
    };
  });
  const groups = array(report.finding_groups, "/finding_groups").map((item, i) => {
    const path = `/finding_groups/${i}`;
    const g = record(item, path, validationReportFields.group);
    return {
      group_id: decodeU64(g.group_id, `${path}/group_id`),
      check_name: text(g.check_name, `${path}/check_name`),
      severity: severity(g.severity, `${path}/severity`),
      count: decodeU64(g.count, `${path}/count`),
      first_sequence: decodeU64(g.first_sequence, `${path}/first_sequence`),
      evidence: evidence(g.evidence, `${path}/evidence`),
    };
  });
  return {
    passed: report.passed as boolean,
    duration_ms: duration,
    summary,
    display_filter: displayFilter,
    omitted_findings: omitted,
    finding_categories: categories,
    finding_groups: groups,
  };
}

/** Structural decode of a current report in field order. */
function structure(value: unknown): ValidationReport {
  // A document with another identity is named as such, whatever its fields.
  if (typeof value === "object" && value !== null && !Array.isArray(value)) {
    const schema = (value as Json).schema;
    if (typeof schema === "string" && schema !== VALIDATION_REPORT_WIRE_SCHEMA) failUnknownSchema(schema);
  }
  const report = record(value, "", validationReportFields.report);
  const schema = text(report.schema, "/schema");
  if (typeof report.passed !== "boolean") fail("structure", "/passed is not a boolean");
  const checksPassed = boolean(report.checks_passed, "/checks_passed");
  const decodedAuthority = authority(report.authority);
  const denial = warningDenial(report.warning_denial);
  return {
    schema: schema as typeof VALIDATION_REPORT_WIRE_SCHEMA,
    checks_passed: checksPassed,
    authority: decodedAuthority,
    warning_denial: denial,
    ...ledger(report),
  };
}

function checkWarningDenial(denial: WarningDenial, failedWarnings: bigint): void {
  const names = new Set(denial.denied_check_names);
  if (names.size === 0 || names.size !== denial.denied_check_names.length) fail("warning_denial", "denied check names are empty or repeated");
  let next = 0;
  denial.violations.forEach((violation, index) => {
    const offset = denial.denied_check_names.slice(next).indexOf(violation.check_name);
    if (offset < 0) fail("warning_denial", `violation ${index} is not a later denied check`);
    next += offset + 1;
    if (violation.count === 0n || violation.count > failedWarnings) fail("warning_denial", `violation ${index} count`);
  });
  if (denial.policy_satisfied !== (denial.violations.length === 0)) fail("warning_denial", "policy_satisfied disagrees with violations");
}

/** The verdict of a current report, in the same order as the Rust decoder. */
function checkVerdict(report: ValidationReport): void {
  const s = report.summary;
  if (report.checks_passed !== (s.failed_errors === 0n)) fail("checks_verdict", "checks_passed disagrees with failed_errors");
  const a = report.authority;
  if (a.policy_satisfied !== policyAccepts(a.policy, a.evidence_level)) fail("authority", "policy_satisfied disagrees with the acceptance table");
  if (report.warning_denial !== null) checkWarningDenial(report.warning_denial, s.failed_warnings);
  const denialSatisfied = report.warning_denial?.policy_satisfied ?? true;
  if (report.passed !== (report.checks_passed && a.policy_satisfied && denialSatisfied)) {
    fail("verdict", "passed is not checks_passed and every policy");
  }
}

/** Ledger reconciliation. The schema guard is separate. */
function checkLedger(report: ValidationLedger): void {
  const s = report.summary;
  if (s.total !== s.passed + s.failed_errors + s.failed_warnings + s.failed_informational) {
    fail("summary_classification", "total differs from passed plus failed severities");
  }
  if (s.total !== s.grouped_findings + s.owned_findings) fail("summary_representation", "total differs from grouped plus owned");
  if (report.omitted_findings > s.total - s.passed) fail("omitted", "omitted findings exceed failed findings");

  const limit = [s.failed_errors, s.failed_warnings, s.failed_informational];
  const categoryKeys = new Set<string>();
  const bySeverity = [0n, 0n, 0n];
  report.finding_categories.forEach((category, index) => {
    if (category.count === 0n) fail("empty_category", `category ${index}`);
    const key = JSON.stringify([category.check_name, rank(category.severity)]);
    if (categoryKeys.has(key)) fail("duplicate_category", `category ${index}`);
    categoryKeys.add(key);
    if (category.first_sequence >= s.total) fail("category_sequence", `category ${index}`);
    bySeverity[rank(category.severity)]! += category.count;
  });
  for (const r of [0, 1, 2] as const) {
    if (bySeverity[r]! > limit[r]!) fail("category_severity_total", `severity rank ${r}`);
  }

  const groupIds = new Set<bigint>();
  let grouped = 0n;
  const groupedByCategory = new Map<string, bigint>();
  report.finding_groups.forEach((group, index) => {
    if (group.count === 0n) fail("empty_group", `group ${index}`);
    if (groupIds.has(group.group_id)) fail("duplicate_group", `group ${index}`);
    groupIds.add(group.group_id);
    if (group.first_sequence >= s.total) fail("group_sequence", `group ${index}`);
    const [check, bound] = evidenceBinding[group.evidence.kind];
    if (group.check_name !== check || group.severity !== bound) fail("evidence_binding", `group ${index}`);
    grouped += group.count;
    const key = JSON.stringify([group.check_name, rank(group.severity)]);
    const running = (groupedByCategory.get(key) ?? 0n) + group.count;
    groupedByCategory.set(key, running);
    const categorized = report.finding_categories
      .find(category => category.check_name === group.check_name && category.severity === group.severity)?.count ?? 0n;
    if (running > categorized) fail("group_category", `group ${index}`);
  });
  if (grouped > s.grouped_findings) fail("group_total", "groups exceed grouped findings");
}

/** Semantic reconciliation for a report. Any other schema is `unknown_schema`. */
export function checkValidationReport(report: ValidationReport): void {
  if (report.schema !== VALIDATION_REPORT_WIRE_SCHEMA) failUnknownSchema(report.schema);
  checkVerdict(report);
  checkLedger(report);
}

function parseRaw(raw: string, limits: JsonLimits): unknown {
  try {
    return parseJson(raw, { maxBytes: 16 * 1024 * 1024, ...limits }).value;
  } catch (error) {
    if (error instanceof ContractError) fail("structure", error.message);
    throw error;
  }
}

/** Strictly decode raw JSON into an exact, semantically checked report. */
export function decodeValidationReport(raw: string, limits: JsonLimits = {}): ValidationReport {
  const report = structure(parseRaw(raw, limits));
  checkValidationReport(report);
  return report;
}

/** Canonical wire encoding; fails closed on a report the decoder would reject. */
export function encodeValidationReport(report: ValidationReport): string {
  checkValidationReport(report);
  const summary = Object.fromEntries(validationReportFields.summary.map(key => [key, encodeU64(report.summary[key])]));
  const denial = report.warning_denial;
  return JSON.stringify({
    schema: report.schema,
    passed: report.passed,
    checks_passed: report.checks_passed,
    authority: { policy: report.authority.policy, evidence_level: report.authority.evidence_level, policy_satisfied: report.authority.policy_satisfied },
    warning_denial: denial === null ? null : {
      denied_check_names: denial.denied_check_names,
      violations: denial.violations.map(v => ({ check_name: v.check_name, count: encodeU64(v.count) })),
      policy_satisfied: denial.policy_satisfied,
    },
    duration_ms: encodeU64(report.duration_ms),
    summary,
    display_filter: report.display_filter,
    omitted_findings: encodeU64(report.omitted_findings),
    finding_categories: report.finding_categories.map(c => ({
      check_name: c.check_name, severity: c.severity, count: encodeU64(c.count), first_sequence: encodeU64(c.first_sequence),
    })),
    finding_groups: report.finding_groups.map(g => ({
      group_id: encodeU64(g.group_id), check_name: g.check_name, severity: g.severity, count: encodeU64(g.count),
      first_sequence: encodeU64(g.first_sequence), evidence: g.evidence,
    })),
  });
}
