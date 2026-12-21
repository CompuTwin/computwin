//! Trust witnesses and first translation-validation slice.
//!
//! This crate implements the witness model described in this crate's README:
//! untrusted stages produce `Unverified<T>`, trusted validators check a pass
//! obligation, and only successful validators mint `Validated<S>`.
//!
//! The witness boundary is part of the public contract:
//!
//! ```compile_fail
//! let receipt = fabric_trust::ValidationReceipt {
//!     links: Vec::new(),
//!     semantics_version: String::new(),
//!     schema_version: 1,
//!     tool_version: String::new(),
//! };
//! let _forged = fabric_trust::Validated { inner: (), receipt };
//! ```
//!
//! A witness also cannot be reconstructed from bytes:
//!
//! ```compile_fail
//! fn requires_deserialize<'de, T: serde::Deserialize<'de>>() {}
//! requires_deserialize::<fabric_trust::Validated<fabric_model::FabricDef>>();
//! ```

mod digest;
mod lower;
mod materialized;
pub mod native_certificate;
pub mod native_refinement;
pub mod native_term_certificate;
pub mod native_term_structure;
mod root_semantics;

use fabric_graph::FabricGraph;
use fabric_model::{FabricDef, MaterializedView, Provenance, Unverified};

pub use digest::{
    connector_catalog_canonical_json, connector_catalog_digest, graph_artifact_digest,
    graph_artifact_snapshot_digest, materialized_view_digest, DigestError,
};
pub use digest::{
    fabric_def_canonical_json, fabric_def_identity, verify_fabric_def_identity, FabricDefIdentity,
    FabricDefIdentityError, TrustDigestAlgorithm, FABRIC_DEF_DIGEST_DOMAIN, FABRIC_DEF_DIGEST_TAG,
};
pub use lower::{
    compare_switch_tier_table, expected_component_kind, expected_hierarchy_kind,
    expected_switch_node_type, graph_lower_contract, validate_lower, ForwardingComparison,
    LowerContract, LowerValidationError, PhysicalStrandComparison, Unmet,
};
pub use materialized::{
    check_source_cable_pair, fabric_materialized_contract, materialized_view_contract,
    validate_materialized, validate_materialized_diagnostic_projection,
    validate_materialized_with_policy, MaterializedBomRowContract, MaterializedBundleContract,
    MaterializedBundleRowContract, MaterializedBundleType, MaterializedContract,
    MaterializedDevicePortsContract, MaterializedFactConflict, MaterializedPartContract,
    MaterializedPortContract, MaterializedPositionContract, MaterializedRackContract,
    MaterializedRowConflict, MaterializedStrandBasis, MaterializedStrandFact,
    MaterializedTransceiverContract, MaterializedUnmet, MaterializedValidationError,
};
pub use root_semantics::{
    FabricDefRootObligation, FabricDefRootSource, FABRICDEF_ROOT_SEMANTICS_VERSION,
    FABRICDEF_ROW_SCOPE_SEMANTICS_VERSION,
};

/// Version label for this first trust-core implementation.
pub const TRUST_TOOL_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Stable meaning of receipt-chain fields, link continuity, and exact-float
/// predecessor identities for receipts this crate mints.
///
/// Every FabricDef link is bound to the self-describing identity
/// `computwin.fabric-def-digest.v1:sha256:<hex>` (RT-ARCH-775).
pub const TRUST_SEMANTICS_VERSION: &str = "computwin.trust-receipt.v1";
/// Schema version for receipts emitted by this crate.
pub const RECEIPT_SCHEMA_VERSION: u32 = 1;

/// Top-level keys only the native producer persists (`PersistedDesign`).
/// The producer facts a native system model may carry.
pub const NATIVE_PRODUCER_FACT_KEYS: &[&str] = &[
    "physical_route_context",
    "service_bindings",
    "hierarchy_context",
    "isolation_constraints",
    "isolation_encoding",
    "hop_constraints",
    "bandwidth_constraints",
    "power_budgets",
    "optical_budgets",
    "latency_bounds",
    "component_specifications",
    "component_bindings",
    "components",
    "device_preference_assessments",
    "preference_assessments",
    "resolution_encoding",
    "resolution",
    "evidence",
    "constraints",
    "constrained_net_cables",
    "link_configurations",
    "link_requests",
    "binding_anchor",
];

const ROOT_HASH: &str = "root";

mod stable_fabric_carrier_sealed {
    pub trait Sealed {}

    impl Sealed for fabric_model::FabricDef {}
    impl Sealed for &fabric_model::FabricDef {}
}

/// A stable FabricDef trust-boundary carrier.
///
/// This trait is sealed: only an owned `FabricDef` or a direct `&FabricDef`
/// can cross validators that mint FabricDef-derived witnesses. An unrelated
/// wrapper cannot substitute a mutable or computed FabricDef view.
///
/// ```compile_fail
/// struct Wrapper(fabric_model::FabricDef);
/// impl fabric_trust::StableFabricDefCarrier for Wrapper {
///     fn stable_fabric_def(&self) -> &fabric_model::FabricDef { &self.0 }
/// }
/// ```
pub trait StableFabricDefCarrier: stable_fabric_carrier_sealed::Sealed {
    fn stable_fabric_def(&self) -> &FabricDef;
}

impl StableFabricDefCarrier for FabricDef {
    fn stable_fabric_def(&self) -> &FabricDef {
        self
    }
}

impl StableFabricDefCarrier for &FabricDef {
    fn stable_fabric_def(&self) -> &FabricDef {
        self
    }
}

/// A content hash used to chain validation receipts.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TrustHash(String);

impl TrustHash {
    /// Construct a hash from an already-canonical string.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Borrow the hash string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for TrustHash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// One accepted validator obligation in a receipt chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertLink {
    pub obligation: String,
    pub validator: String,
    pub in_hash: TrustHash,
    pub out_hash: TrustHash,
}

impl CertLink {
    fn new(
        obligation: impl Into<String>,
        validator: impl Into<String>,
        in_hash: TrustHash,
        out_hash: TrustHash,
    ) -> Self {
        Self {
            obligation: obligation.into(),
            validator: validator.into(),
            in_hash,
            out_hash,
        }
    }
}

/// Composed validation receipt for a trusted pipeline value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationReceipt {
    links: Vec<CertLink>,
    semantics_version: String,
    schema_version: u32,
    tool_version: String,
}

impl ValidationReceipt {
    /// Accepted validator links, in chain order.
    pub fn links(&self) -> &[CertLink] {
        &self.links
    }

    /// Hash of the final trusted value in this receipt.
    pub fn last_out_hash(&self) -> &TrustHash {
        &self
            .links
            .last()
            .expect("ValidationReceipt always has at least one link")
            .out_hash
    }

    pub fn semantics_version(&self) -> &str {
        &self.semantics_version
    }

    pub fn schema_version(&self) -> u32 {
        self.schema_version
    }

    pub fn tool_version(&self) -> &str {
        &self.tool_version
    }
}

/// A value whose receipt proves the listed validator obligations accepted.
#[derive(Debug, Clone)]
pub struct Validated<S> {
    inner: S,
    receipt: ValidationReceipt,
    /// RT-ARCH-361: the checked connector catalog this chain's FabricDef root
    /// (or resolved expansion) was proven against. It is an in-memory binding
    /// only and is never part of the receipt bytes.
    connector_catalog:
        Option<std::sync::Arc<fabric_model::connector_geometry::CheckedConnectorCatalog>>,
}

impl<S> Validated<S> {
    /// Borrow the trusted value.
    pub fn get(&self) -> &S {
        &self.inner
    }

    /// Borrow the composed validation receipt.
    pub fn receipt(&self) -> &ValidationReceipt {
        &self.receipt
    }

    /// The checked connector catalog bound by this chain's FabricDef root or
    /// resolved expansion, if any (RT-ARCH-361).
    pub fn connector_catalog(
        &self,
    ) -> Option<&fabric_model::connector_geometry::CheckedConnectorCatalog> {
        self.connector_catalog.as_deref()
    }

    fn bind_connector_catalog(
        mut self,
        catalog: &fabric_model::connector_geometry::CheckedConnectorCatalog,
    ) -> Self {
        self.connector_catalog = Some(std::sync::Arc::new(catalog.clone()));
        self
    }

    /// Consume the witness and return the trusted value.
    pub fn into_inner(self) -> S {
        self.inner
    }
}

/// Trust-chain construction failures.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TrustError {
    #[error("certificate chain broken: expected in_hash {expected}, got {actual}")]
    ChainBroken {
        expected: TrustHash,
        actual: TrustHash,
    },
}

/// FabricDef root validation failures.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum FabricDefRootValidationError {
    #[error("invalid native source origins: {0}")]
    SourceOrigins(String),
    #[error("invalid native NVLink ownership: {0}")]
    NvlinkOwnership(String),
    #[error("invalid native reachability domains: {0}")]
    ReachabilityDomains(String),
    #[error("FabricDef could not be canonicalized for receipt hash: {0}")]
    Canonicalize(String),
    #[error(
        "FabricDef root from source '{source_class}' fails obligation '{obligation}': {reason}"
    )]
    Unmet {
        source_class: &'static str,
        obligation: &'static str,
        reason: String,
    },
}

fn mint_root_with_validator<S>(
    out: Unverified<S>,
    out_hash: TrustHash,
    obligation: &str,
    validator: &str,
) -> Validated<S> {
    let (inner, _) = out.into_parts();
    let link = CertLink::new(obligation, validator, TrustHash::new(ROOT_HASH), out_hash);
    Validated {
        inner,
        receipt: ValidationReceipt {
            links: vec![link],
            semantics_version: TRUST_SEMANTICS_VERSION.to_string(),
            schema_version: RECEIPT_SCHEMA_VERSION,
            tool_version: TRUST_TOOL_VERSION.to_string(),
        },
        connector_catalog: None,
    }
}

fn mint<In, Out>(
    prev: &Validated<In>,
    out: Unverified<Out>,
    link: CertLink,
) -> Result<Validated<Out>, TrustError> {
    let expected = prev.receipt.last_out_hash();
    if &link.in_hash != expected {
        return Err(TrustError::ChainBroken {
            expected: expected.clone(),
            actual: link.in_hash,
        });
    }

    let (inner, _) = out.into_parts();
    let mut links = prev.receipt.links.clone();
    links.push(link);
    Ok(Validated {
        inner,
        receipt: ValidationReceipt {
            links,
            semantics_version: prev.receipt.semantics_version.clone(),
            schema_version: prev.receipt.schema_version,
            tool_version: TRUST_TOOL_VERSION.to_string(),
        },
        connector_catalog: prev.connector_catalog.clone(),
    })
}

/// Validate a `FabricDef` root against its source class's complete semantic
/// obligation set, then mint `root.fabricdef`.
///
/// The canonical digest is computed only after every obligation passes and
/// serves solely as the receipt's byte identity. The receipt's validator
/// records [`FABRICDEF_ROOT_SEMANTICS_VERSION`] and the source class.
///
/// RT-ARCH-361: the caller passes the checked connector catalog it holds. The
/// root re-proves every cable assembly against it, including each strand-map
/// leg's active pair, and binds it so materialized-view admission reuses it.
/// There is no default: a caller without a catalog must construct and check
/// one explicitly. Admitting without a catalog does not compile:
///
/// ```compile_fail
/// let fabric = fabric_model::FabricDef::new("no-catalog");
/// let _ = fabric_trust::validate_fabricdef_root(
///     fabric_trust::FabricDefRootSource::Generated,
///     None,
///     fabric_model::Unverified::new(fabric, fabric_trust::trust_provenance("doc")),
/// );
/// ```
///
/// The same call with a checked catalog compiles:
///
/// ```
/// let fabric = fabric_model::FabricDef::new("checked-catalog");
/// let catalog =
///     fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin().unwrap();
/// let _ = fabric_trust::validate_fabricdef_root(
///     fabric_trust::FabricDefRootSource::Generated,
///     &catalog,
///     fabric_model::Unverified::new(fabric, fabric_trust::trust_provenance("doc")),
/// );
/// ```
pub fn validate_fabricdef_root<F>(
    source: FabricDefRootSource,
    connector_catalog: &fabric_model::connector_geometry::CheckedConnectorCatalog,
    fabric: Unverified<F>,
) -> Result<Validated<F>, FabricDefRootValidationError>
where
    F: StableFabricDefCarrier,
{
    let (hash, validator) = check_fabricdef_root(
        source,
        fabric.get().stable_fabric_def(),
        Some(connector_catalog),
        None,
    )?;
    Ok(
        mint_root_with_validator(fabric, hash, "root.fabricdef", &validator)
            .bind_connector_catalog(connector_catalog),
    )
}

/// Every `root.fabricdef` obligation, returning the receipt hash and validator
/// token. Only [`validate_fabricdef_root`] mints, and it always supplies a
/// checked connector catalog.
pub(crate) fn check_fabricdef_root(
    source: FabricDefRootSource,
    def: &FabricDef,
    connector_catalog: Option<&fabric_model::connector_geometry::CheckedConnectorCatalog>,
    known_capability: Option<fabric_model::binary_cable_map::BinaryCableCapability>,
) -> Result<(TrustHash, String), FabricDefRootValidationError> {
    // RT-ARCH-846: the digest reads the fabric and does not depend on the obligations, so it is
    // computed beside them; a failed obligation is reported first, as when the digest followed.
    // The obligations stay on the calling thread (they read its `TopologyScope`).
    let mut hash = None;
    let mut checks = fabric_model::serial_order::Ordered::<FabricDefRootValidationError>::new();
    checks.push_local(|| {
        check_fabricdef_obligations(source, def, connector_catalog, known_capability).map(drop)
    });
    checks.push(|| {
        hash = Some(
            fabric_def_identity(def)
                .map(|identity| TrustHash::new(identity.to_string()))
                .map_err(|error| FabricDefRootValidationError::Canonicalize(error.to_string()))?,
        );
        Ok(())
    });
    let outcome = checks.run();
    // The count is the calling thread's, so it is made here, once the obligations passed.
    if matches!(
        outcome,
        Ok(()) | Err(FabricDefRootValidationError::Canonicalize(_))
    ) {
        RECEIPT_DIGESTS.with(|count| count.set(count.get() + 1));
    }
    outcome?;
    let hash = hash.expect("the digest was computed");
    Ok((hash, source.receipt_validator(TRUST_TOOL_VERSION)))
}

thread_local! {
    static OBLIGATION_RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static RECEIPT_DIGESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static LOWER_VALIDATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn count_lower_validation() {
    LOWER_VALIDATIONS.with(|count| count.set(count.get() + 1));
}

/// How many times the calling thread has run the `root.fabricdef` obligations. A reopen runs
/// them once (RT-ARCH-760).
pub fn root_obligation_runs() -> usize {
    OBLIGATION_RUNS.with(|count| count.get())
}

/// How many times the calling thread has computed the `FabricDef` receipt digest. Only a
/// minted root needs it, so a reopen computes it once (RT-ARCH-760).
pub fn receipt_digests_computed() -> usize {
    RECEIPT_DIGESTS.with(|count| count.get())
}

/// How many times the calling thread has validated a graph's lowering against its fabric, in
/// `validate_lower_graph` or in a certificate check. A command validates one graph once
/// (RT-ARCH-760).
pub fn lower_validations_run() -> usize {
    LOWER_VALIDATIONS.with(|count| count.get())
}

/// The `root.fabricdef` obligations for one source class, without a digest. Returns the binary
/// cable capability, which a caller that has already validated the maps passes in
/// `known_capability` instead of validating them again.
pub(crate) fn check_fabricdef_obligations(
    source: FabricDefRootSource,
    def: &FabricDef,
    connector_catalog: Option<&fabric_model::connector_geometry::CheckedConnectorCatalog>,
    known_capability: Option<fabric_model::binary_cable_map::BinaryCableCapability>,
) -> Result<fabric_model::binary_cable_map::BinaryCableCapability, FabricDefRootValidationError> {
    use root_semantics::FabricDefRootObligation as O;
    OBLIGATION_RUNS.with(|count| count.set(count.get() + 1));
    // RT-ARCH-846: the obligations, the catalog check, the binary maps and the assemblies read
    // the same fabric and do not depend on each other, so they run side by side; the failure
    // reported is the first in this order, as when they ran one after another.
    let mut derived = None;
    let mut checks = fabric_model::serial_order::Ordered::new();
    for &obligation in source.obligations() {
        // A capability the caller already derived from these maps proves this obligation.
        if known_capability.is_some() && obligation == O::BinaryCablePositionMaps {
            continue;
        }
        let check = move || {
            root_semantics::check(obligation, def).map_err(|reason| match obligation {
                O::ReachabilityDomains => FabricDefRootValidationError::ReachabilityDomains(reason),
                O::NvlinkOwnership => FabricDefRootValidationError::NvlinkOwnership(reason),
                O::SourceOrigins => FabricDefRootValidationError::SourceOrigins(reason),
                _ => FabricDefRootValidationError::Unmet {
                    source_class: source.token(),
                    obligation: obligation.token(),
                    reason,
                },
            })
        };
        if matches!(obligation, O::NvlinkOwnership | O::BinaryCablePositionMaps) {
            // The first reads the caller's `TopologyScope`, which is thread-local; the second
            // is counted on the calling thread (`reopen_computes_once`) and costs nothing.
            checks.push_local(check);
        } else {
            checks.push(check);
        }
    }
    // RT-ARCH-740: the fabric is admitted against the catalog its own authored connectors extend
    // the built-in one with, never against another catalog the caller happens to hold.
    if let Some(catalog) = connector_catalog {
        checks.push(move || {
            if catalog.authored() != def.authored_connectors.as_slice() {
                return Err(FabricDefRootValidationError::Unmet {
                    source_class: source.token(),
                    obligation: "connector-catalog",
                    reason: fabric_model::check_words::CONNECTOR_CATALOG_DIFFERS.into(),
                });
            }
            Ok(())
        });
    }
    if known_capability.is_none() {
        let derived = &mut derived;
        checks.push_local(move || {
            *derived = Some(
                fabric_model::binary_cable_map::validate_binary_cable_position_maps(def).map_err(
                    |reason| FabricDefRootValidationError::Unmet {
                        source_class: source.token(),
                        obligation: "binary-cable-position-maps",
                        reason,
                    },
                )?,
            );
            Ok(())
        });
    }
    // RT-ARCH-341/361: the shared engine-free assembly checker, with the
    // caller's checked catalog so strand-map active pairs are re-proven.
    checks.push(move || {
        fabric_model::cable_assembly::validate_fabric_cable_assemblies(def, connector_catalog)
            .map_err(|reason| FabricDefRootValidationError::Unmet {
                source_class: source.token(),
                obligation: "cable-assemblies",
                reason,
            })
    });
    checks.run()?;
    Ok(known_capability
        .or(derived)
        .expect("a capability was given or derived"))
}

/// Validate and mint the `FabricDef -> FabricGraph` lowering witness.
pub fn validate_lower_graph<F>(
    prev: &Validated<F>,
    graph: Unverified<FabricGraph>,
) -> Result<Validated<FabricGraph>, LowerValidationError>
where
    F: StableFabricDefCarrier,
{
    let graph_hash = lower::graph_contract_hash(graph.get())?;
    graph
        .get()
        .verify_retained_files_unchanged()
        .map_err(|error| LowerValidationError::ArtifactDigest(error.to_string()))?;
    let unmet = validate_lower(prev.get().stable_fabric_def(), graph.get())?;
    graph
        .get()
        .verify_retained_files_unchanged()
        .map_err(|error| LowerValidationError::ArtifactDigest(error.to_string()))?;
    if !unmet.is_empty() {
        return Err(LowerValidationError::Unmet(unmet));
    }

    let link = CertLink::new(
        "lower.fabricdef_to_fabricgraph",
        TRUST_TOOL_VERSION,
        prev.receipt.last_out_hash().clone(),
        graph_hash,
    );
    mint(prev, graph, link).map_err(LowerValidationError::Trust)
}

/// Validate and mint the `FabricDef -> MaterializedView` witness.
///
/// This convenience entry point proves the default materialization policy.
/// Call [`validate_materialized_view_with_policy`] when the view was produced
/// with a non-default length method, slack percentage, or unit setting.
pub fn validate_materialized_view<F>(
    prev: &Validated<F>,
    view: Unverified<MaterializedView>,
) -> Result<Validated<MaterializedView>, MaterializedValidationError>
where
    F: StableFabricDefCarrier,
{
    validate_materialized_view_with_policy(prev, view, fabric_model::MaterializeDefaults::default())
}

/// Validate and mint a `FabricDef -> MaterializedView` witness under the exact
/// policy supplied to the materializer.
///
/// This entry point accepts only policies that request connector, cable,
/// strand, and BOM emission: `skip_strands`, `skip_bom`, and
/// `skip_connectors` must all be false. This keeps intentionally elided
/// producer modes out of the minting path; it does not by itself prove every
/// materialized collection complete. RT-ARCH-034 tracks the remaining
/// materialized-family bijection work.
///
/// The receipt output hash is domain-separated over both the complete view
/// digest and every [`fabric_model::MaterializeDefaults`] field. Consequently,
/// policies remain distinct even when explicit source facts make their emitted
/// view bytes identical.
pub fn validate_materialized_view_with_policy<F>(
    prev: &Validated<F>,
    view: Unverified<MaterializedView>,
    policy: fabric_model::MaterializeDefaults,
) -> Result<Validated<MaterializedView>, MaterializedValidationError>
where
    F: StableFabricDefCarrier,
{
    // Exhaustive destructuring is intentional: a newly added producer policy
    // field must be classified as authoritative or diagnostic-only here.
    let fabric_model::MaterializeDefaults {
        length_method: _,
        slack_pct: _,
        units: _,
        skip_strands,
        skip_bom,
        skip_connectors,
    } = policy;
    let mut unsupported_fields = Vec::new();
    if skip_strands {
        unsupported_fields.push("skip_strands");
    }
    if skip_bom {
        unsupported_fields.push("skip_bom");
    }
    if skip_connectors {
        unsupported_fields.push("skip_connectors");
    }
    if !unsupported_fields.is_empty() {
        return Err(
            MaterializedValidationError::UnsupportedAuthoritativeProjection {
                fields: unsupported_fields,
            },
        );
    }

    let view_hash = materialized::materialized_view_hash(view.get(), policy)
        .map_err(|error| MaterializedValidationError::Canonicalize(error.to_string()))?;
    // RT-ARCH-361: admission re-proves every assembly against the checked
    // catalog the predecessor bound; a chain that bound none cannot admit.
    let connector_catalog = prev
        .connector_catalog()
        .ok_or(MaterializedValidationError::UnboundConnectorCatalog)?;
    let fabric = prev.get().stable_fabric_def();
    if let Err(reason) = fabric_model::cable_assembly::validate_fabric_cable_assemblies(
        fabric,
        Some(connector_catalog),
    ) {
        return Err(MaterializedValidationError::Unmet(vec![
            MaterializedUnmet::InvalidCableAssembly { reason },
        ]));
    }
    let unmet = materialized::validate_materialized_with_catalog(
        fabric,
        view.get(),
        policy,
        connector_catalog.profiles(),
    );
    if !unmet.is_empty() {
        return Err(MaterializedValidationError::Unmet(unmet));
    }

    let link = CertLink::new(
        "materialize.fabricdef_to_materialized_view",
        TRUST_TOOL_VERSION,
        prev.receipt.last_out_hash().clone(),
        view_hash,
    );
    mint(prev, view, link).map_err(MaterializedValidationError::Trust)
}

/// Convenience provenance for trusted-core tests and adapters.
pub fn trust_provenance(source: impl Into<String>) -> Provenance {
    Provenance::with_source("fabric-trust", source)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unverified_unit(source: &str) -> Unverified<()> {
        Unverified::new((), Provenance::with_source("fabric-trust-test", source))
    }

    #[test]
    fn mint_rejects_broken_receipt_chain() {
        let root = mint_root_with_validator(
            unverified_unit("root"),
            TrustHash::new("unit-root"),
            "root.unit",
            TRUST_TOOL_VERSION,
        );
        let link = CertLink::new(
            "unit.next",
            TRUST_TOOL_VERSION,
            TrustHash::new("wrong-input-hash"),
            TrustHash::new("unit-next"),
        );

        let err = mint(&root, unverified_unit("next"), link).expect_err("broken chain must reject");

        assert_eq!(
            err,
            TrustError::ChainBroken {
                expected: TrustHash::new("unit-root"),
                actual: TrustHash::new("wrong-input-hash"),
            }
        );
    }
}
