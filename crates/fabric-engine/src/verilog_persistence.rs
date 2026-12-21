//! Producer-owned persisted metadata, separate from the language-independent artifact codec.
use crate::verilog_resolution::ResolutionEvidence;
use anyhow::{bail, ensure, Context, Result};
use fabric_verilog::{
    constraints::ConstraintSet,
    elaborate::Evidence,
    specification::{
        BoundCable, BoundMode, BoundNumaTopology, BoundQuantity, BoundSpecification,
        ComponentSpecification,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// A native producer label cannot be interpreted independently of its host.
/// Rebuild legacy absolute-label models from their authored project; reopening
/// never guesses a source root or consults the reader's filesystem.
#[derive(Debug)]
pub struct NativeSourcePathError {
    pub context: &'static str,
    pub path: String,
}
impl std::fmt::Display for NativeSourcePathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} path must be canonical project-relative metadata: {}",
            self.context, self.path
        )
    }
}
impl std::error::Error for NativeSourcePathError {}

fn validate_relative_source_label(context: &'static str, path: &str) -> Result<()> {
    let mut normal = false;
    let valid = !path.is_empty()
        && !path.contains('\\')
        && !path.as_bytes().get(1).is_some_and(|byte| *byte == b':')
        && path.split('/').all(|part| match part {
            "" | "." => false,
            ".." => !normal,
            _ => {
                normal = true;
                true
            }
        })
        && normal;
    if !valid {
        return Err(NativeSourcePathError {
            context,
            path: path.into(),
        }
        .into());
    }
    Ok(())
}

/// [`validate_native_source_labels_of`] over what it reads: the captured inputs, the source origins of
/// the model and the source of each aggregate member cell. Shared by the flat encoder and the term
/// track (RT-ARCH-814 step 7j), so the words are one.
pub(crate) fn validate_native_source_labels_of<'a>(
    evidence: &Evidence,
    source_origins: Option<&fabric_model::source_origins::SourceOrigins>,
    aggregate_member_sources: impl IntoIterator<Item = &'a str>,
) -> Result<()> {
    let mut inputs = BTreeMap::new();
    for input in &evidence.inputs {
        let label = input
            .path
            .to_str()
            .context("native source label is not UTF-8")?;
        validate_relative_source_label("producer input", label)?;
        ensure!(
            inputs.insert(label, input.sha256.as_str()).is_none(),
            "duplicate native source label {label}"
        );
    }
    if let Some(origins) = source_origins {
        for document in &origins.documents {
            validate_relative_source_label("source origin", &document.path)?;
            ensure!(
                inputs.get(document.path.as_str()).copied() == Some(document.sha256.as_str()),
                "source origin project-relative path/digest is absent from captured inputs: {}",
                document.path
            );
        }
    }
    for source in aggregate_member_sources {
        let (document, _) = source
            .rsplit_once(':')
            .context("aggregate member source has no location range")?;
        validate_relative_source_label("aggregate member", document)?;
    }
    Ok(())
}

/// Format of this producer's metadata, independent of the native artifact envelope. Every
/// persisted model names exactly this token as `component_encoding`.
pub const COMPONENT_ENCODING: &str = fabric_model::binary_cable_map::COMPONENT_REFERENCES_ENCODING;

/// The name serde writes for a switch tier (`snake_case`), the one the specification files and the
/// saved model spell; the stored key and the interning of bound copies both use it.
pub(crate) fn serialized_tier_name(tier: fabric_verilog::specification::SwitchTier) -> String {
    serde_json::to_value(tier)
        .ok()
        .and_then(|name| name.as_str().map(str::to_owned))
        .expect("a switch tier serializes as its name")
}

/// The key of a persisted specification: its id, with the parameters of its expanded runs when
/// it was expanded from terminal templates (`id@NAME=value,...`), then, when the constraints gave
/// its switch instance a tier other than the authored one, the tier (`...#switch_tier=spine`,
/// RT-ARCH-970). The two suffixes combine: `id@PORTS=4#switch_tier=spine`. An authored id has no
/// character restriction, so a key can in principle equal another definition's; the content
/// check of [`ComponentTables::add`] then refuses it ("conflicting specification"), never merges.
fn persisted_specification_key(specification: &ComponentSpecification) -> String {
    let mut key = match &specification.expanded_under {
        Some(under) => format!("{}@{under}", specification.id),
        None => specification.id.clone(),
    };
    if specification.tier_overridden {
        if let Some(tier) = specification.switch_tier {
            key.push_str("#switch_tier=");
            key.push_str(&serialized_tier_name(tier));
        }
    }
    key
}

#[derive(Serialize)]
struct ComponentReference<'a> {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    service_resources: &'a BTreeMap<String, BoundQuantity>,
    specification_id: String,
    facts: &'a BTreeMap<String, BoundQuantity>,
    modes: &'a BTreeMap<String, BoundMode>,
    cable: &'a Option<BoundCable>,
    numa: &'a Option<BoundNumaTopology>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnedComponentReference {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    service_resources: BTreeMap<String, BoundQuantity>,
    specification_id: String,
    facts: BTreeMap<String, BoundQuantity>,
    modes: BTreeMap<String, BoundMode>,
    cable: Option<BoundCable>,
    numa: Option<BoundNumaTopology>,
}

/// Content identity covers the complete resolved record and its exact specification.
/// JSON values give both borrowed encoding and owned decoding the same object order.
fn complete_binding_id(
    specification: &ComponentSpecification,
    reference: &impl Serialize,
) -> Result<String> {
    let mut hash = Sha256::new();
    hash.update(b"computwin.complete-binding.v1\0");
    hash.update(fabric_model::canonical_json::to_vec(&(
        specification,
        reference,
    ))?);
    Ok(format!("sha256:{:x}", hash.finalize()))
}

/// Check both links in a persisted binding before using it as an installed part
/// or as an operand in a rejected installation.
pub(crate) fn verify_complete_binding(
    id: &str,
    value: &Value,
    specifications: &BTreeMap<String, Value>,
) -> Result<()> {
    let reference = OwnedComponentReference::deserialize(value)?;
    let specification = ComponentSpecification::deserialize(
        specifications
            .get(&reference.specification_id)
            .context("binding has no component specification")?,
    )?;
    ensure!(
        persisted_specification_key(&specification) == reference.specification_id
            && complete_binding_id(&specification, &reference)? == id,
        "component binding identity mismatch: {id}"
    );
    Ok(())
}

/// The deduplicated component tables of a persisted model: each distinct specification once under
/// its key, each distinct complete binding once under its id. The flat encoder adds the bound
/// specification of every instance; the term build adds the one of every term
/// ([`crate::build::term_build::term_bindings`]); both give the same ids and the same values.
#[derive(Default)]
pub(crate) struct ComponentTables<'a> {
    specifications: BTreeMap<String, &'a ComponentSpecification>,
    bindings: BTreeMap<String, ComponentReference<'a>>,
    binding_ids: BTreeMap<Vec<u8>, String>,
}

impl<'a> ComponentTables<'a> {
    /// Record `bound` (at `path`, for the words of a conflict) and return its binding id.
    pub(crate) fn add(&mut self, path: &str, bound: &'a BoundSpecification) -> Result<String> {
        let BoundSpecification {
            service_resources,
            specification,
            facts,
            modes,
            cable,
            numa,
        } = bound;
        // One authored specification bound under different counts is several definitions with
        // one id; each is stored under the id and the parameters its runs followed.
        let key = persisted_specification_key(specification);
        if let Some(existing) = self.specifications.get(&key) {
            ensure!(
                std::ptr::eq(*existing, specification) || **existing == *specification,
                "conflicting specification {} at {path}",
                specification.id
            );
        } else {
            self.specifications.insert(key.clone(), specification);
        }
        let reference = ComponentReference {
            service_resources,
            specification_id: key,
            facts,
            modes,
            cable,
            numa,
        };
        // Specification identities have already been checked for conflicting content.
        // Hash the full specification only once per distinct complete binding.
        let key = serde_json::to_vec(&reference)?;
        let id = if let Some(id) = self.binding_ids.get(&key) {
            id.clone()
        } else {
            let id = complete_binding_id(specification, &reference)?;
            ensure!(
                self.bindings.insert(id.clone(), reference).is_none(),
                "conflicting component binding identity"
            );
            self.binding_ids.insert(key, id.clone());
            id
        };
        Ok(id)
    }

    /// The `component_specifications` and `component_bindings` values of the payload.
    pub(crate) fn into_values(self) -> Result<(Value, Value)> {
        Ok((
            serde_json::to_value(&self.specifications)?,
            serde_json::to_value(&self.bindings)?,
        ))
    }
}

/// The bound specification of the stored binding `binding_id`: the complete binding and the
/// specification it names, from the stored tables (`component_bindings`,
/// `component_specifications`), as the term model's `TermBindings` hold them.
pub fn bound_from_tables(
    specifications: &BTreeMap<String, Value>,
    bindings: &BTreeMap<String, Value>,
    binding_id: &str,
) -> Result<BoundSpecification> {
    let reference: OwnedComponentReference = serde_json::from_value(
        bindings
            .get(binding_id)
            .with_context(|| format!("missing component binding {binding_id}"))?
            .clone(),
    )?;
    let specification: ComponentSpecification = serde_json::from_value(
        specifications
            .get(&reference.specification_id)
            .with_context(|| format!("missing specification {}", reference.specification_id))?
            .clone(),
    )?;
    Ok(BoundSpecification {
        service_resources: reference.service_resources,
        specification,
        facts: reference.facts,
        modes: reference.modes,
        cable: reference.cable,
        numa: reference.numa,
    })
}

/// The captured modes of an explicitly forwarding switch, held to its binding.
pub fn bound_device_forwarding_modes(
    bound: &BoundSpecification,
) -> Result<Option<BTreeMap<String, Vec<fabric_model::internal_topology::InterfaceMode>>>> {
    if !crate::verilog_internal::forwards(bound) {
        return Ok(None);
    }
    crate::verilog_internal::check_forwarding(bound)?;
    Ok(Some(crate::verilog_internal::forwarding_port_modes(bound)))
}

/// The three component tables of the persisted model of `components`, as the payload holds them
/// under `component_specifications`, `component_bindings` and `components`.
pub struct ComponentValues {
    pub specifications: Value,
    pub bindings: Value,
    /// Instance path to the id of its complete binding.
    pub references: BTreeMap<String, String>,
}

/// The component tables of the flat build: what [`to_value`] saves under those three keys, without
/// the checks the encoder runs. The oracle of the term build's own tables
/// ([`crate::build::term_build::term_bindings`]).
pub fn component_values(components: &crate::verilog::BoundComponents) -> Result<ComponentValues> {
    let mut tables = ComponentTables::default();
    let mut references = BTreeMap::new();
    for (path, bound) in components {
        references.insert(path.clone(), tables.add(path, bound.as_ref())?);
    }
    let (specifications, bindings) = tables.into_values()?;
    Ok(ComponentValues {
        specifications,
        bindings,
        references,
    })
}

/// Bind attributed script paths and digests to captured producer inputs without opening sources.
/// Logical script paths remain producer labels; this is not checked source refinement.
pub(crate) fn validate_constraint_evidence(
    constraints: &ConstraintSet,
    resolution: &ResolutionEvidence,
    evidence: &Evidence,
) -> Result<()> {
    constraints.validate_source_origins()?;
    let captured = evidence
        .inputs
        .iter()
        .map(|input| input.sha256.as_str())
        .collect::<BTreeSet<_>>();
    for (path, digest) in &constraints.source_documents {
        validate_relative_source_label("constraint source", path)?;
        ensure!(
            evidence.inputs.iter().any(|input| {
                input.path == std::path::Path::new(path) && input.sha256 == *digest
            }),
            "constraint source path/digest is absent from captured producer inputs"
        );
    }
    for candidate in &resolution.candidates {
        if let Some(failure) = &candidate.constraint_failure {
            ensure!(
                !candidate.feasible && candidate.rejection.is_some(),
                "feasible candidate cannot carry a constraint rejection"
            );
            use fabric_verilog::constraint_diagnostics::ConstraintFailureClass;
            ensure!(
                matches!(
                    failure.class,
                    ConstraintFailureClass::HardRequirement
                        | ConstraintFailureClass::MissingRequiredTarget
                        | ConstraintFailureClass::ConflictingRequirements
                ),
                "candidate exclusion lacks hard constraint classification"
            );
            ensure!(
                !failure.diagnostics.is_empty(),
                "candidate rejection has no diagnostic evidence"
            );
            failure.validate()?;
            for diagnostic in &failure.diagnostics {
                for source in diagnostic.sources() {
                    // Persisted evidence always digests its documents.
                    let sha256 = source
                        .document
                        .sha256
                        .as_ref()
                        .context("persisted diagnostic source has no digest")?;
                    ensure!(
                        constraints.source_documents.get(&source.document.path) == Some(sha256),
                        "diagnostic source label/digest differs from captured constraint document"
                    );
                    ensure!(
                        captured.contains(sha256.as_str()),
                        "diagnostic source digest is absent from captured producer inputs"
                    );
                }
                // Every persisted rack reference names an elaborated HDL
                // instance, so the producer always binds its declaration; a
                // reference without one has been stripped, not omitted.
                if let Some(context) = &diagnostic.rack_placement {
                    let references = context
                        .rack
                        .iter()
                        .map(|rack| (&rack.path, rack.declaration.is_some()))
                        .chain(
                            context
                                .devices
                                .iter()
                                .map(|device| (&device.path, device.declaration.is_some())),
                        );
                    for (path, declared) in references {
                        ensure!(
                            declared,
                            "persisted rack diagnostic reference {path} has no HDL declaration"
                        );
                    }
                }
                for declaration in diagnostic
                    .rack_placement
                    .iter()
                    .flat_map(|context| context.declarations())
                {
                    // Both sides now carry canonical labels relative to the
                    // manifest. A suffix is insufficient to identify a document.
                    validate_relative_source_label(
                        "diagnostic HDL declaration",
                        &declaration.document.path,
                    )?;
                    ensure!(
                        evidence.inputs.iter().any(|input| {
                            input.path == std::path::Path::new(&declaration.document.path)
                                && Some(&input.sha256) == declaration.document.sha256.as_ref()
                        }),
                        "diagnostic HDL declaration is absent from captured producer inputs"
                    );
                }
            }
        }
    }
    Ok(())
}

/// The configured rate of one cable segment of a connection, as the capacity check reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SegmentRate {
    /// The segment names no selected cable configuration.
    NoConfiguration,
    /// The configuration states no rate.
    Unknown,
    Known(u64),
}

/// The checks one connection makes of the capacity slices at its two ends: the body of the loop of
/// [`validate_port_partitions`], shared with the term track (RT-ARCH-814 step 7j). `ends` are the
/// connection's endpoints with the capacity of the slice each names, `first_use` says whether the
/// endpoint is taken for the first time (a slice holds one realized connection), and `segments` are
/// the configured rates of the cable segments along it. The first failure is returned, endpoint by
/// endpoint, in the words of the flat check.
pub(crate) fn check_capacity_connection<'a>(
    ends: [Option<(&'a str, u64)>; 2],
    first_use: &mut impl FnMut(&'a str) -> bool,
    segments: impl Iterator<Item = SegmentRate> + Clone,
) -> Result<()> {
    for (endpoint, capacity) in ends.into_iter().flatten() {
        ensure!(
            first_use(endpoint),
            "port capacity slice has overlapping realized connections: {endpoint}"
        );
        ensure!(
            segments.clone().next().is_some(),
            "port capacity path lacks exact physical segment identities"
        );
        for segment in segments.clone() {
            let rate = match segment {
                SegmentRate::NoConfiguration => {
                    bail!("port capacity path lacks selected cable configuration")
                }
                SegmentRate::Unknown => bail!("port capacity path has unknown configured rate"),
                SegmentRate::Known(rate) => rate,
            };
            ensure!(
                rate > 0 && rate <= capacity,
                "configured cable rate exceeds fixed port capacity slice: {endpoint}"
            );
        }
    }
    Ok(())
}

/// The key under which a bound specification is persisted ([`persisted_specification_key`]).
pub(crate) fn specification_key(specification: &ComponentSpecification) -> String {
    persisted_specification_key(specification)
}

/// The body of the capacity check's connection loop, which the term track calls once per link
/// class (RT-ARCH-814 step 7j): its five messages, in the order the flat loop meets them.
#[cfg(test)]
mod capacity_connection_tests {
    use super::*;

    fn words(ends: [Option<(&str, u64)>; 2], taken: &[&str], segments: &[SegmentRate]) -> String {
        let mut occupied: BTreeSet<&str> = taken.iter().copied().collect();
        let error = check_capacity_connection(
            ends,
            &mut |endpoint| occupied.insert(endpoint),
            segments.iter().copied(),
        )
        .unwrap_err();
        format!("{error:#}")
    }

    #[test]
    fn a_connection_is_checked_endpoint_by_endpoint_with_the_flat_words() {
        let ok = [SegmentRate::Known(100)];
        // An end that is no slice is not checked.
        check_capacity_connection([None, None], &mut |_| true, [].into_iter()).unwrap();
        check_capacity_connection([Some(("a", 100)), None], &mut |_| true, ok.into_iter()).unwrap();
        assert_eq!(
            words([Some(("a", 100)), None], &["a"], &ok),
            "port capacity slice has overlapping realized connections: a"
        );
        assert_eq!(
            words([None, Some(("b", 100))], &[], &[]),
            "port capacity path lacks exact physical segment identities"
        );
        assert_eq!(
            words(
                [Some(("a", 100)), None],
                &[],
                &[SegmentRate::NoConfiguration]
            ),
            "port capacity path lacks selected cable configuration"
        );
        assert_eq!(
            words([Some(("a", 100)), None], &[], &[SegmentRate::Unknown]),
            "port capacity path has unknown configured rate"
        );
        assert_eq!(
            words([None, Some(("b", 100))], &[], &[SegmentRate::Known(101)]),
            "configured cable rate exceeds fixed port capacity slice: b"
        );
        assert_eq!(
            words([Some(("a", 100)), None], &[], &[SegmentRate::Known(0)]),
            "configured cable rate exceeds fixed port capacity slice: a"
        );
        // Each end is held to its own slice: the first passes, the second fails and is named.
        assert_eq!(
            words(
                [Some(("a", 100)), Some(("b", 50))],
                &[],
                &[SegmentRate::Known(80)]
            ),
            "configured cable rate exceeds fixed port capacity slice: b"
        );
    }

    /// Both ends are one slice only when they are one endpoint: a loop to itself overlaps.
    #[test]
    fn two_ends_on_one_endpoint_overlap() {
        let ok = [SegmentRate::Known(1)];
        assert_eq!(
            words([Some(("a", 1)), Some(("a", 1))], &[], &ok),
            "port capacity slice has overlapping realized connections: a"
        );
    }
}
