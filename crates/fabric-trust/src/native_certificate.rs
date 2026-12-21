//! RT-ARCH-379: checked certificate for native Verilog designs.
//!
//! `computwin.native-design-certificate.v1` binds one anchored source
//! elaboration (RT-ARCH-346), the lowered `FabricDef` and the exact GraphIR
//! artifact. It requires a `computwin.binding-anchor.v1` anchor and a
//! `computwin.fabric-def-digest.v1` FabricDef identity (RT-ARCH-775). It is
//! independent of intent: nothing here reads an `IntentSpec`, a catalog or a
//! resolved expansion. The checker re-derives every claim from
//! persisted evidence (the anchored system-model payload, the `FabricDef` and
//! the opened graph) and never trusts the certificate's own words.
//!
//! Source admission (a second Yosys/Tcl elaboration compared against the
//! anchor) lives in `fabric-engine`; the composition root passes its result as
//! an [`AnchorAdmission`]. Without one the certificate can be internally
//! verified but is never reported as admitted.
//!
//! Slices a v1 certificate covers are listed in [`CHECKED_SLICES`]. A design
//! that authors anything in [`unsupported_slice`] fails closed. Facts the
//! checker does not re-derive are recorded as `diagnostic_slices` and compared
//! on re-check, so they cannot be edited away.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use fabric_graph::FabricGraph;
use fabric_model::FabricDef;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    fabric_def_identity, graph_artifact_digest, validate_lower, verify_fabric_def_identity,
    FabricDefIdentity,
};

/// Certificate format. No other format is read. A certificate accepts only a
/// `computwin.binding-anchor.v1` anchor and a `computwin.fabric-def-digest.v1` FabricDef
/// identity (RT-ARCH-775).
pub const NATIVE_CERTIFICATE_FORMAT: &str = "computwin.native-design-certificate.v1";
/// Version of the checked-slice contract below.
pub const NATIVE_CHECKED_SLICE_VERSION: &str = "computwin.native-checked-slice.v1";
/// Location inside a graph directory (`trust/` is excluded from the graph digest).
pub const NATIVE_CERTIFICATE_PATH: &str = "trust/native-design.json";
/// The only anchor encoding a certificate accepts.
pub const NATIVE_ANCHOR_ENCODING: &str = "computwin.binding-anchor.v1";

/// Slices re-derived by the independent checker.
pub const CHECKED_SLICES: [&str; 5] = [
    "anchor",
    "auxiliary-and-tier-identity",
    "fabric-identity",
    "lower-and-reachability",
    "panel-structure",
];

/// Source admission result, minted by `fabric-engine` after re-elaboration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchorAdmission {
    pub source_digest: String,
    pub bindings_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeAnchorFacts {
    pub encoding: String,
    pub source_digest: String,
    pub bindings_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeElaborationFacts {
    pub profile: String,
    pub tool_version: String,
    pub constraints_profile: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeDesignCertificate {
    pub format: String,
    pub slice_version: String,
    pub anchor: NativeAnchorFacts,
    pub elaboration: NativeElaborationFacts,
    /// Self-describing `FabricDef` identity (`computwin.fabric-def-digest.v1`).
    pub fabric_identity: String,
    /// `graph_artifact_digest` of the lowered GraphIR directory.
    pub graph_digest: String,
    pub checked_slices: Vec<String>,
    pub diagnostic_slices: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeCheckOutcome {
    /// True only when a source re-elaboration agreed with the anchor.
    pub anchor_admitted: bool,
    pub checked_slices: Vec<String>,
    pub diagnostic_slices: Vec<String>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum NativeCertificateError {
    #[error("{}", fabric_model::format_id::unsupported_format(
        "native certificate",
        .0,
        NATIVE_CERTIFICATE_FORMAT
    ))]
    Format(String),
    #[error("{}", fabric_model::format_id::unsupported_format(
        "native certificate slice",
        .0,
        NATIVE_CHECKED_SLICE_VERSION
    ))]
    SliceVersion(String),
    #[error("persisted model has no {NATIVE_ANCHOR_ENCODING} binding anchor")]
    MissingAnchor,
    #[error("binding anchor mismatch: {0}")]
    AnchorMismatch(&'static str),
    #[error("authored slice {0:?} is outside the checked native slice; it is not certified")]
    UnsupportedSlice(&'static str),
    #[error("elaboration identity differs from the persisted evidence: {0}")]
    Elaboration(&'static str),
    #[error("FabricDef identity differs from the certificate: {0}")]
    FabricIdentity(String),
    #[error("GraphIR digest differs from the certificate: {0}")]
    GraphDigest(String),
    #[error("lowering FabricDef -> GraphIR is not exact: {0}")]
    Lower(String),
    #[error("tier or auxiliary-switch identity is inconsistent: {0}")]
    TierIdentity(String),
    #[error("panel structure is inconsistent: {0}")]
    PanelStructure(String),
    #[error("certificate slice lists differ from the independently derived lists")]
    SliceLists,
    #[error("certificate i/o: {0}")]
    Io(String),
}

type Result<T> = std::result::Result<T, NativeCertificateError>;

/// The first authored slice the checker cannot certify, if any.
///
/// RT-108 dedicated leaf-row checks need an authored plane -> row relation that
/// the native frontend does not produce, so a non-empty
/// `dedicated_leaf_row_ordinals` is unsupported rather than silently unchecked.
pub fn unsupported_slice(fabric: &FabricDef) -> Option<&'static str> {
    use fabric_model::binary_cable_map::{
        validate_binary_cable_position_maps, BinaryCableCapability,
    };
    if !fabric.cable_assemblies.is_empty() {
        return Some("cable_assemblies");
    }
    match validate_binary_cable_position_maps(fabric) {
        Ok(BinaryCableCapability::Absent) => {}
        _ => return Some("binary_cable_position_maps"),
    }
    if fabric.facility.is_some() {
        return Some("facility");
    }
    if !fabric.pathways.is_empty() {
        return Some("pathways");
    }
    if !fabric.power_domains.is_empty() {
        return Some("power_domains");
    }
    if !fabric.route_policies.is_empty() {
        return Some("route_policies");
    }
    if !fabric.topology_scopes.is_empty() {
        return Some("topology_scopes");
    }
    if !fabric.dedicated_leaf_row_ordinals.is_empty() {
        return Some("dedicated_leaf_row_ordinals");
    }
    None
}

/// Authored facts present in the model that this certificate does not re-derive.
fn diagnostic_slices(model: &Value, fabric: &FabricDef) -> Vec<String> {
    let mut out = BTreeSet::new();
    for key in [
        "hop_constraints",
        "bandwidth_constraints",
        "isolation_constraints",
        "power_budgets",
        "optical_budgets",
        "latency_bounds",
        "preference_assessments",
        "device_preference_assessments",
        "service_bindings",
    ] {
        let present = match model.get(key) {
            // The optical loss budget (RT-ARCH-817) is present when it assessed a link.
            Some(Value::Object(o)) if key == "optical_budgets" => o
                .get("classes")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty()),
            // The latency bounds (RT-ARCH-818) are present when a domain is bounded.
            Some(Value::Object(o)) if key == "latency_bounds" => o
                .get("domains")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty()),
            Some(Value::Array(a)) => !a.is_empty(),
            Some(Value::Object(o)) => !o.is_empty(),
            Some(Value::Null) | None => false,
            Some(_) => true,
        };
        if present {
            out.insert(key.to_owned());
        }
    }
    if !fabric.device_hardware_facts.is_empty() {
        out.insert("device_hardware_facts".into());
    }
    if !fabric.component_stand_ins.is_empty() {
        out.insert("component_stand_ins".into());
    }
    if !fabric.component_omissions.is_empty() {
        out.insert("component_omissions".into());
    }
    if !fabric.transceivers.is_empty() {
        out.insert("transceivers".into());
    }
    if fabric.internal_topology.is_some() {
        out.insert("internal_topology".into());
    }
    out.into_iter().collect()
}

fn str_at<'a>(model: &'a Value, a: &str, b: &str) -> &'a str {
    model
        .get(a)
        .and_then(|v| v.get(b))
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn anchor_of(model: &Value) -> Result<NativeAnchorFacts> {
    let anchor = model
        .get("binding_anchor")
        .filter(|v| v.is_object())
        .ok_or(NativeCertificateError::MissingAnchor)?;
    let field = |name: &str| {
        anchor
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let facts = NativeAnchorFacts {
        encoding: field("encoding"),
        source_digest: field("source_digest"),
        bindings_digest: field("bindings_digest"),
    };
    if facts.encoding != NATIVE_ANCHOR_ENCODING {
        return Err(NativeCertificateError::MissingAnchor);
    }
    if facts.source_digest.is_empty() || facts.bindings_digest.is_empty() {
        return Err(NativeCertificateError::AnchorMismatch("empty digest"));
    }
    Ok(facts)
}

fn elaboration_of(model: &Value) -> NativeElaborationFacts {
    NativeElaborationFacts {
        profile: str_at(model, "evidence", "profile").to_owned(),
        tool_version: str_at(model, "evidence", "tool_version").to_owned(),
        constraints_profile: str_at(model, "constraints", "profile").to_owned(),
    }
}

/// Mint a certificate from persisted evidence, then check it. Only a design
/// that passes every check yields a certificate.
pub fn mint_native_design_certificate(
    model: &Value,
    fabric: &FabricDef,
    graph: &FabricGraph,
    admission: &AnchorAdmission,
) -> Result<NativeDesignCertificate> {
    let certificate = NativeDesignCertificate {
        format: NATIVE_CERTIFICATE_FORMAT.into(),
        slice_version: NATIVE_CHECKED_SLICE_VERSION.into(),
        anchor: anchor_of(model)?,
        elaboration: elaboration_of(model),
        fabric_identity: fabric_def_identity(fabric)
            .map_err(|e| NativeCertificateError::FabricIdentity(e.to_string()))?
            .to_string(),
        graph_digest: graph_artifact_digest(graph)
            .map_err(|e| NativeCertificateError::GraphDigest(e.to_string()))?,
        checked_slices: CHECKED_SLICES.iter().map(|s| (*s).to_owned()).collect(),
        diagnostic_slices: diagnostic_slices(model, fabric),
    };
    check_certificate(&certificate, model, fabric, graph, Some(admission))?;
    Ok(certificate)
}

/// Independently re-derive every certificate claim from persisted evidence.
pub fn check_native_design_certificate(
    certificate: &NativeDesignCertificate,
    model: &Value,
    fabric: &FabricDef,
    graph: &FabricGraph,
    admission: Option<&AnchorAdmission>,
) -> Result<NativeCheckOutcome> {
    check_certificate(certificate, model, fabric, graph, admission)
}

fn check_certificate(
    certificate: &NativeDesignCertificate,
    model: &Value,
    fabric: &FabricDef,
    graph: &FabricGraph,
    admission: Option<&AnchorAdmission>,
) -> Result<NativeCheckOutcome> {
    use NativeCertificateError as E;
    if certificate.format != NATIVE_CERTIFICATE_FORMAT {
        return Err(E::Format(certificate.format.clone()));
    }
    if certificate.slice_version != NATIVE_CHECKED_SLICE_VERSION {
        return Err(E::SliceVersion(certificate.slice_version.clone()));
    }
    // Fail closed before anything is certified.
    if let Some(slice) = unsupported_slice(fabric) {
        return Err(E::UnsupportedSlice(slice));
    }
    // anchor
    let anchor = anchor_of(model)?;
    if anchor != certificate.anchor {
        return Err(E::AnchorMismatch(
            "certificate anchor differs from the persisted anchor",
        ));
    }
    if elaboration_of(model) != certificate.elaboration {
        return Err(E::Elaboration("profile, tool or constraint profile"));
    }
    if certificate.elaboration.profile.is_empty() || certificate.elaboration.tool_version.is_empty()
    {
        return Err(E::Elaboration("empty elaboration identity"));
    }
    if let Some(admission) = admission {
        if admission.source_digest != anchor.source_digest {
            return Err(E::AnchorMismatch(
                "source digest differs from the re-elaboration",
            ));
        }
        if admission.bindings_digest != anchor.bindings_digest {
            return Err(E::AnchorMismatch(
                "bindings digest differs from the re-elaboration",
            ));
        }
    }
    // fabric identity
    // Parsed under its own declared schema first, so a superseded or unknown
    // schema is refused as such rather than as a string difference.
    let certified: FabricDefIdentity = certificate
        .fabric_identity
        .parse()
        .map_err(|e: crate::FabricDefIdentityError| E::FabricIdentity(e.to_string()))?;
    verify_fabric_def_identity(fabric, &certified).map_err(|e| E::FabricIdentity(e.to_string()))?;
    // graph identity
    let digest = graph_artifact_digest(graph).map_err(|e| E::GraphDigest(e.to_string()))?;
    if digest != certificate.graph_digest {
        return Err(E::GraphDigest(format!(
            "certified {} but the graph is {digest}",
            certificate.graph_digest
        )));
    }
    // lowering (includes port bijection, hierarchy and required reachability)
    let unmet = validate_lower(fabric, graph).map_err(|e| E::Lower(e.to_string()))?;
    if !unmet.is_empty() {
        return Err(E::Lower(format!("{unmet:?}")));
    }
    check_tier_identity(fabric, graph)?;
    check_panel_structure(fabric)?;
    // slice lists
    let expected_checked: Vec<String> = CHECKED_SLICES.iter().map(|s| (*s).to_owned()).collect();
    let expected_diagnostic = diagnostic_slices(model, fabric);
    if certificate.checked_slices != expected_checked
        || certificate.diagnostic_slices != expected_diagnostic
    {
        return Err(E::SliceLists);
    }
    Ok(NativeCheckOutcome {
        anchor_admitted: admission.is_some(),
        checked_slices: expected_checked,
        diagnostic_slices: expected_diagnostic,
    })
}

/// Defense in depth: the lowering builder and `validate_lower` already reject
/// every tier forgery constructible against a consistent graph (see the
/// `tier_forgeries_*` tests); this check pins the contract independently.
fn check_tier_identity(fabric: &FabricDef, graph: &FabricGraph) -> Result<()> {
    let fail = |m: String| Err(NativeCertificateError::TierIdentity(m));
    let graph_tiers = graph
        .switch_tiers()
        .map_err(|e| NativeCertificateError::TierIdentity(e.to_string()))?;
    let graph_names: Vec<&str> = graph_tiers.iter().map(|t| t.name).collect();
    let fabric_names: Vec<&str> = fabric
        .switch_tiers
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    if graph_names != fabric_names {
        return fail(format!(
            "GraphIR tiers {graph_names:?} differ from FabricDef {fabric_names:?}"
        ));
    }
    check_fabric_tier_identity(fabric)
}

/// The tier and auxiliary-switch identity of a flat `FabricDef` alone (the part of
/// [`check_tier_identity`] that reads no graph): the oracle of the term form
/// (`native_term_structure::check_term_tier_identity`).
pub fn check_fabric_tier_identity(fabric: &FabricDef) -> Result<()> {
    let fail = |m: String| Err(NativeCertificateError::TierIdentity(m));
    let fabric_names: Vec<&str> = fabric
        .switch_tiers
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    let switch_paths: BTreeSet<&str> = fabric.switches.iter().map(|s| s.path.as_str()).collect();
    for path in fabric.auxiliary_switch_kinds.keys() {
        if !switch_paths.contains(path.as_str()) {
            return fail(format!("auxiliary switch {path:?} is not a switch"));
        }
    }
    let mut used = BTreeSet::new();
    for switch in &fabric.switches {
        if fabric.auxiliary_switch_kinds.contains_key(&switch.path) {
            continue;
        }
        if !fabric_names.contains(&switch.tier.as_str()) {
            return fail(format!(
                "fabric switch {:?} names tier {:?} outside the tier table",
                switch.path, switch.tier
            ));
        }
        used.insert(switch.tier.as_str());
    }
    if let Some(unused) = fabric_names.iter().find(|n| !used.contains(**n)) {
        return fail(format!(
            "tier {unused:?} has no fabric switch (auxiliary-only tier)"
        ));
    }
    Ok(())
}

/// The panel structure of a flat `FabricDef` (the oracle of the term form,
/// `native_term_structure::check_term_panel_structure`).
pub fn check_panel_structure(fabric: &FabricDef) -> Result<()> {
    let fail = |m: String| Err(NativeCertificateError::PanelStructure(m));
    let racks: BTreeSet<&str> = fabric.racks.iter().map(|r| r.id.as_str()).collect();
    let mut ids = BTreeSet::new();
    let mut ports: BTreeMap<&str, &str> = BTreeMap::new();
    for panel in &fabric.panels {
        if !ids.insert(panel.id.as_str()) {
            return fail(format!("duplicate panel {:?}", panel.id));
        }
        if !racks.contains(panel.rack_id.as_str()) {
            return fail(format!(
                "panel {:?} is in unknown rack {:?}",
                panel.id, panel.rack_id
            ));
        }
        let (Some(front), Some(back)) = (&panel.front_ports, &panel.back_ports) else {
            return fail(format!("panel {:?} lacks an explicit face", panel.id));
        };
        let positions = usize::try_from(panel.positions).unwrap_or(usize::MAX);
        if positions == 0 || front.len() != positions || back.len() != positions {
            return fail(format!(
                "panel {:?} has {} front and {} back ports for {} positions",
                panel.id,
                front.len(),
                back.len(),
                panel.positions
            ));
        }
        for port in front.iter().chain(back) {
            if let Some(first) = ports.insert(port.as_str(), panel.id.as_str()) {
                return fail(format!(
                    "panel port {port:?} is shared by {first:?} and {:?}",
                    panel.id
                ));
            }
        }
    }
    // Connections are end to end: a panel terminal is interior, never an endpoint,
    // and a multi-segment run needs a panel to cross.
    for connection in &fabric.connections {
        for end in [&connection.src_path, &connection.dst_path] {
            if ports.contains_key(end.as_str()) {
                return fail(format!("connection endpoint {end:?} is a panel terminal"));
            }
        }
        if connection.segment_cable_ids.len() > 1 && fabric.panels.is_empty() {
            return fail(format!(
                "multi-segment connection {} -> {} has no panel to cross",
                connection.src_path, connection.dst_path
            ));
        }
    }
    Ok(())
}

pub fn write_native_certificate(
    directory: &Path,
    certificate: &NativeDesignCertificate,
) -> Result<()> {
    let path = directory.join(NATIVE_CERTIFICATE_PATH);
    let io = |e: std::io::Error| NativeCertificateError::Io(format!("{}: {e}", path.display()));
    std::fs::create_dir_all(path.parent().expect("certificate path has a parent")).map_err(io)?;
    let bytes = serde_json::to_vec_pretty(certificate)
        .map_err(|e| NativeCertificateError::Io(e.to_string()))?;
    std::fs::write(&path, bytes).map_err(io)
}

pub fn read_native_certificate(directory: &Path) -> Result<NativeDesignCertificate> {
    let path = directory.join(NATIVE_CERTIFICATE_PATH);
    let bytes = std::fs::read(&path)
        .map_err(|e| NativeCertificateError::Io(format!("{}: {e}", path.display())))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| NativeCertificateError::Io(format!("{}: {e}", path.display())))
}
