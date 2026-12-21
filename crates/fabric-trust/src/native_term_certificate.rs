//! RT-ARCH-1042: the checked certificate of a sealed term model.
//!
//! The same format as the flat track, `computwin.native-design-certificate.v1`, with its bindings
//! read from the term model (the flat bindings stay in `native_certificate` for the flat fallback
//! track until the flat track goes). The two are told apart by the self-describing prefix of
//! `fabric_identity` ([`TERM_IDENTITY_PREFIX`]) and of `graph_digest` ([`TERM_GRAPH_PREFIX`]):
//!
//! - `anchor`: the digest of the sources (`stored.sources`) and of the stored bindings; admission
//!   rebuilds the term model from the sources and compares both digests (the model id decides the
//!   rest, see `fabric-engine`'s `term_certificate`);
//! - `fabric_identity`: the model id of the sealed model;
//! - `graph_digest`: the digest of the stored graph tables' rows, held to the re-derivation of the
//!   tables from the primary rows by the caller (`term_graph::hold_to_derivation`), which is the
//!   engine's, not this crate's;
//! - the panel structure and the tier/auxiliary identity are re-derived per term from the rows
//!   (`native_term_structure`), the fail-closed slices are read from the rows and root facts.
//!
//! This crate reads the model's rows and the plain facts the caller gives ([`TermEvidence`]); it
//! never reads a flat `FabricDef`, a graph, or a file.
use crate::native_certificate::{
    AnchorAdmission, NativeAnchorFacts, NativeCertificateError as E, NativeCheckOutcome,
    NativeDesignCertificate, NativeElaborationFacts, CHECKED_SLICES, NATIVE_ANCHOR_ENCODING,
    NATIVE_CERTIFICATE_FORMAT, NATIVE_CHECKED_SLICE_VERSION,
};
use crate::native_term_structure::{check_term_panel_structure, check_term_tier_identity};
use fabric_model::normalized::{Model, Table};
use serde_json::Value;

type Result<T> = std::result::Result<T, E>;

/// Prefix of the model id as a certificate's `fabric_identity`.
pub const TERM_IDENTITY_PREFIX: &str = "computwin.model-id.v1:";
/// Prefix of the digest of the stored graph tables as a certificate's `graph_digest`.
pub const TERM_GRAPH_PREFIX: &str = "computwin.term-graph-digest.v1:";

/// The facts of a sealed term model the certificate binds, computed by the caller from the
/// verified model file (this crate does not open files).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermEvidence {
    pub model_id: String,
    pub source_digest: String,
    pub bindings_digest: String,
    /// Digest of the stored graph tables' rows (without [`TERM_GRAPH_PREFIX`]).
    pub graph_digest: String,
    pub elaboration: NativeElaborationFacts,
    /// The authored facts present that the certificate does not re-derive, sorted.
    pub diagnostic_slices: Vec<String>,
    /// Every authored assembly was independently checked in its single declaring placement.
    pub checked_cable_assemblies: bool,
}

/// Whether `certificate` is of the term track.
pub fn is_term_certificate(certificate: &NativeDesignCertificate) -> bool {
    certificate
        .fabric_identity
        .starts_with(TERM_IDENTITY_PREFIX)
}

fn unsupported_term_slice_with_assemblies(
    model: &Model,
    checked_cable_assemblies: bool,
) -> Option<&'static str> {
    let rows = |table: Table| model.rows.keys().any(|k| k.table == table);
    let cable_types = || {
        model
            .rows
            .iter()
            .filter(|(k, _)| k.table == Table::CableTypes)
            .map(|(_, v)| v)
    };
    let present = |name: &str| match model.root_facts.get(name) {
        None | Some(Value::Null) => false,
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        Some(_) => true,
    };
    if !checked_cable_assemblies
        && cable_types().any(|row| row.get("harness").is_some_and(|h| !h.is_null()))
    {
        return Some("cable_assemblies");
    }
    if cable_types().any(|row| row.get("binary_map").is_some_and(|h| !h.is_null())) {
        return Some("binary_cable_position_maps");
    }
    if present("facility") {
        return Some("facility");
    }
    if present("pathways") {
        return Some("pathways");
    }
    if present("power_domains") {
        return Some("power_domains");
    }
    if present("route_policies") {
        return Some("route_policies");
    }
    if rows(Table::TopologyScopes) {
        return Some("topology_scopes");
    }
    if rows(Table::DedicatedLeafRowOrdinals) {
        return Some("dedicated_leaf_row_ordinals");
    }
    None
}

fn checked_slices(evidence: &TermEvidence) -> Vec<String> {
    let mut slices = CHECKED_SLICES.to_vec();
    if evidence.checked_cable_assemblies {
        slices.push("cable-assemblies");
        slices.sort_unstable();
    }
    slices.into_iter().map(str::to_owned).collect()
}

/// Mint the certificate of a term model, then check it: only a model that passes every check
/// yields one.
pub fn mint_term_certificate(
    model: &Model,
    evidence: &TermEvidence,
    admission: &AnchorAdmission,
) -> Result<NativeDesignCertificate> {
    let certificate = NativeDesignCertificate {
        format: NATIVE_CERTIFICATE_FORMAT.into(),
        slice_version: NATIVE_CHECKED_SLICE_VERSION.into(),
        anchor: NativeAnchorFacts {
            encoding: NATIVE_ANCHOR_ENCODING.into(),
            source_digest: evidence.source_digest.clone(),
            bindings_digest: evidence.bindings_digest.clone(),
        },
        elaboration: evidence.elaboration.clone(),
        fabric_identity: format!("{TERM_IDENTITY_PREFIX}{}", evidence.model_id),
        graph_digest: format!("{TERM_GRAPH_PREFIX}{}", evidence.graph_digest),
        checked_slices: checked_slices(evidence),
        diagnostic_slices: evidence.diagnostic_slices.clone(),
    };
    check_term_certificate(&certificate, model, evidence, Some(admission))?;
    Ok(certificate)
}

/// Independently re-derive every claim of a term certificate from the model's rows and the
/// verified facts, never trusting the certificate's own words.
pub fn check_term_certificate(
    certificate: &NativeDesignCertificate,
    model: &Model,
    evidence: &TermEvidence,
    admission: Option<&AnchorAdmission>,
) -> Result<NativeCheckOutcome> {
    if certificate.format != NATIVE_CERTIFICATE_FORMAT {
        return Err(E::Format(certificate.format.clone()));
    }
    if certificate.slice_version != NATIVE_CHECKED_SLICE_VERSION {
        return Err(E::SliceVersion(certificate.slice_version.clone()));
    }
    // Fail closed before anything is certified.
    if let Some(slice) =
        unsupported_term_slice_with_assemblies(model, evidence.checked_cable_assemblies)
    {
        return Err(E::UnsupportedSlice(slice));
    }
    // anchor
    if certificate.anchor.encoding != NATIVE_ANCHOR_ENCODING {
        return Err(E::MissingAnchor);
    }
    if certificate.anchor.source_digest != evidence.source_digest {
        return Err(E::AnchorMismatch(
            "certificate source digest differs from the sources the model records",
        ));
    }
    if certificate.anchor.bindings_digest != evidence.bindings_digest {
        return Err(E::AnchorMismatch(
            "certificate bindings digest differs from the bindings the model stores",
        ));
    }
    if certificate.elaboration != evidence.elaboration {
        return Err(E::Elaboration("profile, tool or constraint profile"));
    }
    if certificate.elaboration.profile.is_empty() || certificate.elaboration.tool_version.is_empty()
    {
        return Err(E::Elaboration("empty elaboration identity"));
    }
    if let Some(admission) = admission {
        if admission.source_digest != evidence.source_digest {
            return Err(E::AnchorMismatch(
                "source digest differs from the rebuild from the sources",
            ));
        }
        if admission.bindings_digest != evidence.bindings_digest {
            return Err(E::AnchorMismatch(
                "bindings digest differs from the rebuild from the sources",
            ));
        }
    }
    // identity: the model id
    let id = certificate
        .fabric_identity
        .strip_prefix(TERM_IDENTITY_PREFIX)
        .ok_or_else(|| {
            E::FabricIdentity(format!(
                "not a term model identity: {:?}",
                certificate.fabric_identity
            ))
        })?;
    if id != evidence.model_id {
        return Err(E::FabricIdentity(format!(
            "certified model {id} but the sealed model is {}",
            evidence.model_id
        )));
    }
    // graph: the digest of the stored tables
    let graph = certificate
        .graph_digest
        .strip_prefix(TERM_GRAPH_PREFIX)
        .ok_or_else(|| {
            E::GraphDigest(format!(
                "not a term graph digest: {:?}",
                certificate.graph_digest
            ))
        })?;
    if graph != evidence.graph_digest {
        return Err(E::GraphDigest(format!(
            "certified {graph} but the stored graph tables are {}",
            evidence.graph_digest
        )));
    }
    check_term_tier_identity(model)?;
    check_term_panel_structure(model)?;
    // slice lists
    let expected_checked = checked_slices(evidence);
    if certificate.checked_slices != expected_checked
        || certificate.diagnostic_slices != evidence.diagnostic_slices
    {
        return Err(E::SliceLists);
    }
    Ok(NativeCheckOutcome {
        anchor_admitted: admission.is_some(),
        checked_slices: expected_checked,
        diagnostic_slices: evidence.diagnostic_slices.clone(),
    })
}
