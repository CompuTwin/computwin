//! RT-ARCH-074: the lossless validation-report wire contract.
//!
//! The same corpus (`contracts/validation-report/v1/fixtures/cases.json`) is
//! decoded by `packages/contracts/tests/validation_report.test.mjs`. Both
//! suites check the shared JSON Schema's field sets against their decoder, so
//! a Rust/TypeScript drift fails at least one of them.

use std::collections::BTreeSet;
use std::path::PathBuf;

use fabric_validate::report_wire::{
    parse_canonical_u64, AuthorityWire, CanonicalU64Error, DeniedWarningWire, ReportWireError,
    ValidationReportWire, WarningDenialWire, WireAuthorityPolicy, WireEvidenceLevel, WireU64,
    VALIDATION_REPORT_WIRE_SCHEMA,
};
use fabric_validate::{
    CableLengthEvidenceSource, CheckSeverity, ExactFindingTotals, FindingCategoryReport,
    FindingGroupEvidence, FindingGroupReport, PerInstanceParameters, SwitchOrdinalSource,
    ValidationReport,
};
use serde_json::Value;

const SAFE: u64 = (1 << 53) - 1;
const TWO_53: u64 = 1 << 53;
const ABOVE: u64 = (1 << 53) + 1;
const MAX: u64 = u64::MAX;

fn contract_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../contracts/validation-report/v1")
}

/// The authority of a plain diagnostic review, which every run satisfies.
fn review() -> AuthorityWire {
    AuthorityWire {
        policy: WireAuthorityPolicy::DiagnosticReview,
        evidence_level: WireEvidenceLevel::DiagnosticOnly,
        policy_satisfied: true,
    }
}

fn cases() -> Vec<Value> {
    let raw = std::fs::read_to_string(contract_dir().join("fixtures/cases.json")).unwrap();
    serde_json::from_str::<Value>(&raw)
        .unwrap()
        .as_array()
        .unwrap()
        .clone()
}

fn schema() -> Value {
    let raw = std::fs::read_to_string(contract_dir().join("report.schema.json")).unwrap();
    serde_json::from_str(&raw).unwrap()
}

fn raw_case(case: &Value) -> String {
    match case.get("json") {
        Some(Value::String(json)) => json.clone(),
        _ => serde_json::to_string(&case["value"]).unwrap(),
    }
}

fn case(id: &str) -> Value {
    cases()
        .into_iter()
        .find(|case| case["id"] == id)
        .unwrap_or_else(|| panic!("corpus case {id} is missing"))
}

fn category(check: &str, severity: CheckSeverity, count: u64, first: u64) -> FindingCategoryReport {
    FindingCategoryReport {
        check_name: check.into(),
        severity,
        count,
        first_sequence: first,
    }
}

/// The real producer path: an exact compact merge at the binary64 boundary.
fn boundary_report() -> ValidationReport {
    let informational = MAX - ABOVE - TWO_53;
    let mut report = ValidationReport::from_checks(Vec::new(), ABOVE);
    report
        .merge_compact_findings_checked(
            Vec::new(),
            ExactFindingTotals {
                total: MAX,
                failed_errors: ABOVE,
                failed_warnings: TWO_53,
                failed_informational: informational,
                grouped_findings: SAFE,
                owned_findings: MAX - SAFE,
            },
            MAX,
            vec![
                category("verify.LinkCapacity", CheckSeverity::Error, ABOVE, 0),
                category(
                    "verify.CableLengthFeasibility",
                    CheckSeverity::Warning,
                    TWO_53,
                    SAFE,
                ),
                category(
                    "verify.OversubRatio",
                    CheckSeverity::Info,
                    informational,
                    ABOVE,
                ),
            ],
            vec![
                FindingGroupReport {
                    group_id: TWO_53,
                    check_name: "verify.CableLengthFeasibility".into(),
                    severity: CheckSeverity::Warning,
                    count: 2,
                    first_sequence: SAFE,
                    evidence: FindingGroupEvidence::CableLengthExceeded {
                        source: CableLengthEvidenceSource::ExactConnectorOrdinal,
                    },
                },
                FindingGroupReport {
                    group_id: ABOVE,
                    check_name: "verify.CableLengthFeasibility".into(),
                    severity: CheckSeverity::Warning,
                    count: 3,
                    first_sequence: TWO_53,
                    evidence: FindingGroupEvidence::CableLengthExceeded {
                        source: CableLengthEvidenceSource::ExactConnectionOrdinal,
                    },
                },
                FindingGroupReport {
                    group_id: MAX,
                    check_name: "verify.OversubRatio".into(),
                    severity: CheckSeverity::Info,
                    count: SAFE - 5,
                    first_sequence: ABOVE,
                    evidence: FindingGroupEvidence::UnderSubscribed {
                        source: SwitchOrdinalSource::ExactSwitchOrdinal,
                        parameters: PerInstanceParameters::ReconstructedPerInstance,
                    },
                },
            ],
        )
        .expect("boundary report is a valid exact merge");
    report
}

#[test]
fn canonical_u64_accepts_exact_boundaries_and_rejects_lossy_spellings() {
    for value in [0, 1, SAFE, TWO_53, ABOVE, MAX - 1, MAX] {
        assert_eq!(parse_canonical_u64(&value.to_string()), Ok(value));
    }
    for (text, error) in [
        ("", CanonicalU64Error::Empty),
        ("-1", CanonicalU64Error::NonDigit),
        ("1.0", CanonicalU64Error::NonDigit),
        ("1e3", CanonicalU64Error::NonDigit),
        ("+1", CanonicalU64Error::NonDigit),
        (" 1", CanonicalU64Error::NonDigit),
        ("01", CanonicalU64Error::LeadingZero),
        ("00", CanonicalU64Error::LeadingZero),
        ("18446744073709551616", CanonicalU64Error::Overflow),
        ("99999999999999999999", CanonicalU64Error::Overflow),
        ("100000000000000000000", CanonicalU64Error::Overflow),
    ] {
        assert_eq!(parse_canonical_u64(text), Err(error), "{text:?}");
    }
}

#[test]
fn shared_corpus_verdicts_and_failure_codes_match_the_rust_decoder() {
    let cases = cases();
    assert_eq!(cases.len(), 82, "corpus changed; review both decoders");
    for case in &cases {
        let id = case["id"].as_str().unwrap();
        let result = ValidationReportWire::decode_json(&raw_case(case));
        if case["valid"] == true {
            let wire = result.unwrap_or_else(|error| panic!("{id}: {error}"));
            let encoded: Value = serde_json::from_str(&wire.encode_json().unwrap()).unwrap();
            assert_eq!(
                encoded, case["value"],
                "{id}: canonical re-encoding changed"
            );
        } else {
            let error = result.expect_err(id);
            assert_eq!(
                error.code(),
                case["error"].as_str().unwrap(),
                "{id}: {error}"
            );
        }
    }
}

#[test]
fn producer_output_is_the_checked_boundary_fixture_and_round_trips_exactly() {
    let report = boundary_report();
    let wire = report.to_lossless_wire(review(), None).unwrap();
    let encoded = wire.encode_json().unwrap();
    let value: Value = serde_json::from_str(&encoded).unwrap();
    assert_eq!(
        value,
        case("producer_boundary")["value"],
        "producer drifted from the shared boundary fixture"
    );
    assert!(
        !contains_number(&value),
        "the wire contains a raw JSON number: {encoded}"
    );

    let decoded = ValidationReportWire::decode_json(&encoded).unwrap();
    assert_eq!(decoded, wire);
    assert_eq!(decoded.summary.total, WireU64(MAX));
    assert_eq!(decoded.summary.failed_errors, WireU64(ABOVE));
    assert_eq!(decoded.summary.failed_warnings, WireU64(TWO_53));
    assert_eq!(decoded.summary.grouped_findings, WireU64(SAFE));
    assert_eq!(decoded.duration_ms, WireU64(ABOVE));
    assert_eq!(decoded.omitted_findings, WireU64(MAX));
    let ids: Vec<_> = decoded
        .finding_groups
        .iter()
        .map(|g| g.group_id.0)
        .collect();
    assert_eq!(ids, [TWO_53, ABOVE, MAX]);
    // 2^53 and 2^53 + 1 are the same IEEE-754 double; the wire keeps them distinct.
    assert_eq!(TWO_53 as f64, ABOVE as f64);

    // Consumer category/group arithmetic equals the authoritative totals.
    let categorized: u128 = decoded
        .finding_categories
        .iter()
        .map(|c| u128::from(c.count.0))
        .sum();
    assert_eq!(
        categorized,
        u128::from(report.summary().total - report.summary().passed)
    );
    let grouped: u128 = decoded
        .finding_groups
        .iter()
        .map(|g| u128::from(g.count.0))
        .sum();
    assert_eq!(grouped, u128::from(report.summary().grouped_findings));
}

#[test]
fn producer_rejects_group_evidence_that_disagrees_with_its_classification() {
    let mut report = ValidationReport::from_checks(Vec::new(), 0);
    report
        .merge_compact_findings_checked(
            Vec::new(),
            ExactFindingTotals {
                total: 1,
                failed_errors: 0,
                failed_warnings: 1,
                failed_informational: 0,
                grouped_findings: 1,
                owned_findings: 0,
            },
            1,
            vec![category(
                "verify.OversubRatio",
                CheckSeverity::Warning,
                1,
                0,
            )],
            vec![FindingGroupReport {
                group_id: 0,
                check_name: "verify.OversubRatio".into(),
                severity: CheckSeverity::Warning,
                count: 1,
                first_sequence: 0,
                evidence: FindingGroupEvidence::CableLengthExceeded {
                    source: CableLengthEvidenceSource::ExactConnectionOrdinal,
                },
            }],
        )
        .unwrap();
    assert!(matches!(
        report.to_lossless_wire(review(), None),
        Err(ReportWireError::EvidenceBinding { index: 0 })
    ));
}

fn contains_number(value: &Value) -> bool {
    match value {
        Value::Number(_) => true,
        Value::Array(items) => items.iter().any(contains_number),
        Value::Object(map) => map.values().any(contains_number),
        _ => false,
    }
}

fn object_keys(value: &Value) -> BTreeSet<String> {
    value.as_object().unwrap().keys().cloned().collect()
}

fn schema_keys(definition: &Value) -> (BTreeSet<String>, BTreeSet<String>) {
    assert_eq!(definition["additionalProperties"], false);
    let properties = object_keys(&definition["properties"]);
    let required = definition["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|key| key.as_str().unwrap().to_owned())
        .collect();
    (properties, required)
}

#[test]
fn shared_schema_field_sets_match_the_rust_wire_types() {
    let schema = schema();
    let denial = WarningDenialWire {
        denied_check_names: vec!["verify.CableLengthFeasibility".into()],
        violations: vec![DeniedWarningWire {
            check_name: "verify.CableLengthFeasibility".into(),
            count: WireU64(2),
        }],
        policy_satisfied: false,
    };
    let produced: Value = serde_json::from_str(
        &boundary_report()
            .to_lossless_wire(review(), Some(denial))
            .unwrap()
            .encode_json()
            .unwrap(),
    )
    .unwrap();
    let defs = &schema["$defs"];
    for (definition, instance) in [
        (&schema, &produced),
        (&defs["Summary"], &produced["summary"]),
        (&defs["Category"], &produced["finding_categories"][0]),
        (&defs["Group"], &produced["finding_groups"][0]),
        (&defs["Authority"], &produced["authority"]),
        (&defs["WarningDenial"], &produced["warning_denial"]),
        (
            &defs["DeniedWarning"],
            &produced["warning_denial"]["violations"][0],
        ),
    ] {
        let (properties, required) = schema_keys(definition);
        assert_eq!(properties, object_keys(instance));
        assert_eq!(required, properties, "every wire field is required");
    }
    assert_eq!(
        schema["properties"]["schema"]["const"],
        VALIDATION_REPORT_WIRE_SCHEMA
    );
    assert_eq!(
        defs["Severity"]["enum"],
        serde_json::json!(["error", "warning", "info"])
    );
    let policies = [
        WireAuthorityPolicy::DiagnosticReview,
        WireAuthorityPolicy::RequireChecked,
    ];
    let levels = [
        WireEvidenceLevel::Checked,
        WireEvidenceLevel::DiagnosticOnly,
        WireEvidenceLevel::Unchecked,
        WireEvidenceLevel::Unclassified,
    ];
    assert_eq!(
        defs["Authority"]["properties"]["policy"]["enum"],
        serde_json::to_value(policies).unwrap()
    );
    assert_eq!(
        defs["Authority"]["properties"]["evidence_level"]["enum"],
        serde_json::to_value(levels).unwrap()
    );
    // The acceptance table: review accepts any evidence, require-checked
    // only checked evidence.
    for policy in policies {
        for level in levels {
            assert_eq!(
                policy.accepts(level),
                policy == WireAuthorityPolicy::DiagnosticReview
                    || level == WireEvidenceLevel::Checked,
                "{policy:?} {level:?}"
            );
        }
    }

    let variants = defs["Evidence"]["oneOf"].as_array().unwrap();
    let rust_variants = [
        FindingGroupEvidence::UnderSubscribed {
            source: SwitchOrdinalSource::ExactSwitchOrdinal,
            parameters: PerInstanceParameters::ReconstructedPerInstance,
        },
        FindingGroupEvidence::CableLengthExceeded {
            source: CableLengthEvidenceSource::ExactConnectionOrdinal,
        },
        FindingGroupEvidence::CableLengthExceeded {
            source: CableLengthEvidenceSource::ExactConnectorOrdinal,
        },
    ];
    let mut covered = BTreeSet::new();
    for evidence in rust_variants {
        let value = serde_json::to_value(evidence).unwrap();
        let schema_variant = variants
            .iter()
            .find(|variant| variant["properties"]["kind"]["const"] == value["kind"])
            .unwrap_or_else(|| panic!("schema lacks evidence kind {}", value["kind"]));
        let (properties, required) = schema_keys(schema_variant);
        assert_eq!(properties, object_keys(&value));
        assert_eq!(required, properties);
        let source = &schema_variant["properties"]["source"];
        assert!(
            source["const"] == value["source"]
                || source["enum"]
                    .as_array()
                    .is_some_and(|values| values.contains(&value["source"])),
            "schema rejects Rust evidence source {}",
            value["source"]
        );
        covered.insert(value["kind"].as_str().unwrap().to_owned());
    }
    assert_eq!(
        covered.len(),
        variants.len(),
        "schema has an evidence kind Rust lacks"
    );
}

#[test]
fn report_schema_v1_is_read_and_any_other_schema_is_rejected_with_the_common_message() {
    assert_eq!(
        VALIDATION_REPORT_WIRE_SCHEMA,
        "computwin.validation-report/v1"
    );
    let current_raw = raw_case(&case("producer_boundary"));
    let current = ValidationReportWire::decode_json(&current_raw).unwrap();
    assert_eq!(current.schema, VALIDATION_REPORT_WIRE_SCHEMA);
    for other in [
        "computwin.validation-report/v2",
        "racktwin.validation-report/v1",
        "",
    ] {
        let tampered = current_raw.replacen(VALIDATION_REPORT_WIRE_SCHEMA, other, 1);
        assert_ne!(tampered, current_raw);
        let rejected = ValidationReportWire::decode_json(&tampered).unwrap_err();
        assert_eq!(rejected.code(), "unknown_schema", "{other:?}: {rejected}");
        assert_eq!(
            rejected.to_string(),
            format!(
                "unsupported validation report format: found {other}, accepted \
                 {VALIDATION_REPORT_WIRE_SCHEMA}"
            )
        );
    }
    // The shared corpus names the same rejection.
    assert_eq!(
        case("schema_unknown_version")["value"]["schema"],
        "computwin.validation-report/v2"
    );
}
