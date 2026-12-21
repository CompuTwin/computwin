//! RT-ARCH-1042: the panel and the tier/auxiliary slices of the checked certificate, derived per
//! term from the rows of a normalized term model (never from a flat `FabricDef`).
//!
//! Each check is the flat check of `native_certificate` (`check_panel_structure`,
//! `check_tier_identity`) run over the rows of each term once, times the placements only where a
//! count decides (whether the design holds a panel, whether a tier is used by a placed switch).
//! A row of a term is relative to its owner (`fabric_model::normalized::REL`): ids unique within
//! a term stay unique across its placements because the owner paths differ, so uniqueness is a
//! per-term question. A rack of a panel is the owner of the panel's term (the panels of a rack are
//! rows of the rack's own term), so its id is the relative owner itself.
//!
//! The words are those of the flat checks, so the verdict of a corrupted row reads as the flat
//! verdict reads.
use crate::native_certificate::NativeCertificateError as E;
use fabric_model::normalized::{Model, RowKey, Table, TermKey, REL};
use fabric_model::PatchPanelDef;
use fabric_model::SwitchTierDef;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, E>;

fn rows<'a>(
    model: &'a Model,
    term: TermKey,
    table: Table,
) -> impl Iterator<Item = (&'a RowKey<TermKey>, &'a Value)> + 'a {
    let start = RowKey {
        term,
        table,
        key: String::new(),
    };
    model
        .rows
        .range(start..)
        .take_while(move |(k, _)| k.term == term && k.table == table)
}

/// The ids of the Racks rows of a term, as stored (relative to the term's owner).
fn rack_ids(model: &Model, term: TermKey) -> BTreeSet<String> {
    rows(model, term, Table::Racks)
        .filter_map(|(_, row)| row.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect()
}

/// Whether a rack row of the term `term` (or of the placed terms above it, when the rack sits
/// below non-physical cells) has the id `REL/<rel>`. A rack that is the owner of a term whose
/// panels name it is a row of the nearest physical ancestor, its id the path through the cells
/// between; every placing cell must lead to such a row. Memoized per (term, relative path): the
/// cost follows the cells of the model, never its placements.
fn rack_above(
    model: &Model,
    placers: &BTreeMap<TermKey, Vec<(TermKey, String)>>,
    placed: &BTreeMap<TermKey, u128>,
    term: TermKey,
    rel: &str,
    memo: &mut BTreeMap<(TermKey, String), bool>,
) -> bool {
    if placed.get(&term).is_none_or(|c| *c == 0) {
        return true;
    }
    let key = (term, rel.to_owned());
    if let Some(known) = memo.get(&key) {
        return *known;
    }
    let found = rack_ids(model, term).contains(&format!("{REL}/{rel}"))
        || placers.get(&term).is_some_and(|cells| {
            !cells.is_empty()
                && cells.iter().all(|(parent, name)| {
                    rack_above(
                        model,
                        placers,
                        placed,
                        *parent,
                        &format!("{name}/{rel}"),
                        memo,
                    )
                })
        });
    memo.insert(key, found);
    found
}

struct Placements {
    counts: BTreeMap<TermKey, u128>,
    /// The effective term selected by each explicitly assigned base context.
    variants: BTreeMap<(TermKey, u32), TermKey>,
}

/// Check that the context edges are disjoint structural subsets. Their checked population must
/// cover the complete base term census, so a context cannot borrow cells from another term.
fn verify_context_populations(
    model: &Model,
    order: &[TermKey],
    counts: &BTreeMap<TermKey, u128>,
) -> anyhow::Result<()> {
    let mut weights = BTreeMap::<(TermKey, u32), u128>::new();
    for &base in order {
        let contexts = model
            .contexts
            .terms
            .get(base.0 as usize)
            .map_or(&[][..], Vec::as_slice);
        let mut covered = 0u128;
        let mut ranges = BTreeMap::<(TermKey, u32), Vec<(u32, u32)>>::new();
        for (ordinal, context) in contexts.iter().enumerate() {
            anyhow::ensure!(
                context.key.term == base.0 && context.key.ordinal as usize == ordinal,
                "invalid context identity on term {}",
                base.0
            );
            let mut weight =
                u128::from(base == model.root && ordinal == 0 && context.edges.is_empty());
            for edge in &context.edges {
                let parent = TermKey(edge.parent_term);
                let parent_context = (parent, edge.parent_context);
                let start = edge.cells.start;
                let end = edge.cells.end;
                anyhow::ensure!(
                    start < end
                        && model
                            .cells_of(parent)
                            .get(start as usize..end as usize)
                            .is_some_and(|cells| cells.iter().all(|cell| cell.child == base)),
                    "context of term {} names cells of another term or an invalid range",
                    base.0
                );
                let copies = weights
                    .get(&parent_context)
                    .and_then(|weight| weight.checked_mul(u128::from(end - start)))
                    .ok_or_else(|| anyhow::anyhow!("invalid parent context population"))?;
                weight = weight
                    .checked_add(copies)
                    .ok_or_else(|| anyhow::anyhow!("context population overflow"))?;
                ranges.entry(parent_context).or_default().push((start, end));
            }
            anyhow::ensure!(
                weight != 0 && weight == context.weight,
                "wrong context population for term {}",
                base.0
            );
            weights.insert((base, context.key.ordinal), weight);
            covered = covered
                .checked_add(weight)
                .ok_or_else(|| anyhow::anyhow!("context population overflow"))?;
        }
        anyhow::ensure!(
            covered == counts[&base],
            "contexts do not cover term {}",
            base.0
        );
        for runs in ranges.values_mut() {
            runs.sort_unstable();
            anyhow::ensure!(
                runs.windows(2).all(|runs| runs[0].1 <= runs[1].0),
                "overlapping contexts for term {}",
                base.0
            );
        }
    }
    Ok(())
}

/// Count the structural placements independently of the persisted term census, then distribute
/// the base counts using the verified context populations.
fn placements(model: &Model) -> anyhow::Result<Placements> {
    let mut incoming: BTreeMap<TermKey, usize> = model
        .terms
        .iter()
        .filter_map(|(&key, term)| term.variant_of.is_none().then_some((key, 0)))
        .collect();
    anyhow::ensure!(incoming.contains_key(&model.root), "missing base root term");
    for (&parent, cells) in &model.cells {
        anyhow::ensure!(incoming.contains_key(&parent), "non-base term owns cells");
        for cell in cells {
            *incoming
                .get_mut(&cell.child)
                .ok_or_else(|| anyhow::anyhow!("cell has no base child term"))? += 1;
        }
    }
    let mut ready: Vec<_> = incoming
        .iter()
        .filter_map(|(&term, &parents)| (parents == 0).then_some(term))
        .collect();
    let mut order = Vec::with_capacity(incoming.len());
    let mut count: BTreeMap<TermKey, u128> = model.terms.keys().map(|t| (*t, 0)).collect();
    count.insert(model.root, 1);
    while let Some(term) = ready.pop() {
        order.push(term);
        let here = count[&term];
        for cell in model.cells_of(term) {
            let child = count
                .get_mut(&cell.child)
                .expect("base child term was checked");
            *child = child
                .checked_add(here)
                .ok_or_else(|| anyhow::anyhow!("placement population overflow"))?;
            let parents = incoming
                .get_mut(&cell.child)
                .expect("base child term was checked");
            *parents -= 1;
            if *parents == 0 {
                ready.push(cell.child);
            }
        }
    }
    anyhow::ensure!(order.len() == incoming.len(), "cyclic placement hierarchy");
    let mut variants = BTreeMap::new();
    if !model.variant_contexts.is_empty() {
        verify_context_populations(model, &order, &count)?;
        for (&variant, contexts) in &model.variant_contexts {
            let base = model
                .terms
                .get(&variant)
                .and_then(|term| term.variant_of)
                .ok_or_else(|| anyhow::anyhow!("context assignment has no base term"))?;
            anyhow::ensure!(base != model.root, "the root has no placement variants");
            let mut copies = 0u128;
            for &ordinal in contexts {
                let context = model
                    .contexts
                    .terms
                    .get(base.0 as usize)
                    .and_then(|terms| terms.get(ordinal as usize))
                    .ok_or_else(|| anyhow::anyhow!("variant context does not exist"))?;
                anyhow::ensure!(
                    variants.insert((base, ordinal), variant).is_none(),
                    "context assigned to two variants"
                );
                copies = copies
                    .checked_add(context.weight)
                    .ok_or_else(|| anyhow::anyhow!("variant population overflow"))?;
            }
            let base_count = count
                .get_mut(&base)
                .ok_or_else(|| anyhow::anyhow!("variant base term does not exist"))?;
            *base_count = base_count
                .checked_sub(copies)
                .ok_or_else(|| anyhow::anyhow!("variants exceed the base placement population"))?;
            count.insert(variant, copies);
        }
    }
    Ok(Placements {
        counts: count,
        variants,
    })
}

/// Check the rack in the actual ancestor contexts of an effective placement. Each edge stands
/// for a parent context and a range of its local cells, independently of the number of parents.
fn rack_in_context(
    model: &Model,
    placed: &Placements,
    base: TermKey,
    ordinal: u32,
    rel: &str,
    memo: &mut BTreeMap<(TermKey, u32, String), bool>,
) -> bool {
    let key = (base, ordinal, rel.to_owned());
    if let Some(known) = memo.get(&key) {
        return *known;
    }
    let term = placed
        .variants
        .get(&(base, ordinal))
        .copied()
        .unwrap_or(base);
    let found = (!rel.is_empty() && {
        let racks = rack_ids(model, term);
        racks.contains(&format!("{REL}/{rel}")) || (base == model.root && racks.contains(rel))
    }) || model
        .contexts
        .terms
        .get(base.0 as usize)
        .and_then(|contexts| contexts.get(ordinal as usize))
        .is_some_and(|context| {
            !context.edges.is_empty()
                && context.edges.iter().all(|edge| {
                    let parent = TermKey(edge.parent_term);
                    model
                        .cells_of(parent)
                        .get(edge.cells.start as usize..edge.cells.end as usize)
                        .is_some_and(|cells| {
                            !cells.is_empty()
                                && cells.iter().all(|cell| {
                                    let rel = if rel.is_empty() {
                                        cell.name.clone()
                                    } else {
                                        format!("{}/{rel}", cell.name)
                                    };
                                    cell.child == base
                                        && rack_in_context(
                                            model,
                                            placed,
                                            parent,
                                            edge.parent_context,
                                            &rel,
                                            memo,
                                        )
                                })
                        })
                })
        });
    memo.insert(key, found);
    found
}

/// The panel structure of the design, term by term.
pub fn check_term_panel_structure(model: &Model) -> Result<()> {
    let fail = |m: String| Err(E::PanelStructure(m));
    let placed = placements(model).map_err(|error| E::PanelStructure(error.to_string()))?;
    let mut any_panel = false;
    let mut memo: BTreeMap<(TermKey, String), bool> = BTreeMap::new();
    let mut context_memo = BTreeMap::new();
    // The cells that place each term: (the holding term, the cell's name).
    let mut placers: BTreeMap<TermKey, Vec<(TermKey, String)>> = BTreeMap::new();
    for parent in model.terms.keys() {
        if model.terms[parent].variant_of.is_some() {
            continue;
        }
        for cell in model.cells_of(*parent) {
            placers
                .entry(cell.child)
                .or_default()
                .push((*parent, cell.name.clone()));
        }
    }
    // Port strings that are not relative to the owner are shared across terms: kept globally.
    let mut absolute_ports: BTreeMap<String, String> = BTreeMap::new();
    for (term, count) in &placed.counts {
        if *count == 0 {
            continue;
        }
        let mut ids = BTreeSet::new();
        let mut ports: BTreeMap<String, String> = BTreeMap::new();
        let racks: BTreeSet<&str> = rows(model, *term, Table::Racks)
            .filter_map(|(_, row)| row.get("id").and_then(Value::as_str))
            .collect();
        for (_, row) in rows(model, *term, Table::Panels) {
            any_panel = true;
            let panel: PatchPanelDef = serde_json::from_value(row.clone())
                .map_err(|e| E::PanelStructure(format!("malformed panel row: {e}")))?;
            if !ids.insert(panel.id.clone()) {
                return fail(format!("duplicate panel {:?}", panel.id));
            }
            let rack_found = racks.contains(panel.rack_id.as_str())
                || (panel.rack_id == REL.to_string()
                    && if placed.variants.is_empty() {
                        placers.get(term).is_some_and(|cells| {
                            !cells.is_empty()
                                && cells.iter().all(|(parent, name)| {
                                    rack_above(
                                        model,
                                        &placers,
                                        &placed.counts,
                                        *parent,
                                        name,
                                        &mut memo,
                                    )
                                })
                        })
                    } else {
                        let base = model.terms[term].variant_of.unwrap_or(*term);
                        let contexts = &model.contexts.terms[base.0 as usize];
                        contexts
                            .iter()
                            .filter(|context| {
                                placed
                                    .variants
                                    .get(&(base, context.key.ordinal))
                                    .copied()
                                    .unwrap_or(base)
                                    == *term
                            })
                            .all(|context| {
                                rack_in_context(
                                    model,
                                    &placed,
                                    base,
                                    context.key.ordinal,
                                    "",
                                    &mut context_memo,
                                )
                            })
                    });
            if !rack_found {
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
                let table = if port.starts_with(REL) {
                    &mut ports
                } else {
                    &mut absolute_ports
                };
                if let Some(first) = table.insert(port.clone(), panel.id.clone()) {
                    return fail(format!(
                        "panel port {port:?} is shared by {first:?} and {:?}",
                        panel.id
                    ));
                }
            }
            #[cfg(test)]
            tests::checked_row(*term, Table::Panels, &panel.id);
        }
    }
    // The connection checks of the flat check (an end is never a panel terminal, a multi-segment
    // run needs a panel) read the composed connections, which the term track composes from the
    // cable segments (`build::routes`): they are held by the wiring fold, not by this check.
    let _ = any_panel;
    Ok(())
}

/// The tier and auxiliary-switch identity of the design, term by term.
pub fn check_term_tier_identity(model: &Model) -> Result<()> {
    let fail = |m: String| Err(E::TierIdentity(m));
    let tiers: Vec<SwitchTierDef> = match model.root_facts.get("switch_tiers") {
        Some(value) => serde_json::from_value(value.clone())
            .map_err(|e| E::TierIdentity(format!("malformed switch_tiers: {e}")))?,
        None => Vec::new(),
    };
    let names: Vec<&str> = tiers.iter().map(|t| t.name.as_str()).collect();
    let placed = placements(model).map_err(|error| E::TierIdentity(error.to_string()))?;
    let mut used = BTreeSet::new();
    for (term, count) in &placed.counts {
        if *count == 0 {
            continue;
        }
        let switch_paths: BTreeSet<&str> = rows(model, *term, Table::Switches)
            .filter_map(|(_, row)| row.get("path").and_then(Value::as_str))
            .collect();
        let aux: BTreeSet<&str> = rows(model, *term, Table::AuxiliarySwitchKinds)
            .map(|(k, _)| k.key.as_str())
            .collect();
        for path in &aux {
            if !switch_paths.contains(path) {
                return fail(format!("auxiliary switch {path:?} is not a switch"));
            }
        }
        for (_, row) in rows(model, *term, Table::Switches) {
            let path = row.get("path").and_then(Value::as_str).unwrap_or_default();
            if aux.contains(path) {
                continue;
            }
            let tier = row.get("tier").and_then(Value::as_str).unwrap_or_default();
            if !names.contains(&tier) {
                return fail(format!(
                    "fabric switch {path:?} names tier {tier:?} outside the tier table"
                ));
            }
            used.insert(tier.to_owned());
            #[cfg(test)]
            tests::checked_row(*term, Table::Switches, path);
        }
    }
    if let Some(unused) = names.iter().find(|n| !used.contains(**n)) {
        return fail(format!(
            "tier {unused:?} has no fabric switch (auxiliary-only tier)"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_certificate::{
        check_fabric_tier_identity, check_panel_structure, AnchorAdmission, NativeElaborationFacts,
    };
    use crate::native_term_certificate::{
        check_term_certificate, mint_term_certificate, TermEvidence,
    };
    use fabric_model::{
        normalized::{Cell, Term},
        variants::{assign_ordinals, CellRun, ContextEdge, Variant, VariantTable},
        FabricDef, RackDef, SwitchDef,
    };
    use serde_json::json;

    thread_local! {
        static CHECKED: std::cell::RefCell<Vec<(TermKey, Table, String)>> = const {
            std::cell::RefCell::new(Vec::new())
        };
    }

    pub(super) fn checked_row(term: TermKey, table: Table, id: &str) {
        CHECKED.with(|rows| rows.borrow_mut().push((term, table, id.to_owned())));
    }

    #[test]
    fn a_placed_variant_can_hold_its_own_panel_and_the_only_switch_in_a_tier() {
        let [root, shelf, rack, variant, shelf_variant] = [0, 1, 2, 3, 4].map(TermKey);
        let cell = |name: &str, child| Cell {
            name: name.into(),
            child,
            specification: None,
            original_module: String::new(),
            source: String::new(),
        };
        let row = |term, table, key: &str| RowKey {
            term,
            table,
            key: key.into(),
        };
        let context = |term: TermKey, first, parent: TermKey, parent_context, start| {
            Variant::new(
                term.0,
                Vec::new(),
                1,
                first,
                vec![ContextEdge {
                    parent_term: parent.0,
                    parent_context,
                    cells: CellRun {
                        start,
                        end: start + 1,
                    },
                }],
            )
        };
        let mut contexts = VariantTable {
            terms: vec![
                vec![Variant::new(root.0, Vec::new(), 1, Vec::new(), Vec::new())],
                vec![
                    context(shelf, vec![0], root, 0, 0),
                    context(shelf, vec![1], root, 0, 1),
                ],
                vec![
                    context(rack, vec![0, 0], shelf, 0, 0),
                    context(rack, vec![1, 0], shelf, 1, 0),
                ],
            ],
        };
        for variants in &mut contexts.terms {
            assign_ordinals(variants);
        }
        let rack_path = format!("{REL}/rack");
        let switch_path = format!("{REL}/switch");
        let panel_path = format!("{REL}/panel");
        let rack_at = |path: &str| -> RackDef {
            serde_json::from_value(json!({"id":path,"rack_type":"fixture"})).unwrap()
        };
        let switch_at = |path: &str, tier: &str| SwitchDef {
            name: "switch".into(),
            path: path.into(),
            tier: tier.into(),
            ..Default::default()
        };
        let panel_at = |path: &str, rack: &str| -> PatchPanelDef {
            serde_json::from_value(json!({
                "id":path, "rack_id":rack, "positions":1,
                "connector_type":"lc_duplex", "panel_type":"test fixture",
                "front_ports":[format!("{path}/front0")],
                "back_ports":[format!("{path}/back0")],
                "modules":[], "accessories":[],
            }))
            .unwrap()
        };
        let tiers = json!([
            {"name":"leaf", "role":"leaf"}, {"name":"spine", "role":"spine"},
        ]);
        let independent = FabricDef {
            switches: vec![
                switch_at("east/rack/switch", "leaf"),
                switch_at("west/rack/switch", "spine"),
            ],
            racks: vec![rack_at("west/rack")],
            panels: vec![panel_at("west/rack/panel", "west/rack")],
            switch_tiers: serde_json::from_value(tiers.clone()).unwrap(),
            ..Default::default()
        };
        check_fabric_tier_identity(&independent).unwrap();
        check_panel_structure(&independent).unwrap();
        let model = Model {
            terms: [root, shelf, rack, variant, shelf_variant]
                .into_iter()
                .map(|term| {
                    (
                        term,
                        Term {
                            label: term.0.to_string(),
                            variant_of: if term == variant {
                                Some(rack)
                            } else {
                                (term == shelf_variant).then_some(shelf)
                            },
                            reason: None,
                        },
                    )
                })
                .collect(),
            placements: Vec::new(),
            placement_counts: [
                (root, 1),
                (shelf, 1),
                (rack, 1),
                (variant, 1),
                (shelf_variant, 1),
            ]
            .into(),
            variant_contexts: [(variant, vec![1]), (shelf_variant, vec![1])].into(),
            contexts,
            context_overrides: Vec::new(),
            rows: [
                (
                    row(shelf_variant, Table::Racks, "0"),
                    serde_json::to_value(rack_at(&rack_path)).unwrap(),
                ),
                (
                    row(rack, Table::Switches, "0"),
                    serde_json::to_value(switch_at(&switch_path, "leaf")).unwrap(),
                ),
                (
                    row(variant, Table::Switches, "0"),
                    serde_json::to_value(switch_at(&switch_path, "spine")).unwrap(),
                ),
                (
                    row(variant, Table::Panels, "0"),
                    serde_json::to_value(panel_at(&panel_path, &REL.to_string())).unwrap(),
                ),
            ]
            .into(),
            cells: [
                (root, vec![cell("east", shelf), cell("west", shelf)]),
                (shelf, vec![cell("rack", rack)]),
            ]
            .into(),
            placement_overrides: Vec::new(),
            root,
            root_facts: [("switch_tiers".to_owned(), tiers)].into(),
            present: [Table::Racks, Table::Switches, Table::Panels].into(),
            orders: BTreeMap::new(),
            components_indexed: false,
            ranks: BTreeMap::new(),
        };
        let evidence = TermEvidence {
            model_id: "model".into(),
            source_digest: "source".into(),
            bindings_digest: "bindings".into(),
            graph_digest: "graph".into(),
            elaboration: NativeElaborationFacts {
                profile: "fixture".into(),
                tool_version: "1".into(),
                constraints_profile: "fixture".into(),
            },
            diagnostic_slices: Vec::new(),
            checked_cable_assemblies: false,
        };
        let admission = AnchorAdmission {
            source_digest: evidence.source_digest.clone(),
            bindings_digest: evidence.bindings_digest.clone(),
        };
        let expected_rows = [
            (rack, Table::Switches, switch_path.clone()),
            (variant, Table::Switches, switch_path),
            (variant, Table::Panels, panel_path),
        ];
        let checked = || CHECKED.with(|rows| std::mem::take(&mut *rows.borrow_mut()));
        checked();
        let certificate = mint_term_certificate(&model, &evidence, &admission).unwrap();
        assert_eq!(checked(), expected_rows);
        check_term_certificate(&certificate, &model, &evidence, None).unwrap();
        assert_eq!(checked(), expected_rows);
        assert_eq!(
            placements(&model).unwrap().counts,
            BTreeMap::from([
                (root, 1),
                (shelf, 1),
                (rack, 1),
                (variant, 1),
                (shelf_variant, 1)
            ])
        );
    }
}
