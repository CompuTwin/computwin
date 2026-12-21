//! Independent replay of connector-backed cable reach.
use anyhow::{Context, Result};
use fabric_analysis::check_summary::{CableReachSummary, ComposedCableReach, FirstCable};
use fabric_engine::{
    build::{
        assemblies::{prove_saved_cable_assemblies, saved_unlocated_assembly_reason},
        expand::CONNECTOR_POSITIONS,
        fixed_routes_terms::{has_stored_positions, saved_facility_context_only, STORED_FACT},
        power_budget::{conductor_variant_terms, wiring_variant_terms},
        rack_reach::has_enveloped_assembly_reach,
        routes::{CableRow, CableTypeRow},
    },
    model_store::StoredModel,
    scoped_records::ScopedRecords,
    term_graph::{TermGraphs, Val},
};
use fabric_model::{
    normalized::{join, Model, Table, TermKey},
    numeric::positive_exact_length,
    path_order::compare_paths,
    types::RackDef,
};
use fabric_validate::CheckResult;
use fabric_verify::structure_cable_diagnostics::{
    summarize_cable_length_feasibility, summarize_composed_cable_reach,
    word_cable_length_feasibility, MAX_ASSESSED_CABLES,
};
use std::collections::{BTreeMap, BTreeSet};

fn prepend(prefix: &str, mut cable: FirstCable) -> FirstCable {
    cable.label = join(prefix, &cable.label);
    cable.mate_key = join(prefix, &cable.mate_key);
    cable.first_end_id = join(prefix, &cable.first_end_id);
    cable
}

/// A shared placement prefix preserves natural path order, so retaining the
/// least relative cable per child term suffices for every placement of it.
fn least_cable(
    model: &Model,
    own: &BTreeMap<TermKey, Option<FirstCable>>,
    memo: &mut BTreeMap<TermKey, Option<FirstCable>>,
    term: TermKey,
) -> Option<FirstCable> {
    if let Some(result) = memo.get(&term) {
        return result.clone();
    }
    let mut result = own.get(&term).cloned().flatten();
    for cell in model.cells_of(term) {
        if let Some(first) = least_cable(model, own, memo, cell.child) {
            record_least(&mut result, prepend(&cell.name, first));
        }
    }
    memo.insert(term, result.clone());
    result
}

fn record_least(first: &mut Option<FirstCable>, candidate: FirstCable) {
    if first
        .as_ref()
        .is_none_or(|old| compare_paths(&candidate.label, &old.label).is_lt())
    {
        *first = Some(candidate);
    }
}

/// The geometry budget is decided from the connector population before any
/// placement or route needs to be opened. Count typed cable cells and compare
/// to the compact stored census of distinct cable cells by type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CablePopulation {
    cables: usize,
    connector_ends: usize,
}

/// Independently count the physical cells from the root. A shared definition contributes
/// its children once per placement. Wiring-preserving variants share their base's cells.
fn rooted_census(model: &Model) -> Result<Option<BTreeMap<TermKey, u128>>> {
    use fabric_engine::term_graph::chains::ChainSource;
    let mut rooted = BTreeMap::from([(model.root, 1u128)]);
    let mut visited = BTreeSet::new();
    for term in model.terms_bottom_up().into_iter().rev() {
        let Some(weight) = rooted.get(&term).copied() else {
            continue;
        };
        visited.insert(term);
        for cell in model.cells_of(term) {
            if !model.terms.contains_key(&cell.child) || visited.contains(&cell.child) {
                return Ok(None);
            }
            let count = rooted.entry(cell.child).or_default();
            *count = count
                .checked_add(weight)
                .context("physical placement count overflow")?;
        }
    }
    let mut recorded = BTreeMap::new();
    for (key, &weight) in &model.placement_counts {
        let Some(term) = model.terms.get(key) else {
            return Ok(None);
        };
        if weight > 0 {
            let count = recorded
                .entry(term.variant_of.unwrap_or(*key))
                .or_insert(0u128);
            *count = count
                .checked_add(weight)
                .context("physical placement count overflow")?;
        }
    }
    Ok((recorded == rooted).then_some(rooted))
}

fn verified_cable_population(
    model: &Model,
    graph: &TermGraphs,
    allow_assemblies: bool,
    variants: Option<&BTreeSet<TermKey>>,
) -> Result<Option<CablePopulation>> {
    let Some(variants) = variants else {
        return Ok(None);
    };
    if !model.placements.is_empty() {
        return Ok(None);
    }
    let mut types = BTreeMap::new();
    for (key, row) in &model.rows {
        if key.table == Table::CableTypes {
            let ty: CableTypeRow = serde_json::from_value(row.clone())?;
            if !key.key.is_empty()
                || ty.ends.iter().any(|end| end.pins.is_empty())
                || ty
                    .ends
                    .iter()
                    .map(|end| &end.name)
                    .collect::<BTreeSet<_>>()
                    .len()
                    != ty.ends.len()
                || ty.harness.as_ref().map_or_else(
                    || ty.ends.len() != 2,
                    |harness| {
                        !allow_assemblies
                            || harness.template.strands.is_empty()
                            || !harness.template.members.is_empty()
                    },
                )
            {
                return Ok(None);
            }
            types.insert(
                key.term,
                (
                    ty.harness.is_some(),
                    ty.ends.iter().map(|end| end.pins.len()).collect::<Vec<_>>(),
                ),
            );
        }
    }
    let mut declared = BTreeMap::<TermKey, u128>::new();
    for (key, row) in &model.rows {
        if key.table == Table::Cables {
            let cable: CableRow = serde_json::from_value(row.clone())?;
            let Some(cell) = model
                .cells_of(key.term)
                .get(cable.cell as usize)
                .filter(|cell| cell.name == key.key)
            else {
                return Ok(None);
            };
            if variants.contains(&key.term)
                || variants.contains(&cell.child)
                || types.get(&cell.child).is_none_or(|(_, ends)| {
                    !cable.ends.iter().map(Vec::len).eq(ends.iter().copied())
                })
            {
                return Ok(None);
            }
            let Some(&weight) = model
                .placement_counts
                .get(&key.term)
                .filter(|&&weight| weight > 0)
            else {
                return Ok(None);
            };
            let count = declared.entry(cell.child).or_default();
            *count = count.checked_add(weight).context("cable count overflow")?;
        }
    }
    let cables = declared
        .values()
        .try_fold(0u128, |sum, count| sum.checked_add(*count))
        .context("cable population overflow")?;
    if cables == 0 {
        return Ok(None);
    }
    let mut census = BTreeMap::<TermKey, u128>::new();
    for row in graph.rows("tg_cable_mode") {
        let [Val::Int(term), _, Val::Int(ty), _, _, Val::Int(cells), _] = row.as_slice() else {
            return Ok(None);
        };
        let term = TermKey(u32::try_from(*term)?);
        let ty = TermKey(u32::try_from(*ty)?);
        let Some(&weight) = model
            .placement_counts
            .get(&term)
            .filter(|&&weight| weight > 0)
        else {
            return Ok(None);
        };
        if *cells <= 0 || variants.contains(&term) || variants.contains(&ty) {
            return Ok(None);
        }
        let cells = u128::try_from(*cells)?
            .checked_mul(weight)
            .context("cable census overflow")?;
        let count = census.entry(ty).or_default();
        *count = count.checked_add(cells).context("cable census overflow")?;
    }
    if graph.row_count("tg_cable_mode") == 0 {
        let Some(mut counts) = rooted_census(model)? else {
            return Ok(None);
        };
        counts.retain(|term, _| types.contains_key(term));
        census = counts;
    }
    if census != declared {
        return Ok(None);
    }
    let plain = declared
        .iter()
        .filter(|&(term, _)| !types[term].0)
        .map(|(_, count)| count)
        .sum::<u128>();
    let connector_ends = usize::try_from(plain)?
        .checked_mul(2)
        .context("cable end count overflow")?;
    Ok(Some(CablePopulation {
        cables: usize::try_from(cables)?,
        connector_ends,
    }))
}

/// With no rack or authored connector positions, the first unlocated plain
/// cable comes from its typed owner, end order and stock. Effective changes
/// elsewhere can change the route, while these definitions and weights stay
/// complete. The caller holds the cable census separately.
fn unracked_cable_variants(model: &Model) -> Option<BTreeSet<TermKey>> {
    if model.present.contains(&Table::Racks)
        || model.rows.iter().any(|(key, row)| {
            matches!(key.table, Table::Racks | Table::PlacementFrames)
                || (key.table == Table::Nets && row["kind"] == "rack")
        })
    {
        return None;
    }
    let mut affected = BTreeSet::new();
    for (&term, ty) in &model.terms {
        if let Some(base) = ty.variant_of {
            if model.cells.contains_key(&term) || model.terms.get(&base)?.variant_of.is_some() {
                return None;
            }
            affected.extend([term, base]);
        }
    }
    Some(affected)
}

pub fn rederive_cable_reach(stored: &StoredModel) -> Result<Option<CheckResult>> {
    let model = &stored.model;
    let fixed_positions = has_stored_positions(model);
    let enveloped_assemblies = has_enveloped_assembly_reach(model);
    if (!fixed_positions
        && model.root_facts.contains_key(STORED_FACT)
        && !saved_facility_context_only(stored))
        || [CONNECTOR_POSITIONS, "physical_context"]
            .iter()
            .any(|key| model.root_facts.contains_key(*key))
        || model
            .rows
            .keys()
            .any(|key| matches!(key.table, Table::CableAssemblies | Table::Connectors))
    {
        return Ok(None);
    }
    let conductor_variants = conductor_variant_terms(model);
    let population = verified_cable_population(
        model,
        &stored.graph,
        fixed_positions || enveloped_assemblies,
        conductor_variants.as_ref(),
    )?;
    if let Some(count) = population.filter(|count| count.cables > MAX_ASSESSED_CABLES) {
        let summary = CableReachSummary::OverBudget {
            connector_end_count: count.connector_ends,
            estimated_cables: count.cables,
            budget: MAX_ASSESSED_CABLES,
        };
        return Ok(Some(word_cable_length_feasibility(&summary)));
    }

    if fixed_positions {
        return Ok(ScopedRecords::saved_located_cable_reach_input(
            stored,
            MAX_ASSESSED_CABLES as u128,
        )?
        .map(|fabric| {
            word_cable_length_feasibility(&summarize_cable_length_feasibility(&fabric))
        }));
    }

    let framed_racks =
        model.present.contains(&Table::Racks) && model.present.contains(&Table::PlacementFrames);
    // A placement offset by itself cannot define an envelope. With no
    // authored connector coordinates, even exact rack origins cannot
    // locate an end unless some rack has an envelope to act as a region.
    let without_envelopes = model
        .rows
        .iter()
        .all(|(key, row)| key.table != Table::Racks || row["envelope_mm"].is_null());
    let assemblies = if without_envelopes
        && population.is_none()
        && verified_cable_population(model, &stored.graph, true, conductor_variants.as_ref())?
            .is_some()
    {
        prove_saved_cable_assemblies(model)?
    } else {
        None
    };
    let framed_without_envelopes =
        framed_racks && without_envelopes && (population.is_some() || assemblies.is_some());
    if framed_racks && !framed_without_envelopes {
        if let Some(fabric) =
            ScopedRecords::saved_located_cable_reach_input(stored, MAX_ASSESSED_CABLES as u128)?
        {
            let summary = summarize_cable_length_feasibility(&fabric);
            if matches!(&summary, CableReachSummary::Assessed(facts)
                if facts.physical_cable_count == fabric.connectors.len() / 2 + fabric.cable_assemblies.len())
            {
                return Ok(Some(word_cable_length_feasibility(&summary)));
            }
        }
        return Ok(None);
    }

    if !model.placements.is_empty()
        || !fabric_engine::build::power_budget::rack_unit_contexts_preserve_wiring(model)
        || !model.placement_overrides.is_empty()
        || (!framed_without_envelopes
            && model
                .rows
                .keys()
                .any(|key| key.table == Table::PlacementFrames))
    {
        return Ok(None);
    }

    // Rack assignment alone cannot supply a position. With no rack at all,
    // a different internal route cannot locate the end of a plain cable.
    let has_variants = model.terms.values().any(|term| term.variant_of.is_some());
    if has_variants {
        let affected = wiring_variant_terms(model).or_else(|| unracked_cable_variants(model));
        if model.present.contains(&Table::PlacementFrames)
            || verified_cable_population(model, &stored.graph, false, affected.as_ref())?.is_none()
        {
            return Ok(None);
        }
    }

    let mut types = BTreeMap::new();
    let mut racks = 0u128;
    for (key, value) in &model.rows {
        match key.table {
            Table::Racks => {
                let rack: RackDef = serde_json::from_value(value.clone())?;
                // Dimensions alone cannot locate an endpoint. The geometry reader
                // validates the envelope even when its rack has no authored origin.
                if let Some(envelope) = rack.envelope_mm {
                    if rack.orientation.is_some()
                        || fabric_model::cable_reach::rack_radii(&rack.id, envelope).is_err()
                    {
                        return Ok(None);
                    }
                }
                if !framed_without_envelopes
                    && (rack.position_3d.is_some()
                        || rack.rotation_udeg.is_some()
                        || rack.orientation.is_some())
                {
                    return Ok(None);
                }
                racks += model.placement_counts.get(&key.term).copied().unwrap_or(0);
            }
            Table::CableTypes => {
                let ty: CableTypeRow = serde_json::from_value(value.clone())?;
                if !key.key.is_empty()
                    || match &ty.harness {
                        Some(_) => assemblies.is_none(),
                        None => !matches!(ty.ends.as_slice(), [a, b] if a.name != b.name),
                    }
                    || ty.length_nm.is_some_and(|length| {
                        positive_exact_length(length.meters()) != Some(length)
                    })
                {
                    return Ok(None);
                }
                types.insert(key.term, ty);
            }
            _ => {}
        }
    }

    let mut own = BTreeMap::new();
    let mut harnesses = BTreeMap::new();
    let mut cables = 0u128;
    let mut strand_assemblies = 0u128;
    let mut unknown_stock = 0u128;
    for (key, value) in &model.rows {
        if key.table != Table::Cables {
            continue;
        }
        let cable: CableRow = serde_json::from_value(value.clone())?;
        let placement = model
            .cells_of(key.term)
            .get(cable.cell as usize)
            .filter(|cell| cell.name == key.key);
        let Some(ty) = placement.and_then(|cell| types.get(&cell.child)) else {
            return Ok(None);
        };
        let Some(&weight) = model.placement_counts.get(&key.term).filter(|&&n| n > 0) else {
            return Ok(None);
        };
        let stock_nm = ty
            .length_nm
            .map(|length| i64::try_from(length.nm()))
            .transpose()?;
        if ty.harness.is_some() {
            strand_assemblies += weight;
            record_least(
                harnesses.entry(key.term).or_default(),
                FirstCable {
                    first_end_id: String::new(),
                    label: key.key.clone(),
                    mate_key: key.key.clone(),
                    stock_nm,
                    assembly_reason: None,
                },
            );
            continue;
        }
        if cable.ends.len() != 2 || cable.ends.iter().any(Vec::is_empty) {
            return Ok(None);
        }
        cables += weight;
        if ty.length_nm.is_none() {
            unknown_stock += weight;
        }
        if (framed_without_envelopes || has_variants)
            && fabric_model::identifier_escape::escape(&ty.ends[0].name)
                >= fabric_model::identifier_escape::escape(&ty.ends[1].name)
        {
            return Ok(None);
        }
        let end = fabric_model::identifier_escape::escape(&ty.ends[0].name);
        let first = FirstCable {
            first_end_id: join(&key.key, &end),
            label: key.key.clone(),
            mate_key: key.key.clone(),
            stock_nm,
            assembly_reason: None,
        };
        record_least(own.entry(key.term).or_default(), first);
    }

    if strand_assemblies != assemblies.unwrap_or(0) as u128 {
        return Ok(None);
    }
    // Two-ended cables precede strand assemblies in the public reach diagnostic.
    let first = if cables > 0 {
        least_cable(model, &own, &mut BTreeMap::new(), model.root)
    } else {
        let Some(mut cable) = least_cable(model, &harnesses, &mut BTreeMap::new(), model.root)
        else {
            return Ok(None);
        };
        let Some(reason) = saved_unlocated_assembly_reason(model, &cable.label)? else {
            return Ok(None);
        };
        cable.first_end_id.clear();
        cable.assembly_reason = Some(reason);
        Some(cable)
    };
    if first.is_none() {
        return Ok(None);
    }
    let cables = u64::try_from(cables)?;
    let summary = summarize_composed_cable_reach(&ComposedCableReach {
        connector_ends: cables.checked_mul(2).context("cable end count overflow")?,
        strand_assemblies: u64::try_from(strand_assemblies)?,
        cables: cables
            .checked_add(u64::try_from(strand_assemblies)?)
            .context("cable population overflow")?,
        unknown_stock: u64::try_from(unknown_stock)?,
        racks: u64::try_from(racks)?,
        has_connections: stored.graph.row_count("tg_chain") > 0
            || stored.graph.row_count("tg_closed") > 0,
        first,
        located: None,
        positioned: None,
    });
    Ok(Some(word_cable_length_feasibility(&summary)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::normalized::{Cell, RowKey};
    use serde_json::{json, Value};

    #[test]
    fn structural_cable_census_detects_missing_cables_and_changed_weights() {
        let design = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/direct/design.json");
        let archive = tempfile::tempdir().unwrap();
        fabric_engine::model_store::physical::build_archive(
            &design,
            archive.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        let mut model = fabric_engine::model_store::physical::read_normalized(&db).unwrap();
        let count = |model: &Model| {
            verified_cable_population(model, &TermGraphs::default(), false, Some(&BTreeSet::new()))
                .unwrap()
        };
        assert_eq!(
            count(&model),
            Some(CablePopulation {
                cables: 1,
                connector_ends: 2
            })
        );
        let cable = model
            .rows
            .keys()
            .find(|key| key.table == Table::CableTypes)
            .unwrap()
            .term;
        model.placement_counts.insert(cable, 2);
        assert_eq!(count(&model), None);
        model.placement_counts.insert(cable, 1);
        model.rows.retain(|key, _| key.table != Table::Cables);
        assert_eq!(count(&model), None);
    }

    #[test]
    fn located_reach_budget_uses_independent_cable_counts() {
        let owner = TermKey(0);
        let cable = TermKey(1);
        let cable_key = RowKey {
            term: cable,
            table: Table::CableTypes,
            key: String::new(),
        };
        let mut model = Model {
            root: owner,
            terms: Default::default(),
            placements: Vec::new(),
            placement_counts: BTreeMap::from([(owner, MAX_ASSESSED_CABLES as u128)]),
            variant_contexts: Default::default(),
            contexts: Default::default(),
            context_overrides: Vec::new(),
            rows: BTreeMap::from([
                (
                    cable_key.clone(),
                    json!({
                        "medium":"fiber", "positions":2, "lane_positions":2,
                        "ends":[{"name":"a","pins":[0],"connector":"lc","mates_itself":true}, {"name":"b","pins":[1],"connector":"lc","mates_itself":true}],
                        "terminals":["a","b"], "lane_map":[0]
                    }),
                ),
                (
                    RowKey {
                        term: owner,
                        table: Table::Cables,
                        key: "cord".into(),
                    },
                    json!({
                        "cell":0, "cable_type":"optical cable", "ends":[[{}],[{}]]
                    }),
                ),
            ]),
            cells: BTreeMap::from([(
                owner,
                vec![Cell {
                    name: "cord".into(),
                    child: cable,
                    specification: None,
                    original_module: "optical cable".into(),
                    source: String::new(),
                }],
            )]),
            placement_overrides: Vec::new(),
            root_facts: Default::default(),
            present: [Table::Racks, Table::PlacementFrames].into_iter().collect(),
            orders: Default::default(),
            components_indexed: false,
            ranks: Default::default(),
        };
        let mut graph = TermGraphs::default();
        graph.push(
            "tg_cable_mode",
            vec![
                Val::Int(0),
                Val::Int(0),
                Val::Int(1),
                Val::Text("eth1g".into()),
                Val::Int(1_000_000_000),
                Val::Int(1),
                Val::Text("".into()),
            ],
        );
        assert_eq!(
            verified_cable_population(&model, &graph, false, Some(&BTreeSet::new())).unwrap(),
            Some(CablePopulation {
                cables: MAX_ASSESSED_CABLES,
                connector_ends: MAX_ASSESSED_CABLES * 2,
            })
        );
        model
            .placement_counts
            .insert(owner, MAX_ASSESSED_CABLES as u128 + 1);
        let mut stored = StoredModel {
            from_physical_snapshot: false,
            model,
            bindings: Default::default(),
            producer: Default::default(),
            sources: Vec::new(),
            checks: Vec::new(),
            instances: MAX_ASSESSED_CABLES as u128 + 1,
            tool_version: String::new(),
            evidence_level: "diagnostic_only".into(),
            graph,
        };
        let result = rederive_cable_reach(&stored)
            .unwrap()
            .expect("over-budget proof");
        let result = serde_json::to_value(result).unwrap();
        assert_eq!(result["details"]["unassessed_cable_count"], 100001);
        assert_eq!(result["message"], "modeled cable reach was not assessed for 100001 physical cable(s): exceeds the 100000-cable diagnostic budget");

        let mode = &mut stored.graph.tamper_rows_mut("tg_cable_mode")[0];
        mode[5] = Val::Int(2);
        assert!(rederive_cable_reach(&stored).unwrap().is_none());
        stored.graph.tamper_rows_mut("tg_cable_mode")[0][5] = Val::Int(1);
        stored.model.placement_counts.insert(owner, 1);
        let rack_key = RowKey {
            term: owner,
            table: Table::Racks,
            key: "rack".into(),
        };
        stored.model.rows.insert(
            rack_key.clone(),
            json!({"id":"rack","rack_type":"test-rack"}),
        );
        stored.model.rows.insert(
            RowKey {
                term: owner,
                table: Table::PlacementFrames,
                key: "rack".into(),
            },
            json!({"offset_mm":[123,0,0]}),
        );
        let result = rederive_cable_reach(&stored)
            .unwrap()
            .expect("unlocated framed cable");
        let result = serde_json::to_value(result).unwrap();
        assert_eq!(result["details"]["physical_cable_count"], 1);
        assert_eq!(result["details"]["unknown_geometry_cable_count"], 1);
        assert_eq!(result["details"]["rack_envelope_bounded_cable_count"], 0);
        stored.model.rows.get_mut(&rack_key).unwrap()["envelope_mm"] =
            json!({"width_mm":600,"depth_mm":1000,"height_mm":2000});
        assert!(rederive_cable_reach(&stored).unwrap().is_none());
        stored
            .model
            .placement_counts
            .insert(owner, MAX_ASSESSED_CABLES as u128 + 1);

        stored.model.rows.get_mut(&cable_key).unwrap()["harness"] = Value::Bool(true);
        assert!(rederive_cable_reach(&stored).is_err());

        // A changed internal wiring definition does not locate an unracked
        // cable. The same change on a counted cable invalidates the census.
        use fabric_model::normalized::Term;
        stored
            .model
            .rows
            .retain(|key, _| !matches!(key.table, Table::Racks | Table::PlacementFrames));
        stored.model.present.clear();
        stored.model.placement_counts.insert(owner, 1);
        let ty = stored.model.rows.get_mut(&cable_key).unwrap();
        ty["harness"] = Value::Null;
        ty["length_nm"] = json!(5_000_000_000u64);
        let base = TermKey(2);
        let variant = TermKey(3);
        let term = |variant_of| Term {
            label: "internal".into(),
            variant_of,
            reason: None,
        };
        stored.model.terms.extend([
            (cable, term(None)),
            (base, term(None)),
            (variant, term(Some(base))),
        ]);
        stored.model.rows.insert(
            RowKey {
                term: variant,
                table: Table::TopoInstances,
                key: String::new(),
            },
            json!({"owner_path":"internal", "topology":{"components":[],"links":[]}}),
        );
        assert!(wiring_variant_terms(&stored.model).is_none());
        let reach = rederive_cable_reach(&stored)
            .unwrap()
            .expect("one unlocated lead");
        let reach = serde_json::to_value(reach).unwrap();
        assert_eq!(reach["details"]["physical_cable_count"], 1);
        assert_eq!(reach["details"]["unknown_geometry_cable_count"], 1);
        assert_eq!(reach["details"]["unknown_stock_cable_count"], 0);
        stored.model.terms.get_mut(&variant).unwrap().variant_of = Some(cable);
        assert!(rederive_cable_reach(&stored).unwrap().is_none());
    }
}
