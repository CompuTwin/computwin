//! The first active unrankable fabric switch in GraphIR's grouped vertex order.
use crate::{
    build::flat_order::{first_untiered_switch, Tier},
    term_graph::{
        connectivity::TermId,
        local_graph::{LocalGraphs, PhysicalKind, PortNode, TierRole, VClass},
    },
};
use fabric_model::{
    normalized::{Model, Order, RowKey, Table, REL},
    SwitchTierDef, SwitchTierRole,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn first_generic_tier(
    model: &Model,
    graphs: &LocalGraphs,
    active: &BTreeSet<TermId>,
) -> Option<String> {
    let fact = model.root_facts.get("switch_tiers")?;
    let tiers: Vec<SwitchTierDef> = serde_json::from_value(fact.clone()).ok()?;
    let mut generic = tiers
        .iter()
        .filter(|tier| tier.role == SwitchTierRole::Generic);
    let only = generic.next()?;
    if generic.next().is_none() {
        // The caller independently found an active switching vertex with the generic role.
        return Some(only.name.clone());
    }
    // The native switch sequence follows its block cells. These other model shapes can
    // specify another sequence or different switch identities per placement.
    if model
        .root_facts
        .get("groups")
        .is_some_and(|groups| groups.as_array().is_none_or(|groups| !groups.is_empty()))
        || model
            .orders
            .get(&Table::Switches)
            .is_some_and(|order| *order != Order::Sorted)
        || model.context_overrides.iter().any(|item| {
            let pointer = item.pointer.as_str();
            item.table == Table::AuxiliarySwitchKinds
                || item.table == Table::Switches
                    && (matches!(
                        pointer,
                        "" | "/path" | "/tier" | "/ports" | "/num_ports" | "/populated_ports"
                    ) || pointer.starts_with("/ports/"))
        })
    {
        return None;
    }
    let roles = tiers
        .iter()
        .map(|tier| (tier.name.as_str(), tier.role))
        .collect::<BTreeMap<_, _>>();
    if roles.len() != tiers.len() {
        return None;
    }
    let own = |term: TermId| &graphs.info[term][..graphs.own_vertices[term] as usize];
    let mut switches = vec![(None, None); graphs.terms.len()];
    for (key, row) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::Switches)
    {
        let saved_path = row["path"].as_str()?;
        if model.rows.contains_key(&RowKey {
            term: key.term,
            table: Table::AuxiliarySwitchKinds,
            key: saved_path.to_owned(),
        }) {
            // Auxiliary switch kinds have no GraphIR fabric tier and never set the carry.
            continue;
        }
        let &holder = graphs.ids.get(&i64::from(key.term.0))?;
        let path = saved_path
            .strip_prefix(REL)
            .unwrap_or(saved_path)
            .trim_start_matches('/');
        let term = graphs.resolve_scope_from(holder, path).ok()?.term;
        if !active.contains(&term) {
            continue;
        }
        let name = row["tier"].as_str()?;
        let (tier, stored) = match roles.get(name)? {
            SwitchTierRole::Leaf => (Some(Tier::Leaf), TierRole::Leaf),
            SwitchTierRole::Spine => (Some(Tier::Spine), TierRole::Spine),
            SwitchTierRole::Core => (Some(Tier::Core), TierRole::Core),
            SwitchTierRole::Generic => (None, TierRole::Other),
        };
        let ports = row["ports"].as_array()?.len();
        let mut actual = 0;
        for info in own(term) {
            if info.physical_kind == PhysicalKind::Port && info.node == PortNode::Plain {
                if info.pin.is_none() || info.tier != Some(stored) {
                    return None;
                }
                actual += 1;
            }
        }
        if actual != ports {
            return None;
        }
        let address = (
            tier,
            (actual != 0 && stored == TierRole::Other).then_some(name),
        );
        if switches[term] != (None, None) && switches[term] != address {
            return None;
        }
        switches[term] = address;
    }
    // The proof must account for each active switch-role vertex that prompted this check.
    // An unbound switching owner or a role held at another scope needs the general refusal.
    for &term in active {
        for info in own(term) {
            if info.class == VClass::Switching {
                match info.tier {
                    None => return None,
                    Some(TierRole::Other) if switches[term].1.is_none() => return None,
                    Some(TierRole::Leaf | TierRole::Spine | TierRole::Core)
                        if info.physical_kind == PhysicalKind::Port
                            && switches[term].0.is_none() =>
                    {
                        return None;
                    }
                    _ => {}
                }
            }
        }
    }
    first_untiered_switch(graphs.root, &flat_cells(graphs)?, &switches).map(str::to_owned)
}

/// The flat block tree uses elaborated cell names in text order. The term producer may
/// assign indexed generate cells numeric coordinates. Recover the elaborator name from
/// its canonical segments, decoding literal punctuation before comparing raw names.
fn flat_cells(graphs: &LocalGraphs) -> Option<Vec<Vec<TermId>>> {
    (0..graphs.terms.len())
        .map(|term| {
            Some(
                graphs
                    .authored_cell_order(term)?
                    .into_iter()
                    .map(|index| graphs.cell_child[term][index])
                    .collect(),
            )
        })
        .collect()
}
