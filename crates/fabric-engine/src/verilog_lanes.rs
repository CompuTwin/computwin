//! Lane faces: HDL bits are Tx/Rx lanes and lane groups are the physical faces
//! (optic connectors, panel positions, cable ends) that carry them whole.
use crate::verilog_harness::Catalog;
use anyhow::{bail, ensure, Context, Result};
use fabric_model::PortCapacityPartition;
use fabric_verilog::{
    identity::escape,
    specification::{ComponentKind, ComponentSpecification, Granularity},
};
use std::collections::BTreeSet;

/// Reject lane semantics the native model cannot represent instead of reading them as links.
/// `exporter` is the nearest enclosing computer or switch, if any: the
/// owner a chip's lane face belongs on.
pub(crate) fn validate(
    catalog: &Catalog,
    path: &str,
    spec: &ComponentSpecification,
    exporter: Option<&str>,
) -> Result<()> {
    for (name, interface) in &spec.interfaces {
        let lane = interface.granularity == Granularity::Lane && !spec.lane_groups.is_empty();
        // Pin/bus terminals stay ungrouped and lower only through explicit internal links.
        let non_link = matches!(interface.granularity, Granularity::Pin | Granularity::Bus);
        if non_link {
            crate::verilog_breakouts::validate_non_link_owner(
                path,
                spec,
                name,
                interface.granularity,
            )?;
        }
        ensure!(
            interface.granularity == Granularity::Link || lane || non_link,
            "unsupported interface granularity {:?} at {path}/{}; native attachment lowering requires complete links or installed lane faces",
            interface.granularity,
            escape(name)
        );
        for id in interface.binding.terminals() {
            let grouped = spec
                .terminals
                .iter()
                .find(|t| &t.id == id)
                .is_some_and(|t| t.lane_group.is_some());
            ensure!(
                grouped == lane,
                "unsupported lane group lowering at {path}/{}; lane interfaces bind exactly the grouped lane terminals",
                escape(name)
            );
        }
    }
    if spec.lane_groups.is_empty() {
        return Ok(());
    }
    match spec.kind {
        ComponentKind::Computer | ComponentKind::Switch => device(catalog, path, spec),
        ComponentKind::Panel => {
            let panel = spec
                .panel
                .as_ref()
                .context("lane panel requires front/back faces")?;
            let mut faces = panel_faces(catalog, spec, &panel.front)?;
            faces.extend(panel_faces(catalog, spec, &panel.back)?);
            let grouped = faces.iter().filter(|f| f.grouped).count();
            ensure!(
                grouped == spec.lane_groups.len(),
                "unsupported lane group lowering at {path}; every panel lane group is one front or back face"
            );
            Ok(())
        }
        // A harness has one common lane face and ungrouped branches (RT-ARCH-105).
        ComponentKind::Cable if !spec.breakouts.is_empty() => Ok(()),
        ComponentKind::Cable => {
            ensure!(
                spec.lane_groups.len() == 2
                    && spec.terminals.iter().all(|t| t.lane_group.is_some())
                    && spec.lane_groups[0].terminals.len() == spec.lane_groups[1].terminals.len(),
                "unsupported lane group lowering at {path}; a lane cable has exactly two equal whole-face ends; a plug that populates some lanes of a face, or ends of different sizes, is a harness whose common end is the plug (RT-ARCH-1000)"
            );
            Ok(())
        }
        // A carrier: a part whose lane face is wired by exports to the devices it carries
        // (RT-ARCH-741). The face is checked where a cable mates it, against the exports.
        _ if spec.lane_groups.iter().all(|group| {
            group.terminals.iter().all(|id| {
                spec.terminals
                    .iter()
                    .any(|t| &t.id == id && t.export.is_some())
            })
        }) =>
        {
            Ok(())
        }
        _ => bail!(
            "unsupported lane group lowering at {path}; lane groups belong to computers, switches, panels, two-ended cables and harnesses, so declare the face on the exporting computer or switch{}",
            exporter.map(|device| format!(" ({device})")).unwrap_or_default()
        ),
    }
}

fn device(catalog: &Catalog, path: &str, spec: &ComponentSpecification) -> Result<()> {
    // Grouped lanes require installed faces. Independently declared whole links
    // (including copper NVLink) retain their own sourced connector and do not
    // become optic lanes merely because this device also has optical faces.
    ensure!(
        spec.terminals
            .iter()
            .all(|t| t.lane_group.is_some() || t.connector.is_none()
                || spec.interfaces.values().any(|interface| {
                    interface.granularity == Granularity::Link
                        && interface.binding.terminals().iter().any(|id| id == &t.id)
                })),
        "unsupported lane group lowering at {path}; only installed transceiver faces covering every connectorized terminal have a native lane mapping"
    );
    // A capacity slice is a face lane, or the whole link of a link-granular
    // port (the mixed switch: link downlinks and lane-granular uplink faces).
    ensure!(
        spec.port_capacity_partitions
            .iter()
            .flat_map(|p| &p.slices)
            .all(|s| spec.terminals.iter().any(|t| t.id == s.terminal
                && (t.lane_group.is_some() || is_link_port(spec, &t.id)))),
        "unsupported lane group lowering at {path}; every capacity slice of a lane device is a face lane or a link-granular port"
    );
    for partition in &spec.port_capacity_partitions {
        ensure!(
            partition_is_links(spec, partition)
                || partition.slices.iter().all(|s| spec
                    .terminals
                    .iter()
                    .any(|t| t.id == s.terminal && t.lane_group.is_some())),
            "unsupported lane group lowering at {path}; partition {} mixes face lanes and link-granular ports",
            partition.id
        );
    }
    let mut covered = BTreeSet::new();
    for optic in &spec.transceivers {
        let partition = spec
            .port_capacity_partitions
            .iter()
            .find(|p| p.id == optic.partition)
            .context("installed transceiver partition is missing")?;
        if partition_is_links(spec, partition) {
            continue;
        }
        for face in faces(spec, partition)? {
            covered.insert(face.0);
        }
    }
    // RT-ARCH-105 schema 2: a partition with no installed optic is a bare cage
    // whose faces are its sourced electrical connector (for direct-attach
    // copper), when every face's connector is the cited cage of the
    // partition's form factor.
    for partition in &spec.port_capacity_partitions {
        if partition_is_links(spec, partition)
            || spec
                .transceivers
                .iter()
                .any(|t| t.partition == partition.id)
        {
            continue;
        }
        let partition_faces = faces(spec, partition)?;
        let cage = partition_faces.iter().all(|(group, _)| {
            group_connector(spec, group)
                .is_some_and(|connector| catalog.is_cage_of(connector, &partition.form_factor))
        });
        if cage {
            covered.extend(partition_faces.into_iter().map(|(group, _)| group));
        }
    }
    ensure!(
        spec.lane_groups.iter().all(|g| covered.contains(g.id.as_str())),
        "unsupported lane group lowering at {path}; every lane face requires an installed transceiver or a sourced electrical cage connector of its partition form factor"
    );
    for group in &spec.lane_groups {
        let connectors: BTreeSet<_> = group
            .terminals
            .iter()
            .map(|id| {
                spec.terminals
                    .iter()
                    .find(|t| &t.id == id)
                    .and_then(|t| t.connector.as_deref())
            })
            .collect();
        let [Some(connector)] = connectors.into_iter().collect::<Vec<_>>()[..] else {
            bail!(
                "lane face {} at {path} needs one explicit connector",
                group.id
            );
        };
        let pairs = lane_count(catalog, connector)?;
        ensure!(
            usize::try_from(pairs)? == group.terminals.len(),
            "lane face {} at {path} has {} lanes but connector {connector} carries {pairs}",
            group.id,
            group.terminals.len()
        );
    }
    Ok(())
}

/// True when a terminal is bound by a link-granular interface (one whole link per terminal).
fn is_link_port(spec: &ComponentSpecification, terminal: &str) -> bool {
    spec.interfaces.values().any(|interface| {
        interface.granularity == Granularity::Link
            && interface
                .binding
                .terminals()
                .iter()
                .any(|id| id == terminal)
    })
}

/// A partition whose slices are all ungrouped link-granular ports: every slice is its own face.
pub(crate) fn partition_is_links(
    spec: &ComponentSpecification,
    partition: &PortCapacityPartition,
) -> bool {
    !partition.slices.is_empty()
        && partition.slices.iter().all(|s| {
            spec.terminals
                .iter()
                .any(|t| t.id == s.terminal && t.lane_group.is_none())
                && is_link_port(spec, &s.terminal)
        })
}

/// Ordered faces of one partition: each lane group is one contiguous run of its slices.
pub(crate) fn faces<'a>(
    spec: &'a ComponentSpecification,
    partition: &'a PortCapacityPartition,
) -> Result<Vec<(&'a str, Vec<&'a str>)>> {
    let mut result: Vec<(&str, Vec<&str>)> = Vec::new();
    for slice in &partition.slices {
        let group = spec
            .terminals
            .iter()
            .find(|t| t.id == slice.terminal)
            .and_then(|t| t.lane_group.as_deref())
            .with_context(|| format!("lane slice {} has no lane face", slice.terminal))?;
        match result.last_mut() {
            Some((id, lanes)) if *id == group => lanes.push(&slice.terminal),
            _ => result.push((group, vec![&slice.terminal])),
        }
    }
    let mut seen = BTreeSet::new();
    for (id, lanes) in &result {
        let group = spec
            .lane_groups
            .iter()
            .find(|g| g.id == *id)
            .context("validated lane group")?;
        ensure!(
            seen.insert(*id)
                && group
                    .terminals
                    .iter()
                    .map(String::as_str)
                    .eq(lanes.iter().copied()),
            "lane group {id} is not one contiguous ordered face of partition {}",
            partition.id
        );
    }
    Ok(result)
}

/// The lane count of each face of a bare cage partition, in slice order (RT-ARCH-1004): a
/// partition with no installed optic whose faces are lane groups of several lanes. Empty for
/// every other partition (optics, link-granular ports, single-lane faces), which stay as they
/// were. The face boundaries live in the device's lane groups only; the model keeps them here.
pub(crate) fn bare_cage_faces(
    spec: &ComponentSpecification,
    partition: &PortCapacityPartition,
) -> Result<Vec<u32>> {
    if spec.lane_groups.is_empty()
        || partition_is_links(spec, partition)
        || spec
            .transceivers
            .iter()
            .any(|t| t.partition == partition.id)
    {
        return Ok(Vec::new());
    }
    // A partition that is no ordered run of lane faces is refused where the lane groups are
    // checked (`validate`), with its own words; it has no faces here.
    let Ok(faces) = faces(spec, partition) else {
        return Ok(Vec::new());
    };
    if faces.is_empty() || faces.iter().any(|(_, lanes)| lanes.len() < 2) {
        return Ok(Vec::new());
    }
    faces
        .iter()
        .map(|(_, lanes)| Ok(u32::try_from(lanes.len())?))
        .collect()
}

/// One physical connector position: a lane group, or one ungrouped whole-link terminal.
pub(crate) struct Face<'a> {
    pub id: &'a str,
    pub lanes: Vec<&'a str>,
    pub connector: &'a str,
    pub grouped: bool,
}

/// Ordered panel faces of one side; lane groups must be contiguous and lane-complete.
pub(crate) fn panel_faces<'a>(
    catalog: &Catalog,
    spec: &'a ComponentSpecification,
    side: &'a [String],
) -> Result<Vec<Face<'a>>> {
    let mut result: Vec<Face> = Vec::new();
    for id in side {
        let terminal = spec
            .terminals
            .iter()
            .find(|t| &t.id == id)
            .with_context(|| format!("panel face {id} is not a terminal"))?;
        let connector = terminal
            .connector
            .as_deref()
            .context("panel connector is missing")?;
        match (terminal.lane_group.as_deref(), result.last_mut()) {
            (Some(group), Some(face)) if face.grouped && face.id == group => {
                ensure!(
                    face.connector == connector,
                    "panel lane face {group} mixes connector geometry"
                );
                face.lanes.push(id);
            }
            (group, _) => result.push(Face {
                id: group.unwrap_or(id),
                lanes: vec![id],
                connector,
                grouped: group.is_some(),
            }),
        }
    }
    let mut seen = BTreeSet::new();
    for face in result.iter().filter(|f| f.grouped) {
        let group = spec
            .lane_groups
            .iter()
            .find(|g| g.id == face.id)
            .context("validated lane group")?;
        ensure!(
            seen.insert(face.id)
                && group
                    .terminals
                    .iter()
                    .map(String::as_str)
                    .eq(face.lanes.iter().copied()),
            "lane group {} is not one contiguous ordered panel face",
            face.id
        );
        ensure!(
            usize::try_from(lane_count(catalog, face.connector)?)? == face.lanes.len(),
            "panel lane face {} has {} lanes but connector {} carries {}",
            face.id,
            face.lanes.len(),
            face.connector,
            lane_count(catalog, face.connector)?
        );
    }
    Ok(result)
}

/// The one connector of a lane group's terminals.
fn group_connector<'a>(spec: &'a ComponentSpecification, group: &str) -> Option<&'a str> {
    let ids = &spec.lane_groups.iter().find(|g| g.id == group)?.terminals;
    let mut connectors = ids.iter().map(|id| {
        spec.terminals
            .iter()
            .find(|t| &t.id == id)
            .and_then(|t| t.connector.as_deref())
    });
    let first = connectors.next()??;
    connectors.all(|c| c == Some(first)).then_some(first)
}

/// Active Tx/Rx pairs of a catalog connector: an optical shell of the neutral
/// catalog, a sourced electrical cage connector (RT-ARCH-105 schema 2) or a connector the
/// design's catalog authors (RT-ARCH-740).
pub(crate) fn lane_count(catalog: &Catalog, connector: &str) -> Result<u32> {
    match catalog.get(connector) {
        Some(profile) => profile.active_pair_count(),
        // Keep the by-name citation-gap message for unsourced cages.
        None => Err(
            fabric_model::electrical_contacts::electrical_connector(connector)
                .err()
                .map_or_else(
                    || anyhow::anyhow!("unknown connector type: {connector}"),
                    |error| anyhow::anyhow!("unknown connector type: {connector}; {error}"),
                ),
        ),
    }
}

/// Physical positions each lane of a cable carries (RT-ARCH-766): the whole
/// shell for a single-lane cable, otherwise one active Tx/Rx pair per lane of
/// a catalog connector (optical, or a sourced electrical cage). Lowering,
/// reload and route validation all use this one rule.
pub(crate) fn cable_lane_positions(
    catalog: &Catalog,
    connector: &str,
    positions: u16,
    lanes: usize,
) -> Result<u16> {
    if lanes == 1 {
        return Ok(positions);
    }
    let profile = catalog
        .get(connector)
        .with_context(|| format!("lane-grouped cable uses uncatalogued connector {connector}"))?;
    ensure!(
        positions == u16::from(profile.position_count),
        "connector {connector} has {} positions, not {positions}",
        profile.position_count
    );
    if catalog.is_electrical(connector) {
        // A straight copper cable carries every position of its connector, split evenly over
        // its lanes (a pair and its ground): the strand count a harness leg on one lane of the
        // same connector carries (RT-ARCH-1004).
        ensure!(
            profile.active_pairs.len() == lanes && usize::from(positions) % lanes == 0,
            "connector {connector} has {} positions and {} active pairs; {lanes} lanes do not divide it evenly",
            profile.position_count,
            profile.active_pairs.len()
        );
        return Ok(positions / u16::try_from(lanes)?);
    }
    profile
        .lane_positions(lanes)
        .with_context(|| format!("connector {connector}"))
}

/// The whole face a lane terminal belongs to, if it is part of a lane group.
/// Device faces are named by their first lane port; panel faces by their group.
pub(crate) fn face_of<'a>(
    spec: &'a ComponentSpecification,
    terminal: &str,
) -> Option<(&'a str, &'a [String])> {
    let group = spec
        .terminals
        .iter()
        .find(|t| t.id == terminal)?
        .lane_group
        .as_deref()?;
    let lanes = &spec.lane_groups.iter().find(|g| g.id == group)?.terminals;
    let id = if spec.kind == ComponentKind::Panel {
        group
    } else {
        lanes.first()?.as_str()
    };
    Some((id, lanes))
}
