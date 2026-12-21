//! Independent replay of switch-port adjacency degree.
use anyhow::Result;
use fabric_analysis::check_summary::{
    DegreeCount, DegreeSummary, TierDegrees, DEGREE_SAMPLE_PORTS,
};
use fabric_engine::{
    build::{
        power_budget::wiring_variant_terms, rack_hierarchy::RackHierarchy, routes::CableTypeRow,
    },
    model_store::StoredModel,
    term_graph::local_graph::{
        rows_from_model, separated_saved_nvlink, LocalGraphs, PhysicalKind, PortNode, Resolved,
        TierRole, VClass,
    },
};
use fabric_model::{
    identifier_escape::escape,
    internal_graph::component_path,
    internal_topology::{ComponentKind, InternalTopologyInstance},
    normalized::{absolutize_str, Table, TermKey},
    CableMedium,
};
use fabric_validate::CheckResult;
use std::collections::{BTreeMap, BTreeSet};

/// A model without any represented switch has an empty switch-degree population.
pub(super) fn switchless_degree(stored: &StoredModel) -> Option<CheckResult> {
    use fabric_engine::term_graph::{
        derive::{NVSWITCH_PORT, SWITCHING},
        Val,
    };

    let switch_kind = |kind: &str| matches!(kind, "switch" | "nv_switch" | "nvswitch");
    if stored.model.rows.iter().any(|(key, row)| match key.table {
        Table::Switches => true,
        Table::GraphHierarchy | Table::TopoHierarchy => {
            row["kind"].as_str().is_none_or(switch_kind)
        }
        Table::TopoInstances => row["topology"]["components"]
            .as_array()
            .is_none_or(|parts| {
                parts
                    .iter()
                    .any(|part| part["kind"].as_str().is_none_or(switch_kind))
            }),
        _ => false,
    }) || stored
        .graph
        .rows("tg_device")
        .iter()
        .any(|row| !matches!(row.get(3), Some(Val::Text(kind)) if !switch_kind(kind)))
        || stored.graph.rows("tg_vertex").iter().any(|row| {
            !matches!(&row[..], [_, _, _, _, _, Val::Text(tier), Val::Int(flags)]
            if tier.is_empty() && flags & (SWITCHING | NVSWITCH_PORT) == 0)
        })
    {
        return None;
    }
    Some(fabric_validate::graph::word_uniform_degree(
        &DegreeSummary::Tiers {
            non_uniform: Vec::new(),
        },
    ))
}

/// Replay the degree finding when its port counts and ordered examples are proved.
pub fn rederive_uniform_degree(stored: &StoredModel) -> Result<Option<CheckResult>> {
    rederive_uniform_degree_with_routes(stored, None)
}

pub(super) fn rederive_uniform_degree_with_routes(
    stored: &StoredModel,
    routes: Option<&LocalGraphs>,
) -> Result<Option<CheckResult>> {
    let model = &stored.model;
    let invariants = wiring_variant_terms(model);
    let inherited = invariants.is_none();
    if inherited
        && (model.variant_contexts.is_empty()
            || !model.placement_overrides.is_empty()
            || !fabric_engine::build::power_budget::rack_unit_contexts_preserve_wiring(model)
            || model.terms.iter().any(|(term, definition)| {
                definition.variant_of.is_some() != model.variant_contexts.contains_key(term)
            })
            || model.rows.keys().any(|key| {
                matches!(
                    key.table,
                    Table::TopoDeviceForwarding | Table::TopoLogicalLinks
                )
            }))
    {
        return Ok(None);
    }
    let nvlink = model
        .rows
        .keys()
        .any(|key| key.table == Table::TopoLogicalLinks);
    let primary_only = model.rows.keys().any(|key| key.table == Table::Cables)
        && stored.graph.row_count("tg_chain") == 0;
    if primary_only && !stored.is_physical() {
        return Ok(None);
    }
    // Multiple structural placement contexts preserve the typed terminal slots.
    // A context-dependent override can change what one of the slots represents.
    if nvlink
        && (invariants
            .as_ref()
            .is_none_or(|variants| !variants.is_empty())
            || !model.context_overrides.is_empty())
    {
        return Ok(None);
    }

    let Some(tiers) = model.root_facts.get("switch_tiers") else {
        if primary_only {
            return Ok(None);
        }
        return Ok(switchless_degree(stored));
    };
    let Some(tiers) = tiers.as_array() else {
        return Ok(None);
    };
    let mut roles = BTreeMap::new();
    for tier in tiers {
        let (Some(name), Some(role)) = (tier["name"].as_str(), tier["role"].as_str()) else {
            return Ok(None);
        };
        let role = match role {
            "leaf" => TierRole::Leaf,
            "spine" => TierRole::Spine,
            "core" => TierRole::Core,
            "generic" => TierRole::Other,
            _ => return Ok(None),
        };
        if roles.insert(name, role).is_some() {
            return Ok(None);
        }
    }
    let mut hierarchy = BTreeSet::new();
    let mut auxiliary_hierarchy = BTreeSet::new();
    let mut auxiliary_rows = BTreeSet::new();
    for (key, row) in &model.rows {
        let owners = match key.table {
            Table::GraphHierarchy if row["kind"] == "switch" => &mut hierarchy,
            Table::GraphHierarchy if !nvlink && row["kind"] == "nv_switch" => {
                &mut auxiliary_hierarchy
            }
            Table::AuxiliarySwitchKinds if !nvlink => {
                if row != "nv_switch" || !auxiliary_rows.insert((key.term, key.key.as_str())) {
                    return Ok(None);
                }
                continue;
            }
            _ => continue,
        };
        let Some(path) = row["path"].as_str() else {
            return Ok(None);
        };
        if !owners.insert((key.term, path)) {
            return Ok(None);
        }
    }
    let physical_auxiliary = !auxiliary_rows.is_empty() || !auxiliary_hierarchy.is_empty();
    if inherited && physical_auxiliary {
        return Ok(None);
    }
    let mut ranked_switches = if hierarchy.is_empty() && !physical_auxiliary && !nvlink {
        let Some(ranked) = RackHierarchy::verified(stored)? else {
            return Ok(None);
        };
        if ranked.owner() != model.root {
            return Ok(None);
        }
        Some(
            ranked
                .frontier_terms()
                .filter_map(|(term, kind)| {
                    matches!(kind, fabric_model::schema::NodeKind::Switch).then_some(term)
                })
                .collect::<BTreeSet<_>>(),
        )
    } else {
        if hierarchy.is_empty() {
            return Ok(None);
        }
        None
    };

    // Physical archives carry the primary wiring of every cable. A per-pin
    // strand proof accounts for its incidence without materializing cable routes.
    let wiring = if stored.is_physical()
        && (primary_only || routes.is_some())
        && !physical_auxiliary
        && !inherited
    {
        fabric_engine::term_graph::failure_checks::uniform_switch_graph(stored)?
    } else {
        None
    };
    if primary_only && wiring.is_none() {
        return Ok(None);
    }
    let rebuilt;
    let topology = if physical_auxiliary {
        // Rebuild the packed incidence so the proof also accounts for omitted
        // routes or vertices, rather than trusting the saved degree subjects.
        let Ok(derived) = fabric_engine::term_graph::derive(stored) else {
            return Ok(None);
        };
        rebuilt = derived;
        &rebuilt
    } else {
        &stored.graph
    };
    let local;
    let graph = if let Some(graph) = &wiring {
        graph
    } else if let Some(routes) = routes.filter(|_| !physical_auxiliary && !inherited) {
        routes
    } else {
        let Ok(rows) = rows_from_model(model, topology) else {
            return Ok(None);
        };
        let Ok(mut built) = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0)) else {
            return Ok(None);
        };
        if inherited {
            if !fabric_engine::verilog_isolation::saved_inherited_switch_layout_holds(
                stored, &mut built,
            )? {
                return Ok(None);
            }
            fabric_engine::term_graph::hold_to_derivation(stored)?;
        }
        local = built;
        &local
    };
    // Authored logical edges can affect GraphIR adjacency. Exclude them
    // only after independently resolving every end to its typed NVLink slot.
    if nvlink && !separated_saved_nvlink(stored, graph)? {
        return Ok(None);
    }
    let mut hierarchy_claims = SwitchClaims::default();
    let mut auxiliary_hierarchy_claims = SwitchClaims::default();
    let mut switch_claims = SwitchClaims::default();
    let mut auxiliary_switch_claims = SwitchClaims::default();
    // Hierarchy and switch rows may name the same device through different holders.
    for (rows, claims) in [
        (hierarchy, &mut hierarchy_claims),
        (auxiliary_hierarchy, &mut auxiliary_hierarchy_claims),
    ] {
        for (term, path) in rows {
            let Some((parent, scope)) = switch_scope(graph, term, path) else {
                return Ok(None);
            };
            let copies = model
                .placement_counts
                .get(&term)
                .copied()
                .unwrap_or_default();
            if !claims.add(graph, parent, &scope, copies) {
                return Ok(None);
            }
        }
    }
    let mut declared = BTreeMap::<(usize, usize), u128>::new();
    let mut auxiliary_slots = BTreeMap::<(usize, usize), u128>::new();
    let mut switches = BTreeMap::new();
    for (key, row) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::Switches)
    {
        let (Some(path), Some(tier), Some(ports)) = (
            row["path"].as_str(),
            row["tier"].as_str(),
            row["ports"].as_array(),
        ) else {
            return Ok(None);
        };
        let auxiliary = tier == "nvlink" && auxiliary_rows.remove(&(key.term, path));
        let role = if (nvlink && tier == "nvlink") || auxiliary {
            None
        } else {
            let Some(role) = roles.get(tier) else {
                return Ok(None);
            };
            Some(*role)
        };
        if invariants
            .as_ref()
            .is_some_and(|variants| variants.contains(&key.term))
            || Some(ports.len() as u64) != row["num_ports"].as_u64()
        {
            return Ok(None);
        }
        let Some((parent, resolved)) = switch_scope(graph, key.term, path) else {
            return Ok(None);
        };
        let info = &graph.info[resolved.term][..graph.own_vertices[resolved.term] as usize];
        let Some(copies) = model.placement_counts.get(&key.term).copied() else {
            return Ok(None);
        };
        let mut counts = if auxiliary {
            if !auxiliary_switch_claims.add(graph, parent, &resolved, copies) {
                return Ok(None);
            }
            Some(&mut auxiliary_slots)
        } else if role.is_some() {
            if !switch_claims.add(graph, parent, &resolved, copies) {
                return Ok(None);
            }
            Some(&mut declared)
        } else {
            None
        };
        let prefix = format!("{path}/");
        let mut seen = BTreeSet::new();
        let mut pins = BTreeSet::new();
        for port in ports {
            let Some(pin) = port["path"]
                .as_str()
                .and_then(|path| path.strip_prefix(&prefix))
            else {
                return Ok(None);
            };
            let Some(vertex) = info
                .iter()
                .position(|vertex| vertex.pin_name.as_deref() == Some(pin))
            else {
                return Ok(None);
            };
            let port = &info[vertex];
            if !seen.insert(vertex)
                || port.physical_kind != PhysicalKind::Port
                || port.tier != role
                || match role {
                    Some(_) => port.node != PortNode::Plain || port.class != VClass::Switching,
                    None => {
                        port.node != PortNode::NvSwitchPort
                            || (auxiliary && port.class != VClass::Blocked)
                    }
                }
            {
                return Ok(None);
            }
            if let Some(counts) = &mut counts {
                *counts.entry((resolved.term, vertex)).or_default() += copies;
            }
            pins.insert(pin);
        }
        if role.is_some() {
            switches.insert((key.term, path.to_owned()), (info, pins));
        }
    }
    // A nested switch can also describe the external switch at the same
    // place. Prove the alias owns exactly the admitted network ports and
    // that any extra boundary pins are power terminals, not switch ports.
    let mut aliased = BTreeSet::new();
    for (key, row) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::TopoInstances)
    {
        let instance: InternalTopologyInstance = serde_json::from_value(row.clone())?;
        for part in instance
            .topology
            .components
            .iter()
            .filter(|part| part.kind == ComponentKind::Switch)
        {
            if part.forwarding.is_some()
                || instance
                    .bindings
                    .iter()
                    .any(|binding| binding.endpoint.component == part.id)
                || instance
                    .topology
                    .links
                    .iter()
                    .any(|link| link.from.component == part.id || link.to.component == part.id)
            {
                return Ok(None);
            }
            let path = (key.term, component_path(&instance.owner_path, &part.id));
            if !aliased.insert(path.clone()) {
                return Ok(None);
            }
            let Some((info, pins)) = switches.get(&path) else {
                return Ok(None);
            };
            let mut remaining = pins.clone();
            for pin in &part.ports {
                let spelling = escape(pin);
                if remaining.remove(spelling.as_str()) {
                    continue;
                }
                if !part.port_modes.get(pin).is_some_and(|modes| {
                    !modes.is_empty() && modes.iter().all(|mode| mode.protocol == "power")
                }) || !instance.fabric_terminals.iter().any(|endpoint| {
                    endpoint.component == part.id && endpoint.port.as_ref() == Some(pin)
                }) || !info.iter().any(|vertex| {
                    vertex.pin_name.as_deref() == Some(&spelling)
                        && vertex.physical_kind == PhysicalKind::Terminal
                        && vertex.class == VClass::Unclassified
                }) {
                    return Ok(None);
                }
            }
            if !remaining.is_empty() {
                return Ok(None);
            }
        }
    }

    // Every ordinary switch port counted by the degree fold must have a
    // declared typed owner and tier, in exactly the recorded placements.
    for (&term, &index) in &graph.ids {
        let term = TermKey(u32::try_from(term)?);
        let copies = model
            .placement_counts
            .get(&term)
            .copied()
            .unwrap_or_default();
        let mut ordinary = false;
        let mut auxiliary = false;
        for (vertex, info) in graph.info[index][..graph.own_vertices[index] as usize]
            .iter()
            .enumerate()
        {
            if info.physical_kind != PhysicalKind::Port {
                continue;
            }
            if info.node != PortNode::Plain {
                if info.tier.is_some() || !(nvlink || physical_auxiliary) {
                    return Ok(None);
                }
                if physical_auxiliary && info.node == PortNode::NvSwitchPort {
                    auxiliary = true;
                    if auxiliary_slots.remove(&(index, vertex)).unwrap_or_default() != copies {
                        return Ok(None);
                    }
                }
                continue;
            }
            if info.class == VClass::Switching || info.tier.is_some() {
                ordinary = true;
                if declared.remove(&(index, vertex)).unwrap_or_default() != copies {
                    return Ok(None);
                }
            }
        }
        let expected = if ordinary { copies } else { 0 };
        let auxiliary_expected = if auxiliary { copies } else { 0 };
        // Bare ranked forests hold the switch type in a checked frontier. The slot
        // and disjoint per-placement claims above still have to cover every port.
        let hierarchy_holds = match &mut ranked_switches {
            Some(types) => types.remove(&term.0) == ordinary,
            None => hierarchy_claims.covers(index, expected),
        };
        if !switch_claims.covers(index, expected)
            || !hierarchy_holds
            || !auxiliary_switch_claims.covers(index, auxiliary_expected)
            || !auxiliary_hierarchy_claims.covers(index, auxiliary_expected)
        {
            return Ok(None);
        }
    }
    if !declared.is_empty()
        || !auxiliary_rows.is_empty()
        || !auxiliary_slots.is_empty()
        || ranked_switches.is_some_and(|types| !types.is_empty())
    {
        return Ok(None);
    }
    if wiring.is_some() {
        return Ok(Some(uniform_degree()));
    }
    if physical_auxiliary {
        // Degree uses local cable and forwarding incidence. The physical NVLink
        // routes can stay in this graph because only owned plain switch slots
        // are marked as subjects of the fold.
        let Some(profile) = physical_auxiliary_port_degrees(stored, graph, topology)? else {
            return Ok(None);
        };
        let mut degrees = profile.values().flat_map(|bins| bins.keys());
        return Ok(degrees
            .next()
            .is_none_or(|first| degrees.all(|degree| degree == first))
            .then(uniform_degree));
    }
    if inherited {
        let Some(profile) = graph.cabled_switch_port_degrees()? else {
            return Ok(None);
        };
        let mut degrees = profile.values().flat_map(|bins| bins.keys());
        return Ok(degrees
            .next()
            .is_none_or(|first| degrees.all(|degree| degree == first))
            .then(uniform_degree));
    }
    let compact = if routes.is_some() {
        graph.uniform_cabled_switch_degree_from_closed_classes(stored)?
    } else {
        None
    };
    if !compact.unwrap_or_else(|| matches!(graph.uniform_cabled_switch_degree(), Ok(true))) {
        if nvlink {
            return Ok(None);
        }
        // Named packet samples are rebuilt from the normalized wiring, including
        // when a route graph was supplied to attempt the uniform-degree proof.
        return Ok(named_packet_degrees(stored, tiers, &roles)?
            .as_ref()
            .map(fabric_validate::graph::word_uniform_degree));
    }
    Ok(Some(uniform_degree()))
}

fn physical_auxiliary_port_degrees(
    stored: &StoredModel,
    graph: &LocalGraphs,
    topology: &fabric_engine::term_graph::TermGraphs,
) -> Result<Option<fabric_engine::term_graph::local_graph::CabledPortDegrees>> {
    if let Ok(Some(degrees)) = graph.cabled_switch_port_degrees() {
        return Ok(Some(degrees));
    }
    // A saved cable-failure unit can combine routes that need separate
    // physical segment evidence to prove their strand weights.
    let Ok(mut rows) = rows_from_model(&stored.model, topology) else {
        return Ok(None);
    };
    if !fabric_engine::term_graph::physical_cuts::restore_route_units(stored, &mut rows)? {
        return Ok(None);
    }
    let graph = LocalGraphs::from_owned_rows(rows, i64::from(stored.model.root.0))?;
    Ok(graph.cabled_switch_port_degrees().ok().flatten())
}

fn uniform_degree() -> CheckResult {
    fabric_validate::graph::word_uniform_degree(&DegreeSummary::Tiers {
        non_uniform: Vec::new(),
    })
}

/// For ordinary packet switches, the flat path emits owners in structural preorder
/// within each tier and each owner's ports in its declared order. The degree fold
/// labels the physical port slot and counts exactly which placements are cabled.
fn named_packet_degrees(
    stored: &StoredModel,
    tiers: &[serde_json::Value],
    roles: &BTreeMap<&str, TierRole>,
) -> Result<Option<DegreeSummary>> {
    let model = &stored.model;
    if !model.placements.is_empty()
        || !model.variant_contexts.is_empty()
        || !model.context_overrides.is_empty()
        || !model.placement_overrides.is_empty()
        || model.terms.values().any(|term| term.variant_of.is_some())
        || model.rows.keys().any(|key| {
            key.table == Table::AuxiliarySwitchKinds
                || key.table.name().starts_with("internal_topology.")
        })
    {
        return Ok(None);
    }
    for (key, row) in &model.rows {
        if key.table == Table::CableTypes {
            let cable: CableTypeRow = serde_json::from_value(row.clone())?;
            if cable.medium != CableMedium::Fiber
                || cable.lane_positions == 0
                || cable.binary_map.is_some()
                || cable.harness.is_some()
            {
                return Ok(None);
            }
        }
    }
    // Recreate the cable and forwarding incidences from the normalized wiring.
    // This proof has no dependency on the saved finding or its histogram.
    let Ok(rebuilt) = fabric_engine::term_graph::derive(stored) else {
        return Ok(None);
    };
    let Ok(rows) = rows_from_model(model, &rebuilt) else {
        return Ok(None);
    };
    let Ok(graph) = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0)) else {
        return Ok(None);
    };
    let Ok(Some(profile)) = graph.cabled_switch_port_degrees() else {
        return Ok(None);
    };
    if profile.is_empty() {
        return Ok(None);
    }
    let mut claims = SwitchClaims::default();
    let mut ports = BTreeMap::new();
    for (key, row) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::Switches)
    {
        let path = row["path"].as_str().expect("validated switch path");
        let name = row["tier"].as_str().expect("validated switch tier");
        let Some(tier) = tiers.iter().position(|tier| tier["name"] == name) else {
            return Ok(None);
        };
        let Some((parent, scope)) = switch_scope(&graph, key.term, path) else {
            return Ok(None);
        };
        let Some(&copies) = model.placement_counts.get(&key.term) else {
            return Ok(None);
        };
        if !claims.add(&graph, parent, &scope, copies) {
            return Ok(None);
        }
        let own = &graph.info[scope.term][..graph.own_vertices[scope.term] as usize];
        let prefix = format!("{path}/");
        for (slot, port) in row["ports"]
            .as_array()
            .expect("validated switch ports")
            .iter()
            .enumerate()
        {
            let Some(pin) = port["path"]
                .as_str()
                .and_then(|path| path.strip_prefix(&prefix))
            else {
                return Ok(None);
            };
            let Some(vertex) = own.iter().position(|info| {
                info.pin_name.as_deref() == Some(pin)
                    && info.physical_kind == PhysicalKind::Port
                    && info.class == VClass::Switching
                    && info.node == PortNode::Plain
                    && info.tier.as_ref() == roles.get(name)
            }) else {
                return Ok(None);
            };
            let words = (tier, slot, pin);
            if ports
                .insert((scope.term, vertex as u32), words)
                .is_some_and(|prior| prior != words)
            {
                return Ok(None);
            }
        }
    }
    let types = graph
        .ids
        .iter()
        .map(|(&id, &index)| Ok((index, TermKey(u32::try_from(id)?))))
        .collect::<Result<BTreeMap<_, _>>>()?;
    type Sample<'a> = (Vec<u32>, usize, &'a str);
    #[derive(Default)]
    struct Bin<'a> {
        count: u128,
        partial_slot: bool,
        samples: BTreeSet<Sample<'a>>,
    }
    let mut distributions = BTreeMap::<usize, BTreeMap<u64, Bin<'_>>>::new();
    for ((term, port), bins) in profile {
        let Some(&(tier, slot, pin)) = ports.get(&(term, port)) else {
            return Ok(None);
        };
        let ty = types[&term];
        let Some(&placed) = model.placement_counts.get(&ty) else {
            return Ok(None);
        };
        if !claims.covers(term, placed)
            || model.contexts.count(ty.0, 0).ok() != Some(placed)
            || bins.values().sum::<u128>() > placed
        {
            return Ok(None);
        }
        let tier = distributions.entry(tier).or_default();
        let one_degree = bins.len() == 1;
        for (degree, count) in bins {
            let bin = tier.entry(degree).or_default();
            bin.count += count;
            // Counts remain exact for partly cabled slots. Their sample names
            // need evidence of which placements attach in this bin.
            let chains = if count == placed {
                model
                    .contexts
                    .chains(ty.0, 0)
                    .take(DEGREE_SAMPLE_PORTS)
                    .collect::<Vec<_>>()
            } else if one_degree {
                let Some(chains) = fabric_engine::build::routes::locally_cabled_pin_samples(
                    model,
                    ty,
                    pin,
                    count,
                    DEGREE_SAMPLE_PORTS,
                )?
                else {
                    return Ok(None);
                };
                chains
            } else {
                bin.partial_slot = true;
                continue;
            };
            if chains.len() as u128 != count.min(DEGREE_SAMPLE_PORTS as u128) {
                return Ok(None);
            }
            for chain in chains {
                bin.samples.insert((chain, slot, pin));
                if bin.samples.len() > DEGREE_SAMPLE_PORTS {
                    bin.samples.pop_last();
                }
            }
        }
    }
    let mut non_uniform = Vec::new();
    for (tier, bins) in distributions.into_iter().filter(|(_, bins)| bins.len() > 1) {
        let mut cabled_ports = 0usize;
        let mut distribution = Vec::new();
        for (
            degree,
            Bin {
                count,
                partial_slot,
                samples,
            },
        ) in bins
        {
            if partial_slot || samples.len() as u128 != count.min(DEGREE_SAMPLE_PORTS as u128) {
                return Ok(None);
            }
            let count = usize::try_from(count)?;
            let Some(total) = cabled_ports.checked_add(count) else {
                return Ok(None);
            };
            cabled_ports = total;
            let sample_ports = samples
                .into_iter()
                .map(|(chain, _, pin)| {
                    let device = model.chain_path(&chain)?;
                    Ok(if device.is_empty() {
                        pin.to_owned()
                    } else {
                        format!("{device}/{pin}")
                    })
                })
                .collect::<Result<_>>()?;
            distribution.push(DegreeCount {
                degree: usize::try_from(degree)?,
                count,
                sample_ports,
            });
        }
        non_uniform.push(TierDegrees {
            tier: tiers[tier]["name"]
                .as_str()
                .expect("validated tier name")
                .to_owned(),
            ordinal: u32::try_from(tier)?,
            cabled_ports,
            distribution,
        });
    }
    Ok(Some(DegreeSummary::Tiers { non_uniform }))
}

// A switch row can live in its holder or higher in the hierarchy. Suffixes
// from distinct holders must cover disjoint sets of placements. Reversing
// the typed slot paths lets us detect a shared suffix without listing them.
#[derive(Default)]
pub(super) struct SwitchClaims(BTreeMap<usize, (ClaimSuffix, u128)>);

#[derive(Default)]
struct ClaimSuffix {
    terminal: bool,
    parts: BTreeMap<(usize, usize, u64), ClaimSuffix>,
}

impl SwitchClaims {
    pub(super) fn add(
        &mut self,
        graph: &LocalGraphs,
        start: usize,
        resolved: &Resolved,
        copies: u128,
    ) -> bool {
        if copies == 0 {
            return true;
        }
        let (trie, count) = self.0.entry(resolved.term).or_default();
        let mut term = start;
        let mut steps = Vec::new();
        for &(placement, copy) in &resolved.path {
            steps.push((term, placement, copy));
            term = graph.terms[term].children[placement].term;
        }
        let mut at = trie;
        for step in steps.into_iter().rev() {
            if at.terminal {
                return false;
            }
            at = at.parts.entry(step).or_default();
        }
        if at.terminal || !at.parts.is_empty() {
            return false;
        }
        at.terminal = true;
        *count += copies;
        true
    }

    pub(super) fn covers(&self, term: usize, expected: u128) -> bool {
        self.0.get(&term).map_or(0, |(_, copies)| *copies) == expected
    }
}

fn local_graph_path(path: &str) -> String {
    absolutize_str(path, "").trim_start_matches('/').to_owned()
}

pub(super) fn switch_scope(
    graph: &LocalGraphs,
    owner: TermKey,
    path: &str,
) -> Option<(usize, Resolved)> {
    let &start = graph.ids.get(&i64::from(owner.0))?;
    let resolved = graph
        .resolve_scope_from(start, &local_graph_path(path))
        .ok()?;
    Some((start, resolved))
}
