#![allow(dead_code)]
//! RT-ARCH-814 step 4b.5a, Law 2 of the composition: the lane path composed from the cable
//! segments and passive wiring of the term track equals every connection of the flat model (the
//! oracle). Shared by the corpus harness (`term_lower.rs`) and the full-dimension hall tests.
use fabric_engine::build::{
    internal::LocalPin,
    wiring::{self, Pinned},
    BuildCx, LocalCell,
};
use fabric_model::normalized::TermKey;
use fabric_model::FabricDef;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

/// One placement of the block tree: its absolute path, the cells from the root, and its term.
pub struct Placement {
    pub path: String,
    pub chain: Vec<LocalCell>,
    pub term: TermKey,
}

/// Every placement of every cell below the root, by absolute path in path order: what
/// `wiring::placements_by_path` lists, as a vector sorted by path (a path listed twice keeps its
/// last placement, as the map did), listed by the subtrees side by side.
pub fn placements_sorted(cx: &BuildCx<'_>) -> Vec<Placement> {
    use rayon::prelude::*;
    fn below(
        cx: &BuildCx<'_>,
        term: TermKey,
        prefix: &str,
        chain: &[LocalCell],
        depth: usize,
    ) -> Vec<Placement> {
        let ids = cx.ids();
        let count = ids.block(term).cells.len();
        let one = |index: usize| -> Vec<Placement> {
            let cell = LocalCell(index as u32);
            let rendered = ids.paths(term).render(cell);
            let path = if prefix.is_empty() {
                rendered
            } else {
                format!("{prefix}/{rendered}")
            };
            let mut here = chain.to_vec();
            here.push(cell);
            let child = ids.child(term, cell);
            let mut out = below(cx, child, &path, &here, depth + 1);
            out.insert(
                0,
                Placement {
                    path,
                    chain: here,
                    term: child,
                },
            );
            out
        };
        if depth < 4 && count > 1 {
            (0..count)
                .into_par_iter()
                .map(one)
                .collect::<Vec<_>>()
                .into_iter()
                .flatten()
                .collect()
        } else {
            (0..count).flat_map(one).collect()
        }
    }
    let mut all = below(cx, cx.ids().root(), "", &[], 0);
    // Stable: equal paths stay in listing order, and the last of them is the one kept.
    all.par_sort_by(|a, b| a.path.cmp(&b.path));
    let mut kept: Vec<Placement> = Vec::with_capacity(all.len());
    for placement in all {
        if kept.last().is_some_and(|last| last.path == placement.path) {
            kept.pop();
        }
        kept.push(placement);
    }
    kept
}

/// What the specification of a term says of its terminals, read once per term: whether the part is
/// a computer or a switch, and the position of each escaped terminal id (the first, when two
/// escape alike).
struct TermPins {
    device: bool,
    ids: Vec<String>,
    position: HashMap<String, u32>,
}

/// The terminals of a term's specification: the error of its fact, `None` when the term has no
/// specification.
type TermTable = Result<Option<TermPins>, String>;

fn term_table(cx: &BuildCx<'_>, term: TermKey) -> TermTable {
    let bound = cx
        .get::<fabric_engine::build::parts::Bound>(term)
        .map_err(|e| format!("{e:#}"))?;
    let Some(bound) = fabric_engine::build::parts::bound_of(&bound) else {
        return Ok(None);
    };
    let ids: Vec<String> = bound
        .specification
        .terminals
        .iter()
        .map(|t| fabric_verilog::identity::escape(&t.id))
        .collect();
    let mut position = HashMap::with_capacity(ids.len());
    for (pin, id) in ids.iter().enumerate() {
        position.entry(id.clone()).or_insert(pin as u32);
    }
    Ok(Some(TermPins {
        device: matches!(
            bound.specification.kind,
            fabric_verilog::specification::ComponentKind::Computer
                | fabric_verilog::specification::ComponentKind::Switch
        ),
        ids,
        position,
    }))
}

/// What Law 2 compared on one design.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WiringCounts {
    /// Flat connections whose composed path ends at their other end through their cable segments.
    pub connections: usize,
    /// Of those, the ones with more than one cable segment (a path through a passive part).
    pub composed: usize,
    /// Device terminals no flat connection ends on, which have no path.
    pub unconnected: usize,
}

/// Law 2 of the composition (RT-ARCH-814 step 4b.5a): for every flat connection, the path composed
/// from its `src_path` ends at its `dst_path` through exactly its `segment_cable_ids` in order, and
/// the path from its `dst_path` is the same path backwards; and every device terminal no flat
/// connection ends on has no path. Reads the flat model as the oracle and builds the instance list
/// of the placements (the test only; the term track never does).
pub fn check_wiring_law(
    cx: &BuildCx<'_>,
    flat: &FabricDef,
    unconnected: bool,
) -> Result<WiringCounts, String> {
    use rayon::prelude::*;
    let placed = placements_sorted(cx);
    let root = cx.ids().root();
    let mut counts = WiringCounts::default();
    // The terminals of each term's specification, read once (a part's terminals are looked up by
    // every connection that ends on it).
    let tables: HashMap<TermKey, TermTable> = {
        let mut terms: Vec<TermKey> = placed.par_iter().map(|p| p.term).collect();
        terms.par_sort_unstable();
        terms.dedup();
        terms
            .par_iter()
            .map(|&term| (term, term_table(cx, term)))
            .collect()
    };
    let locate = |owner: &str| -> Option<&Placement> {
        placed
            .binary_search_by(|p| p.path.as_str().cmp(owner))
            .ok()
            .map(|i| &placed[i])
    };
    // The terminal an end string of the flat model names (`<part path>/<escaped terminal id>`), as a
    // placement and a pin.
    let terminal_of = |end: &str| -> Result<Pinned, String> {
        let (owner, tail) = end
            .rsplit_once('/')
            .ok_or_else(|| format!("{end} is no terminal"))?;
        let at =
            locate(owner).ok_or_else(|| format!("{owner} is no placement of the block tree"))?;
        let table = match &tables[&at.term] {
            Err(e) => return Err(e.clone()),
            Ok(None) => return Err(format!("{owner} has no specification")),
            Ok(Some(table)) => table,
        };
        let pin = table
            .position
            .get(tail)
            .ok_or_else(|| format!("{owner} has no terminal {tail}"))?;
        Ok(Pinned {
            chain: at.chain.clone(),
            pin: LocalPin(*pin),
        })
    };
    // Every connection is checked on its own against the shared build context: they run in
    // parallel, and the first failing connection in flat order is the one reported.
    let check_one = |c: &fabric_model::ConnectionDef| -> Result<(), String> {
        let ctx = |what: &str| {
            format!(
                "connection {} to {} (segments {:?}): {what}",
                c.src_path, c.dst_path, c.segment_cable_ids
            )
        };
        for (from, to, backwards) in [
            (&c.src_path, &c.dst_path, false),
            (&c.dst_path, &c.src_path, true),
        ] {
            let start = terminal_of(from).map_err(|e| ctx(&e))?;
            let path = wiring::lane_path(cx, &start)
                .map_err(|e| ctx(&format!("no path: {e:#}")))?
                .ok_or_else(|| ctx("the composition finds no path from the terminal"))?;
            let end =
                wiring::render_terminal(cx, root, &path.end).map_err(|e| ctx(&format!("{e:#}")))?;
            if &end != to {
                return Err(ctx(&format!("the path from {from} ends at {end}")));
            }
            let cables: Vec<String> = path
                .cables()
                .map(|chain| wiring::render_chain(cx, root, chain))
                .collect();
            // The segments in the order this direction runs them.
            let same = if backwards {
                cables.iter().eq(c.segment_cable_ids.iter().rev())
            } else {
                cables.iter().eq(c.segment_cable_ids.iter())
            };
            if !same {
                return Err(ctx(&format!(
                    "the path from {from} runs through {cables:?}"
                )));
            }
        }
        Ok(())
    };
    if let Some(failure) = flat
        .connections
        .par_iter()
        .find_map_first(|c| check_one(c).err())
    {
        return Err(failure);
    }
    // The ends of the flat connections, sorted, to ask whether a terminal is on one.
    let mut connected: Vec<&str> = flat
        .connections
        .par_iter()
        .flat_map_iter(|c| [c.src_path.as_str(), c.dst_path.as_str()])
        .collect();
    connected.par_sort_unstable();
    connected.dedup();
    counts.connections = flat.connections.len();
    counts.composed = flat
        .connections
        .par_iter()
        .filter(|c| c.segment_cable_ids.len() > 1)
        .count();
    // Every device terminal that no flat connection ends on has no path (placements in parallel,
    // read in path order).
    let entries: &[Placement] = if unconnected { &placed } else { &[] };
    let counted: Vec<Result<usize, String>> = entries
        .par_iter()
        .map(|at| -> Result<usize, String> {
            let table = match &tables[&at.term] {
                Err(e) => return Err(e.clone()),
                Ok(None) => return Ok(0),
                Ok(Some(table)) => table,
            };
            if !table.device {
                return Ok(0);
            }
            let mut unconnected_here = 0;
            let mut end = String::new();
            for (pin, id) in table.ids.iter().enumerate() {
                end.clear();
                end.push_str(&at.path);
                end.push('/');
                end.push_str(id);
                if connected.binary_search(&end.as_str()).is_ok() {
                    continue;
                }
                let start = Pinned {
                    chain: at.chain.clone(),
                    pin: LocalPin(pin as u32),
                };
                match wiring::lane_path(cx, &start) {
                    Ok(None) => unconnected_here += 1,
                    Ok(Some(found)) => {
                        return Err(format!(
                        "{end} is on no flat connection, but the composition finds a path to {}",
                        wiring::render_terminal(cx, root, &found.end).unwrap_or_default()
                    ))
                    }
                    Err(e) => return Err(format!("{end} is on no flat connection: {e:#}")),
                }
            }
            Ok(unconnected_here)
        })
        .collect();
    for count in counted {
        counts.unconnected += count?;
    }
    Ok(counts)
}

/// Every connection the composition finds, from every computer and switch terminal that has a
/// lane path (each once, oriented `src < dst`): `segment_cable_ids` in order from `src`. The flat
/// model is not read. Sorted.
pub fn composed_connections(cx: &BuildCx<'_>) -> Result<Vec<fabric_model::ConnectionDef>, String> {
    let by_path = wiring::placements_by_path(cx);
    let root = cx.ids().root();
    let mut out = Vec::new();
    for (path, chain) in &by_path {
        let mut at = root;
        for cell in chain {
            at = cx.ids().child(at, *cell);
        }
        let bound = cx
            .get::<fabric_engine::build::parts::Bound>(at)
            .map_err(|e| format!("{e:#}"))?;
        let Some(bound) = fabric_engine::build::parts::bound_of(&bound) else {
            continue;
        };
        if !matches!(
            bound.specification.kind,
            fabric_verilog::specification::ComponentKind::Computer
                | fabric_verilog::specification::ComponentKind::Switch
        ) {
            continue;
        }
        for (pin, terminal) in bound.specification.terminals.iter().enumerate() {
            let start = Pinned {
                chain: chain.clone(),
                pin: LocalPin(pin as u32),
            };
            let src = format!("{path}/{}", fabric_verilog::identity::escape(&terminal.id));
            let Some(found) = wiring::lane_path(cx, &start).map_err(|e| format!("{src}: {e:#}"))?
            else {
                continue;
            };
            let dst =
                wiring::render_terminal(cx, root, &found.end).map_err(|e| format!("{e:#}"))?;
            if src < dst {
                out.push(fabric_model::ConnectionDef {
                    src_path: src,
                    dst_path: dst,
                    positions: 0,
                    length_nm: None,
                    length_unknown: None,
                    cable_name: None,
                    segment_cable_ids: found
                        .cables()
                        .map(|chain| wiring::render_chain(cx, root, chain))
                        .collect(),
                    bundle_name: None,
                    medium: fabric_model::CableMedium::Fiber,
                    mate_key: None,
                    polarity: None,
                });
            }
        }
    }
    out.sort_by(|a, b| (&a.src_path, &a.dst_path).cmp(&(&b.src_path, &b.dst_path)));
    Ok(out)
}

/// What the route oracle compared on one design.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RouteCounts {
    pub connections: usize,
    pub connectors: usize,
    pub cable_assemblies: usize,
    pub end_faces: usize,
    pub binary_maps: usize,
    pub fabric_links: usize,
    pub terminal_ends: usize,
    /// Fabric service resources, transits and annotated-cable links compared.
    pub fabric_services: usize,
    /// Cable placements and lane ends the two sources of net resolution were compared on.
    pub source_cables: usize,
    pub source_ends: usize,
}

fn first_difference<T: serde::Serialize + Sync>(
    what: &str,
    derived: &[T],
    flat: &[T],
) -> Result<(), String> {
    use rayon::prelude::*;
    let json = |x: &T| serde_json::to_value(x).expect("a row serializes");
    // Every row pair is compared exactly as before; the pairs are independent, and the first
    // differing one (lowest index) is the one reported.
    let first = derived
        .par_iter()
        .zip(flat.par_iter())
        .enumerate()
        .find_map_first(|(i, (a, b))| {
            let (a, b) = (json(a), json(b));
            (a != b).then(|| (i, a, b))
        });
    if let Some((i, a, b)) = first {
        return Err(format!(
            "{what} row {i} differs: derived from the term rows {a}, flat {b}"
        ));
    }
    if derived.len() != flat.len() {
        return Err(format!(
            "{what}: {} rows derived from the term rows, {} flat (the first {} agree)",
            derived.len(),
            flat.len(),
            derived.len().min(flat.len())
        ));
    }
    Ok(())
}

/// The route oracle (RT-ARCH-814 step 4b.5b-1): the route collections derived from the rows of the
/// term track (`routes::expand_routes`, which holds no flat route row) equal the flat lowering's,
/// every field and in flat order: `connections`, `connectors`, `cable_assemblies`, `end_faces`,
/// `binary_cable_position_maps`, `internal_topology.fabric_links` (with the service `resources` of an
/// annotated cable's route, 4b.5d) and the terminals cables end on that are no fabric port; `bundles` stay
/// empty. Also the two sources of net resolution (the facts and the rows) give the same ends for
/// every lane end of every cable.
pub fn check_route_law(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
    flat: &FabricDef,
) -> Result<RouteCounts, String> {
    use fabric_engine::build::routes;
    use fabric_model::stage_timing::phases::phase_here as phase;
    let sources = phase("term_lower.routes.sources", || {
        routes::check_sources_agree(cx, model)
    })
    .map_err(|e| format!("sources: {e:#}"))?;
    let derived = phase("term_lower.routes.expand", || {
        routes::expand_routes(model, cx)
    })
    .map_err(|e| format!("expand_routes: {e:#}"))?;
    phase("term_lower.routes.compare", || -> Result<(), String> {
        first_difference("connections", &derived.connections, &flat.connections)?;
        first_difference("connectors", &derived.connectors, &flat.connectors)?;
        first_difference(
            "cable_assemblies",
            &derived.cable_assemblies,
            &flat.cable_assemblies,
        )?;
        first_difference("end_faces", &derived.end_faces, &flat.end_faces)
    })?;
    let maps = |m: &BTreeMap<String, fabric_model::binary_cable_map::BinaryCablePositionMap>| {
        m.iter()
            .map(|(k, v)| (k.clone(), serde_json::to_value(v).unwrap()))
            .collect::<Vec<_>>()
    };
    if maps(&derived.binary_cable_position_maps) != maps(&flat.binary_cable_position_maps) {
        return Err(format!(
            "binary_cable_position_maps: {} derived, {} flat, or a map differs",
            derived.binary_cable_position_maps.len(),
            flat.binary_cable_position_maps.len()
        ));
    }
    if !flat.bundles.is_empty() {
        return Err(format!(
            "{} flat bundles: the native build writes none",
            flat.bundles.len()
        ));
    }
    let links: Vec<_> = flat
        .internal_topology
        .as_ref()
        .map(|t| t.fabric_links.clone())
        .unwrap_or_default();
    first_difference("fabric_links", &derived.fabric_links, &links)?;
    // The fabric services of the datacenter (4b.5d): resources, transits and annotated cables
    // computed from the placements that carry them equal the flat `internal_topology.fabric`.
    let flat_fabric = flat
        .internal_topology
        .as_ref()
        .map(|t| t.fabric.clone())
        .unwrap_or_default();
    let services = phase("term_lower.routes.services", || {
        fabric_engine::build::services::fabric_services(cx, &derived.connections)
    })
    .map_err(|e| format!("fabric services: {e:#}"))?;
    first_difference(
        "fabric service resources",
        &services.services.resources,
        &flat_fabric.resources,
    )?;
    first_difference(
        "fabric service transits",
        &services.services.transits,
        &flat_fabric.transits,
    )?;
    first_difference(
        "fabric service links",
        &services.services.links,
        &flat_fabric.links,
    )?;
    let fabric_services = services.services.resources.len()
        + services.services.transits.len()
        + services.services.links.len();
    // The terminal ends are compared as sets of vertex paths (RT-ARCH-959; they were compared by
    // count while no corpus design had one).
    let flat_terminals: std::collections::BTreeSet<String> = flat
        .internal_topology
        .as_ref()
        .map(|t| {
            t.instances
                .iter()
                .flat_map(|i| {
                    i.fabric_terminals
                        .iter()
                        .filter_map(|e| i.fabric_terminal_path(e))
                })
                .collect()
        })
        .unwrap_or_default();
    if derived.terminal_ends != flat_terminals {
        return Err(format!(
            "fabric_terminals: {} derived ({:?}), {} flat ({:?}): first difference {:?}",
            derived.terminal_ends.len(),
            derived.terminal_ends.iter().next(),
            flat_terminals.len(),
            flat_terminals.iter().next(),
            derived
                .terminal_ends
                .symmetric_difference(&flat_terminals)
                .next()
        ));
    }
    Ok(RouteCounts {
        connections: derived.connections.len(),
        connectors: derived.connectors.len(),
        cable_assemblies: derived.cable_assemblies.len(),
        end_faces: derived.end_faces.len(),
        binary_maps: derived.binary_cable_position_maps.len(),
        fabric_links: derived.fabric_links.len(),
        terminal_ends: derived.terminal_ends.len(),
        fabric_services,
        source_cables: sources.cables,
        source_ends: sources.ends,
    })
}

/// [`check_route_law`] over the term-track model of `cx` (for a caller that has none yet).
pub fn check_route_law_of(cx: &BuildCx<'_>, flat: &FabricDef) -> Result<RouteCounts, String> {
    let model = fabric_engine::build::term_lower(cx).map_err(|e| format!("term_lower: {e:#}"))?;
    let counts = check_route_law(cx, &model, flat)?;
    check_power_law(cx, &model, flat)?;
    Ok(counts)
}

/// What the power oracle compared on one design.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PowerCounts {
    pub parts: usize,
    pub terminals: usize,
    /// Conductor terminals with a `meets`.
    pub meets: usize,
    pub boundary: usize,
}

/// The power oracle (RT-ARCH-814 step 4b.5d): the power network expanded from the power parts of
/// the terms and the wiring (`power::expand_power`) equals the flat `power_network`, every field,
/// from both sources of net resolution: the facts of the `BuildCx` and the rows of the term model.
pub fn check_power_law(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
    flat: &FabricDef,
) -> Result<PowerCounts, String> {
    use fabric_engine::build::{power, routes};
    let from_facts = power::expand_power(cx).map_err(|e| format!("expand_power (facts): {e:#}"))?;
    let rows = routes::ModelSource::new(model, cx);
    let from_rows =
        power::expand_power(&rows).map_err(|e| format!("expand_power (rows): {e:#}"))?;
    for (what, network) in [("facts", &from_facts), ("rows", &from_rows)] {
        if network != &flat.power_network {
            let a = serde_json::to_value(network).unwrap();
            let b = serde_json::to_value(&flat.power_network).unwrap();
            let first = a
                .as_object()
                .into_iter()
                .flatten()
                .find(|(k, v)| b.get(*k) != Some(*v))
                .map(|(k, v)| format!("{k}: {v} against {}", b.get(k).unwrap_or(&Value::Null)))
                .or_else(|| {
                    b.as_object()
                        .into_iter()
                        .flatten()
                        .find(|(k, _)| a.get(*k).is_none())
                        .map(|(k, _)| format!("{k}: missing from the expansion"))
                })
                .unwrap_or_default();
            return Err(format!(
                "the power network expanded from the term {what} differs from the flat one: {first}"
            ));
        }
    }
    let terminals = flat.power_network.terminals().count();
    Ok(PowerCounts {
        parts: flat.power_network.parts.len(),
        terminals,
        meets: flat
            .power_network
            .parts
            .values()
            .flat_map(|p| p.terminals.values())
            .filter(|t| t.meets.is_some())
            .count(),
        boundary: flat
            .power_network
            .parts
            .values()
            .flat_map(|p| p.terminals.values())
            .filter(|t| t.boundary)
            .count(),
    })
}
