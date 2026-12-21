//! Reconciliation plan receipts (RT-ARCH-035).
//!
//! A [`ReconcilePlanDocument`] binds a plan to the exact desired-state digest,
//! observed-snapshot digest, lens, link scope, evidence policy, semantics and
//! tool version that produced it, plus an explicit approval record. Only
//! [`ReconcilePlanDocument::validate_operational`] produces a
//! [`ValidatedReconcilePlan`], and it does so only when the plan is approved and
//! a fresh recomputation from the *current* inputs reproduces the stored diffs
//! byte for byte. Timestamps and filename order are never freshness evidence.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use fabric_model::FabricDef;

use crate::codec::{
    canonical_json, decode_document, encode_document, observed_snapshot_digest, DocumentError,
    DocumentFormat, Sha256Digest,
};
use crate::{
    reconcile_at, Lens, ObservedTopology, ReconcileLinkScope, ReconcileOptions, ReconcilePlan,
};

pub const PLAN_DOCUMENT_KIND: &str = "computwin.reconcile-plan";
/// The one accepted plan-document version.
pub const PLAN_DOCUMENT_VERSION: u32 = 1;
/// Meaning of the reconciliation algorithm bound into every receipt.
///
/// [`ReconcileLinkScope::ExternalOnly`] excludes exactly the links whose two
/// endpoints are declared NVLink terminals of the desired design. Every diff
/// description prints port paths, and a Missing and an Unexpected diff that
/// share a port name each other in the description and in the typed `related`
/// field (RT-ARCH-771).
pub const RECONCILE_SEMANTICS_VERSION: &str = "computwin.reconcile.v1";
/// Producer identity bound into every receipt.
pub const RECONCILE_TOOL_VERSION: &str = concat!("fabric-reconcile ", env!("CARGO_PKG_VERSION"));

/// Digest of the complete canonical desired state, computed by its owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DesiredStateDigest(pub Sha256Digest);

/// Digest of the canonical observed snapshot document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ObservedSnapshotDigest(Sha256Digest);

impl ObservedSnapshotDigest {
    /// Compute the digest; it cannot be supplied by a caller.
    pub fn of(observed: &ObservedTopology) -> Result<Self, DocumentError> {
        observed_snapshot_digest(observed).map(Self)
    }
    pub fn digest(&self) -> &Sha256Digest {
        &self.0
    }
}

/// Every reconciliation parameter that affects the plan. No field has a default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReconcilePolicy {
    pub lens: Lens,
    pub link_scope: ReconcileLinkScope,
    pub stale_days: u64,
}

/// Evidence policy, including the instant staleness was evaluated at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidencePolicy {
    pub stale_days: u64,
    pub evaluated_at: DateTime<Utc>,
}

/// Input and policy bindings of a plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanReceipt {
    pub semantics_version: String,
    pub tool_version: String,
    pub desired_state: DesiredStateDigest,
    pub observed_snapshot: ObservedSnapshotDigest,
    pub lens: Lens,
    pub link_scope: ReconcileLinkScope,
    pub evidence_policy: EvidencePolicy,
    /// Digest of the canonical plan bytes.
    pub plan: Sha256Digest,
}

impl PlanReceipt {
    /// Digest binding every receipt field; approvals sign this value.
    pub fn digest(&self) -> Sha256Digest {
        Sha256Digest::of(&canonical_json(self).expect("receipt fields are always serializable"))
    }
    fn options(&self) -> ReconcileOptions {
        ReconcileOptions {
            lens: self.lens,
            stale_days: self.evidence_policy.stale_days,
        }
    }
}

/// Explicit approval state; an approval names the receipt it approves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum PlanApproval {
    Pending,
    Approved {
        approver: String,
        approved_at: DateTime<Utc>,
        receipt: Sha256Digest,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanPayload {
    receipt: PlanReceipt,
    approval: PlanApproval,
    plan: ReconcilePlan,
}

/// The desired side of a reconciliation: a flat fabric, or the terms of a sealed model with the
/// engine that composes its connections lazily (RT-ARCH-1036).
#[derive(Clone, Copy)]
pub enum DesiredInput<'a> {
    Flat(&'a FabricDef),
    Terms(&'a dyn crate::term_plan::TermResolver),
}

impl DesiredInput<'_> {
    /// `reconcile_at` over either form.
    pub fn reconcile_at(
        self,
        observed: &ObservedTopology,
        options: &ReconcileOptions,
        link_scope: ReconcileLinkScope,
        as_of: DateTime<Utc>,
    ) -> Result<ReconcilePlan, PlanBindingError> {
        match self {
            Self::Flat(fabric) => Ok(reconcile_at(fabric, observed, options, link_scope, as_of)),
            Self::Terms(resolver) => {
                crate::term_plan::reconcile_terms(resolver, observed, options, link_scope, as_of)
                    .map_err(|error| PlanBindingError::Resolve(format!("{error:#}")))
            }
        }
    }
}

/// Current inputs an operational plan is rechecked against before egress.
pub struct CurrentPlanInputs<'a> {
    pub desired: DesiredInput<'a>,
    pub desired_digest: DesiredStateDigest,
    pub observed: &'a ObservedTopology,
}

/// Why a decoded plan is not operational.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PlanBindingError {
    #[error("reconciliation plan is not approved; rerun `computwin plan --approve`")]
    NotApproved,
    #[error("reconciliation plan approval names receipt {found}, not {expected}")]
    ApprovalMismatch { expected: String, found: String },
    #[error("reconciliation plan approval has an empty approver")]
    EmptyApprover,
    #[error("unsupported reconcile semantics format: found {found}, accepted {expected}")]
    Semantics { expected: String, found: String },
    #[error(
        "reconciliation plan was produced by `{found}`, not the current `{expected}`; rerun `computwin plan` to replace it"
    )]
    ToolVersion { expected: String, found: String },
    #[error(
        "reconciliation plan is stale: desired state changed (plan {planned}, current {current})"
    )]
    DesiredChanged { planned: String, current: String },
    #[error("reconciliation plan is stale: observed snapshot changed (plan {planned}, current {current})")]
    ObservedChanged { planned: String, current: String },
    #[error(
        "reconciliation plan diffs do not match a recomputation from its bound inputs and policy"
    )]
    PlanMismatch,
    #[error("reconciliation plan digest mismatch: receipt {expected}, plan bytes {found}")]
    PlanDigest { expected: String, found: String },
    #[error("current observed snapshot cannot be encoded: {0}")]
    Observed(String),
    #[error("the desired connections cannot be read from the term model: {0}")]
    Resolve(String),
}

/// Strict plan-document failures.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PlanDocumentError {
    #[error(transparent)]
    Codec(#[from] DocumentError),
    #[error(transparent)]
    Binding(#[from] PlanBindingError),
}

/// A plan with its receipt and approval. Fields are private: documents come
/// only from [`Self::mint`], [`Self::approve`] or a strict [`Self::decode`].
#[derive(Debug, Clone, PartialEq)]
pub struct ReconcilePlanDocument {
    receipt: PlanReceipt,
    approval: PlanApproval,
    plan: ReconcilePlan,
}

fn plan_digest(plan: &ReconcilePlan) -> Sha256Digest {
    Sha256Digest::of(&canonical_json(plan).expect("plans are always serializable"))
}

impl ReconcilePlanDocument {
    /// Reconcile validated inputs under an explicit policy and bind the result.
    pub fn mint(
        inputs: &CurrentPlanInputs<'_>,
        policy: ReconcilePolicy,
        as_of: DateTime<Utc>,
    ) -> Result<Self, PlanBindingError> {
        let observed = ObservedSnapshotDigest::of(inputs.observed)
            .map_err(|error| PlanBindingError::Observed(error.to_string()))?;
        let options = ReconcileOptions {
            lens: policy.lens,
            stale_days: policy.stale_days,
        };
        let plan =
            inputs
                .desired
                .reconcile_at(inputs.observed, &options, policy.link_scope, as_of)?;
        let receipt = PlanReceipt {
            semantics_version: RECONCILE_SEMANTICS_VERSION.into(),
            tool_version: RECONCILE_TOOL_VERSION.into(),
            desired_state: inputs.desired_digest.clone(),
            observed_snapshot: observed,
            lens: policy.lens,
            link_scope: policy.link_scope,
            evidence_policy: EvidencePolicy {
                stale_days: policy.stale_days,
                evaluated_at: as_of,
            },
            plan: plan_digest(&plan),
        };
        Ok(Self {
            receipt,
            approval: PlanApproval::Pending,
            plan,
        })
    }

    /// Record an explicit approval of this exact receipt.
    pub fn approve(
        mut self,
        approver: &str,
        approved_at: DateTime<Utc>,
    ) -> Result<Self, PlanBindingError> {
        if approver.trim().is_empty() {
            return Err(PlanBindingError::EmptyApprover);
        }
        self.approval = PlanApproval::Approved {
            approver: approver.into(),
            approved_at,
            receipt: self.receipt.digest(),
        };
        Ok(self)
    }

    pub fn receipt(&self) -> &PlanReceipt {
        &self.receipt
    }
    pub fn approval(&self) -> &PlanApproval {
        &self.approval
    }
    /// Read-only view of the plan for display. Not an operational witness.
    pub fn plan(&self) -> &ReconcilePlan {
        &self.plan
    }

    /// Canonical document bytes.
    pub fn encode(&self) -> Result<Vec<u8>, DocumentError> {
        encode_document(
            DocumentFormat::Json,
            PLAN_DOCUMENT_KIND,
            PLAN_DOCUMENT_VERSION,
            &PlanPayload {
                receipt: self.receipt.clone(),
                approval: self.approval.clone(),
                plan: self.plan.clone(),
            },
        )
    }

    /// Kind-bound identity: digest of the canonical document bytes.
    pub fn digest(&self) -> Result<Sha256Digest, DocumentError> {
        Ok(Sha256Digest::of(&self.encode()?))
    }

    /// Strictly decode and check internal consistency (not freshness).
    pub fn decode(bytes: &[u8]) -> Result<Self, PlanDocumentError> {
        let payload: PlanPayload = decode_document(
            bytes,
            DocumentFormat::Json,
            PLAN_DOCUMENT_KIND,
            PLAN_DOCUMENT_VERSION,
        )?;
        let document = Self {
            receipt: payload.receipt,
            approval: payload.approval,
            plan: payload.plan,
        };
        document.check_consistency()?;
        Ok(document)
    }

    fn check_consistency(&self) -> Result<(), PlanBindingError> {
        if self.receipt.semantics_version != RECONCILE_SEMANTICS_VERSION {
            return Err(PlanBindingError::Semantics {
                expected: RECONCILE_SEMANTICS_VERSION.into(),
                found: self.receipt.semantics_version.clone(),
            });
        }
        let found = plan_digest(&self.plan);
        if found != self.receipt.plan {
            return Err(PlanBindingError::PlanDigest {
                expected: self.receipt.plan.to_string(),
                found: found.to_string(),
            });
        }
        if let PlanApproval::Approved {
            approver, receipt, ..
        } = &self.approval
        {
            if approver.trim().is_empty() {
                return Err(PlanBindingError::EmptyApprover);
            }
            let expected = self.receipt.digest();
            if *receipt != expected {
                return Err(PlanBindingError::ApprovalMismatch {
                    expected: expected.to_string(),
                    found: receipt.to_string(),
                });
            }
        }
        Ok(())
    }

    /// Check that the document still describes `current` (approval not required).
    pub fn check_fresh(&self, current: &CurrentPlanInputs<'_>) -> Result<(), PlanBindingError> {
        self.check_consistency()?;
        if self.receipt.tool_version != RECONCILE_TOOL_VERSION {
            return Err(PlanBindingError::ToolVersion {
                expected: RECONCILE_TOOL_VERSION.into(),
                found: self.receipt.tool_version.clone(),
            });
        }
        if self.receipt.desired_state != current.desired_digest {
            return Err(PlanBindingError::DesiredChanged {
                planned: self.receipt.desired_state.0.to_string(),
                current: current.desired_digest.0.to_string(),
            });
        }
        let observed = ObservedSnapshotDigest::of(current.observed)
            .map_err(|error| PlanBindingError::Observed(error.to_string()))?;
        if self.receipt.observed_snapshot != observed {
            return Err(PlanBindingError::ObservedChanged {
                planned: self.receipt.observed_snapshot.0.to_string(),
                current: observed.0.to_string(),
            });
        }
        let recomputed = current.desired.reconcile_at(
            current.observed,
            &self.receipt.options(),
            self.receipt.link_scope,
            self.receipt.evidence_policy.evaluated_at,
        )?;
        if plan_digest(&recomputed) == self.receipt.plan {
            return Ok(());
        }
        // Early v1 plans bound each explicit variant cable placement as a
        // singleton. Accept only the exact digest of that recomputation.
        if let DesiredInput::Terms(resolver) = current.desired {
            let historical = crate::term_plan::historical_variant_plan(
                resolver,
                current.observed,
                &self.receipt.options(),
                self.receipt.link_scope,
                self.receipt.evidence_policy.evaluated_at,
            )
            .map_err(|error| PlanBindingError::Resolve(format!("{error:#}")))?;
            if historical
                .as_ref()
                .is_some_and(|plan| plan_digest(plan) == self.receipt.plan)
            {
                return Ok(());
            }
        }
        Err(PlanBindingError::PlanMismatch)
    }

    /// The only constructor of an operational witness.
    pub fn validate_operational(
        self,
        current: &CurrentPlanInputs<'_>,
    ) -> Result<ValidatedReconcilePlan, PlanBindingError> {
        self.check_fresh(current)?;
        if self.approval == PlanApproval::Pending {
            return Err(PlanBindingError::NotApproved);
        }
        Ok(ValidatedReconcilePlan { document: self })
    }
}

/// An approved plan proven fresh against current inputs. Work-order egress
/// should accept only this type.
#[derive(Debug, Clone)]
pub struct ValidatedReconcilePlan {
    document: ReconcilePlanDocument,
}

impl ValidatedReconcilePlan {
    pub fn plan(&self) -> &ReconcilePlan {
        &self.document.plan
    }
    pub fn receipt(&self) -> &PlanReceipt {
        &self.document.receipt
    }
    pub fn approval(&self) -> &PlanApproval {
        &self.document.approval
    }
    pub fn document(&self) -> &ReconcilePlanDocument {
        &self.document
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fabric_to_observed, Evidence};
    use chrono::TimeZone;
    use fabric_model::{ComputeDef, ConnectionDef, FabricDef, PortDef, PortDirection, SwitchDef};

    fn fabric(lengths: &[u32]) -> FabricDef {
        let mut fabric = FabricDef::new("receipt");
        let count = lengths.len() as u32;
        fabric.add_switch(SwitchDef {
            name: "sw0".into(),
            path: "dc/sw0".into(),
            tier: "leaf".into(),
            num_ports: count,
            ports: (0..count)
                .map(|i| PortDef {
                    index: i,
                    path: format!("dc/sw0/p{i}"),
                    direction: PortDirection::Down,
                })
                .collect(),
            ..Default::default()
        });
        for (i, length) in lengths.iter().enumerate() {
            fabric.add_compute(ComputeDef {
                name: format!("n{i}"),
                path: format!("dc/n{i}"),
                num_nics: 1,
                ports: vec![PortDef {
                    index: 0,
                    path: format!("dc/n{i}/nic0"),
                    direction: PortDirection::Up,
                }],
                ..Default::default()
            });
            fabric.add_connection(ConnectionDef {
                src_path: format!("dc/sw0/p{i}"),
                dst_path: format!("dc/n{i}/nic0"),
                positions: 2,
                length_nm: Some(fabric_model::Length::from_cm(u64::from(*length)).unwrap()),
                length_unknown: None,
                cable_name: Some(format!("CAB-{i}")),
                segment_cable_ids: Vec::new(),
                bundle_name: None,
                medium: fabric_model::CableMedium::Fiber,
                mate_key: None,
                polarity: None,
            });
        }
        fabric
    }

    fn at(day: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 10, day, 0, 0, 0).unwrap()
    }

    fn digest(byte: char) -> DesiredStateDigest {
        DesiredStateDigest(Sha256Digest::from_hex(&byte.to_string().repeat(64)).unwrap())
    }

    struct Fixture {
        desired: FabricDef,
        observed: ObservedTopology,
    }

    fn fixture() -> Fixture {
        let desired = fabric(&[300, 300]);
        let mut evidence = Evidence::import_now("cutsheet");
        evidence.last_seen = at(1);
        let mut observed = fabric_to_observed(&fabric(&[300]), evidence).unwrap();
        observed.gathered_at = at(1);
        Fixture { desired, observed }
    }

    fn inputs(f: &Fixture) -> CurrentPlanInputs<'_> {
        CurrentPlanInputs {
            desired: DesiredInput::Flat(&f.desired),
            desired_digest: digest('a'),
            observed: &f.observed,
        }
    }

    const POLICY: ReconcilePolicy = ReconcilePolicy {
        lens: Lens::Mixed,
        link_scope: ReconcileLinkScope::ExternalOnly,
        stale_days: 90,
    };

    fn approved(f: &Fixture) -> ReconcilePlanDocument {
        ReconcilePlanDocument::mint(&inputs(f), POLICY, at(2))
            .unwrap()
            .approve("operator", at(2))
            .unwrap()
    }

    #[test]
    fn approved_fresh_plan_is_operational_and_round_trips() {
        let f = fixture();
        let document = approved(&f);
        assert_eq!(document.plan().summary.missing, 1);
        let bytes = document.encode().unwrap();
        let decoded = ReconcilePlanDocument::decode(&bytes).unwrap();
        assert_eq!(decoded, document);
        assert_eq!(decoded.encode().unwrap(), bytes);
        let witness = decoded.validate_operational(&inputs(&f)).unwrap();
        assert_eq!(witness.plan().summary.missing, 1);
    }

    #[test]
    fn pending_plan_is_not_operational() {
        let f = fixture();
        let document = ReconcilePlanDocument::mint(&inputs(&f), POLICY, at(2)).unwrap();
        let error = document.validate_operational(&inputs(&f)).unwrap_err();
        assert_eq!(error, PlanBindingError::NotApproved);
        assert!(error.to_string().contains("computwin plan --approve"));
        assert_eq!(
            ReconcilePlanDocument::mint(&inputs(&f), POLICY, at(2))
                .unwrap()
                .approve("  ", at(2))
                .unwrap_err(),
            PlanBindingError::EmptyApprover
        );
    }

    #[test]
    fn each_changed_input_invalidates_the_plan() {
        let f = fixture();
        let document = approved(&f);

        // Desired-state identity.
        let mut changed = inputs(&f);
        changed.desired_digest = digest('b');
        assert!(matches!(
            document.clone().validate_operational(&changed).unwrap_err(),
            PlanBindingError::DesiredChanged { .. }
        ));

        // Desired facts behind an unchanged (forged) digest: the observed
        // link's length now conflicts, so recomputation differs.
        let other = fabric(&[500, 300]);
        let forged = CurrentPlanInputs {
            desired: DesiredInput::Flat(&other),
            ..inputs(&f)
        };
        assert_eq!(
            document.clone().validate_operational(&forged).unwrap_err(),
            PlanBindingError::PlanMismatch
        );

        // Observed snapshot content and evidence.
        let mut observed = f.observed.clone();
        observed.links[0].evidence.last_seen = at(3);
        let changed = CurrentPlanInputs {
            observed: &observed,
            ..inputs(&f)
        };
        assert!(matches!(
            document.clone().validate_operational(&changed).unwrap_err(),
            PlanBindingError::ObservedChanged { .. }
        ));
    }

    /// Mutate one receipt field of an encoded approved document.
    fn tamper(document: &ReconcilePlanDocument, from: &str, to: &str) -> Vec<u8> {
        let text = String::from_utf8(document.encode().unwrap()).unwrap();
        assert!(text.contains(from), "{from} not in {text}");
        text.replacen(from, to, 1).into_bytes()
    }

    #[test]
    fn tampered_policy_scope_lens_and_approval_are_rejected() {
        let f = fixture();
        let document = approved(&f);
        for (from, to) in [
            ("\"lens\":\"Mixed\"", "\"lens\":\"DesiredOnly\""),
            ("\"link_scope\":\"ExternalOnly\"", "\"link_scope\":\"All\""),
            ("\"stale_days\":90", "\"stale_days\":1"),
            (
                "\"evaluated_at\":\"2026-10-02",
                "\"evaluated_at\":\"2026-10-09",
            ),
            ("\"approver\":\"operator\"", "\"approver\":\"intruder\""),
        ] {
            let bytes = tamper(&document, from, to);
            // Receipt fields are covered by the approval's receipt digest, and
            // the approver by the decoded approval itself; either way the edited
            // document is no longer the approved one.
            match ReconcilePlanDocument::decode(&bytes) {
                Err(PlanDocumentError::Binding(PlanBindingError::ApprovalMismatch { .. })) => {}
                Ok(decoded) => {
                    assert_ne!(decoded, document, "{from}");
                    assert_ne!(decoded.digest().unwrap(), document.digest().unwrap());
                }
                other => panic!("{from}: unexpected {other:?}"),
            }
        }
        // An unapproved document with a tampered policy fails recomputation.
        let pending = ReconcilePlanDocument::mint(&inputs(&f), POLICY, at(2)).unwrap();
        for (from, to) in [
            ("\"lens\":\"Mixed\"", "\"lens\":\"ObservedOnly\""),
            ("\"stale_days\":90", "\"stale_days\":0"),
        ] {
            let decoded = ReconcilePlanDocument::decode(&tamper(&pending, from, to)).unwrap();
            assert_eq!(
                decoded.check_fresh(&inputs(&f)).unwrap_err(),
                PlanBindingError::PlanMismatch,
                "{from}"
            );
        }
        // Editing the diffs breaks the plan digest.
        let bytes = tamper(&document, "\"missing\":1", "\"missing\":0");
        assert!(matches!(
            ReconcilePlanDocument::decode(&bytes).unwrap_err(),
            PlanDocumentError::Binding(PlanBindingError::PlanDigest { .. })
        ));
    }

    #[test]
    fn reconcile_semantics_v1_is_read_and_any_other_is_rejected() {
        let f = fixture();
        let document = approved(&f);
        for other in ["computwin.reconcile.v2", "racktwin.reconcile.v1", ""] {
            let bytes = tamper(
                &document,
                &format!("\"semantics_version\":\"{RECONCILE_SEMANTICS_VERSION}\""),
                &format!("\"semantics_version\":\"{other}\""),
            );
            let error = ReconcilePlanDocument::decode(&bytes).unwrap_err();
            assert_eq!(
                error,
                PlanDocumentError::Binding(PlanBindingError::Semantics {
                    expected: RECONCILE_SEMANTICS_VERSION.into(),
                    found: other.into(),
                })
            );
            assert_eq!(
                error.to_string(),
                format!(
                    "unsupported reconcile semantics format: found {other}, accepted \
                     {RECONCILE_SEMANTICS_VERSION}"
                )
            );
        }
    }

    #[test]
    fn approval_changes_change_document_identity() {
        let f = fixture();
        let pending = ReconcilePlanDocument::mint(&inputs(&f), POLICY, at(2)).unwrap();
        let approved = pending.clone().approve("operator", at(2)).unwrap();
        let reapproved = pending.clone().approve("operator", at(3)).unwrap();
        let ids = [
            pending.digest().unwrap(),
            approved.digest().unwrap(),
            reapproved.digest().unwrap(),
        ];
        assert_ne!(ids[0], ids[1]);
        assert_ne!(ids[1], ids[2]);
        // Deterministic: the same inputs and policy mint the same document.
        assert_eq!(
            ReconcilePlanDocument::mint(&inputs(&f), POLICY, at(2)).unwrap(),
            pending
        );
    }

    #[test]
    fn plan_codec_rejects_bare_other_versions_and_unknown_fields() {
        let f = fixture();
        let document = approved(&f);
        let bare = serde_json::to_vec(document.plan()).unwrap();
        assert!(matches!(
            ReconcilePlanDocument::decode(&bare).unwrap_err(),
            PlanDocumentError::Codec(DocumentError::MissingEnvelope { .. })
        ));
        for other in [0, 2, 3] {
            let tampered = tamper(
                &document,
                &format!("\"version\":{PLAN_DOCUMENT_VERSION}"),
                &format!("\"version\":{other}"),
            );
            let error = ReconcilePlanDocument::decode(&tampered).unwrap_err();
            assert!(
                matches!(
                    error,
                    PlanDocumentError::Codec(DocumentError::UnsupportedVersion { found, .. })
                        if found == other
                ),
                "{error}"
            );
            assert_eq!(
                error.to_string(),
                format!(
                    "unsupported {PLAN_DOCUMENT_KIND} document format: found version {other}, \
                     accepted version {PLAN_DOCUMENT_VERSION}"
                )
            );
        }
        let unknown = tamper(
            &document,
            "\"lens\":\"Mixed\"",
            "\"lens\":\"Mixed\",\"approved\":true",
        );
        assert!(matches!(
            ReconcilePlanDocument::decode(&unknown).unwrap_err(),
            PlanDocumentError::Codec(DocumentError::UnknownField { .. })
        ));
        let missing_policy = tamper(&document, "\"link_scope\":\"ExternalOnly\",", "");
        assert!(matches!(
            ReconcilePlanDocument::decode(&missing_policy).unwrap_err(),
            PlanDocumentError::Codec(DocumentError::Invalid { .. })
        ));
        let wrong_kind = tamper(&document, PLAN_DOCUMENT_KIND, "racktwin.observed-snapshot");
        assert!(matches!(
            ReconcilePlanDocument::decode(&wrong_kind).unwrap_err(),
            PlanDocumentError::Codec(DocumentError::WrongKind { .. })
        ));
    }

    #[test]
    fn plan_document_v1_loads() {
        let f = fixture();
        let document = approved(&f);
        let current = document.encode().unwrap();
        let text = String::from_utf8(current.clone()).unwrap();
        assert!(text.contains(&format!("\"kind\":\"{PLAN_DOCUMENT_KIND}\"")));
        assert!(text.contains("\"version\":1"));
        assert!(text.contains(RECONCILE_SEMANTICS_VERSION));
        assert_eq!(ReconcilePlanDocument::decode(&current).unwrap(), document);
    }
}
