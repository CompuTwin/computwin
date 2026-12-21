//! The inventory of a term model: how many entries each flat list or map of the flat model has,
//! computed by multiplication from the stored rows and the placement counts, never by expanding
//! (RT-ARCH-833 piece R2).
//!
//! The law (`tests/model_inventory.rs`, and the 200MW and 2GW tests of `fabric-cli`): on a design
//! that builds both ways, every counted entry equals the length of the flat list or map of that
//! name in the flat build.
//!
//! - A table the term model stores as rows has one entry per row and placement of its term.
//! - `required_reachability_domains` has one entry per listed domain and one per claim: a
//!   declaration row says whether it is claimed at all, none or some of its placements.
//! - The route tables the term model holds as segments are derived by multiplication: a plain
//!   cable has two connectors, one connection per lane and a binary map when its type has one.
//!   The fabric links of the topology view are one per connection.
//! - Not counted, with the reason: the rows that depend on what each cable end resolves to. The
//!   end faces; every route row of a design that has harness cables; and the connections (and
//!   the fabric links) of a design that has panels, because a passive path joins two segments
//!   only through the panel lanes that are cabled on both sides, which is decided per
//!   placement (the lanes of the panel type say how many it could join, not how many it does).
//!
//! A table of the term track alone ([`Table::is_term_only`]) has no flat list of its own: its
//! entry is the number of stored rows times the placements.
use fabric_model::normalized::{Model, RowKey, Table, TermKey};
use std::collections::BTreeMap;

/// The entries of every table of [`Table::ALL`], and why a table is not counted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inventory {
    pub counts: BTreeMap<Table, Option<u128>>,
    /// Why a table has no count.
    pub reasons: BTreeMap<Table, &'static str>,
}

const END_FACES: &str = "the end faces name the device face each cable end resolves to, which is \
                         decided per placement";
const PANELS: &str = "the design has panels: a passive path joins two segments through the \
                      panel lanes cabled on both sides, which is decided per placement";
const HARNESS: &str = "the design has harness cables: their legs, the branches mated and the \
                       assemblies are decided per placement";

/// The inventory of `model`.
pub fn inventory(model: &Model) -> Inventory {
    let placed = |term: &TermKey| model.placement_counts.get(term).copied().unwrap_or(0);
    let mut counts: BTreeMap<Table, Option<u128>> =
        Table::ALL.iter().map(|table| (*table, Some(0))).collect();
    for key in model.rows.keys() {
        if let Some(Some(n)) = counts.get_mut(&key.table) {
            *n += placed(&key.term);
        }
    }
    let mut reasons = BTreeMap::new();
    match crate::build::rack_hierarchy::RackHierarchy::from_model(model) {
        Ok(Some(racks)) => {
            for table in [Table::GraphHierarchy, Table::TopoHierarchy]
                .into_iter()
                .filter(|table| model.present.contains(table))
            {
                counts.entry(table).and_modify(|count| {
                    *count = count.and_then(|n| n.checked_add(racks.len() as u128));
                });
            }
        }
        Ok(None) => {}
        Err(_) => {
            for table in [Table::GraphHierarchy, Table::TopoHierarchy]
                .into_iter()
                .filter(|table| model.present.contains(table))
            {
                counts.insert(table, None);
                reasons.insert(table, "the structural rack hierarchy is invalid");
            }
        }
    }
    // The reachability domains: listed ones, and the claims of the declarations.
    let mut domains = 0u128;
    for (key, value) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::DomainDecls)
    {
        if key.key.starts_with("listed:") {
            domains += 1;
        } else {
            domains += crate::build::domains::claims_in(value).unwrap_or(0);
        }
    }
    counts.insert(Table::RequiredReachabilityDomains, Some(domains));
    // The route tables: from the cables and panels.
    let routes = Routes::of(model);
    let mut set = |table: Table, count: Option<u128>, reason: &'static str| {
        counts.insert(table, count);
        if count.is_none() {
            reasons.insert(table, reason);
        }
    };
    set(Table::EndFaces, None, END_FACES);
    let derived = |n: u128| (!routes.harness).then_some(n);
    set(Table::Connectors, derived(routes.connectors), HARNESS);
    set(Table::CableAssemblies, derived(0), HARNESS);
    set(
        Table::BinaryCablePositionMaps,
        derived(routes.binary_maps),
        HARNESS,
    );
    let connections = if routes.harness || routes.panels {
        None
    } else {
        Some(routes.connections)
    };
    let why = if routes.harness { HARNESS } else { PANELS };
    set(Table::Connections, connections, why);
    // One fabric link per connection, when the model has the topology view.
    let links = if model.present.contains(&Table::TopoInstances) {
        connections
    } else {
        Some(0)
    };
    set(Table::TopoFabricLinks, links, why);
    Inventory { counts, reasons }
}

/// What the cables and panels of a model add up to.
struct Routes {
    harness: bool,
    connectors: u128,
    binary_maps: u128,
    /// The segments, one per lane of a plain cable.
    connections: u128,
    /// The model has a panel that continues lanes.
    panels: bool,
}

impl Routes {
    fn of(model: &Model) -> Self {
        let placed = |term: &TermKey| model.placement_counts.get(term).copied().unwrap_or(0);
        let mut routes = Routes {
            harness: false,
            connectors: 0,
            binary_maps: 0,
            connections: 0,
            panels: false,
        };
        for (key, value) in model.rows.iter() {
            match key.table {
                Table::Cables => {
                    let times = placed(&key.term);
                    let Some(cell) = value["cell"].as_u64() else {
                        continue;
                    };
                    let Some(child) = model
                        .cells_of(key.term)
                        .get(cell as usize)
                        .map(|cell| cell.child)
                    else {
                        continue;
                    };
                    let ty = [
                        Some(child),
                        model.terms.get(&child).and_then(|t| t.variant_of),
                    ]
                    .into_iter()
                    .flatten()
                    .find_map(|term| {
                        model.rows.get(&RowKey {
                            term,
                            table: Table::CableTypes,
                            key: String::new(),
                        })
                    });
                    let Some(ty) = ty else { continue };
                    if !ty["harness"].is_null() {
                        routes.harness = true;
                        continue;
                    }
                    let ends = ty["ends"].as_array();
                    routes.connectors += times * ends.map_or(0, |ends| ends.len() as u128);
                    routes.connections += times
                        * ends
                            .and_then(|ends| ends.first())
                            .and_then(|end| end["pins"].as_array())
                            .map_or(0, |pins| pins.len() as u128);
                    if !ty["binary_map"].is_null() {
                        routes.binary_maps += times;
                    }
                }
                Table::PassiveMaps => {
                    routes.panels |= placed(&key.term) > 0
                        && value["mapping"].as_array().is_some_and(|m| !m.is_empty());
                }
                _ => {}
            }
        }
        routes
    }
}
