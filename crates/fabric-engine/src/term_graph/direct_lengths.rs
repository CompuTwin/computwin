//! Saved direct connection length evidence from closed cable families.

use super::{
    cable_runs::cable_cell_runs, chains::native_families::NativeFamilies,
    derive::ordered_closed_families_of, saved_direct_port_invariants,
};
use crate::{build::routes::CableTypeRow, model_store::StoredModel};
use anyhow::{Context, Result};
use fabric_model::{
    breakout::ConnectorSpec,
    normalized::{Model, RowKey, Table, TermKey},
    Length,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum DirectLength {
    Known(Length),
    Unknown(String),
}

/// Positive E7, E8 and direct R2 evidence for a held graph. A direct
/// connection and its two connectors are materialized by the existing
/// lowering from the same cable type. No independent connection override or
/// composition with another segment is admitted by this proof.
pub fn saved_direct_lengths(stored: &StoredModel) -> Result<Option<BTreeMap<DirectLength, u128>>> {
    if !saved_direct_port_invariants(stored)? {
        return Ok(None);
    }
    let model = &stored.model;
    if model.rows.iter().any(|(key, value)| {
        key.table == Table::Cables
            && (value.get("length_nm").is_some() || value.get("length_unknown").is_some())
    }) {
        return Ok(None);
    }
    let expected = super::cable_totals(model)?;
    let families = ordered_closed_families_of(stored)?;
    if families
        .values()
        .flatten()
        .any(|family| !matches!(family.hops.as_slice(), [hop] if hop.cable))
    {
        return Ok(None);
    }
    let mut by_type = BTreeMap::<u32, u128>::new();
    let mut lengths = BTreeMap::new();
    for (term, runs) in cable_cell_runs(&families)? {
        let Some(&copies) = model.placement_counts.get(&term) else {
            return Ok(None);
        };
        for run in runs {
            if run.hops.len() != 1 {
                return Ok(None);
            }
            let count = run
                .dim
                .iter()
                .map(|&axis| u128::from(axis))
                .product::<u128>()
                * copies;
            let key = RowKey {
                term: run.ty,
                table: Table::CableTypes,
                key: String::new(),
            };
            let cable: CableTypeRow = serde_json::from_value(
                model
                    .rows
                    .get(&key)
                    .context("a closed cable has no typed length evidence")?
                    .clone(),
            )?;
            let length = match (cable.length_nm, cable.length_unknown) {
                (Some(length), None) if length != Length::ZERO => DirectLength::Known(length),
                (None, Some(reason)) if !reason.trim().is_empty() => DirectLength::Unknown(reason),
                _ => return Ok(None),
            };
            *by_type.entry(run.ty.0).or_default() += count;
            *lengths.entry(length).or_default() += count;
        }
    }
    Ok((!lengths.is_empty() && by_type == expected).then_some(lengths))
}

/// Positive connector-invariant proof for the same direct route shape.
/// Normalized cell paths are prefix-free at every parent, and cable types
/// are leaves. The direct lowering emits exactly two unique connector IDs
/// for each cable path, with one common mate key and medium.
pub fn saved_direct_connector_invariants(stored: &StoredModel) -> Result<bool> {
    if saved_direct_lengths(stored)?.is_none()
        || !stored.model.root_facts.contains_key("authored_connectors")
    {
        return Ok(false);
    }
    Ok(connector_catalog(&stored.model)?.is_some())
}

fn connector_catalog(model: &Model) -> Result<Option<BTreeMap<String, ConnectorSpec>>> {
    use fabric_model::{check_words, identifier_escape::escape, FabricDef};

    if !safe_root_cells(model) || !prefix_free_cells(model) {
        return Ok(None);
    }
    let mut fabric = FabricDef::default();
    if let Some(connectors) = model.root_facts.get("authored_connectors") {
        fabric.authored_connectors = serde_json::from_value(connectors.clone())?;
    }
    let profiles = fabric.connector_profiles()?;
    if check_words::catalog_profiles_valid(&profiles).is_err() {
        return Ok(None);
    }
    for (key, row) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::CableTypes)
    {
        let cable: CableTypeRow = serde_json::from_value(row.clone())?;
        let [a, b] = cable.ends.as_slice() else {
            return Ok(None);
        };
        let (Some(a_profile), Some(b_profile)) =
            (profiles.get(&a.connector), profiles.get(&b.connector))
        else {
            return Ok(None);
        };
        if !model.cells_of(key.term).is_empty()
            || a.name.is_empty()
            || b.name.is_empty()
            || escape(&a.name) == escape(&b.name)
            || a_profile.position_count == 0
            || a_profile.position_count != b_profile.position_count
        {
            return Ok(None);
        }
    }
    Ok(Some(profiles))
}

fn prefix_free_cells(model: &Model) -> bool {
    for cells in model.cells.values() {
        let names: std::collections::BTreeSet<_> =
            cells.iter().map(|cell| cell.name.as_str()).collect();
        if names.len() != cells.len()
            || names.iter().any(|name| {
                name.is_empty()
                    || name.split('/').any(str::is_empty)
                    || name
                        .match_indices('/')
                        .any(|(end, _)| names.contains(&name[..end]))
            })
        {
            return false;
        }
    }
    true
}

fn safe_root_cells(model: &Model) -> bool {
    use fabric_model::check_words::is_no_match_mate_key;
    let roots = model.cells_of(model.root);
    !roots.is_empty()
        && roots
            .iter()
            .all(|cell| !cell.name.is_empty() && !is_no_match_mate_key(&cell.name))
}

pub(crate) fn mapped_type_holds(
    stored: &StoredModel,
    term: TermKey,
    cable: &CableTypeRow,
    catalog: &fabric_model::connector_geometry::CheckedConnectorCatalog,
) -> Result<bool> {
    if !stored.model.cells_of(term).is_empty() {
        return Ok(false);
    }
    let Some(rebuilt) = bound_cable_type(stored, term, catalog)? else {
        return Ok(false);
    };
    Ok(serde_json::to_value(cable)? == serde_json::to_value(&*rebuilt)?)
}

/// Re-derive a stored cable type from the sealed binding, using the producer's type checker.
pub(crate) fn bound_cable_type(
    stored: &StoredModel,
    term: TermKey,
    catalog: &fabric_model::connector_geometry::CheckedConnectorCatalog,
) -> Result<Option<std::sync::Arc<CableTypeRow>>> {
    use crate::build::routes::CableTypes;
    use fabric_verilog::specification::ComponentKind;
    let Some(id) = stored.bindings.terms.get(&term) else {
        return Ok(None);
    };
    let bound = crate::verilog_persistence::bound_from_tables(
        &stored.bindings.specifications,
        &stored.bindings.bindings,
        id,
    )?;
    if bound.specification.kind != ComponentKind::Cable {
        return Ok(None);
    }
    let owner = stored
        .model
        .terms
        .get(&term)
        .context("unknown bound cable term")?;
    Ok(Some(CableTypes::from_bound(&bound, catalog, &owner.label)?))
}

/// Prove connector and route invariants for optical routes and direct electrical links.
/// The derivation verifies the occupied cable faces and the terminal incidences.
pub fn saved_routed_connector_invariants(stored: &StoredModel) -> Result<bool> {
    routed_connector_invariants(stored, None, 0)
}

/// Recheck routed connectors and the independently known uncovered NIC count
/// for a diagnostic report whose graph proof includes isolated endpoints.
pub fn saved_routed_connector_invariants_with_uncovered(
    stored: &StoredModel,
    uncovered: u128,
) -> Result<bool> {
    routed_connector_invariants(stored, None, uncovered)
}

/// Check mapped types and assemblies using the same closed-route proof.
pub fn saved_mapped_connector_invariants(
    stored: &StoredModel,
    graph: &super::local_graph::LocalGraphs,
) -> Result<bool> {
    routed_connector_invariants(stored, Some(graph), 0)
}

fn routed_connector_invariants(
    stored: &StoredModel,
    mapped_graph: Option<&super::local_graph::LocalGraphs>,
    uncovered: u128,
) -> Result<bool> {
    use super::{
        local_graph::{rows_with_logical_incidence, LocalGraphs},
        network::distinct_cable_ports,
    };
    use fabric_model::{numeric::positive_exact_length, CableMedium, PatchPanelDef, PortDef};

    #[derive(serde::Deserialize)]
    struct ComputePorts {
        num_nics: u32,
        ports: Vec<PortDef>,
    }

    let model = &stored.model;
    if !model.placements.is_empty()
        || !crate::build::power_budget::rack_unit_contexts_preserve_wiring(model)
        || !model.placement_overrides.is_empty()
    {
        return Ok(false);
    }
    let Some(variants) = crate::build::power_budget::wiring_variant_terms(model) else {
        return Ok(false);
    };
    let direct_electrical = mapped_graph.is_none()
        && uncovered == 0
        && model
            .rows
            .iter()
            .any(|(key, row)| key.table == Table::CableTypes && row["medium"] == "copper");
    let typed_catalog = if mapped_graph.is_some() || direct_electrical {
        if !variants.is_empty()
            || !prefix_free_cells(model)
            || !safe_root_cells(model)
            || (direct_electrical && !model.root_facts.contains_key("authored_connectors"))
        {
            return Ok(false);
        }
        let mut fabric = fabric_model::FabricDef::default();
        if let Some(connectors) = model.root_facts.get("authored_connectors") {
            fabric.authored_connectors = serde_json::from_value(connectors.clone())?;
        }
        Some(
            fabric
                .checked_connector_catalog()
                .map_err(anyhow::Error::msg)?,
        )
    } else {
        None
    };
    let plain_profiles;
    let profiles = if let Some(catalog) = &typed_catalog {
        catalog.profiles()
    } else {
        let Some(catalog) = connector_catalog(model)? else {
            return Ok(false);
        };
        plain_profiles = catalog;
        &plain_profiles
    };
    let mut types = BTreeMap::new();
    let mut panels = BTreeMap::<_, Vec<PatchPanelDef>>::new();
    let mut nics = 0u128;
    let mut measured_conductors = false;
    for (key, row) in &model.rows {
        match key.table {
            Table::CableTypes => {
                let cable: CableTypeRow = serde_json::from_value(row.clone())?;
                if cable.medium != CableMedium::Fiber
                    && !(direct_electrical && cable.medium == CableMedium::Copper)
                {
                    return Ok(false);
                }
                if let Some(catalog) = &typed_catalog {
                    if !mapped_type_holds(stored, key.term, &cable, catalog)? {
                        return Ok(false);
                    }
                }
                if mapped_graph.is_none() {
                    let [a, b] = cable.ends.as_slice() else {
                        return Ok(false);
                    };
                    if cable.harness.is_some()
                        || cable.binary_map.is_some()
                        || a.pins.is_empty()
                        || a.pins.len() != b.pins.len()
                        || cable.lane_map.iter().copied().ne(0..a.pins.len())
                    {
                        return Ok(false);
                    }
                }
                let length = match (cable.length_nm, cable.length_unknown) {
                    (Some(length), None)
                        if length != Length::ZERO
                            && positive_exact_length(length.meters()) == Some(length) =>
                    {
                        Some(length)
                    }
                    (None, Some(reason)) if mapped_graph.is_none() && !reason.trim().is_empty() => {
                        None
                    }
                    _ => return Ok(false),
                };
                if types.insert(key.term, length).is_some() && typed_catalog.is_some() {
                    return Ok(false);
                }
            }
            Table::Cables
                if row.get("length_nm").is_some() || row.get("length_unknown").is_some() =>
            {
                return Ok(false)
            }
            Table::Computes => {
                let compute: ComputePorts = serde_json::from_value(row.clone())?;
                let ports: std::collections::BTreeSet<_> =
                    compute.ports.iter().map(|port| &port.path).collect();
                if ports.len() != compute.ports.len() || ports.len() != compute.num_nics as usize {
                    return Ok(false);
                }
                let Some(copies) = model.placement_counts.get(&key.term) else {
                    return Ok(false);
                };
                nics = nics
                    .checked_add(
                        copies
                            .checked_mul(ports.len() as u128)
                            .context("saved NIC population overflow")?,
                    )
                    .context("saved NIC population overflow")?;
            }
            // Panel ancestry is checked once at its declaring term.
            Table::Panels if variants.contains(&key.term) => return Ok(false),
            Table::Panels => panels
                .entry(key.term)
                .or_default()
                .push(serde_json::from_value(row.clone())?),
            Table::TopoInstances => {
                let instance: fabric_model::internal_topology::InternalTopologyInstance =
                    serde_json::from_value(row.clone())?;
                for component in &instance.topology.components {
                    match (component.length_nm, component.length_unknown.as_deref()) {
                        (None, None) => continue,
                        (Some(length), None)
                            if component.is_conductor() && length != Length::ZERO => {}
                        (None, Some(reason))
                            if component.is_conductor() && !reason.trim().is_empty() => {}
                        _ => return Ok(false),
                    }
                    measured_conductors = true;
                }
            }
            _ => {}
        }
    }
    // Board traces carry their own lengths in the internal graph. They do
    // not contribute a segment to an external cable's routed length.
    if measured_conductors && !super::internal::saved_internal_links_match(stored)? {
        return Ok(false);
    }
    if (direct_electrical && !panels.is_empty()) || !panel_invariants(stored, &panels, profiles)? {
        return Ok(false);
    }
    if mapped_graph.is_some() {
        if crate::build::assemblies::prove_saved_cable_assemblies(model)?.is_none() {
            return Ok(false);
        }
    } else if uncovered == 0 && !direct_electrical {
        if let Some(usage) = crate::build::paths::prove_plain_cable_path_usage(stored)? {
            if let Some(complete) = compact_routed_terminals(stored, &types, usage.classes())? {
                fabric_model::stage_timing::mark("validate_saved_routed_terminal_classes");
                return Ok(complete);
            }
        }
    }
    let Some(lanes) = routed_lane_count(stored, &types, &variants, direct_electrical)? else {
        return Ok(false);
    };
    if lanes == 0 {
        return Ok(false);
    }
    let graph_from_rows;
    let graph = if let Some(graph) = mapped_graph {
        graph
    } else {
        let rows = rows_with_logical_incidence(model, &stored.graph)?;
        graph_from_rows = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0))?;
        &graph_from_rows
    };
    let attached = graph.inferred_nic_incidence();
    Ok(
        attached.attached.checked_add(attached.unattached) == Some(nics)
            && attached.unattached == uncovered
            && !attached.unattached_with_other_edges
            && lanes
                .checked_mul(2)
                .is_some_and(|count| distinct_cable_ports(graph) == Some(count)),
    )
}

fn routed_lane_count(
    stored: &StoredModel,
    types: &BTreeMap<TermKey, Option<Length>>,
    variants: &BTreeSet<TermKey>,
    direct_electrical: bool,
) -> Result<Option<u128>> {
    let model = &stored.model;
    let mut lanes = 0u128;
    let families = ordered_closed_families_of(stored)?;
    for (term, closing) in &families {
        // Route families are owned by the structural term. Its placement count
        // can be split across variants even when their wire rows agree.
        if !closing.is_empty() && variants.contains(term) {
            return Ok(None);
        }
        let Some(&copies) = model.placement_counts.get(term) else {
            return Ok(None);
        };
        let native = NativeFamilies::from_model(model, *term, closing);
        for family in native.iter() {
            // Electrical cable evidence here covers complete direct legs.
            // A compound route needs proof of every intermediate contact.
            if direct_electrical && !matches!(family.hops(), [hop] if hop.cable) {
                return Ok(None);
            }
            if !valid_routed_length(
                types,
                family
                    .hops()
                    .iter()
                    .filter(|hop| hop.cable)
                    .map(|hop| hop.ty),
            ) {
                return Ok(None);
            }
            lanes += family
                .dim()
                .iter()
                .map(|&extent| u128::from(extent))
                .product::<u128>()
                * copies;
        }
    }
    let mut by_type = BTreeMap::new();
    for (term, runs) in cable_cell_runs(&families)? {
        let Some(&copies) = model.placement_counts.get(&term) else {
            return Ok(None);
        };
        for run in runs {
            let count = run
                .dim
                .iter()
                .map(|&axis| u128::from(axis))
                .product::<u128>()
                * copies;
            *by_type.entry(run.ty.0).or_default() += count;
        }
    }
    Ok((by_type == super::cable_totals(model)?).then_some(lanes))
}

fn compact_routed_terminals(
    stored: &StoredModel,
    types: &BTreeMap<TermKey, Option<Length>>,
    classes: &crate::build::paths::ClosedPathClasses,
) -> Result<Option<bool>> {
    use crate::build::{
        routes::{FaceRow, ModelSource},
        wiring::WireSource,
    };
    use fabric_model::{identifier_escape::escape, normalized::REL, PortDef};
    use fabric_verilog::specification::ComponentKind;

    #[derive(serde::Deserialize)]
    struct ComputePorts {
        path: String,
        ports: Vec<PortDef>,
    }

    let model = &stored.model;
    let mut faces = BTreeMap::<TermKey, BTreeMap<String, u32>>::new();
    for (key, row) in &model.rows {
        if key.table == Table::Faces {
            let face: FaceRow = serde_json::from_value(row.clone())?;
            if face.fabric_port {
                faces
                    .entry(key.term)
                    .or_default()
                    .insert(escape(&key.key), face.pin);
            }
        }
    }
    let wires = ModelSource::new(model, model);
    let mut expected = BTreeMap::new();
    let own_port = format!("{REL}/");
    for (key, row) in &model.rows {
        if key.table != Table::Computes {
            continue;
        }
        let compute: ComputePorts = serde_json::from_value(row.clone())?;
        if compute.path != REL.to_string() || wires.kind(key.term)? != Some(ComponentKind::Computer)
        {
            return Ok(None);
        }
        let (Some(owned_faces), Some(&copies)) =
            (faces.get(&key.term), model.placement_counts.get(&key.term))
        else {
            return Ok(None);
        };
        for port in &compute.ports {
            let Some(pin) = port
                .path
                .strip_prefix(&own_port)
                .and_then(|name| owned_faces.get(name))
            else {
                return Ok(None);
            };
            if expected.insert((key.term, *pin), copies).is_some() {
                return Ok(None);
            }
        }
    }

    let mut attached = BTreeMap::<_, u128>::new();
    for (term, links) in classes {
        let Some(&copies) = model.placement_counts.get(term) else {
            return Ok(None);
        };
        for (link, &count) in links {
            if !valid_routed_length(
                types,
                link.steps
                    .iter()
                    .filter(|step| step.cable)
                    .map(|step| step.ty),
            ) {
                return Ok(Some(false));
            }
            let uses = u128::from(count)
                .checked_mul(copies)
                .context("placed terminal count overflow")?;
            for end in [link.a, link.b] {
                match wires.kind(end.0)? {
                    Some(ComponentKind::Computer) => {
                        let total = attached.entry(end).or_default();
                        *total = total
                            .checked_add(uses)
                            .context("placed terminal count overflow")?;
                    }
                    Some(ComponentKind::Switch) => {}
                    _ => return Ok(None),
                }
            }
        }
    }

    // Whole faces checked unique terminal-to-cable incidence and excluded
    // aliases on each occupied endpoint. Per-type pin counts can therefore
    // cover exactly the declared NIC placements without listing them.
    Ok(Some(expected == attached))
}

fn valid_routed_length(
    types: &BTreeMap<TermKey, Option<Length>>,
    steps: impl Iterator<Item = TermKey>,
) -> bool {
    let mut known = Length::ZERO;
    let mut has_unknown = false;
    for ty in steps {
        match types.get(&ty) {
            Some(Some(length)) => {
                let Some(sum) = known.checked_add(*length) else {
                    return false;
                };
                known = sum;
            }
            Some(None) => has_unknown = true,
            None => return false,
        }
    }
    // The route inherits its unknown length from an explicitly unknown segment.
    // Known segments still have to fit the accumulator used by route lowering.
    has_unknown || fabric_model::numeric::positive_exact_length(known.meters()) == Some(known)
}

fn panel_invariants(
    stored: &StoredModel,
    panels: &BTreeMap<fabric_model::normalized::TermKey, Vec<fabric_model::PatchPanelDef>>,
    catalog: &BTreeMap<String, ConnectorSpec>,
) -> Result<bool> {
    use crate::build::{
        routes::{ModelSource, PanelWires},
        wiring::{terms_along, WireSource},
        LocalCell,
    };
    use fabric_model::{check_words, normalized::REL};
    use fabric_verilog::specification::ComponentKind;
    use std::collections::BTreeSet;

    let model = &stored.model;
    let source = ModelSource::new(model, model);
    if panels.is_empty() {
        // A missing panel row alone says nothing about the hardware. Check
        // both the normalized wiring and the bound part types before treating
        // the panel obligations as empty.
        if model.rows.keys().any(|key| key.table == Table::PassiveMaps) {
            return Ok(false);
        }
        for &term in model.terms.keys() {
            if source.kind(term)? == Some(ComponentKind::Panel) {
                return Ok(false);
            }
        }
        let bindings = &stored.bindings;
        for id in bindings.terms.values().collect::<BTreeSet<_>>() {
            let bound = crate::verilog_persistence::bound_from_tables(
                &bindings.specifications,
                &bindings.bindings,
                id,
            )?;
            if bound.specification.kind == ComponentKind::Panel {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    let wire = PanelWires::new(model);
    let mut paths = BTreeMap::<_, BTreeSet<Vec<LocalCell>>>::new();
    for (&owner, group) in panels {
        if group
            .iter()
            .any(|panel| panel.validate_authored_ports().is_err())
            || check_words::panel_port_conservation_of_panels(group, catalog).is_err()
        {
            return Ok(false);
        }
        let prefix: Vec<_> = model
            .contexts
            .placement(owner.0, 0, 0)?
            .into_iter()
            .map(LocalCell)
            .collect();
        for panel in group {
            let Some(relative) = panel.id.strip_prefix(REL) else {
                return Ok(false);
            };
            let Some(chain) = wire.chain_of(&prefix, relative) else {
                return Ok(false);
            };
            let term = *terms_along(&source, model.root, &chain)
                .last()
                .expect("a rooted panel path");
            if source.kind(term)? != Some(ComponentKind::Panel)
                || !paths
                    .entry(owner)
                    .or_default()
                    .insert(chain[prefix.len()..].to_vec())
            {
                return Ok(false);
            }
        }
    }
    // A panel listed by an ancestor and a descendant would occur twice at every matching placement.
    for (&owner, group) in &paths {
        for path in group {
            for (depth, term) in terms_along(&source, owner, path)
                .into_iter()
                .enumerate()
                .skip(1)
            {
                if paths
                    .get(&term)
                    .is_some_and(|paths| paths.contains(&path[depth..]))
                {
                    return Ok(false);
                }
            }
        }
    }
    Ok(!paths.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_segment_preserves_the_checks_on_other_segments() {
        let measured = TermKey(1);
        let unknown = TermKey(2);
        let missing = TermKey(3);
        let length = Length::from_nm(fabric_model::numeric::MAX_EXACT_NANOMETERS as u64);
        let types = BTreeMap::from([(measured, Some(length)), (unknown, None)]);
        assert!(valid_routed_length(&types, [unknown, measured].into_iter()));
        assert!(!valid_routed_length(&types, [unknown, missing].into_iter()));
        // 4,097 individually exact segments exceed u64 nanometers.
        let overflowing = [unknown]
            .into_iter()
            .chain(std::iter::repeat_n(measured, 4097));
        assert!(!valid_routed_length(&types, overflowing));
    }
}
