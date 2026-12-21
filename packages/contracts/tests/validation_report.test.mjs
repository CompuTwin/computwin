// RT-ARCH-074, RT-ARCH-771: TypeScript side of the lossless validation-report
// contract (computwin.validation-report/v1).
// The Rust suite (crates/fabric-validate/tests/report_wire_contract.rs) runs
// the same corpus and schema field checks, so drift fails one of them.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { Ajv2020 } from "ajv/dist/2020.js";
import {
  U64_MAX, VALIDATION_REPORT_WIRE_SCHEMA, ValidationReportWireError, authorityPolicies, decodeU64,
  decodeValidationReport, encodeU64,
  encodeValidationReport, evidenceBinding, evidenceLevels, policyAccepts, validationReportFields,
} from "../build/index.js";

const root = new URL("../../../", import.meta.url);
const read = path => JSON.parse(readFileSync(new URL(path, root), "utf8"));
const schema = read("contracts/validation-report/v1/report.schema.json");
const cases = read("contracts/validation-report/v1/fixtures/cases.json");
const raw = item => item.json ?? JSON.stringify(item.value);
const byId = id => cases.find(item => item.id === id);
const SAFE = (1n << 53n) - 1n, TWO_53 = 1n << 53n, ABOVE = TWO_53 + 1n;

test("canonical u64 decoding is exact across the binary64 boundary and u64::MAX", () => {
  for (const value of [0n, 1n, SAFE, TWO_53, ABOVE, U64_MAX - 1n, U64_MAX]) {
    assert.equal(decodeU64(encodeU64(value)), value);
  }
  // The collision a `number` mirror would introduce.
  assert.equal(Number(TWO_53.toString()), Number(ABOVE.toString()));
  assert.notEqual(decodeU64(TWO_53.toString()), decodeU64(ABOVE.toString()));
  for (const bad of ["", "-1", "1.0", "1e3", "+1", " 1", "01", "00", "0x10", "18446744073709551616", "100000000000000000000", 1, null, 2 ** 53]) {
    assert.throws(() => decodeU64(bad), error => error instanceof ValidationReportWireError && error.code === "u64", String(bad));
  }
  assert.throws(() => encodeU64(-1n), RangeError);
  assert.throws(() => encodeU64(U64_MAX + 1n), RangeError);
});

test("shared corpus verdicts and failure codes match the TypeScript decoder", () => {
  assert.equal(cases.length, 82, "corpus changed; review both decoders");
  for (const item of cases) {
    let error;
    let report;
    try {
      report = decodeValidationReport(raw(item));
    } catch (caught) {
      error = caught;
    }
    if (item.valid) {
      assert.equal(error, undefined, `${item.id}: ${error?.message}`);
      assert.deepEqual(JSON.parse(encodeValidationReport(report)), item.value, `${item.id}: canonical re-encoding changed`);
    } else {
      assert.ok(error instanceof ValidationReportWireError, `${item.id}: ${error ?? "unexpected acceptance"}`);
      assert.equal(error.code, item.error, `${item.id}: ${error.message}`);
    }
  }
});

test("boundary report decodes every u64 exactly and its arithmetic equals the authoritative totals", () => {
  const report = decodeValidationReport(raw(byId("producer_boundary")));
  assert.equal(report.summary.total, U64_MAX);
  assert.equal(report.summary.failed_errors, ABOVE);
  assert.equal(report.summary.failed_warnings, TWO_53);
  assert.equal(report.summary.grouped_findings, SAFE);
  assert.equal(report.duration_ms, ABOVE);
  assert.equal(report.omitted_findings, U64_MAX);
  assert.deepEqual(report.finding_groups.map(group => group.group_id), [TWO_53, ABOVE, U64_MAX]);
  const categorized = report.finding_categories.reduce((sum, category) => sum + category.count, 0n);
  assert.equal(categorized, report.summary.total - report.summary.passed);
  const grouped = report.finding_groups.reduce((sum, group) => sum + group.count, 0n);
  assert.equal(grouped, report.summary.grouped_findings);
  // A `number` decoder would see a duplicate group identity here.
  assert.equal(new Set(report.finding_groups.map(group => Number(group.group_id))).size, 2);
});

test("decoder field sets and evidence bindings match the shared JSON Schema", () => {
  const defs = schema.$defs;
  const keys = definition => {
    assert.equal(definition.additionalProperties, false);
    assert.deepEqual([...definition.required].sort(), Object.keys(definition.properties).sort());
    return Object.keys(definition.properties).sort();
  };
  assert.deepEqual(keys(schema), [...validationReportFields.report].sort());
  assert.deepEqual(keys(defs.Summary), [...validationReportFields.summary].sort());
  assert.deepEqual(keys(defs.Category), [...validationReportFields.category].sort());
  assert.deepEqual(keys(defs.Group), [...validationReportFields.group].sort());
  assert.deepEqual(keys(defs.Authority), [...validationReportFields.authority].sort());
  assert.deepEqual(keys(defs.WarningDenial), [...validationReportFields.warningDenial].sort());
  assert.deepEqual(keys(defs.DeniedWarning), [...validationReportFields.deniedWarning].sort());
  assert.deepEqual(defs.Authority.properties.policy.enum, [...authorityPolicies]);
  assert.deepEqual(defs.Authority.properties.evidence_level.enum, [...evidenceLevels]);
  for (const policy of authorityPolicies) {
    for (const level of evidenceLevels) {
      assert.equal(policyAccepts(policy, level), policy === "diagnostic_review" || level === "checked", `${policy} ${level}`);
    }
  }
  assert.equal(schema.properties.schema.const, "computwin.validation-report/v1");
  assert.equal(schema.properties.schema.const, VALIDATION_REPORT_WIRE_SCHEMA);
  assert.equal(schema.$id, "https://computwin.invalid/contracts/validation-report/v1/report.schema.json");
  const variants = Object.fromEntries(defs.Evidence.oneOf.map(variant => [variant.properties.kind.const, variant]));
  assert.deepEqual(Object.keys(variants).sort(), Object.keys(validationReportFields.evidence).sort());
  assert.deepEqual(Object.keys(evidenceBinding).sort(), Object.keys(validationReportFields.evidence).sort());
  for (const [kind, fields] of Object.entries(validationReportFields.evidence)) {
    assert.deepEqual(keys(variants[kind]), [...fields].sort(), kind);
  }
});

test("schema-level verdicts agree with the decoder for every structural case", () => {
  const ajv = new Ajv2020({ strict: true, allErrors: false });
  const validate = ajv.compile(schema);
  for (const item of cases) {
    let value;
    try {
      value = JSON.parse(raw(item));
    } catch {
      assert.equal(item.error, "structure", item.id);
      continue;
    }
    const schemaValid = validate(value);
    if (item.valid) assert.ok(schemaValid, `${item.id}: ${ajv.errorsText(validate.errors)}`);
    // Structural and u64 failures are schema failures, except duplicate keys,
    // which JSON.parse cannot observe and the strict parser rejects.
    if (item.error === "u64" || (item.error === "structure" && item.id !== "duplicate_key")) {
      assert.ok(!schemaValid, `${item.id}: schema accepted a structurally invalid report`);
    }
    // Semantic failures are schema-valid: the decoder adds reconciliation.
    if (item.error && !["u64", "structure", "unknown_schema"].includes(item.error)) {
      assert.ok(schemaValid, `${item.id}: ${ajv.errorsText(validate.errors)}`);
    }
  }
});

test("contract bundle manifest fingerprints every file the same way as the other bundles", async () => {
  const { createHash } = await import("node:crypto");
  const { readdirSync } = await import("node:fs");
  const dir = new URL("contracts/validation-report/v1/", root);
  const digest = bytes => `sha256:${createHash("sha256").update(bytes).digest("hex")}`;
  const manifest = JSON.parse(readFileSync(new URL("bundle.manifest.json", dir), "utf8"));
  const inventory = (path, prefix = "") => readdirSync(path, { withFileTypes: true }).flatMap(entry =>
    entry.isDirectory() ? inventory(new URL(`${entry.name}/`, path), `${prefix}${entry.name}/`) : [prefix + entry.name]);
  assert.deepEqual(inventory(dir).sort(), [...Object.keys(manifest.files), "bundle.manifest.json"].sort());
  for (const [name, expected] of Object.entries(manifest.files)) {
    assert.equal(digest(readFileSync(new URL(name, dir))), expected, `contract source drift: ${name}`);
  }
  const ordered = Object.fromEntries(Object.entries(manifest.files).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)));
  assert.equal(digest(JSON.stringify(ordered)), manifest.bundle_sha256, "contract bundle fingerprint drift");
  assert.equal(manifest.schema, "computwin.validation-report/v1");
  assert.equal(manifest.contract_version, 1);
});

test("real grouped ledger decodes at the current schema and its category/group arithmetic matches the exact totals", () => {
  // Shared grouped ledger at computwin.validation-report/v1. The native CLI
  // golden for minimal-leaf-spine is pinned separately by
  // crates/fabric-cli/tests/validation_report_output.rs.
  const raw = readFileSync(new URL("contracts/validation-report/v1/fixtures/cli-bounded-grouped.json", root), "utf8").trimEnd();
  const report = decodeValidationReport(raw);
  assert.equal(encodeValidationReport(report), raw, "TypeScript canonical bytes differ from the shared grouped ledger");
  const s = report.summary;
  assert.equal(s.total, s.passed + s.failed_errors + s.failed_warnings + s.failed_informational);
  assert.equal(s.total, s.grouped_findings + s.owned_findings);
  const categorized = report.finding_categories.reduce((sum, category) => sum + category.count, 0n);
  const grouped = report.finding_groups.reduce((sum, group) => sum + group.count, 0n);
  assert.equal(grouped, s.grouped_findings);
  assert.equal(grouped, 896n);
  assert.equal(categorized, 897n);
  assert.ok(categorized <= s.failed_errors + s.failed_warnings + s.failed_informational);
  assert.ok(report.omitted_findings <= categorized);
  assert.equal(report.checks_passed, s.failed_errors === 0n);
  assert.equal(report.passed, report.checks_passed && report.authority.policy_satisfied);
  assert.equal(report.warning_denial, null);
  assert.equal(report.schema, "computwin.validation-report/v1");
});

test("validation-report v1 is read and any other schema is rejected with the common message", () => {
  const v1 = readFileSync(new URL("contracts/validation-report/v1/fixtures/cli-bounded-grouped.json", root), "utf8").trimEnd();
  assert.equal(decodeValidationReport(v1).schema, VALIDATION_REPORT_WIRE_SCHEMA);
  for (const found of ["computwin.validation-report/v2", "computwin.validation-report/v0", "validation-report/v1"]) {
    assert.throws(
      () => decodeValidationReport(v1.replace(VALIDATION_REPORT_WIRE_SCHEMA, found)),
      error => error instanceof ValidationReportWireError && error.code === "unknown_schema"
        && error.message === `unsupported validation report format: found ${found}, accepted ${VALIDATION_REPORT_WIRE_SCHEMA}`,
      found,
    );
  }
});
