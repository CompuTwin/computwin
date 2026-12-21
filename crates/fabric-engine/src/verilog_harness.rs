//! RT-ARCH-105: native lowering of multi-ended passive cable harnesses.
//!
//! A cable specification with `breakouts` is one harness. The common face is
//! the one lane group holding every breakout upstream. Every other lane group
//! is a multi-lane branch face (RT-ARCH-122) that mates one whole device face
//! lane i to lane i or stays wholly dark, and every ungrouped terminal is a
//! single-pair branch face. An explicit `cable.assembly.strands` map gives the
//! manufacturer's passive position continuity. Each breakout names one common
//! lane and the branch lane it reaches; that declaration must equal the active
//! legs (common pair, branch face, branch pair) the strand map carries between
//! catalogued active pairs. No lane is derived from strand count and no map is
//! derived from lane order.
//!
//! The harness becomes one `CableAssemblyDef` and one logical connection per
//! carried active lane, each listing the harness as its single physical
//! segment. It emits no `ConnectorDef` and no mate key, so binary mate keys keep
//! exactly two equal-profile ends.
use crate::verilog::BoundComponents;
use anyhow::{bail, ensure, Context, Result};
use fabric_model::cable_assembly::{
    AssemblyLeg, AssemblyStrand, AssemblyTerminalRole, AssemblyTermination, CableAssemblyDef,
    CableAssemblyTerminal, CABLE_ASSEMBLY_SCHEMA_VERSION,
};
use fabric_model::connector_geometry::ConnectorSpec;
use fabric_model::CableMedium;
use fabric_verilog::{
    identity::escape,
    specification::{self as spec, BoundSpecification, ComponentKind},
};
use std::collections::{BTreeMap, BTreeSet};

/// The checked connector catalog of a design: the built-in catalog extended by the connectors its
/// specifications author (RT-ARCH-740), selected and checked once by the lowering that reads the
/// specifications (RT-ARCH-104) and borrowed by every cable, terminal and panel terminal.
pub(crate) type Catalog = fabric_model::breakout::CheckedConnectorCatalog;

/// Resolve one authored connector spelling strictly through the design's
/// catalog (the built-in optical shells and sourced electrical cages, RT-ARCH-766, and the
/// connectors the design authors, RT-ARCH-740).
///
/// Only an exact catalog key resolves; lowering stores it unchanged. An alias
/// of a key (another case, or a `ConnectorType` alias such as `LC`) is
/// rejected with the key to write. A position-only `customN`/`strandsN`
/// spelling has a profile only if the design's connector catalog defines it. A
/// citation-gap cage keeps its sourced reason.
pub(crate) fn authored_connector(
    catalog: &Catalog,
    owner: &str,
    terminal: &str,
    spelling: &str,
) -> Result<(String, ConnectorSpec)> {
    if let Some(profile) = catalog.get(spelling) {
        return Ok((spelling.to_owned(), profile.clone()));
    }
    let key = catalog
        .profiles()
        .keys()
        .find(|key| key.eq_ignore_ascii_case(spelling))
        .cloned();
    let parsed = spelling.parse::<fabric_model::ConnectorType>().ok();
    if let Some(key) = key.or_else(|| {
        parsed
            .and_then(fabric_model::ConnectorType::standard_profile_name)
            .map(str::to_owned)
    }) {
        bail!("{owner}/{terminal} uses connector '{spelling}'; write the catalog key '{key}'");
    }
    if matches!(parsed, Some(fabric_model::ConnectorType::Custom(_))) {
        bail!(
            "{owner}/{terminal} uses position-only connector '{spelling}'; define it in the design's connector catalog (RT-ARCH-740: a `connectors` entry of a specification file) or write a catalog connector"
        );
    }
    if fabric_model::electrical_contacts::CITATION_GAPS
        .iter()
        .any(|(gap, _)| *gap == spelling)
    {
        let error = fabric_model::electrical_contacts::electrical_connector(spelling)
            .err()
            .unwrap_or_default();
        bail!("{owner}/{terminal}: {error}");
    }
    bail!(
        "{owner}/{terminal} uses unknown connector '{spelling}'; it is neither in the built-in connector catalog nor defined in the design's connector catalog (a `connectors` entry of one of its specification files)"
    )
}

/// The leg profile of one harness connector: the neutral optical catalog for
/// fiber, only the sourced electrical contact catalog for copper (RT-ARCH-105
/// schema 2), where an unsourced connector is a by-name citation gap.
fn profile(
    catalog: &Catalog,
    path: &str,
    medium: CableMedium,
    connector: &str,
) -> Result<ConnectorSpec> {
    if medium == CableMedium::Fiber {
        // The catalog also holds electrical cage profiles and authored electrical connectors.
        ensure!(
            !catalog.is_electrical(connector),
            "fiber cable harness {path} uses electrical connector {connector}"
        );
        return catalog.get(connector).cloned().with_context(|| {
            format!("cable harness {path} uses uncatalogued connector {connector}")
        });
    }
    catalog
        .electrical_profile(connector)
        .map_err(|error| anyhow::anyhow!("cable harness {path}: {error}"))
}

/// True for a cable specification lowered as a multi-ended harness.
pub(crate) fn is_harness(bound: &BoundSpecification) -> bool {
    bound.specification.kind == ComponentKind::Cable && !bound.specification.breakouts.is_empty()
}

/// One branch face: an ungrouped terminal carrying at most one active pair, or
/// a branch lane group whose ordered lanes are its connector's active pairs.
pub(crate) struct Branch<'a> {
    pub id: &'a str,
    pub lanes: Vec<&'a spec::Terminal>,
    pub grouped: bool,
}

/// Specification-derived harness shape: terminals unmated, strands canonical.
pub(crate) struct Harness<'a> {
    pub common: &'a spec::LaneGroup,
    pub branches: Vec<Branch<'a>>,
    pub template: CableAssemblyDef,
    pub legs: Vec<AssemblyLeg>,
    pub length: fabric_model::Length,
    pub medium: CableMedium,
}

fn connector<'a>(path: &str, terminal: &'a spec::Terminal) -> Result<&'a str> {
    terminal.connector.as_deref().with_context(|| {
        format!(
            "cable harness {path} terminal {} needs an explicit connector",
            escape(&terminal.id)
        )
    })
}

/// The ordered terminals of one validated lane group.
fn members<'a>(
    specification: &'a spec::ComponentSpecification,
    group: &spec::LaneGroup,
) -> Result<Vec<&'a spec::Terminal>> {
    group
        .terminals
        .iter()
        .map(|id| {
            specification
                .terminals
                .iter()
                .find(|t| &t.id == id)
                .context("validated lane terminal")
        })
        .collect()
}

/// The common face is the one lane group holding every breakout upstream.
pub(crate) fn common_face<'a>(
    path: &str,
    specification: &'a spec::ComponentSpecification,
) -> Result<&'a spec::LaneGroup> {
    let upstream_groups: BTreeSet<&str> = specification
        .breakouts
        .iter()
        .map(|b| {
            specification
                .lane_groups
                .iter()
                .find(|group| group.terminals.contains(&b.upstream))
                .map_or("", |group| group.id.as_str())
        })
        .collect();
    match upstream_groups.iter().next() {
        Some(id) if upstream_groups.len() == 1 && !id.is_empty() => specification
            .lane_groups
            .iter()
            .find(|g| g.id == *id)
            .context("validated lane group"),
        _ => bail!(
            "cable harness {path} needs exactly one lane group as its common face holding every breakout upstream, got {upstream_groups:?}"
        ),
    }
}

/// Every other lane group is a branch face, followed by the scalar branches.
pub(crate) fn branch_faces<'a>(
    path: &str,
    specification: &'a spec::ComponentSpecification,
    common: &spec::LaneGroup,
) -> Result<Vec<Branch<'a>>> {
    let mut branches = Vec::new();
    for group in &specification.lane_groups {
        if group.id != common.id {
            branches.push(Branch {
                id: &group.id,
                lanes: members(specification, group)?,
                grouped: true,
            });
        }
    }
    for terminal in &specification.terminals {
        if terminal.lane_group.is_none() {
            branches.push(Branch {
                id: &terminal.id,
                lanes: vec![terminal],
                grouped: false,
            });
        }
    }
    ensure!(
        !branches.is_empty(),
        "cable harness {path} has no branch terminals"
    );
    Ok(branches)
}

pub(crate) fn missing_common_face(path: &str) -> String {
    format!("cable harness {path} common face must mate one device face")
}

/// Derive and check the harness shape from one bound cable specification.
pub(crate) fn harness<'a>(
    catalog: &Catalog,
    path: &str,
    bound: &'a BoundSpecification,
) -> Result<Harness<'a>> {
    let specification = &bound.specification;
    ensure!(is_harness(bound), "{path} is not a cable harness");
    let cable = specification
        .cable
        .as_ref()
        .with_context(|| format!("cable harness {path} lacks cable facts"))?;
    let medium = match cable.medium {
        spec::CableMedium::Fiber => CableMedium::Fiber,
        // A passive direct-attach copper harness (RT-ARCH-105 schema 2).
        spec::CableMedium::Copper => CableMedium::Copper,
    };
    let map = cable.assembly.as_ref().with_context(|| {
        format!(
            "cable harness {path} requires an explicit assembly strand map (cable.assembly.strands); RT-ARCH-105 never derives one from lane order"
        )
    })?;
    let common = common_face(path, specification)?;
    let lanes = members(specification, common)?;
    let common_connector = connector(path, lanes[0])?;
    let common_profile = profile(catalog, path, medium, common_connector)?;
    let strands = bound
        .cable
        .as_ref()
        .and_then(|c| c.positions)
        .with_context(|| format!("cable harness {path} has unknown strands"))?;
    // The cable's positions are its wired conductors: the strand map's length. A plug that
    // populates only some lanes wires fewer than its connector holds, the rest being empty
    // (RT-ARCH-1000); more than the connector holds never fits.
    ensure!(
        strands <= u64::from(common_profile.position_count),
        "cable harness {path} strand count {strands} disagrees with common connector capacity {}",
        common_profile.position_count
    );
    // A full plug is checked by the assembly's capacity conservation; a partial one states
    // exactly the conductors its strand map wires.
    ensure!(
        strands == u64::from(common_profile.position_count)
            || strands == map.strands.len() as u64,
        "cable harness {path} strand count {strands} disagrees with its strand map of {} strands (a plug that populates some lanes states the conductors it wires, RT-ARCH-1000)",
        map.strands.len()
    );
    let branches = branch_faces(path, specification, common)?;
    let mut terminals = vec![CableAssemblyTerminal {
        id: common.id.clone(),
        role: AssemblyTerminalRole::Common,
        connector_type: Some(common_connector.to_owned()),
        positions: u16::from(common_profile.position_count),
        termination: AssemblyTermination::Unmated {},
    }];
    let mut face_ids = BTreeSet::from([common.id.as_str()]);
    for branch in &branches {
        ensure!(
            face_ids.insert(branch.id),
            "cable harness {path} face identity {} is ambiguous",
            escape(branch.id)
        );
        let connector = connector(path, branch.lanes[0])?;
        let profile = profile(catalog, path, medium, connector)?;
        // The specification layer fixes each lane group at its connector's
        // active-pair count; an ungrouped branch carries at most one pair.
        if !branch.grouped {
            ensure!(
                profile.active_pairs.len() <= 1,
                "unsupported cable harness branch {path}/{}: one ungrouped terminal carries at most one active pair; author a branch lane group for a multi-lane face",
                escape(branch.id)
            );
        }
        terminals.push(CableAssemblyTerminal {
            id: branch.id.to_owned(),
            role: AssemblyTerminalRole::Branch,
            connector_type: Some(connector.to_owned()),
            positions: u16::from(profile.position_count),
            termination: AssemblyTermination::Unmated {},
        });
    }
    let mut canonical: Vec<AssemblyStrand> = map
        .strands
        .iter()
        .map(|strand| {
            if strand.b.terminal == common.id && strand.a.terminal != common.id {
                AssemblyStrand {
                    a: strand.b.clone(),
                    b: strand.a.clone(),
                }
            } else {
                strand.clone()
            }
        })
        .collect();
    canonical.sort();
    // An unknown length is missing facts; a known one must be an exact
    // positive length (RT-ARCH-766, RT-ARCH-797).
    let length = bound
        .facts
        .get("length")
        .filter(|q| q.value.is_some())
        .ok_or_else(|| {
            crate::verilog_constraints::missing_length(&format!("cable harness {path}"))
        })?;
    let length = length
        .exact_length()
        .ok()
        .flatten()
        .filter(|length| *length > fabric_model::Length::ZERO)
        .with_context(|| format!("cable harness {path} length must be an exact positive length"))?;
    let template = CableAssemblyDef {
        schema_version: CABLE_ASSEMBLY_SCHEMA_VERSION,
        id: path.to_owned(),
        part: crate::verilog::authored_device_part(specification),
        medium,
        length_nm: Some(length),
        terminals,
        strands: canonical,
        members: Vec::new(),
    };
    template
        .validate_shape()
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let legs = template
        .active_legs(catalog)
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let carried: BTreeSet<(usize, &str, usize)> = legs
        .iter()
        .map(|leg| (leg.from_pair, leg.to_terminal.as_str(), leg.to_pair))
        .collect();
    let mut declared = BTreeSet::new();
    for breakout in &specification.breakouts {
        let lane = common
            .terminals
            .iter()
            .position(|t| t == &breakout.upstream)
            .with_context(|| {
                format!(
                    "cable harness {path} breakout {} upstream {} is not a common-face lane",
                    breakout.id, breakout.upstream
                )
            })?;
        let [target] = breakout.downstream.as_slice() else {
            bail!(
                "cable harness {path} breakout {} must reach exactly one branch lane",
                breakout.id
            );
        };
        // A breakout names the branch lane it reaches: an ungrouped branch
        // terminal (its only pair) or one lane of a branch lane group.
        let reached = branches.iter().find_map(|branch| {
            branch
                .lanes
                .iter()
                .position(|t| &t.id == target)
                .map(|pair| (branch.id, pair))
        });
        let Some((branch, pair)) = reached else {
            bail!(
                "cable harness {path} breakout {} downstream {target} is not a branch face",
                breakout.id
            );
        };
        declared.insert((lane, branch, pair));
    }
    ensure!(
        declared == carried,
        "cable harness {path} breakouts {declared:?} disagree with the active legs {carried:?} its strand map carries"
    );
    Ok(Harness {
        common,
        branches,
        template,
        legs,
        length,
        medium,
    })
}

/// Whether branch `index` of the harness ends on a connector that carries exactly one active pair:
/// a single-lane branch face then records its lane as the lane port of its termination.
pub(crate) fn single_pair_branch(
    catalog: &Catalog,
    path: &str,
    shape: &Harness<'_>,
    index: usize,
) -> bool {
    shape.template.terminals[index + 1]
        .connector_type
        .as_deref()
        .and_then(|c| {
            profile(catalog, path, shape.medium, c)
                .ok()
                .map(|p| p.active_pairs.len())
        })
        == Some(1)
}

/// Bind-time admission of one harness specification.
pub(crate) fn validate(catalog: &Catalog, path: &str, bound: &BoundSpecification) -> Result<()> {
    harness(catalog, path, bound).map(|_| ())
}

/// Persisted admission: every harness has exactly its specification-derived
/// assembly record, and every assembly belongs to a captured harness.
pub fn validate_persisted(
    components: &BoundComponents,
    fabric: &fabric_model::FabricDef,
) -> Result<()> {
    let catalog = fabric
        .checked_connector_catalog()
        .map_err(anyhow::Error::msg)?;
    let mut expected = BTreeMap::new();
    for (path, bound) in components {
        if is_harness(bound) {
            expected.insert(path.as_str(), harness(&catalog, path, bound)?.template);
        }
    }
    let mut seen = BTreeSet::new();
    for assembly in &fabric.cable_assemblies {
        let template = expected.get(assembly.id.as_str()).with_context(|| {
            format!(
                "persisted cable assembly {} has no captured harness specification",
                assembly.id
            )
        })?;
        ensure!(
            seen.insert(assembly.id.as_str()),
            "duplicate persisted cable assembly {}",
            assembly.id
        );
        let mut shape = assembly.clone();
        for (index, terminal) in shape.terminals.iter_mut().enumerate() {
            let mated = matches!(terminal.termination, AssemblyTermination::Mated { .. });
            ensure!(
                mated || (index > 0 && terminal.termination == AssemblyTermination::Unmated {}),
                "persisted cable assembly {} terminal {} has an unsupported termination",
                assembly.id,
                terminal.id
            );
            if let AssemblyTermination::Mated {
                bind_port,
                lane_ports,
            } = &terminal.termination
            {
                if let Some((owner, _)) = bind_port.rsplit_once('/') {
                    if let Some(component) = components
                        .get(owner)
                        .filter(|bound| bound.specification.kind == ComponentKind::Panel)
                    {
                        let panel = component
                            .specification
                            .panel
                            .as_ref()
                            .context("captured panel lacks its physical faces")?;
                        let mut faces = crate::verilog_lanes::panel_faces(
                            &catalog,
                            &component.specification,
                            &panel.front,
                        )?;
                        faces.extend(crate::verilog_lanes::panel_faces(
                            &catalog,
                            &component.specification,
                            &panel.back,
                        )?);
                        let face = faces.iter().find(|face| format!("{owner}/{}", escape(face.id)) == *bind_port)
                        .with_context(|| format!("persisted cable assembly {} binds an unknown panel face {bind_port}", assembly.id))?;
                        let expected: Vec<String> = face
                            .lanes
                            .iter()
                            .map(|lane| format!("{owner}/{}", escape(lane)))
                            .collect();
                        ensure!(lane_ports == &expected && terminal.connector_type.as_deref() == Some(face.connector),
                        "persisted cable assembly {} panel face {bind_port} differs from captured connector or ordered lanes", assembly.id);
                    }
                }
            }
            terminal.termination = AssemblyTermination::Unmated {};
        }
        ensure!(
            serde_json::to_value(&shape)? == serde_json::to_value(template)?,
            "persisted cable assembly {} differs from its captured harness specification",
            assembly.id
        );
    }
    ensure!(
        seen.len() == expected.len(),
        "captured cable harness lacks its persisted cable assembly"
    );
    fabric_model::cable_assembly::validate_cable_assemblies(fabric, &catalog)
        .map_err(|error| anyhow::anyhow!("{error}"))
}
