//! `FabricDef -> MaterializedView` construction (RT-ARCH-066).
//!
//! `fabric-model` owns the materialized schema, its strict codec and the
//! schema-local validators. This integration-owned module constructs complete
//! materialized views from an expanded `FabricDef`: connector pairing,
//! cable/strand/bundle/trunk/BOM synthesis, rack-placement projection. The projection rules that the schema-side
//! validators re-derive (cable weights, trunk groups, lengths, connector
//! capacity and labels) have one definition in `fabric_model::materialized` and
//! are called from here.

use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use fabric_model::materialized::{
    build_trunk_groups, cable_length_m, combine_weight_source, connector_position_count,
    format_label, resolve_cable_weight, unbound_rack_elevation_absences,
    validate_rack_placement_records, MaterializeDefaults, MaterializedView, MvBomItem, MvBundle,
    MvCable, MvConnector, MvDevice, MvPatchPanel, MvPowerDomain, MvRack, MvStrand, MvStrandEnd,
    MvTransceiver, PanelPortIndexing,
};
use fabric_model::{
    BundleDef, BundleTypeDef, CableMedium, ConnectorDef, DslError, FabricDef, GraphHierarchyIndex,
    Result,
};

/// Project an authored panel and the connector-backed faces of a panel without ordered ports.
pub fn panel_inventory(
    panel: &fabric_model::PatchPanelDef,
    ports_front: Vec<String>,
    ports_back: Vec<String>,
) -> MvPatchPanel {
    MvPatchPanel {
        port_indexing: if panel.front_ports.is_some() {
            PanelPortIndexing::Ordered
        } else {
            PanelPortIndexing::PanelFaceIds
        },
        geometry: panel.geometry,
        row_layout: panel.row_layout,
        id: panel.id.clone(),
        rack_id: panel.rack_id.clone(),
        positions: panel.positions,
        connector_type: panel.connector_type.clone(),
        front_connector: panel.front_connector.clone(),
        back_connector: panel.back_connector.clone(),
        panel_type: panel.panel_type.clone(),
        label: panel.label.clone(),
        back_positions: panel.back_positions,
        wiring: panel.wiring.clone(),
        position_3d: panel.position_3d,
        height_u: panel.height_u,
        tray: panel.tray.as_ref().map(mv_tray_position),
        ports_front: panel.front_ports.clone().unwrap_or(ports_front),
        ports_back: panel.back_ports.clone().unwrap_or(ports_back),
    }
}

fn mv_tray_position(at: &fabric_model::TrayPosition) -> fabric_model::materialized::MvTrayPosition {
    fabric_model::materialized::MvTrayPosition {
        tray_id: at.tray.clone(),
        position: at.position,
    }
}

fn validate_source_rack_placements<'a>(
    fabric: &'a FabricDef,
    device_racks: &HashMap<&'a str, &'a str>,
) -> Result<()> {
    fabric_model::rack_equipment::validate(fabric).map_err(DslError::InvalidTopology)?;
    let switches = fabric
        .switches
        .iter()
        .chain(fabric.groups.iter().flat_map(|g| &g.switches));
    let computes = fabric
        .computes
        .iter()
        .chain(fabric.groups.iter().flat_map(|g| &g.computes));
    validate_rack_placement_records(
        &fabric.device_rack_placements,
        fabric.racks.iter().map(|r| r.id.as_str()),
        switches
            .map(|d| {
                (
                    d.path.as_str(),
                    device_racks.get(d.path.as_str()).copied(),
                    d.height_u,
                )
            })
            .chain(computes.map(|d| {
                (
                    d.path.as_str(),
                    device_racks.get(d.path.as_str()).copied(),
                    d.height_u,
                )
            }))
            .chain(
                fabric
                    .panels
                    .iter()
                    .map(|p| (p.id.as_str(), Some(p.rack_id.as_str()), p.height_u)),
            )
            .chain(fabric.rack_equipment.iter().map(|e| {
                (
                    e.path.as_str(),
                    Some(e.rack_path.as_str()),
                    Some(e.height_u),
                )
            })),
    )
}

fn exact_connector_medium(connector: &ConnectorDef) -> Result<CableMedium> {
    connector.medium.ok_or_else(|| {
        DslError::InvalidTopology(format!(
            "connector '{}' has no exact cable medium",
            connector.id
        ))
    })
}

fn exact_pair_medium(a: &ConnectorDef, b: &ConnectorDef, mate_key: &str) -> Result<CableMedium> {
    let a_medium = exact_connector_medium(a)?;
    let b_medium = exact_connector_medium(b)?;
    if a_medium != b_medium {
        return Err(DslError::InvalidTopology(format!(
            "mate_key '{mate_key}' connector media differ: {} is {:?}, {} is {:?}",
            a.id, a_medium, b.id, b_medium
        )));
    }
    Ok(a_medium)
}

fn resolve_cable_weights(
    cables: &mut [MvCable],
    fabric_connectors: &[ConnectorDef],
    fabric: &FabricDef,
) -> Result<()> {
    let connector_by_id: std::collections::HashMap<
        &fabric_model::connector_id::ConnectorId,
        &ConnectorDef,
    > = fabric_connectors
        .iter()
        .map(|conn| (&conn.id, conn))
        .collect();

    for cable in cables {
        let (Some(a), Some(b)) = (
            connector_by_id.get(&cable.connector_a),
            connector_by_id.get(&cable.connector_b),
        ) else {
            continue;
        };

        resolve_cable_weight(cable, a, b, fabric)?;
    }
    Ok(())
}

fn update_bundle_weights(
    bundles: &mut std::collections::BTreeMap<String, MvBundle>,
    cables: &[MvCable],
) {
    let cable_by_id = cables
        .iter()
        .map(|cable| (cable.id.as_str(), cable))
        .collect::<std::collections::HashMap<_, _>>();

    for bundle in bundles.values_mut() {
        let mut weight_kg_per_m = 0.0;
        let mut total_weight_kg = 0.0;
        let mut source = None;
        let mut complete = !bundle.cables.is_empty();

        for cable_id in &bundle.cables {
            let Some(cable) = cable_by_id.get(cable_id.as_str()) else {
                complete = false;
                break;
            };
            let (Some(weight), Some(total), Some(cable_source)) = (
                cable.weight_kg_per_m,
                cable.total_weight_kg,
                cable.weight_source,
            ) else {
                complete = false;
                break;
            };
            weight_kg_per_m += weight;
            total_weight_kg += total;
            source = Some(match source {
                Some(existing) => combine_weight_source(existing, cable_source),
                None => cable_source,
            });
        }

        if complete {
            bundle.weight_kg_per_m = Some(weight_kg_per_m);
            bundle.total_weight_kg = Some(total_weight_kg);
            bundle.weight_source = source;
        } else {
            bundle.weight_kg_per_m = None;
            bundle.total_weight_kg = None;
            bundle.weight_source = None;
        }
    }
}

pub fn validate_transceiver_models(
    fabric: &FabricDef,
    catalog: &std::collections::BTreeMap<String, fabric_model::breakout::ConnectorSpec>,
) -> Result<()> {
    for transceiver in &fabric.transceivers {
        transceiver
            .validate_physical_model(catalog)
            .map_err(|error| {
                DslError::InvalidTopology(format!(
                    "transceiver '{}' has an invalid physical model: {error}",
                    transceiver.id
                ))
            })?;
    }
    Ok(())
}

fn validate_materialized_physical_dimensions(fabric: &FabricDef) -> Result<()> {
    for geometry in fabric.device_geometry.values() {
        geometry.validate().map_err(DslError::InvalidTopology)?;
    }
    for panel in &fabric.panels {
        panel
            .validate_authored_ports()
            .map_err(DslError::InvalidTopology)?;
        if let Some(geometry) = &panel.geometry {
            geometry
                .validate(panel.positions, panel.effective_back_positions())
                .map_err(|error| {
                    DslError::InvalidTopology(format!("panel '{}': {error}", panel.id))
                })?;
        }
        // A panel mounted in a rack states a positive height; a module of a tray has none and
        // is placed by its tray (RT-ARCH-814 decision 28). Which tray, and that it exists, is
        // checked with the rack equipment.
        match (panel.height_u, &panel.tray) {
            (Some(height), None) if height > 0 => {}
            (None, Some(_)) => {}
            (Some(_), Some(_)) => {
                return Err(DslError::InvalidTopology(format!(
                    "patch panel '{}' states both a height_u and a tray position; a module has no rack height of its own",
                    panel.id
                )))
            }
            _ => {
                return Err(DslError::InvalidTopology(format!(
                    "patch panel '{}' requires an explicit positive height_u before materialization, or a position in a module tray (state rack_units on its specification, or place it in a tray specification that states module_positions)",
                    panel.id
                )))
            }
        }
    }

    let validate_switch = |switch: &fabric_model::SwitchDef| -> Result<()> {
        match switch.height_u {
            None | Some(1..) => Ok(()),
            _ => Err(DslError::InvalidTopology(format!(
                "switch '{}' requires an explicit positive height_u before materialization",
                switch.path
            ))),
        }
    };
    let validate_compute = |compute: &fabric_model::ComputeDef| -> Result<()> {
        match compute.height_u {
            None | Some(1..) => Ok(()),
            _ => Err(DslError::InvalidTopology(format!(
                "compute '{}' requires an explicit positive height_u before materialization",
                compute.path
            ))),
        }
    };
    for switch in &fabric.switches {
        validate_switch(switch)?;
    }
    for compute in &fabric.computes {
        validate_compute(compute)?;
    }
    for group in &fabric.groups {
        for switch in &group.switches {
            validate_switch(switch)?;
        }
        for compute in &group.computes {
            validate_compute(compute)?;
        }
    }
    Ok(())
}

fn materialized_source_origins(
    fabric: &FabricDef,
    include_cables: bool,
) -> Option<fabric_model::source_origins::SourceOrigins> {
    fabric.source_origins.as_ref().map(|origins| {
        let mut projected = origins.clone();
        if !include_cables {
            let assemblies: std::collections::BTreeSet<_> = fabric
                .cable_assemblies
                .iter()
                .map(|assembly| assembly.id.as_str())
                .collect();
            projected
                .cables
                .retain(|id, _| assemblies.contains(id.as_str()));
        }
        projected
    })
}

pub fn materialize(fabric: &FabricDef, defaults: MaterializeDefaults) -> Result<MaterializedView> {
    materialize_with_staging_stats(fabric, defaults, MATERIALIZE_STAGING_BATCH)
        .map(|(view, _)| view)
}

/// Fixed RT-ARCH-117 staging batch: the maximum number of connector or cable
/// rows whose construction results are simultaneously staged outside the final
/// output vectors. It is a constant, independent of topology size or name.
pub const MATERIALIZE_STAGING_BATCH: usize = 1 << 16;

/// Deterministic RT-ARCH-117 materialization lifetime telemetry.
///
/// Every field is a record count derived from the construction algorithm, not
/// an allocator or RSS observation, so it is stable across hosts and worker
/// counts.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MaterializeStagingStats {
    /// Peak connector results staged outside the final connector vector.
    pub peak_staged_connectors: usize,
    /// Peak cable results staged outside the final cable vector.
    pub peak_staged_cables: usize,
    /// Peak strand rows staged outside the final strand vector.
    pub peak_staged_strands: usize,
    /// Connector-identity validation entries still live when connector
    /// emission begins.
    pub connector_id_entries_live_at_connector_emission: usize,
    /// Mate-group staging entries still live when cable renaming begins.
    pub mate_staging_entries_live_at_rename: usize,
    /// Heap vectors allocated per distinct mate key.
    pub per_key_mate_vectors: usize,
}

/// [`materialize`] with an explicit staging batch and lifetime telemetry.
///
/// The output is independent of `staging_batch`; it exists so regressions can
/// exercise batch boundaries on small fixtures. A zero batch is rejected.
#[doc(hidden)]
pub fn materialize_with_staging_stats(
    fabric: &FabricDef,
    defaults: MaterializeDefaults,
    staging_batch: usize,
) -> Result<(MaterializedView, MaterializeStagingStats)> {
    materialize_checked(fabric, defaults, staging_batch, &BTreeMap::new())
}

/// Materialize owned rows with their external binding declarations available for validation.
#[cfg(feature = "verilog")]
pub(crate) fn materialize_scoped(
    fabric: &FabricDef,
    defaults: MaterializeDefaults,
    ancestor_terminals: &BTreeMap<String, String>,
) -> Result<MaterializedView> {
    materialize_checked(
        fabric,
        defaults,
        MATERIALIZE_STAGING_BATCH,
        ancestor_terminals,
    )
    .map(|(view, _)| view)
}

fn materialize_checked(
    fabric: &FabricDef,
    defaults: MaterializeDefaults,
    staging_batch: usize,
    ancestor_terminals: &BTreeMap<String, String>,
) -> Result<(MaterializedView, MaterializeStagingStats)> {
    if staging_batch == 0 {
        return Err(DslError::InvalidTopology(
            "materialization staging batch must be positive".into(),
        ));
    }
    let mut staging = MaterializeStagingStats::default();
    let catalog = fabric
        .connector_profiles()
        .map_err(|error| DslError::InvalidTopology(error.to_string()))?;
    fabric_model::binary_cable_map::validate_binary_cable_position_maps(fabric)
        .map_err(DslError::InvalidTopology)?;
    fabric_model::cable_naming::validate_authored_cable_ids(&fabric.connectors)
        .map_err(DslError::InvalidTopology)?;
    fabric_model::cable_assembly::validate_fabric_cable_assemblies(fabric, None)
        .map_err(DslError::InvalidTopology)?;
    validate_transceiver_models(fabric, &catalog)?;
    validate_materialized_physical_dimensions(fabric)?;
    if let Some(origins) = &fabric.source_origins {
        origins
            .validate_fabric(fabric)
            .map_err(DslError::InvalidTopology)?;
    }

    let hierarchy =
        GraphHierarchyIndex::build(&fabric.graph_hierarchy).map_err(DslError::InvalidTopology)?;
    let rack_halls = build_rack_hall_map(fabric, &hierarchy)?;
    let racks = fabric
        .racks
        .iter()
        .map(|rack| MvRack {
            id: rack.id.clone(),
            hall_id: rack_halls
                .get(rack.id.as_str())
                .map(|hall| (*hall).to_string()),
            row: rack.row.clone(),
            position: rack.position,
            position_3d: rack.position_3d,
            rack_type: rack.rack_type.clone(),
            template: rack.template.clone(),
        })
        .collect::<Vec<_>>();

    // Build connector ID set for filtering panel ports to only those with actual connectors.
    // Panels declare nominal capacity (e.g., 64 positions for a 64-port switch), but only
    // positions with through-panel connections have ConnectorDefs. Listing phantom ports
    // (those with no connectors) breaks the panel_peers table in the packed pipeline.
    //
    // RT-ARCH-117: the set borrows opaque identities, holds only identities
    // that can equal a panel-face lookup, and is dropped at the end of this
    // block, before any later model-sized allocation phase.
    let panels = {
        let connector_ids = panel_face_connector_id_set(fabric);
        fabric
            .panels
            .par_iter()
            .map(|panel| {
                let mut ports_front = Vec::with_capacity(panel.positions as usize);
                let back_positions = panel.back_positions.unwrap_or(panel.positions);
                let mut ports_back = Vec::with_capacity(back_positions as usize);
                let prefix_len = panel.id.len() + 2; // "{id}.p"
                for i in 0..panel.positions {
                    let mut s = String::with_capacity(prefix_len + 6 + 6);
                    s.push_str(&panel.id);
                    s.push_str(".p");
                    let _ = std::fmt::Write::write_fmt(&mut s, format_args!("{}", i));

                    // Only include ports backed by actual ConnectorDefs.
                    s.push_str(".front");
                    let front_id = s.clone();
                    if connector_ids.contains(front_id.as_str()) {
                        ports_front.push(front_id);
                    }
                }
                for i in 0..back_positions {
                    let back_id = format!("{}.p{}.back", panel.id, i);
                    if connector_ids.contains(back_id.as_str()) {
                        ports_back.push(back_id);
                    }
                }
                panel_inventory(panel, ports_front, ports_back)
            })
            .collect::<Vec<_>>()
    };

    // Collect devices (switches + computes) from top-level and groups
    let mut devices = Vec::new();
    let device_racks = build_device_rack_map(fabric, &hierarchy)?;
    validate_source_rack_placements(fabric, &device_racks)?;
    let device_kinds = build_device_kind_map(fabric, &hierarchy)?;
    let collect_switch = |sw: &fabric_model::SwitchDef| -> MvDevice {
        let rack_id = device_racks
            .get(sw.path.as_str())
            .map(|rack| (*rack).to_string());
        MvDevice {
            hardware_facts: fabric.device_hardware_facts.get(&sw.path).cloned(),
            path: sw.path.clone(),
            name: sw.name.clone(),
            device_type: "switch".to_string(),
            node_kind: device_kinds[sw.path.as_str()].clone(),
            tier: Some(sw.tier.clone()),
            rack_id,
            num_ports: sw.num_ports,
            ports: sw.ports.clone(),
            nvlink_ports: Vec::new(),
            position: sw.position_3d,
            height_u: sw.height_u,
            part: sw.part.clone(),
        }
    };
    let collect_compute = |c: &fabric_model::ComputeDef| -> MvDevice {
        let rack_id = device_racks
            .get(c.path.as_str())
            .map(|rack| (*rack).to_string());
        MvDevice {
            hardware_facts: fabric.device_hardware_facts.get(&c.path).cloned(),
            path: c.path.clone(),
            name: c.name.clone(),
            device_type: "compute".to_string(),
            node_kind: device_kinds[c.path.as_str()].clone(),
            tier: None,
            rack_id,
            num_ports: c.num_nics,
            ports: c.ports.clone(),
            nvlink_ports: c.nvlink_ports.clone(),
            position: c.position_3d,
            height_u: c.height_u,
            part: c.part.clone(),
        }
    };
    for sw in &fabric.switches {
        devices.push(collect_switch(sw));
    }
    for c in &fabric.computes {
        devices.push(collect_compute(c));
    }
    for group in &fabric.groups {
        for sw in &group.switches {
            devices.push(collect_switch(sw));
        }
        for c in &group.computes {
            devices.push(collect_compute(c));
        }
    }

    // Build connectors, cables, strands, and bundles — unless skip_connectors is set.
    // When skip_connectors is true (viewer mode), these are empty and cable data is
    // built lazily from the original ConnectorDefs via build_packed_cables.
    let (connectors, cables, strands, bundles_by_id) = if defaults.skip_connectors {
        (
            Vec::new(),
            Vec::new(),
            Vec::new(),
            std::collections::BTreeMap::<String, MvBundle>::new(),
        )
    } else {
        // RT-ARCH-117: build connectors in deterministic bounded batches.
        // Each batch is constructed in parallel and moved into the exactly
        // reserved final vector before the next batch starts, so at most
        // `staging_batch` results are staged outside the output. The first
        // error in connector order is returned, exactly as before.
        let mv_connectors = collect_in_bounded_batches(
            &fabric.connectors,
            staging_batch,
            &mut staging.peak_staged_connectors,
            |conn| {
                let capacity = connector_position_count(conn, &catalog)?;
                let position_labels = conn.label_positions.as_ref().map(|template| {
                    (0..capacity)
                        .map(|pos| format_label(template, conn, pos))
                        .collect()
                });

                Ok(MvConnector {
                    id: conn.id.clone(),
                    connector_type: conn.connector_type.clone(),
                    capacity,
                    bind_port: conn.bind_port.clone(),
                    parent: conn.parent.clone(),
                    parent_index: conn.parent_index,
                    position: conn.position,
                    mate_key: conn.mate_key.clone(),
                    bundle: conn.bundle_name.clone(),
                    label: conn.label.clone(),
                    position_labels,
                    part: conn.part.clone(),
                    medium: conn.medium,
                })
            },
        )?;

        // Exact mate pairing by deterministic sort/merge over one flat
        // borrowed record per mated connector: no per-key heap vector. Runs
        // are visited in ascending mate-key order (the previous BTree order)
        // and connector order within a run is preserved by the index.
        let mut mated: Vec<(&str, usize)> = fabric
            .connectors
            .iter()
            .enumerate()
            .filter_map(|(index, conn)| conn.mate_key.as_deref().map(|key| (key, index)))
            .collect();
        mated.par_sort_unstable();
        let (cable_count, strand_count) = {
            let mut cables = 0usize;
            let mut strands = 0usize;
            let mut start = 0usize;
            while start < mated.len() {
                let end = mate_run_end(&mated, start);
                cables += 1;
                if end - start == 2 {
                    strands += usize::from(mv_connectors[mated[start].1].capacity);
                }
                start = end;
            }
            (cables, strands)
        };

        // RT-ARCH-794: cables whose authored length is explicitly unknown.
        // Their connectors carry no length, and their length must stay
        // unknown rather than be inferred from connector positions.
        let unknown_length_cables = fabric_model::unknown_length_cables(fabric);

        // RT-ARCH-817: the manufactured polarity type of a cable (the rule is shared with its validation).
        let cable_polarities = fabric_model::polarity::cable_polarities(fabric);

        // Process mate groups in bounded parallel batches: each produces a
        // cable + (optionally) its strands.
        let skip_strands = defaults.skip_strands;
        let build_cable = |group: &[(&str, usize)]| -> Result<(MvCable, Vec<MvStrand>)> {
            let mate_key = group[0].0;
            if group.len() != 2 {
                return Err(DslError::InvalidTopology(format!(
                    "mate_key '{}' has {} connectors (expected 2)",
                    mate_key,
                    group.len()
                )));
            }
            let a = &fabric.connectors[group[0].1];
            let b = &fabric.connectors[group[1].1];

            let cap_a = connector_position_count(a, &catalog)?;
            let cap_b = connector_position_count(b, &catalog)?;
            if cap_a != cap_b {
                return Err(DslError::InvalidTopology(format!(
                    "mate_key '{}' connector capacities differ: {} vs {}",
                    mate_key, cap_a, cap_b
                )));
            }

            let length_unknown = unknown_length_cables
                .get(mate_key)
                .map(|reason| reason.to_string());
            let length_m = if length_unknown.is_some() {
                None
            } else {
                Some(cable_length_m(a, b, defaults)?)
            };
            let bundle = match (&a.bundle_name, &b.bundle_name) {
                (Some(x), Some(y)) if x == y => Some(x.clone()),
                _ => None,
            };

            let cable_id = mate_key.to_string();
            let cable_part = match (&a.part, &b.part) {
                (Some(pa), Some(pb)) if pa.part_number == pb.part_number => Some(pa.with_qty(1)),
                _ => None,
            };
            let medium = exact_pair_medium(a, b, mate_key)?;
            let cable = MvCable {
                id: cable_id.clone(),
                connector_a: a.id.clone(),
                connector_b: b.id.clone(),
                strand_count: cap_a as u16,
                length_m,
                length_unknown,
                bundle: bundle.clone(),
                mate_key: cable_id.clone(),
                part: cable_part,
                medium,
                cable_class: None,
                weight_kg_per_m: None,
                total_weight_kg: None,
                weight_source: None,
                polarity: cable_polarities.get(cable_id.as_str()).copied(),
            };

            let local_strands = if skip_strands {
                Vec::new()
            } else {
                let mut v = Vec::with_capacity(cap_a as usize);
                for pos in 0..cap_a {
                    v.push(MvStrand {
                        id: format!("{}:{}", cable_id, pos),
                        cable_id: cable_id.clone(),
                        index: pos,
                        end_a: MvStrandEnd {
                            connector_id: a.id.clone(),
                            position: pos,
                        },
                        end_b: MvStrandEnd {
                            connector_id: b.id.clone(),
                            position: mapped_binary_position(fabric, a, pos)?,
                        },
                        length_m,
                    });
                }
                v
            };

            Ok((cable, local_strands))
        };

        let mut mv_cables = Vec::new();
        mv_cables.try_reserve_exact(cable_count).map_err(|_| {
            DslError::InvalidTopology("materialized cable allocation failed".into())
        })?;
        let mut mv_strands = Vec::new();
        if !skip_strands {
            mv_strands.try_reserve_exact(strand_count).map_err(|_| {
                DslError::InvalidTopology("materialized strand allocation failed".into())
            })?;
        }
        let mut start = 0usize;
        let mut groups: Vec<&[(&str, usize)]> = Vec::new();
        while start < mated.len() {
            groups.clear();
            while start < mated.len() && groups.len() < staging_batch {
                let end = mate_run_end(&mated, start);
                groups.push(&mated[start..end]);
                start = end;
            }
            let staged: Vec<Result<(MvCable, Vec<MvStrand>)>> =
                groups.par_iter().map(|group| build_cable(group)).collect();
            staging.peak_staged_cables = staging.peak_staged_cables.max(staged.len());
            staging.peak_staged_strands = staging.peak_staged_strands.max(
                staged
                    .iter()
                    .map(|result| result.as_ref().map_or(0, |(_, strands)| strands.len()))
                    .sum(),
            );
            for result in staged {
                let (cable, local_strands) = result?;
                mv_cables.push(cable);
                if !skip_strands {
                    mv_strands.extend(local_strands);
                }
            }
        }
        // Release mate staging before the next model-sized phase.
        drop(groups);
        drop(mated);

        rename_cables_with_locale(
            &mut mv_cables,
            &mut mv_strands,
            fabric,
            &hierarchy,
            &devices,
            &panels,
            skip_strands,
        )?;

        resolve_cable_weights(&mut mv_cables, &fabric.connectors, fabric)?;

        let mut bundles = std::collections::BTreeMap::<String, MvBundle>::new();
        for bundle in &fabric.bundles {
            bundles.insert(bundle.name.clone(), bundle_to_mv(bundle));
        }

        for cable in &mv_cables {
            if let Some(bundle_id) = &cable.bundle {
                bundles
                    .entry(bundle_id.clone())
                    .or_insert_with(|| MvBundle {
                        id: bundle_id.clone(),
                        bundle_type: BundleTypeDef::Logical,
                        description: None,
                        location: None,
                        cables: Vec::new(),
                        weight_kg_per_m: None,
                        total_weight_kg: None,
                        weight_source: None,
                    })
                    .cables
                    .push(cable.id.clone());
            }
        }

        update_bundle_weights(&mut bundles, &mv_cables);

        (mv_connectors, mv_cables, mv_strands, bundles)
    };

    let bom = if defaults.skip_bom {
        Vec::new()
    } else {
        let mut bom: Vec<MvBomItem> = Vec::new();
        for item in &fabric.rack_equipment {
            if let Some(part) = &item.part {
                bom.push(MvBomItem {
                    id: format!("rack_equipment:{}", item.path),
                    category: "rack_equipment".into(),
                    component: item.path.clone(),
                    part: part.clone(),
                    length_m: None,
                });
            }
        }

        for rack in &fabric.racks {
            if let Some(part) = &rack.part {
                bom.push(MvBomItem {
                    id: format!("rack:{}", rack.id),
                    category: "rack".to_string(),
                    component: rack.id.clone(),
                    part: part.clone(),
                    length_m: None,
                });
            }
        }

        for panel in &fabric.panels {
            if let Some(part) = &panel.part {
                bom.push(MvBomItem {
                    id: format!("panel:{}", panel.id),
                    category: "patch_panel_chassis".to_string(),
                    component: panel.id.clone(),
                    part: part.clone(),
                    length_m: None,
                });
            }
            for (idx, part) in panel.modules.iter().enumerate() {
                bom.push(MvBomItem {
                    id: format!("panel:{}:module:{}", panel.id, idx),
                    category: "patch_panel_module".to_string(),
                    component: panel.id.clone(),
                    part: part.clone(),
                    length_m: None,
                });
            }
            for (idx, part) in panel.accessories.iter().enumerate() {
                bom.push(MvBomItem {
                    id: format!("panel:{}:accessory:{}", panel.id, idx),
                    category: "patch_panel_accessory".to_string(),
                    component: panel.id.clone(),
                    part: part.clone(),
                    length_m: None,
                });
            }
        }

        for sw in &fabric.switches {
            if let Some(part) = &sw.part {
                let category = switch_bom_category(&sw.tier);
                bom.push(MvBomItem {
                    id: format!("{}:{}", category, sw.path),
                    category,
                    component: sw.path.clone(),
                    part: part.clone(),
                    length_m: None,
                });
            }
        }

        for group in &fabric.groups {
            for sw in &group.switches {
                if let Some(part) = &sw.part {
                    let category = switch_bom_category(&sw.tier);
                    bom.push(MvBomItem {
                        id: format!("{}:{}", category, sw.path),
                        category,
                        component: sw.path.clone(),
                        part: part.clone(),
                        length_m: None,
                    });
                }
            }
            for comp in &group.computes {
                if let Some(part) = &comp.part {
                    bom.push(MvBomItem {
                        id: format!("compute:{}", comp.path),
                        category: "compute".to_string(),
                        component: comp.path.clone(),
                        part: part.clone(),
                        length_m: None,
                    });
                }
            }
        }

        for comp in &fabric.computes {
            if let Some(part) = &comp.part {
                bom.push(MvBomItem {
                    id: format!("compute:{}", comp.path),
                    category: "compute".to_string(),
                    component: comp.path.clone(),
                    part: part.clone(),
                    length_m: None,
                });
            }
        }

        // RT-ARCH-105 schema 2 membership: a purchased membership assembly (an
        // NVLink cartridge, for example) is one BOM unit; its binary member
        // segments stay in the cable schedule but are not purchased again.
        let purchased_members: BTreeSet<&str> = {
            let members: BTreeSet<&str> = fabric
                .cable_assemblies
                .iter()
                .filter(|assembly| assembly.part.is_some())
                .flat_map(|assembly| &assembly.members)
                .map(|member| member.segment_cable_id.as_str())
                .collect();
            fabric
                .connectors
                .iter()
                // Members are authored binary cables (`assembly_hops` rule).
                .filter(|connector| {
                    connector
                        .authored_cable_id
                        .as_deref()
                        .is_some_and(|id| members.contains(id))
                })
                .filter_map(|connector| connector.mate_key.as_deref())
                .collect()
        };
        for cable in &cables {
            if purchased_members.contains(cable.mate_key.as_str()) {
                continue;
            }
            if let Some(part) = &cable.part {
                bom.push(MvBomItem {
                    id: format!("cable:{}", cable.id),
                    category: "cable".to_string(),
                    component: cable.id.clone(),
                    part: part.clone(),
                    length_m: cable.length_m,
                });
            }
        }

        // RT-ARCH-105: one BOM identity per assembly, never one per leg.
        for assembly in &fabric.cable_assemblies {
            if let Some(part) = &assembly.part {
                bom.push(MvBomItem {
                    id: format!("cable_assembly:{}", assembly.id),
                    category: "cable_assembly".to_string(),
                    component: assembly.id.clone(),
                    part: part.clone(),
                    length_m: assembly.length_nm.map(fabric_model::Length::meters),
                });
            }
        }

        bom
    };

    let transceivers: Vec<MvTransceiver> = fabric
        .transceivers
        .iter()
        .map(|t| MvTransceiver {
            id: t.id.clone(),
            catalog_ref: t.catalog_ref.clone(),
            form_factor: t.form_factor.clone(),
            capacity_bps: t.capacity_bps,
            bind_port: t.bind_port.clone(),
            connectors: t.connector_ids.clone(),
            connector_types: t.connector_types.clone(),
            connector_lane_ports: t.connector_lane_ports.clone(),
            device_path: t.device_path.clone(),
            port_index: t.port_index,
            port_label: t.port_label.clone(),
            part: t.part.clone(),
        })
        .collect();

    let power_domains = fabric
        .power_domains
        .iter()
        .map(|domain| MvPowerDomain {
            id: domain.id.clone(),
            name: domain.name.clone(),
            max_kw: domain.max_kw,
            selector: domain.selector.clone(),
            members: domain.members.clone(),
            used_kw: None,
            utilization: None,
            violations: Vec::new(),
        })
        .collect();

    let trunk_groups = build_trunk_groups(&cables, &connectors, &racks, &panels, &devices, fabric)?;

    let (cable_routes, constraint_results) = fabric_model::fixed_routes::assess(fabric)?;
    let mv = MaterializedView {
        source_origins: materialized_source_origins(fabric, !defaults.skip_connectors),
        internal_topology: fabric.internal_topology.clone(),
        device_geometry: fabric.device_geometry.clone(),
        device_rack_placements: fabric.device_rack_placements.clone(),
        faceplate_labels: fabric.port_faceplate_labels.clone(),
        rack_elevation_absences: unbound_rack_elevation_absences(&fabric.rack_elevation_absences)?,
        rack_equipment: fabric.rack_equipment.clone(),
        units: defaults.units.to_string(),
        racks,
        panels,
        devices,
        connectors,
        cables,
        cable_assemblies: fabric.cable_assemblies.clone(),
        binary_cable_position_maps: fabric.binary_cable_position_maps.clone(),
        strands,
        bundles: bundles_by_id.into_values().collect(),
        cable_classes: fabric.cable_classes.clone(),
        cable_overrides: fabric.cable_overrides.clone(),
        trunk_overrides: fabric.trunk_overrides.clone(),
        trunk_groups,
        bom,
        transceivers,
        facility: fabric.facility.clone(),
        pathways: fabric.pathways.clone(),
        cable_routes,
        power_domains,
        route_policies: fabric.route_policies.clone(),
        constraint_results,
    };

    if let Some(topology) = &mv.internal_topology {
        topology
            .validate_with_ancestor_terminals(&mv.devices, ancestor_terminals)
            .map_err(DslError::InvalidTopology)?;
    }

    Ok((mv, staging))
}

/// The record `materialize` builds for ONE cable of a term model (RT-ARCH-1040): the connector
/// pair `a`, `b` in the flat connector order, with the id the term build authored (every cable
/// cell's id is its path) instead of the one the pass over all cables generates, and the weights
/// the context `fabric` classes give. `fabric` holds the catalog and the cable classes and
/// overrides of the design, never its instances; `binary_maps` are the cable's own position maps
/// and `length_unknown` and `polarity` the facts of its connection.
pub fn mv_cable_of(
    a: &ConnectorDef,
    b: &ConnectorDef,
    fabric: &FabricDef,
    catalog: &std::collections::BTreeMap<String, fabric_model::breakout::ConnectorSpec>,
    binary_maps: &std::collections::BTreeMap<
        String,
        fabric_model::binary_cable_map::BinaryCablePositionMap,
    >,
    length_unknown: Option<&str>,
    polarity: Option<fabric_model::PolarityType>,
    defaults: MaterializeDefaults,
) -> Result<(MvCable, Vec<MvStrand>)> {
    let mate_key = a.mate_key.as_deref().ok_or_else(|| {
        DslError::InvalidTopology(format!("connector '{}' has no mate key", a.id))
    })?;
    let cap_a = connector_position_count(a, catalog)?;
    let cap_b = connector_position_count(b, catalog)?;
    if cap_a != cap_b {
        return Err(DslError::InvalidTopology(format!(
            "mate_key '{}' connector capacities differ: {} vs {}",
            mate_key, cap_a, cap_b
        )));
    }
    let length_unknown = length_unknown.map(str::to_owned);
    let length_m = if length_unknown.is_some() {
        None
    } else {
        Some(cable_length_m(a, b, defaults)?)
    };
    let bundle = match (&a.bundle_name, &b.bundle_name) {
        (Some(x), Some(y)) if x == y => Some(x.clone()),
        _ => None,
    };
    let cable_id = a
        .authored_cable_id
        .clone()
        .or_else(|| b.authored_cable_id.clone())
        .ok_or_else(|| {
            DslError::InvalidTopology(format!(
                "cable '{mate_key}' has no authored id: its generated id needs the rank among the \
                 cables of its group"
            ))
        })?;
    let cable_part = match (&a.part, &b.part) {
        (Some(pa), Some(pb)) if pa.part_number == pb.part_number => Some(pa.with_qty(1)),
        _ => None,
    };
    let medium = exact_pair_medium(a, b, mate_key)?;
    let mut cable = MvCable {
        id: cable_id.clone(),
        connector_a: a.id.clone(),
        connector_b: b.id.clone(),
        strand_count: cap_a as u16,
        length_m,
        length_unknown,
        bundle,
        mate_key: mate_key.to_owned(),
        part: cable_part,
        medium,
        cable_class: None,
        weight_kg_per_m: None,
        total_weight_kg: None,
        weight_source: None,
        polarity,
    };
    let strands = if defaults.skip_strands {
        Vec::new()
    } else {
        mv_strands_of(
            &cable,
            a.authored_cable_id
                .as_ref()
                .and_then(|id| binary_maps.get(id)),
        )?
    };
    resolve_cable_weights(
        std::slice::from_mut(&mut cable),
        &[a.clone(), b.clone()],
        fabric,
    )?;
    Ok((cable, strands))
}

/// The exact physical positions of one materialized cable, in its stored end orientation.
pub fn mv_strands_of(
    cable: &MvCable,
    mapping: Option<&fabric_model::binary_cable_map::BinaryCablePositionMap>,
) -> Result<Vec<MvStrand>> {
    let count = u8::try_from(cable.strand_count).map_err(|_| {
        DslError::InvalidTopology(format!(
            "cable '{}' has too many strand positions",
            cable.id
        ))
    })?;
    (0..count)
        .map(|position| {
            let end_b = if let Some(mapping) = mapping {
                let mapped = mapping
                    .position_from(&cable.connector_a, position.into())
                    .map_err(DslError::InvalidTopology)?;
                u8::try_from(mapped).map_err(|_| {
                    DslError::InvalidTopology(format!(
                        "binary cable map position {mapped} at connector '{}' exceeds the materialized position range",
                        cable.connector_a
                    ))
                })?
            } else {
                position
            };
            Ok(MvStrand {
                id: format!("{}:{position}", cable.id),
                cable_id: cable.id.clone(),
                index: position,
                end_a: MvStrandEnd {
                    connector_id: cable.connector_a.clone(),
                    position,
                },
                end_b: MvStrandEnd {
                    connector_id: cable.connector_b.clone(),
                    position: end_b,
                },
                length_m: cable.length_m,
            })
        })
        .collect()
}

/// Create a MaterializedView with only racks, devices, and panels — no connectors,
/// cables, strands, bundles, or BOM.
///
/// This is the streaming-pipeline counterpart to `materialize()`. For 2GW topologies
/// the connector/cable data is generated directly into packed arrays by
/// `resolve_connections_packed()`, bypassing the intermediate
/// ConnectorDef/MvConnector representations that would require unnecessary intermediate allocations.
pub fn materialize_base_only(fabric: &FabricDef) -> Result<MaterializedView> {
    let catalog = fabric
        .connector_profiles()
        .map_err(|error| DslError::InvalidTopology(error.to_string()))?;
    fabric_model::cable_assembly::validate_fabric_cable_assemblies(fabric, None)
        .map_err(DslError::InvalidTopology)?;
    fabric_model::binary_cable_map::validate_binary_cable_position_maps(fabric)
        .map_err(DslError::InvalidTopology)?;
    fabric_model::cable_naming::validate_authored_cable_ids(&fabric.connectors)
        .map_err(DslError::InvalidTopology)?;
    validate_transceiver_models(fabric, &catalog)?;
    validate_materialized_physical_dimensions(fabric)?;
    if let Some(origins) = &fabric.source_origins {
        origins
            .validate_fabric(fabric)
            .map_err(DslError::InvalidTopology)?;
    }

    let hierarchy =
        GraphHierarchyIndex::build(&fabric.graph_hierarchy).map_err(DslError::InvalidTopology)?;
    let rack_halls = build_rack_hall_map(fabric, &hierarchy)?;
    let racks = fabric
        .racks
        .iter()
        .map(|rack| MvRack {
            id: rack.id.clone(),
            hall_id: rack_halls
                .get(rack.id.as_str())
                .map(|hall| (*hall).to_string()),
            row: rack.row.clone(),
            position: rack.position,
            position_3d: rack.position_3d,
            rack_type: rack.rack_type.clone(),
            template: rack.template.clone(),
        })
        .collect::<Vec<_>>();

    // Filter panel ports to only those with actual connectors (same as
    // materialize() — listing phantom ports breaks the panel_peers table).
    let connector_ids = panel_face_connector_id_set(fabric);

    let panels = fabric
        .panels
        .iter()
        .map(|panel| {
            let mut ports_front = Vec::with_capacity(panel.positions as usize);
            let back_positions = panel.back_positions.unwrap_or(panel.positions);
            let mut ports_back = Vec::with_capacity(back_positions as usize);
            for i in 0..panel.positions {
                let front_id = format!("{}.p{}.front", panel.id, i);
                if connector_ids.contains(front_id.as_str()) {
                    ports_front.push(front_id);
                }
            }
            for i in 0..back_positions {
                let back_id = format!("{}.p{}.back", panel.id, i);
                if connector_ids.contains(back_id.as_str()) {
                    ports_back.push(back_id);
                }
            }
            panel_inventory(panel, ports_front, ports_back)
        })
        .collect::<Vec<_>>();

    let mut devices = Vec::new();
    let device_racks = build_device_rack_map(fabric, &hierarchy)?;
    validate_source_rack_placements(fabric, &device_racks)?;
    let device_kinds = build_device_kind_map(fabric, &hierarchy)?;
    let collect_switch = |sw: &fabric_model::SwitchDef| -> MvDevice {
        let rack_id = device_racks
            .get(sw.path.as_str())
            .map(|rack| (*rack).to_string());
        MvDevice {
            hardware_facts: fabric.device_hardware_facts.get(&sw.path).cloned(),
            path: sw.path.clone(),
            name: sw.name.clone(),
            device_type: "switch".to_string(),
            node_kind: device_kinds[sw.path.as_str()].clone(),
            tier: Some(sw.tier.clone()),
            rack_id,
            num_ports: sw.num_ports,
            ports: sw.ports.clone(),
            nvlink_ports: Vec::new(),
            position: sw.position_3d,
            height_u: sw.height_u,
            part: sw.part.clone(),
        }
    };
    let collect_compute = |c: &fabric_model::ComputeDef| -> MvDevice {
        let rack_id = device_racks
            .get(c.path.as_str())
            .map(|rack| (*rack).to_string());
        MvDevice {
            hardware_facts: fabric.device_hardware_facts.get(&c.path).cloned(),
            path: c.path.clone(),
            name: c.name.clone(),
            device_type: "compute".to_string(),
            node_kind: device_kinds[c.path.as_str()].clone(),
            tier: None,
            rack_id,
            num_ports: c.num_nics,
            ports: c.ports.clone(),
            nvlink_ports: c.nvlink_ports.clone(),
            position: c.position_3d,
            height_u: c.height_u,
            part: c.part.clone(),
        }
    };
    for sw in &fabric.switches {
        devices.push(collect_switch(sw));
    }
    for c in &fabric.computes {
        devices.push(collect_compute(c));
    }
    for group in &fabric.groups {
        for sw in &group.switches {
            devices.push(collect_switch(sw));
        }
        for c in &group.computes {
            devices.push(collect_compute(c));
        }
    }

    let (cable_routes, constraint_results) = fabric_model::fixed_routes::assess(fabric)?;
    let mv = MaterializedView {
        source_origins: materialized_source_origins(fabric, false),
        internal_topology: fabric.internal_topology.clone(),
        device_geometry: fabric.device_geometry.clone(),
        device_rack_placements: fabric.device_rack_placements.clone(),
        faceplate_labels: fabric.port_faceplate_labels.clone(),
        rack_elevation_absences: unbound_rack_elevation_absences(&fabric.rack_elevation_absences)?,
        rack_equipment: fabric.rack_equipment.clone(),
        units: "m".to_string(),
        racks,
        panels,
        devices,
        connectors: Vec::new(),
        cables: Vec::new(),
        cable_assemblies: fabric.cable_assemblies.clone(),
        binary_cable_position_maps: fabric.binary_cable_position_maps.clone(),
        strands: Vec::new(),
        bundles: Vec::new(),
        cable_classes: fabric.cable_classes.clone(),
        cable_overrides: fabric.cable_overrides.clone(),
        trunk_overrides: fabric.trunk_overrides.clone(),
        trunk_groups: Vec::new(),
        bom: Vec::new(),
        transceivers: fabric
            .transceivers
            .iter()
            .map(|t| MvTransceiver {
                id: t.id.clone(),
                catalog_ref: t.catalog_ref.clone(),
                form_factor: t.form_factor.clone(),
                capacity_bps: t.capacity_bps,
                bind_port: t.bind_port.clone(),
                connectors: t.connector_ids.clone(),
                connector_types: t.connector_types.clone(),
                connector_lane_ports: t.connector_lane_ports.clone(),
                device_path: t.device_path.clone(),
                port_index: t.port_index,
                port_label: t.port_label.clone(),
                part: t.part.clone(),
            })
            .collect(),
        facility: fabric.facility.clone(),
        pathways: fabric.pathways.clone(),
        cable_routes,
        power_domains: fabric
            .power_domains
            .iter()
            .map(|domain| MvPowerDomain {
                id: domain.id.clone(),
                name: domain.name.clone(),
                max_kw: domain.max_kw,
                selector: domain.selector.clone(),
                members: domain.members.clone(),
                used_kw: None,
                utilization: None,
                violations: Vec::new(),
            })
            .collect(),
        route_policies: fabric.route_policies.clone(),
        constraint_results,
    };

    if let Some(topology) = &mv.internal_topology {
        topology
            .validate(&mv.devices)
            .map_err(DslError::InvalidTopology)?;
    }

    Ok(mv)
}

fn count_devices(fabric: &FabricDef) -> usize {
    fabric.switches.len()
        + fabric.computes.len()
        + fabric
            .groups
            .iter()
            .map(|group| group.switches.len() + group.computes.len())
            .sum::<usize>()
}

fn build_device_rack_map<'a>(
    fabric: &'a FabricDef,
    hierarchy: &GraphHierarchyIndex<'a>,
) -> Result<HashMap<&'a str, &'a str>> {
    fn insert<'a>(
        out: &mut HashMap<&'a str, &'a str>,
        hierarchy: &GraphHierarchyIndex<'a>,
        device_path: &'a str,
    ) -> Result<()> {
        let rack = hierarchy
            .ancestor(device_path, fabric_model::schema::NodeKind::Rack)
            .map_err(DslError::InvalidTopology)?;
        if let Some(rack) = rack {
            out.insert(device_path, rack.path.as_str());
        }
        Ok(())
    }

    // Containment supplies a rack identity independently of an authored
    // U-slot. The placement validator checks the exact height of placed devices.
    let mut out = HashMap::with_capacity(count_devices(fabric));
    // A manually assembled FabricDef may explicitly carry no hierarchy
    // projection. In that case ownership is unavailable (`None`), never
    // reconstructed from names. A partial projection still fails closed.
    if fabric.graph_hierarchy.is_empty() {
        return Ok(out);
    }
    for sw in &fabric.switches {
        insert(&mut out, hierarchy, &sw.path)?;
    }
    for compute in &fabric.computes {
        insert(&mut out, hierarchy, &compute.path)?;
    }
    for group in &fabric.groups {
        for sw in &group.switches {
            insert(&mut out, hierarchy, &sw.path)?;
        }
        for compute in &group.computes {
            insert(&mut out, hierarchy, &compute.path)?;
        }
    }
    Ok(out)
}

fn build_device_kind_map<'a>(
    fabric: &'a FabricDef,
    hierarchy: &GraphHierarchyIndex<'_>,
) -> Result<HashMap<&'a str, fabric_model::schema::NodeKind>> {
    use fabric_model::schema::NodeKind;

    if !fabric.switches.is_empty()
        || !fabric.computes.is_empty()
        || fabric
            .groups
            .iter()
            .any(|group| !group.switches.is_empty() || !group.computes.is_empty())
    {
        if fabric.graph_hierarchy.is_empty() {
            return Err(DslError::InvalidTopology(
                "device materialization requires exact graph_hierarchy node_kind ownership".into(),
            ));
        }
    }

    fn insert<'a>(
        out: &mut HashMap<&'a str, NodeKind>,
        hierarchy: &GraphHierarchyIndex<'_>,
        path: &'a str,
        fallback: NodeKind,
    ) -> Result<()> {
        let expected = fallback.clone();
        let kind = hierarchy
            .node(path)
            .map_err(DslError::InvalidTopology)?
            .kind
            .clone();
        let valid = match expected {
            NodeKind::Compute => kind == NodeKind::Compute,
            NodeKind::Switch => {
                matches!(kind, NodeKind::Switch | NodeKind::Gpu | NodeKind::NvSwitch)
            }
            _ => false,
        };
        if !valid {
            return Err(DslError::InvalidTopology(format!(
                "device '{}' has exact hierarchy kind {:?}, incompatible with {:?}",
                path, kind, expected
            )));
        }
        if out.insert(path, kind).is_some() {
            return Err(DslError::InvalidTopology(format!(
                "duplicate exact device identity '{}'",
                path
            )));
        }
        Ok(())
    }

    let mut out = HashMap::with_capacity(count_devices(fabric));
    for switch in &fabric.switches {
        insert(&mut out, hierarchy, &switch.path, NodeKind::Switch)?;
    }
    for compute in &fabric.computes {
        insert(&mut out, hierarchy, &compute.path, NodeKind::Compute)?;
    }
    for group in &fabric.groups {
        for switch in &group.switches {
            insert(&mut out, hierarchy, &switch.path, NodeKind::Switch)?;
        }
        for compute in &group.computes {
            insert(&mut out, hierarchy, &compute.path, NodeKind::Compute)?;
        }
    }
    Ok(out)
}

fn build_rack_hall_map<'a>(
    fabric: &'a FabricDef,
    hierarchy: &GraphHierarchyIndex<'a>,
) -> Result<HashMap<&'a str, &'a str>> {
    let mut out = HashMap::with_capacity(fabric.racks.len());
    if fabric.graph_hierarchy.is_empty() {
        return Ok(out);
    }
    for rack in &fabric.racks {
        let hall = hierarchy
            .ancestor(&rack.id, fabric_model::schema::NodeKind::Hall)
            .map_err(DslError::InvalidTopology)?;
        if let Some(hall) = hall {
            out.insert(rack.id.as_str(), hall.path.as_str());
        }
    }
    Ok(out)
}

fn bundle_to_mv(bundle: &BundleDef) -> MvBundle {
    MvBundle {
        id: bundle.name.clone(),
        bundle_type: bundle.bundle_type,
        description: bundle.description.clone(),
        location: bundle.location.clone(),
        cables: Vec::new(),
        weight_kg_per_m: None,
        total_weight_kg: None,
        weight_source: None,
    }
}

/// Replace each cable's provisional id (which equals its mate_key) with a
/// locale-encoded id. Strand ids are rebuilt from the new cable id.
/// `MvCable.mate_key` keeps the original mate_key for traceability.
fn rename_cables_with_locale(
    cables: &mut [MvCable],
    strands: &mut [MvStrand],
    fabric: &FabricDef,
    hierarchy: &GraphHierarchyIndex<'_>,
    devices: &[MvDevice],
    panels: &[MvPatchPanel],
    skip_strands: bool,
) -> Result<()> {
    if cables.is_empty() {
        return Ok(());
    }
    let connectors_by_id: std::collections::HashMap<
        &fabric_model::connector_id::ConnectorId,
        &ConnectorDef,
    > = fabric.connectors.iter().map(|c| (&c.id, c)).collect();
    let resolver =
        fabric_model::cable_naming::LocaleResolver::from_fabric(fabric, hierarchy, devices, panels)
            .map_err(DslError::InvalidTopology)?;

    let inputs: Vec<fabric_model::cable_naming::CableNameInput<'_>> = cables
        .iter()
        .map(|cable| {
            let a = connectors_by_id
                .get(&cable.connector_a)
                .copied()
                .expect("cable connector_a must reference an existing connector");
            let b = connectors_by_id
                .get(&cable.connector_b)
                .copied()
                .expect("cable connector_b must reference an existing connector");
            fabric_model::cable_naming::CableNameInput {
                connector_a: a,
                connector_b: b,
            }
        })
        .collect();

    let roles = fabric_model::cable_naming::CableRouteRoles::from_connections(&fabric.connections);
    let new_ids = fabric_model::cable_naming::assign_cable_ids(&inputs, &resolver, &roles)
        .map_err(DslError::InvalidTopology)?;

    let mut id_map: std::collections::HashMap<String, String> =
        std::collections::HashMap::with_capacity(cables.len());
    for (cable, new_id) in cables.iter_mut().zip(new_ids.iter()) {
        id_map.insert(cable.id.clone(), new_id.clone());
        cable.id = new_id.clone();
    }

    if !skip_strands {
        for strand in strands.iter_mut() {
            if let Some(new_id) = id_map.get(&strand.cable_id) {
                strand.cable_id = new_id.clone();
                strand.id = format!("{}:{}", new_id, strand.index);
            }
        }
    }
    Ok(())
}

/// Connector identities that can equal a panel-face lookup string
/// (`{panel}.p{i}.front|back`). Direct identities display as `c-{hex}` and can
/// never match, so they are excluded; opaque identities are borrowed.
fn panel_face_connector_id_set(fabric: &FabricDef) -> HashSet<std::borrow::Cow<'_, str>> {
    fabric
        .connectors
        .iter()
        .filter_map(|connector| match &connector.id {
            fabric_model::connector_id::ConnectorId::Direct(_) => None,
            fabric_model::connector_id::ConnectorId::PanelFace(_) => {
                Some(std::borrow::Cow::Owned(connector.id.to_string()))
            }
            fabric_model::connector_id::ConnectorId::Opaque(value) => (value.ends_with(".front")
                || value.ends_with(".back"))
            .then_some(std::borrow::Cow::Borrowed(&**value)),
        })
        .collect()
}

/// End (exclusive) of the equal-mate-key run starting at `start`.
fn mate_run_end(mated: &[(&str, usize)], start: usize) -> usize {
    let key = mated[start].0;
    let mut end = start + 1;
    while end < mated.len() && mated[end].0 == key {
        end += 1;
    }
    end
}

/// Map `items` in deterministic bounded parallel batches into one exactly
/// reserved vector, returning the first error in item order.
fn collect_in_bounded_batches<S, T, F>(
    items: &[S],
    batch: usize,
    peak_staged: &mut usize,
    f: F,
) -> Result<Vec<T>>
where
    S: Sync,
    T: Send,
    F: Fn(&S) -> Result<T> + Sync + Send,
{
    let mut out = Vec::new();
    out.try_reserve_exact(items.len())
        .map_err(|_| DslError::InvalidTopology("materialized row allocation failed".into()))?;
    for chunk in items.chunks(batch) {
        let staged: Vec<Result<T>> = chunk.par_iter().map(&f).collect();
        *peak_staged = (*peak_staged).max(staged.len());
        for result in staged {
            out.push(result?);
        }
    }
    Ok(out)
}

/// Determine BOM category for a switch based on its tier string.
fn switch_bom_category(tier: &str) -> String {
    match tier {
        "gpu" => "gpu".to_string(),
        "nvswitch" => "nvswitch".to_string(),
        _ => "switch".to_string(),
    }
}

#[cfg(test)]
mod hierarchy_index_regression_tests {
    const SOURCE: &str = include_str!("materialization.rs");

    fn function_source(start: &str, end: &str) -> &'static str {
        let start = SOURCE.find(start).expect("target function must exist");
        let rest = &SOURCE[start..];
        let end = rest.find(end).expect("next function must exist");
        &rest[..end]
    }

    #[test]
    fn each_materialization_pass_reuses_one_complete_exact_index() {
        let materialize = function_source("pub fn materialize(", "pub fn materialize_base_only(");
        let base_only = function_source("pub fn materialize_base_only(", "fn count_devices(");

        for (name, pass) in [
            ("materialize", materialize),
            ("base-only materialize", base_only),
        ] {
            assert_eq!(
                pass.matches("GraphHierarchyIndex::build").count(),
                1,
                "{name} must build exactly one complete hierarchy index"
            );
            for projection in [
                "build_device_rack_map(fabric, &hierarchy)",
                "build_device_kind_map(fabric, &hierarchy)",
                "build_rack_hall_map(fabric, &hierarchy)",
            ] {
                assert!(
                    pass.contains(projection),
                    "{name} must reuse its pass-level index in {projection}"
                );
            }
        }

        let device_racks =
            function_source("fn build_device_rack_map(", "fn build_device_kind_map(");
        let device_kinds = function_source("fn build_device_kind_map(", "fn build_rack_hall_map(");
        let rack_halls = function_source("fn build_rack_hall_map(", "fn bundle_to_mv(");

        for (name, pass) in [
            ("device rack", device_racks),
            ("device kind", device_kinds),
            ("rack hall", rack_halls),
        ] {
            assert!(
                !pass.contains("GraphHierarchyIndex::build"),
                "{name} projection must consume the pass-level exact hierarchy index"
            );
            assert!(
                !pass.contains("fabric.graph_hierarchy_"),
                "{name} pass must not call a FabricDef helper that rebuilds the index"
            );
            assert!(
                !pass.contains("rack_ancestor_id"),
                "{name} pass must not hide a per-device index rebuild behind a helper"
            );
        }
    }
}

fn mapped_binary_position(fabric: &FabricDef, from: &ConnectorDef, position: u8) -> Result<u8> {
    match from
        .authored_cable_id
        .as_ref()
        .and_then(|id| fabric.binary_cable_position_maps.get(id))
    {
        None => Ok(position),
        Some(mapping) => mapping
            .position_from(&from.id, position.into())
            .map_err(DslError::InvalidTopology)
            .and_then(|p| {
                u8::try_from(p).map_err(|_| {
                    DslError::InvalidTopology(format!(
                        "binary cable map position {p} at connector '{}' exceeds the materialized position range",
                        from.id
                    ))
                })
            }),
    }
}

#[cfg(test)]
mod binary_position_tests {
    use super::*;
    use fabric_model::cable_assembly::{AssemblyPosition, AssemblyStrand};
    use fabric_model::connector_id::ConnectorId;

    /// RT-ARCH-766 F10a: a mapped position beyond the u8 materialized range
    /// is an error, never a truncated position.
    #[test]
    fn mapped_binary_position_rejects_positions_beyond_u8() {
        let a = ConnectorId::Opaque("cable/a".to_owned().into());
        let mut fabric = FabricDef::new("map");
        fabric.binary_cable_position_maps.insert(
            "cable".into(),
            fabric_model::binary_cable_map::BinaryCablePositionMap {
                schema_version: 1,
                specification_id: "x.cable.v1".into(),
                specification_revision: "1".into(),
                connector_a: a.clone(),
                connector_b: ConnectorId::Opaque("cable/b".to_owned().into()),
                strands: vec![AssemblyStrand {
                    a: AssemblyPosition {
                        terminal: "a".into(),
                        position: 0,
                    },
                    b: AssemblyPosition {
                        terminal: "b".into(),
                        position: 300,
                    },
                }],
            },
        );
        let connector = fabric_model::ConnectorDef {
            authored_cable_id: Some("cable".into()),
            id: a,
            connector_type: "Mpo8".into(),
            bind_port: None,
            parent: None,
            parent_index: None,
            position: None,
            mate_key: Some("cable".into()),
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: None,
            part: None,
            medium: None,
        };
        assert!(mapped_binary_position(&fabric, &connector, 0).is_err());
    }
}
