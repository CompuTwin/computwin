//! The pure pieces of the cable loop (RT-ARCH-814 step 4b.5b-1): what a cable type states and how
//! the rows of one cable follow from its type and its resolved ends. The flat lowering
//! (`verilog.rs`, `verilog_harness.rs`) and the term track (`build::routes`) both call these, so the
//! rows cannot drift between the tracks and the error words are the flat ones.
use crate::verilog_harness::Catalog;
use anyhow::{ensure, Context, Result};
use fabric_model::{
    binary_cable_map::BinaryCablePositionMap, cable_assembly::AssemblyLeg,
    connector_geometry::ConnectorSpec, ConnectionDef, ConnectorDef, Length,
};
use fabric_verilog::{
    identity::escape,
    specification::{self as spec, BoundSpecification, ComponentSpecification},
};
use std::collections::BTreeMap;

/// The end faces of a plain cable, in the specification's order: two lane groups of a lane cable,
/// otherwise its two terminals. Each is the face name and its terminals in lane order.
pub(crate) fn cable_ends<'a>(
    path: &str,
    specification: &'a ComponentSpecification,
) -> Result<Vec<(&'a str, Vec<&'a spec::Terminal>)>> {
    if specification.lane_groups.is_empty() {
        ensure!(
            specification.terminals.len() == 2,
            "multi-terminal cable {path} requires assembly lowering"
        );
        return Ok(specification
            .terminals
            .iter()
            .map(|t| (t.id.as_str(), vec![t]))
            .collect());
    }
    specification
        .lane_groups
        .iter()
        .map(|group| {
            let lanes = group
                .terminals
                .iter()
                .map(|id| {
                    specification
                        .terminals
                        .iter()
                        .find(|t| &t.id == id)
                        .context("validated lane terminal")
                })
                .collect::<Result<Vec<_>>>()?;
            Ok((group.id.as_str(), lanes))
        })
        .collect()
}

/// The connector of a cable end is the `connector` of the cable's terminal for that end
/// (RT-ARCH-974): the one spelling every terminal of the end states.
pub(crate) fn end_connector<'a>(
    path: &str,
    end: &str,
    terminals: &[&'a spec::Terminal],
) -> Result<&'a str> {
    let mut spelling: Option<&'a str> = None;
    for terminal in terminals {
        let own = terminal.connector.as_deref().with_context(|| {
            format!(
                "cable {path} end {} declares no connector",
                escape(&terminal.id)
            )
        })?;
        ensure!(
            *spelling.get_or_insert(own) == own,
            "cable {path} end {} states more than one connector ({} and {own})",
            escape(end),
            spelling.unwrap_or_default()
        );
    }
    spelling.with_context(|| format!("cable {path} end {} has no terminal", escape(end)))
}

/// The first checks of a plain cable (RT-ARCH-766): every connector spelling on it is an exact
/// catalog key, the connector of each end is catalogued and the ends agree on their positions,
/// fiber does not use an electrical cage and a copper cable of several lanes has one lane per
/// active pair of its connector (RT-ARCH-1004). Returns the profile of
/// the cable's ends (equal for both) and the connector of each end, in order (RT-ARCH-974).
pub(crate) fn check_cable_head<'a>(
    catalog: &Catalog,
    path: &str,
    cable: &spec::BoundCable,
    ends: &[(&str, Vec<&'a spec::Terminal>)],
) -> Result<(ConnectorSpec, Vec<&'a str>)> {
    let lanes = ends[0].1.len();
    for terminal in ends.iter().flat_map(|(_, terminals)| terminals) {
        if let Some(spelling) = terminal.connector.as_deref() {
            crate::verilog_harness::authored_connector(catalog, path, &terminal.id, spelling)?;
        }
    }
    let mut connectors = Vec::new();
    let mut head: Option<(ConnectorSpec, &str)> = None;
    for (name, terminals) in ends {
        let connector = end_connector(path, name, terminals)?;
        let (_, profile) =
            crate::verilog_harness::authored_connector(catalog, path, name, connector)?;
        let electrical = catalog.is_electrical(connector);
        ensure!(
            !(electrical && matches!(cable.medium, spec::CableMedium::Fiber)),
            "fiber cable {path} uses electrical connector {connector}"
        );
        if electrical && lanes > 1 {
            // Per-lane evidence is the catalog's: lane j of a cage is its active pair j
            // (RT-ARCH-740), so a straight cable carries one lane per active pair (RT-ARCH-1004).
            let evidence = catalog
                .electrical_profile(connector)
                .map_or(0, |profile| profile.active_pairs.len());
            ensure!(
                evidence == lanes,
                "cable {path} carries {lanes} lanes between {connector} cages whose catalog entry records {evidence} lane(s) (active pairs); author straight multi-lane copper as one cable with two whole lane faces of as many lanes as the connector has active pairs (RT-ARCH-1004)"
            );
        }
        match &head {
            None => head = Some((profile, connector)),
            Some((first, first_connector)) => ensure!(
                *first == profile,
                "cable {path} end {} connector {connector} has a different position profile than connector {first_connector} of its other end",
                escape(name)
            ),
        }
        connectors.push(connector);
    }
    let (profile, _) = head.context("a cable has ends")?;
    Ok((profile, connectors))
}

/// RT-ARCH-797: any length unit, held exactly as whole nanometers. RT-ARCH-794: an omitted length
/// is still missing, but an explicitly unknown one is unknown with its authored reason.
pub(crate) fn cable_length(
    path: &str,
    bound: &BoundSpecification,
) -> Result<(Option<Length>, Option<String>)> {
    let length = bound
        .facts
        .get("length")
        .ok_or_else(|| crate::verilog_constraints::missing_length(path))?
        .exact_length()
        .map_err(anyhow::Error::msg)?;
    match length {
        Some(length) => {
            ensure!(
                length > Length::ZERO,
                "cable {path} length must be positive"
            );
            Ok((Some(length), None))
        }
        None => Ok((
            None,
            Some(
                crate::verilog_internal::authored_unknown_length_reason(&bound.specification)
                    .with_context(|| format!("cable {path} length is unknown without a reason"))?,
            ),
        )),
    }
}

/// The position count and the positions of one lane: the count agrees with the connector.
pub(crate) fn cable_positions(
    path: &str,
    catalog: &Catalog,
    cable: &spec::BoundCable,
    connector: &str,
    profile: &ConnectorSpec,
    lanes: usize,
) -> Result<(u16, u16)> {
    let positions: u16 = cable
        .positions
        .context("missing cable position count")?
        .try_into()
        .context("cable position count exceeds native range")?;
    ensure!(positions == u16::from(profile.position_count),
        "cable {path} position count {positions} disagrees with connector capacity {}; partial population requires an explicit position mapping",profile.position_count);
    let lane_positions =
        crate::verilog_lanes::cable_lane_positions(catalog, connector, positions, lanes)
            .with_context(|| format!("cable {path} lanes"))?;
    Ok((positions, lane_positions))
}

/// The binary position map of the cable, if it has one, and the lane each lane of end 0 reaches on
/// end 1 (the map's `lane_from`, else the identity).
pub(crate) fn lane_destinations_of(
    path: &str,
    specification: &ComponentSpecification,
    lanes: usize,
) -> Result<(Option<BinaryCablePositionMap>, Vec<usize>)> {
    let mapping = crate::verilog_binary_cable_map::from_specification(path, specification)?;
    let lane_destinations = if let Some(mapping) = &mapping {
        (0..lanes)
            .map(|lane| {
                mapping
                    .lane_from(&mapping.connector_a, lane)
                    .map_err(anyhow::Error::msg)
            })
            .collect::<Result<Vec<_>>>()?
    } else {
        (0..lanes).collect()
    };
    Ok((mapping, lane_destinations))
}

/// RT-ARCH-817: a manufactured polarity type is a map of the cable's positions. It must respect
/// the lane structure the cable has: every lane lands on the lane the lane map sends it to, with
/// its two positions kept together. The check needs the lanes of the cable to be the active pairs
/// of its connector; a face that is not lane granular names no lane, and its polarity is only
/// composed where the lane is known.
pub(crate) fn check_polarity(
    path: &str,
    specification: &ComponentSpecification,
    profile: &ConnectorSpec,
    lanes: usize,
    lane_destinations: &[usize],
) -> Result<Option<fabric_model::PolarityType>> {
    let polarity = specification
        .cable
        .as_ref()
        .and_then(|cable| cable.polarity);
    if let Some(polarity) = polarity {
        if lanes == profile.active_pairs.len() {
            fabric_model::polarity::check_lane_map(polarity, profile, lane_destinations)
                .map_err(|message| anyhow::anyhow!("cable {path}: {message}"))?;
        }
    }
    Ok(polarity)
}

/// What a plain cable states once, whatever its ends: the part of one lane connection.
pub(crate) struct LaneFacts<'a> {
    pub positions: u16,
    pub length: Option<Length>,
    pub length_unknown: &'a Option<String>,
    pub medium: fabric_model::CableMedium,
    pub polarity: Option<fabric_model::PolarityType>,
}

/// Logical continuity is per lane; the physical cable is one mate group: lane `l` runs from lane
/// `l` of end 0 to lane `lane_destinations[l]` of end 1.
pub(crate) fn lane_connections(
    path: &str,
    ends: [&[String]; 2],
    lane_destinations: &[usize],
    facts: &LaneFacts<'_>,
) -> Vec<ConnectionDef> {
    (0..ends[0].len())
        .map(|lane| ConnectionDef {
            src_path: ends[0][lane].clone(),
            dst_path: ends[1][lane_destinations[lane]].clone(),
            positions: facts.positions,
            length_nm: facts.length,
            length_unknown: facts.length_unknown.clone(),
            cable_name: Some(path.to_owned()),
            segment_cable_ids: vec![path.to_owned()],
            bundle_name: None,
            medium: facts.medium,
            mate_key: None,
            // One cable with a stated type; a passive path of several cables says none.
            polarity: facts.polarity,
        })
        .collect()
}

/// The connector row of one end face of a plain cable.
pub(crate) fn connector_row(
    path: &str,
    end: &str,
    connector: &str,
    face: &str,
    length: Option<Length>,
    part: Option<fabric_model::PartSpec>,
    medium: fabric_model::CableMedium,
) -> ConnectorDef {
    ConnectorDef {
        id: fabric_model::connector_id::ConnectorId::Opaque(
            format!("{path}/{}", escape(end)).into(),
        ),
        connector_type: connector.to_owned(),
        bind_port: Some(face.to_owned()),
        parent: None,
        parent_index: None,
        position: None,
        mate_key: Some(path.to_owned()),
        authored_cable_id: Some(path.to_owned()),
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: length.map(Length::meters),
        part,
        medium: Some(medium),
    }
}

/// The logical lanes of one harness: one connection per carried leg whose branch is mated. A leg
/// hands over at a panel face port carries the harness identity so panel composition can chain it
/// with the binary remainder; a direct device-to-device leg keeps no per-leg cable name.
pub(crate) fn leg_connections(
    path: &str,
    legs: &[AssemblyLeg],
    common_ports: &[String],
    branch_ports: &BTreeMap<&str, Vec<String>>,
    terminals: &[fabric_model::cable_assembly::CableAssemblyTerminal],
    length: Length,
    medium: fabric_model::CableMedium,
    panel_port: &dyn Fn(&str) -> bool,
) -> Result<Vec<ConnectionDef>> {
    let mut connections = Vec::new();
    for leg in legs {
        let Some(branch) = branch_ports.get(leg.to_terminal.as_str()) else {
            continue; // Both ends must be mated for a logical leg.
        };
        let dst_path = branch
            .get(leg.to_pair)
            .with_context(|| format!("cable harness {path} leg reaches an unmated branch lane"))?
            .clone();
        let src_path = common_ports[leg.from_pair].clone();
        let hop = panel_port(&src_path) || panel_port(&dst_path);
        // RT-ARCH-968: the leg's strands are the lane positions of the branch it reaches, the
        // value a plain cable on that connector would carry.
        let positions = terminals
            .iter()
            .find(|terminal| terminal.id == leg.to_terminal)
            .with_context(|| format!("cable harness {path} leg reaches an unknown branch"))?
            .leg_strands();
        connections.push(ConnectionDef {
            src_path,
            dst_path,
            positions,
            length_nm: Some(length),
            length_unknown: None,
            cable_name: hop.then(|| path.to_owned()),
            segment_cable_ids: vec![path.to_owned()],
            bundle_name: None,
            medium,
            mate_key: None,
            polarity: None,
        });
    }
    Ok(connections)
}

/// A direct multi-lane cable carries one logical connection per lane, so its instance path cannot
/// also name each lane relation. As for composed passive paths, the physical identity stays in
/// `segment_cable_ids` and the connectors: a cable name held by more than one connection is
/// cleared.
pub(crate) fn name_lane_relations(connections: &mut [ConnectionDef]) {
    let mut lane_relations = BTreeMap::<String, usize>::new();
    for connection in connections.iter() {
        if let Some(name) = &connection.cable_name {
            *lane_relations.entry(name.clone()).or_default() += 1;
        }
    }
    for connection in connections.iter_mut() {
        if connection
            .cable_name
            .as_ref()
            .is_some_and(|name| lane_relations[name] > 1)
        {
            connection.cable_name = None;
        }
    }
}

/// The fabric link of a connection (resources are the services' and are added after).
pub(crate) fn fabric_link_of(
    connection: &ConnectionDef,
) -> fabric_model::internal_topology::InternalFabricLink {
    fabric_model::internal_topology::InternalFabricLink {
        // A composed passive path has several real cables. Its relation identity is distinct from
        // the exact segment inventory below.
        id: connection.canonical_cable_identity(),
        from_port: connection.src_path.clone(),
        to_port: connection.dst_path.clone(),
        medium: connection.medium,
        segment_cable_ids: connection.segment_cable_ids.clone(),
        resources: vec![],
    }
}

/// A cable lane does not mate the same lane of one whole face (shared by both tracks).
pub(crate) fn lane_face_message(path: &str, lane: usize, owner: &str, terminal: &str) -> String {
    format!(
        "cable {path} lane {lane} must mate the same lane of one whole face at {owner}/{terminal}"
    )
}

/// A lane cable ends on a terminal that is no lane of a whole face.
pub(crate) fn whole_face_message(path: &str, owner: &str, terminal: &str) -> String {
    format!("lane cable {path} requires a whole lane face at {owner}/{terminal}")
}

/// The lanes of one cable end meet more than one face.
pub(crate) fn spans_faces_message(path: &str) -> String {
    format!("cable {path} end spans several physical faces")
}

/// No mode of the cable is admitted by every terminal it mates (shared by both tracks).
pub(crate) fn no_compatible_mode_message(path: &str, harness: bool) -> String {
    if harness {
        format!("cable harness {path} has no compatible physical protocol mode")
    } else {
        format!("cable {path} has no compatible physical protocol mode")
    }
}
