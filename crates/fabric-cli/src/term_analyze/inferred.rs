//! The inferred global contract when saved compute inventory names every attached NIC.
use super::{local_graph_rows, valley, ReachabilityAnswer};
use anyhow::{Context, Result};
use fabric_analysis::{failure::TierReachabilityReport, RoutingPolicy};
use fabric_engine::{
    model_store::StoredModel,
    term_graph::{
        connected_inferred_saved_nics,
        connectivity::KIND_ENDPOINT,
        internal::saved_internal_links_match,
        local_graph::{
            classify_unranked_compute_interiors, LocalGraphs, PhysicalKind, PortNode, VClass,
        },
        physical_hops::{Distances, Terminal},
    },
};
use fabric_model::{
    normalized::{absolutize_str, Model, Order, Table, REL},
    PortDef,
};
use std::collections::{BTreeMap, BTreeSet};

mod cartesian;

#[derive(serde::Deserialize)]
struct ComputePorts {
    path: String,
    ports: Vec<PortDef>,
    num_nvlink_ports: usize,
    #[serde(default)]
    nvlink_ports: Vec<PortDef>,
}

pub(super) fn answer(
    stored: &StoredModel,
    routing: RoutingPolicy,
) -> Result<Option<ReachabilityAnswer>> {
    let model = &stored.model;
    if let Some((mut graph, members)) =
        fabric_engine::term_graph::inferred_nics_without_peers(stored)?
    {
        if routing == RoutingPolicy::ValleyFree {
            classify_unranked_compute_interiors(&mut graph, model);
            Distances::new(&graph)
                .check_valley_tiers(model)
                .context("cannot analyze under valley-free routing")?;
        }
        return Ok(Some(ReachabilityAnswer {
            required_pairs: 0,
            reachable_pairs: 0,
            report: TierReachabilityReport {
                compute_count: members,
                fully_reachable: members,
                partially_reachable: 0,
                isolated: 0,
                avg_reachability: if members == 0 { 0.0 } else { 1.0 },
            },
            longest: ("no required pairs".to_owned(), None),
        }));
    }
    if model.rows.keys().any(|key| {
        matches!(
            key.table,
            Table::DomainDecls
                | Table::RequiredReachabilityDomains
                | Table::TopoLogicalLinks
                | Table::Connections
                | Table::Connectors
        )
    }) || !model.context_overrides.is_empty()
        || !model.placement_overrides.is_empty()
        || model.terms.values().any(|term| term.variant_of.is_some())
        || model
            .root_facts
            .get("groups")
            .is_some_and(|groups| groups.as_array().is_none_or(|groups| !groups.is_empty()))
    {
        return Ok(None);
    }
    let has_topology = model
        .rows
        .keys()
        .any(|key| key.table == Table::TopoInstances);
    if has_topology && !saved_internal_links_match(stored).unwrap_or(false) {
        return Ok(None);
    }
    let Some(rows) = local_graph_rows(stored)? else {
        return Ok(None);
    };
    if rows.iter().any(|term| !term.domains.is_empty()) {
        return Ok(None);
    }
    let mut graph = LocalGraphs::from_rows(&rows, i64::from(model.root.0))?;
    if !graph.terms[graph.root].ports.is_empty() {
        return Ok(None);
    }
    if routing == RoutingPolicy::Any {
        if let Some(answer) = cartesian::answer(model, &rows) {
            fabric_model::stage_timing::mark("analyze_folded_cartesian_reachability");
            return Ok(Some(answer));
        }
    }
    if has_topology && routing == RoutingPolicy::ValleyFree {
        classify_unranked_compute_interiors(&mut graph, model);
    }
    let mut distances = Distances::new(&graph);
    if routing == RoutingPolicy::ValleyFree {
        valley::check_tiers(&distances, model)?;
    }
    let incidence = graph.inferred_nic_incidence();
    if incidence.unattached != 0 {
        return Ok(None);
    }
    let Some(members) = ordered_nics(model, &graph, &distances, incidence.attached)? else {
        return Ok(None);
    };
    if routing == RoutingPolicy::Any {
        let names = members
            .iter()
            .map(|at| distances.name(at))
            .collect::<Option<Vec<_>>>();
        if let Some(names) = names {
            let names = names.iter().map(String::as_str).collect::<Vec<_>>();
            if let Some(answer) = super::switch_answer(stored, &rows, &names)? {
                fabric_model::stage_timing::mark("analyze_inferred_switch_diameter");
                return Ok(Some(answer));
            }
        }
    }
    let count = u64::try_from(members.len())?;
    let Some(connected) = connected_inferred_saved_nics(model, rows)? else {
        return Ok(None);
    };
    let required_pairs = count
        .checked_mul(count.saturating_sub(1))
        .context("required pair count overflow")?
        / 2;
    if connected
        .closed_counts
        .get(&(KIND_ENDPOINT, 0))
        .copied()
        .unwrap_or(0)
        != u128::from(count)
        || connected
            .closed_pairs
            .get(&(KIND_ENDPOINT, 0))
            .copied()
            .unwrap_or(0)
            != u128::from(required_pairs)
    {
        return Ok(None);
    }
    if routing == RoutingPolicy::ValleyFree {
        return valley::report(
            &mut distances,
            None,
            vec![(1, members)],
            required_pairs,
            count,
        );
    }

    // GraphIR's any-routing diameter starts from the first emitted NIC and
    // retains its first farthest witness when that pivot attains the diameter.
    let mut longest = ("no required pairs".to_owned(), None);
    if let Some(first) = members.first().filter(|_| members.len() >= 2) {
        let mut witness = first;
        let mut radius = 0;
        for to in &members[1..] {
            let Some(hops) = distances.distance(first, to) else {
                return Ok(None);
            };
            if hops > radius {
                witness = to;
                radius = hops;
            }
        }
        let Some((radius, pivot, witness)) =
            super::certify_domain_diameter(&mut distances, &members, radius, witness, |_| None)?
        else {
            return Ok(None);
        };
        let name = |at| {
            distances
                .name(at)
                .context("missing stored domain terminal name")
        };
        longest = (
            format!("{radius} graph-edge hops"),
            Some(format!("between {} and {}", name(pivot)?, name(witness)?)),
        );
    }
    Ok(Some(ReachabilityAnswer {
        reachable_pairs: required_pairs,
        required_pairs,
        report: TierReachabilityReport {
            compute_count: count,
            fully_reachable: count,
            partially_reachable: 0,
            isolated: 0,
            avg_reachability: if count == 0 { 0.0 } else { 1.0 },
        },
        longest,
    }))
}

/// Native GraphIR emits compute devices in authored cell order and ports in
/// their saved array order. Resolve only the placements of terms that own
/// compute rows. Compare that population to the independent physical census.
fn ordered_nics(
    model: &Model,
    graph: &LocalGraphs,
    distances: &Distances<'_>,
    population: u128,
) -> Result<Option<Vec<Terminal>>> {
    let mut inventory = Vec::new();
    let mut total = 0u128;
    for (key, value) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::Computes)
    {
        let compute: ComputePorts = serde_json::from_value(value.clone())?;
        if compute.num_nvlink_ports != 0 || !compute.nvlink_ports.is_empty() {
            return Ok(None);
        }
        let root_row = key.term == model.root;
        if !root_row
            && (!compute
                .path
                .strip_prefix(REL)
                .is_some_and(|path| path.is_empty() || path.starts_with('/'))
                || !model.placements.is_empty()
                || !matches!(
                    model.orders.get(&Table::Computes),
                    None | Some(Order::Sorted)
                ))
        {
            return Ok(None);
        }
        let copies = if root_row {
            1
        } else {
            model.variant_count(key.term)
        };
        total = total
            .checked_add(
                (compute.ports.len() as u128)
                    .checked_mul(copies)
                    .context("stored compute population overflow")?,
            )
            .context("stored compute population overflow")?;
        if !compute.ports.is_empty() {
            inventory.push((key.term, root_row, copies, compute));
        }
    }
    if total != population {
        return Ok(None);
    }
    // Placement coordinates can be numeric even when elaboration emitted the
    // generate cells in text order. Invert that order once per definition.
    let mut authored_ranks = BTreeMap::new();
    let mut ordered = BTreeMap::new();
    for (term, root_row, copies, compute) in inventory {
        for ordinal in 0..copies {
            let (holder, held) = if root_row {
                (String::new(), None)
            } else {
                let Some(path) = model.family_path_at(term, ordinal)? else {
                    return Ok(None);
                };
                let Ok(scope) = graph.resolve_scope(&path) else {
                    return Ok(None);
                };
                if graph.ids.get(&i64::from(term.0)) != Some(&scope.term) {
                    return Ok(None);
                }
                (path, Some(scope))
            };
            let owner = absolutize_str(&compute.path, &holder);
            let Ok(scope) = graph.resolve_scope(&owner) else {
                return Ok(None);
            };
            if root_row && scope.path.len() != 1
                || held.is_some_and(|holder| !scope.path.starts_with(&holder.path))
            {
                return Ok(None);
            }
            let mut ancestor = graph.root;
            let mut order = Vec::with_capacity(scope.path.len());
            for &(placement, cell) in &scope.path {
                let ranks = match authored_ranks.entry(ancestor) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        let Some(cells) = graph.authored_cell_order(ancestor) else {
                            return Ok(None);
                        };
                        let mut ranks = vec![0; cells.len()];
                        for (rank, index) in cells.into_iter().enumerate() {
                            ranks[index] = rank;
                        }
                        entry.insert(ranks)
                    }
                };
                order.push(ranks[graph.cell_of(ancestor, placement, cell) as usize]);
                ancestor = graph.terms[ancestor].children[placement].term;
            }
            for (slot, port) in compute.ports.iter().enumerate() {
                if !root_row && !port.path.starts_with(REL) {
                    return Ok(None);
                }
                let name = absolutize_str(&port.path, &holder);
                let Some((path, _, vertex)) = graph.resolve_terminal(&name) else {
                    return Ok(None);
                };
                let Some(terminal) = distances.owned(Terminal { path, vertex }) else {
                    return Ok(None);
                };
                if terminal.path != scope.path {
                    return Ok(None);
                }
                let info = &graph.info[scope.term][terminal.vertex as usize];
                if info.physical_kind != PhysicalKind::Port
                    || info.class != VClass::Endpoint
                    || info.node != PortNode::Plain
                    || info.pin.is_none()
                    || ordered.insert((order.clone(), slot), terminal).is_some()
                {
                    return Ok(None);
                }
            }
        }
    }
    let members: Vec<_> = ordered.into_values().collect();
    let unique: BTreeSet<_> = members.iter().collect();
    Ok((unique.len() == members.len() && members.len() as u128 == total).then_some(members))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term_analyze::{load_verified_with_seal, reachability_from_model};
    use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
    use fabric_analysis::FailureSimulator;
    use std::path::PathBuf;

    fn stage_stock(name: &str) -> (tempfile::TempDir, PathBuf) {
        let source = design(name);
        let repo = source.ancestors().nth(4).unwrap();
        let inputs = tempfile::tempdir().unwrap();
        for path in ["libraries", "specifications"] {
            std::os::unix::fs::symlink(repo.join(path), inputs.path().join(path)).unwrap();
        }
        let project = inputs.path().join("examples/designs").join(name);
        copy_dir(source.parent().unwrap(), &project);
        (inputs, project.join("design.v"))
    }

    fn sealed_stock(name: &str) -> (tempfile::TempDir, PathBuf) {
        let (inputs, source) = stage_stock(name);
        let (saved_owner, archive) = term_project(&source);
        assert!(seal_of(&archive).graph.is_none());
        inputs.close().unwrap();
        assert!(!source.exists());
        (saved_owner, archive)
    }

    fn query_graph(saved: &std::path::Path) -> (tempfile::TempDir, fabric_graph::FabricGraph) {
        let (stored, _) = load_verified_with_seal(saved).unwrap();
        crate::term_query_graph::open(std::sync::Arc::new(stored)).unwrap()
    }

    #[test]
    fn uncabled_nics_keep_their_singleton_domains_without_expansion() {
        use fabric_validate::graph::FabricOnlyNMinus1Resilience as Finding;

        for (name, count) in [("fill-in-cpu-node", 1), ("fill-in-gpu-node", 2)] {
            let (_saved_root, saved) = sealed_stock(name);
            let (_graph_dir, oracle) = query_graph(&saved);
            assert_eq!(oracle.reachability_scope().unwrap().domain_count(), count);
            crate::term_graph_tests::assert_saved_reachability_matches_graphir(
                &saved,
                &oracle,
                [(0, 0), (0, 0)],
            );
            let (stored, _) = load_verified_with_seal(&saved).unwrap();
            let got = crate::term_validate::failure_checks::recompute(
                std::sync::Arc::new(stored),
                [true, true],
            )
            .unwrap()
            .expect("a singleton has no required peer to disconnect");
            let expected = [false, true]
                .map(|per_nic| Finding::vacuous(Finding::descriptor_for(per_nic), count));
            assert_eq!(
                serde_json::to_value(got).unwrap(),
                serde_json::to_value(expected).unwrap()
            );
        }
    }

    #[test]
    fn wrapped_switch_axes_certify_the_saved_domain_diameter() {
        let (inputs, source) = stage_stock("showcase-blue-gene-l");
        let manifest = source.with_file_name("design.json");
        let mut settings: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        settings["parameters"] = serde_json::json!({"D0":4,"D1":4,"D2":4,"RACKS_PER_ROW":1});
        std::fs::write(&manifest, settings.to_string()).unwrap();
        let (_saved_owner, saved) = term_project(&source);
        inputs.close().unwrap();
        let (_graph_dir, oracle) = query_graph(&saved);
        let witness = crate::cmd::longest_required_path(&oracle, RoutingPolicy::Any).unwrap();
        assert_eq!(witness.0, "22 graph-edge hops");
        let (stored, _) = load_verified_with_seal(&saved).unwrap();
        let answer = reachability_from_model(&stored, false, RoutingPolicy::Any)
            .unwrap()
            .expect("wrapped switch axes bound every pair of NICs");
        assert_eq!(
            (answer.reachable_pairs, answer.required_pairs),
            (2016, 2016)
        );
        assert_eq!(answer.longest, witness);
    }

    #[test]
    fn repeated_groups_with_local_and_exterior_links_certify_the_first_pivot() {
        for (name, computers, pairs) in [
            ("showcase-aurora", 16, 8128),
            ("showcase-frontier", 17, 2278),
            ("showcase-el-capitan", 17, 2278),
            ("showcase-lumi", 17, 2278),
        ] {
            let (inputs, source) = stage_stock(name);
            let manifest = source.with_file_name("design.json");
            let mut settings: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
            settings["parameters"] = serde_json::json!({
                "COMPUTERS": computers, "GROUPS": 4, "SWITCHES": 4, "LINKS_PER_PAIR": 1
            });
            std::fs::write(&manifest, settings.to_string()).unwrap();
            let (_saved_owner, saved) = term_project(&source);
            inputs.close().unwrap();
            let (_graph_dir, oracle) = query_graph(&saved);
            let witness = crate::cmd::longest_required_path(&oracle, RoutingPolicy::Any).unwrap();
            assert_eq!(witness.0, "13 graph-edge hops");
            let (stored, _) = load_verified_with_seal(&saved).unwrap();
            let answer = reachability_from_model(&stored, false, RoutingPolicy::Any)
                .unwrap()
                .expect("the local and exterior switch links bound every required pair");
            assert_eq!(
                (answer.reachable_pairs, answer.required_pairs),
                (pairs, pairs)
            );
            assert_eq!(answer.longest, witness);
            if name == "showcase-lumi" {
                let classes =
                    fabric_engine::build::domains::domain_summaries(&stored.model, &stored.model)
                        .unwrap();
                let [class] = classes.as_slice() else {
                    panic!("one listed NIC domain")
                };
                let rows = crate::term_analyze::reachability_rows(&stored)
                    .unwrap()
                    .unwrap();
                let from_switches =
                    crate::term_analyze::listed_switch_answer(&stored, &rows, class)
                        .unwrap()
                        .unwrap();
                assert_eq!(from_switches.longest, witness);
            }
            let expected = FailureSimulator::with_routing(&oracle, RoutingPolicy::Any)
                .unwrap()
                .compute_tier_reachability(&fabric_graph::FailureSet::new())
                .unwrap();
            assert_eq!(answer.report, expected);

            use fabric_engine::term_graph::physical_hops::repeated_group_hop_bound;
            let mut rows = local_graph_rows(&stored).unwrap().unwrap();
            assert!(repeated_group_hop_bound(&stored.model, &rows, 13).unwrap());
            assert!(!repeated_group_hop_bound(&stored.model, &rows, 12).unwrap());
            // A single surviving group pair cannot certify the whole exterior mesh.
            let exterior = rows
                .iter_mut()
                .find(|row| {
                    stored.model.terms[&fabric_model::normalized::TermKey(row.id as u32)]
                        .label
                        .ends_with("rt_sdf_hall")
                        && (!row.chains.is_empty() || !row.chain_runs.is_empty())
                })
                .unwrap();
            exterior.chains.truncate(1);
            exterior.chain_runs.truncate(1);
            if let Some(run) = exterior.chain_runs.first_mut() {
                run.n = 1;
                run.outer = 1;
            }
            assert!(!repeated_group_hop_bound(&stored.model, &rows, 13).unwrap());
        }
    }

    #[test]
    fn inferred_switch_diameter_requires_the_entire_attached_nic_population() {
        let (inputs, source) = stage_stock("cm2-hypercube");
        let manifest = source.with_file_name("design.json");
        let mut cfg: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        cfg["parameters"]["DIMENSIONS"] = 5.into();
        std::fs::write(&manifest, cfg.to_string()).unwrap();
        let (_saved_owner, saved) = term_project(&source);
        inputs.close().unwrap();
        let (_graph_dir, oracle) = query_graph(&saved);
        let witness = crate::cmd::longest_required_path(&oracle, RoutingPolicy::Any).unwrap();
        let (stored, _) = load_verified_with_seal(&saved).unwrap();
        let rows = local_graph_rows(&stored).unwrap().unwrap();
        let names: Vec<_> = (0..32)
            .map(|n| format!("nodes[{n}]/endpoint/nic0"))
            .collect();
        let mut names = names.iter().map(String::as_str).collect::<Vec<_>>();
        let baseline = super::super::switch_answer(&stored, &rows, &names)
            .unwrap()
            .unwrap();
        assert_eq!(baseline.required_pairs, 496);
        assert_eq!(baseline.longest, witness);
        assert_eq!(
            reachability_from_model(&stored, false, RoutingPolicy::Any)
                .unwrap()
                .unwrap()
                .longest,
            witness
        );
        assert!(super::super::switch_answer(&stored, &rows, &names[1..])
            .unwrap()
            .is_none());
        names[0] = names[1];
        assert!(super::super::switch_answer(&stored, &rows, &names)
            .unwrap()
            .is_none());
    }

    #[test]
    fn composed_planes_preserve_partially_reachable_ranked_pairs() {
        let (inputs, source) = stage_stock("showcase-colossus");
        let mut verilog = std::fs::read_to_string(&source).unwrap();
        for (parameter, old, new) in [
            ("HALLS", 17, 4),
            ("LONG_HALLS", 14, 2),
            ("ROWS", 8, 2),
            ("RACKS", 24, 3),
            ("LONG_LAST", 16, 2),
            ("SHORT_LAST", 15, 1),
            ("SPINES", 46, 2),
            ("CORES", 23, 2),
            ("UPLINKS", 32, 2),
            ("SPINE_UPLINK_PORT", 32, 62),
        ] {
            let old = format!(".{parameter}({old})");
            assert_eq!(verilog.matches(&old).count(), 1);
            verilog = verilog.replace(&old, &format!(".{parameter}({new})"));
        }
        std::fs::write(&source, verilog).unwrap();
        let (_archive, saved) = term_project(&source);
        inputs.close().unwrap();
        let (_graph_dir, oracle) = query_graph(&saved);
        let routing = RoutingPolicy::ValleyFree;
        let expected = FailureSimulator::with_routing(&oracle, routing)
            .unwrap()
            .compute_tier_reachability(&fabric_graph::FailureSet::new())
            .unwrap();
        let longest = crate::cmd::longest_required_path(&oracle, routing).unwrap();
        let (stored, _) = load_verified_with_seal(&saved).unwrap();
        let actual = reachability_from_model(&stored, false, routing)
            .unwrap()
            .expect("composed plane reachability from saved ranked switches");
        assert_eq!(actual.required_pairs, 82_368);
        assert_eq!(actual.reachable_pairs, 52_672);
        assert_eq!(actual.report, expected);
        assert_eq!(actual.longest, longest);
        let physical = reachability_from_model(&stored, false, RoutingPolicy::Any)
            .unwrap()
            .expect("composed plane diameter from saved switches");
        assert_eq!(physical.reachable_pairs, 82_368);
        assert_eq!(
            physical.longest,
            crate::cmd::longest_required_path(&oracle, RoutingPolicy::Any).unwrap()
        );
    }

    #[test]
    fn ranked_switch_domains_match_the_independent_full_cm5_report() {
        let (_saved_owner, saved) = sealed_stock("showcase-cm-5");
        let (_graph_dir, oracle) = query_graph(&saved);
        let expected = FailureSimulator::with_routing(&oracle, RoutingPolicy::ValleyFree)
            .unwrap()
            .compute_tier_reachability(&fabric_graph::FailureSet::new())
            .unwrap();
        let longest =
            crate::cmd::longest_required_path(&oracle, RoutingPolicy::ValleyFree).unwrap();
        let (stored, _) = load_verified_with_seal(&saved).unwrap();
        let result = reachability_from_model(&stored, false, RoutingPolicy::ValleyFree)
            .unwrap()
            .unwrap();
        assert_eq!(result.report, expected);
        assert_eq!(result.longest, longest);
        assert_eq!(result.required_pairs, 1024 * 1023 / 2);
        assert_eq!(result.reachable_pairs, result.required_pairs);
    }

    #[test]
    fn listed_torus_diameters_keep_domain_order_with_partly_populated_switches() {
        for (name, dims, nics) in [
            ("showcase-fugaku", [4, 6, 8], 192u64),
            ("showcase-jaguar", [3, 4, 4], 47),
        ] {
            let (inputs, source) = stage_stock(name);
            let manifest = source.with_file_name("design.json");
            let mut cfg: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
            for (key, value) in ["D0", "D1", "D2"].into_iter().zip(dims) {
                cfg["parameters"][key] = value.into();
            }
            cfg["parameters"]["RACKS_PER_ROW"] = 1.into();
            if let Some(endpoints) = cfg["parameters"].get_mut("ENDPOINTS") {
                *endpoints = nics.into();
            }
            std::fs::write(&manifest, cfg.to_string()).unwrap();
            let (_db, saved) = term_project(&source);
            inputs.close().unwrap();
            let (_graph_dir, oracle) = query_graph(&saved);
            let expected = crate::cmd::longest_required_path(&oracle, RoutingPolicy::Any).unwrap();
            let (stored, _) = load_verified_with_seal(&saved).unwrap();
            let model = &stored.model;
            let classes = fabric_engine::build::domains::domain_summaries(model, model).unwrap();
            let [class] = classes.as_slice() else {
                panic!("expected one listed NIC domain")
            };
            let mut rows = crate::term_analyze::reachability_rows(&stored)
                .unwrap()
                .unwrap();
            let exact = crate::term_analyze::listed_switch_answer(&stored, &rows, class)
                .unwrap()
                .unwrap();
            assert_eq!(exact.longest, expected);
            assert_eq!(exact.required_pairs, nics * (nics - 1) / 2);
            assert_eq!(exact.reachable_pairs, exact.required_pairs);
            let actual = reachability_from_model(&stored, false, RoutingPolicy::Any)
                .unwrap()
                .unwrap();
            assert_eq!(actual.longest, expected);
            let hall = rows
                .iter_mut()
                .find(|r| {
                    model.terms[&fabric_model::normalized::TermKey(r.id as u32)]
                        .label
                        .ends_with("_hall")
                        && !r.chain_runs.is_empty()
                })
                .unwrap();
            hall.chains.clear();
            hall.chain_runs.clear();
            assert!(
                crate::term_analyze::listed_switch_answer(&stored, &rows, class)
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[test]
    fn logical_fabrics_without_packet_nics_match_the_empty_global_scope() {
        for name in ["nvl72-gb200", "nvl72-gb300-two-racks"] {
            let (_saved_owner, saved) = sealed_stock(name);
            let (_graph_dir, oracle) = query_graph(&saved);
            assert!(oracle.reachability_scope().unwrap().is_global());
            crate::term_graph_tests::assert_saved_reachability_matches_graphir(
                &saved,
                &oracle,
                [(0, 0); 2],
            );
        }
    }

    #[test]
    fn listed_network_diameters_keep_the_ordered_graph_witness() {
        for (name, pairs) in [
            ("lane-diversity-single-trunk", 2016),
            ("dual-rail-clos", 4160),
            ("ib-cluster-64", 8064),
            ("gb200-nvl72-pod", 32704),
        ] {
            let (_saved_owner, saved) = sealed_stock(name);
            let (_graph_dir, oracle) = query_graph(&saved);
            crate::term_graph_tests::assert_saved_reachability_matches_graphir(
                &saved,
                &oracle,
                [(pairs, pairs); 2],
            );
        }
    }

    #[test]
    fn oriented_faces_keep_the_independent_diameter_witness() {
        let (_saved_owner, archive) = sealed_stock("oriented-frames");
        let (_graph_dir, graph) = query_graph(&archive);
        crate::term_graph_tests::assert_saved_reachability_matches_graphir(
            &archive,
            &graph,
            [(496, 496); 2],
        );
    }

    #[test]
    fn inferred_diameter_can_start_beyond_the_first_host() {
        let (inputs, source) = stage_stock("minimal-leaf-spine");
        std::fs::write(
            &source,
            r#"module design;
                wire [15:0] center, left, right;
                wire a, b, c;
                rt_server a_center(.uplink(a));
                rt_server b_left(.uplink(b));
                rt_server c_right(.uplink(c));
                rt_spine16 middle(.p(center));
                rt_leaf16 west(.p(left));
                rt_leaf16 east(.p(right));
                rt_fiber #(.LENGTH_MM(2000)) host_a(.a(a),.b(center[0]));
                rt_fiber #(.LENGTH_MM(2000)) host_b(.a(b),.b(left[0]));
                rt_fiber #(.LENGTH_MM(2000)) host_c(.a(c),.b(right[0]));
                rt_fiber #(.LENGTH_MM(2000)) west_link(.a(center[1]),.b(left[1]));
                rt_fiber #(.LENGTH_MM(2000)) east_link(.a(center[2]),.b(right[1]));
            endmodule"#,
        )
        .unwrap();
        std::fs::write(source.with_file_name("constraints.tcl"), "").unwrap();
        let (_saved, archive) = term_project(&source);
        inputs.close().unwrap();
        let (_graph_dir, graph) = query_graph(&archive);
        let scope = graph.reachability_scope().unwrap();
        let members = scope.domain(0).unwrap();
        assert_eq!(members.len(), 3);
        assert_eq!(graph.vertex(members[0]).unwrap().path(), "a_center/nic0");
        let witness = crate::cmd::longest_required_path(&graph, RoutingPolicy::Any).unwrap();
        let ends = witness.1.unwrap();
        assert!(
            ends.contains("b_left/nic0") && ends.contains("c_right/nic0"),
            "{ends}"
        );
        crate::term_graph_tests::assert_saved_reachability_matches_graphir(
            &archive,
            &graph,
            [(3, 3), (3, 3)],
        );
    }

    #[test]
    fn routed_inferred_panel_reachability_matches_graphir_under_both_policies() {
        let (_saved_owner, archive) = sealed_stock("cutsheet-sample-infer");
        let (_graph_dir, graph) = query_graph(&archive);
        crate::term_graph_tests::assert_saved_reachability_matches_graphir(
            &archive,
            &graph,
            [(28, 28), (28, 28)],
        );
    }

    #[test]
    fn nested_inferred_nics_keep_public_population_and_witness_order() {
        for (name, nics, pairs, hops) in [
            ("failure-demo", 8, 28, 10),
            ("dual-row-leaf", 32, 496, 10),
            ("fat-tree-k4", 16, 120, 16),
            ("lane-shuffle-800g", 16, 120, 10),
        ] {
            let (_saved_owner, archive) = sealed_stock(name);
            let (_graph_dir, graph) = query_graph(&archive);
            let (stored, seal) = load_verified_with_seal(&archive).unwrap();
            let declared = name == "lane-shuffle-800g";

            assert_eq!(
                stored
                    .model
                    .rows
                    .keys()
                    .any(|key| key.table == Table::DomainDecls),
                declared,
                "{name}"
            );
            assert!(stored
                .model
                .rows
                .keys()
                .any(|key| key.table == Table::Computes && key.term != stored.model.root));
            if !declared {
                let rows = local_graph_rows(&stored).unwrap().unwrap();
                let local = LocalGraphs::from_rows(&rows, i64::from(stored.model.root.0)).unwrap();
                let distances = Distances::new(&local);
                let incidence = local.inferred_nic_incidence();
                assert_eq!(incidence.attached, u128::from(nics), "{name}");
                assert_eq!(incidence.unattached, 0, "{name}");
                let actual = ordered_nics(&stored.model, &local, &distances, u128::from(nics))
                    .unwrap()
                    .unwrap_or_else(|| panic!("{name} has no saved ordered compute population"));
                let scope = graph.reachability_scope().unwrap();
                assert_eq!(scope.domain_count(), 1);
                let expected = scope
                    .domain(0)
                    .unwrap()
                    .iter()
                    .map(|&vertex| graph.vertex(vertex).unwrap().path().to_owned());
                assert!(
                    actual
                        .iter()
                        .map(|terminal| distances.name(terminal).unwrap())
                        .eq(expected),
                    "{name} inferred member order"
                );
                let members = scope.domain(0).unwrap();
                let oracle =
                    fabric_analysis::RoutingView::new(&graph, RoutingPolicy::ValleyFree).unwrap();
                let no_failures = fabric_graph::FailureSet::new();
                for (&source, terminal) in members.iter().zip(&actual) {
                    let expected = oracle.distances_from(source, &no_failures);
                    let label = distances
                        .bounded_valley_distances(terminal, &actual)
                        .unwrap_or_else(|| panic!("{name} declined a complete point search"));
                    assert!(
                        label.into_iter().eq(members.iter().map(|&target| {
                            let hops = expected[target as usize];
                            (hops != u32::MAX).then_some(hops)
                        })),
                        "{name} directed valley-free distances from {}",
                        graph.vertex(source).unwrap().path()
                    );
                }
            }
            let no_failures = fabric_graph::FailureSet::new();
            let before = fabric_engine::model_store::flat_expansions_on_this_thread();
            for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
                let oracle = FailureSimulator::with_routing(&graph, policy).unwrap();
                let expected_pairs = oracle.required_pair_counts(&no_failures).unwrap();
                let expected_report = oracle.compute_tier_reachability(&no_failures).unwrap();
                let expected_path = crate::cmd::longest_required_path(&graph, policy).unwrap();
                assert_eq!(expected_pairs, (pairs, pairs), "{name} {policy:?}");
                assert_eq!(expected_report.compute_count, nics, "{name} {policy:?}");
                assert_eq!(
                    expected_path.0,
                    format!("{hops} graph-edge hops"),
                    "{name} {policy:?}"
                );
                for input in [
                    &archive,
                    &archive.join(fabric_engine::model_store::MODEL_FILE),
                ] {
                    crate::cmd::cmd_analyze(input, true, false, false, None, policy)
                        .unwrap_or_else(|error| panic!("{name} {policy:?}: {error:#}"));
                }
                let answer = reachability_from_model(&stored, seal.graph.is_some(), policy)
                    .unwrap()
                    .expect("the sealed physical graph proves the reachability report");
                assert_eq!(
                    (answer.reachable_pairs, answer.required_pairs),
                    expected_pairs
                );
                assert_eq!(answer.report, expected_report);
                assert_eq!(answer.longest, expected_path);
            }
            assert_eq!(
                fabric_engine::model_store::flat_expansions_on_this_thread(),
                before
            );
        }
    }

    #[test]
    fn a_real_uncabled_nic_remains_an_e2_source_rejection() {
        let (inputs, source) = stage_stock("fat-tree-k4");
        let (_healthy_owner, healthy_saved) = term_project(&source);
        let original = std::fs::read_to_string(&source).unwrap();
        let (top, _) = original.rsplit_once("endmodule").unwrap();
        std::fs::write(
            &source,
            format!("{top}\nrt_ft_computer never_cabled(.p());\nendmodule\n"),
        )
        .unwrap();
        let out = tempfile::tempdir().unwrap();
        let failure = match crate::snapshot_compiler::build_archive(
            &source,
            out.path(),
            Default::default(),
            false,
        ) {
            Ok(_) => panic!("an uncabled compute NIC passed source validation"),
            Err(failure) => failure,
        };
        assert_eq!(
            failure.to_string(),
            "[E2:NicCoverage] 1 compute NICs not in any connection: [\"never_cabled/nic0\"]"
        );
        inputs.close().unwrap();
        assert!(!source.exists());

        // Injecting an uncabled compute into the healthy expanded fabric yields the singleton domain.
        let (stored, _) = load_verified_with_seal(&healthy_saved).unwrap();
        let mut fabric = fabric_engine::build::expand::expand_stored(&stored).unwrap();
        let sample_path = fabric.computes[0].path.clone();
        if let Some(mut node) = fabric
            .graph_hierarchy
            .iter()
            .find(|n| n.path == sample_path)
            .cloned()
        {
            node.path = "never_cabled".into();
            node.parent_path = None;
            node.local_id = "never_cabled".into();
            node.sibling_order = fabric
                .graph_hierarchy
                .iter()
                .filter(|n| n.parent_path.is_none())
                .map(|n| n.sibling_order + 1)
                .max()
                .unwrap_or(0);
            node.traversal_order = fabric
                .graph_hierarchy
                .iter()
                .map(|n| n.traversal_order + 1)
                .max()
                .unwrap_or(0);
            fabric.graph_hierarchy.push(node);
        }
        let mut singleton_compute = fabric.computes[0].clone();
        singleton_compute.name = "never_cabled".into();
        singleton_compute.path = "never_cabled".into();
        singleton_compute.ports[0].path = "never_cabled/nic0".into();
        fabric.computes.push(singleton_compute);
        let scope = fabric_engine::native_reachability_scope_contract(&fabric).unwrap();
        let (graph, _flat_owner) =
            fabric_verify::generators::build_graph_from_def_with_scope(&fabric, scope).unwrap();
        let scope = graph.reachability_scope().unwrap();
        assert_eq!(scope.domain_count(), 2);
        let singleton = scope.domain(1).unwrap();
        assert_eq!(singleton.len(), 1);
        assert_eq!(
            graph.vertex(singleton[0]).unwrap().path(),
            "never_cabled/nic0"
        );
        let no_failures = fabric_graph::FailureSet::new();
        for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
            let oracle = FailureSimulator::with_routing(&graph, policy).unwrap();
            assert_eq!(
                oracle.required_pair_counts(&no_failures).unwrap(),
                (120, 120)
            );
            assert_eq!(
                oracle
                    .compute_tier_reachability(&no_failures)
                    .unwrap()
                    .compute_count,
                17
            );
        }
    }

    #[test]
    fn a_saved_incomplete_compute_inventory_cannot_claim_global_reachability() {
        let (_saved_owner, archive) = sealed_stock("failure-demo");
        let (_graph_dir, graph) = query_graph(&archive);
        assert_eq!(
            graph.reachability_scope().unwrap().domain(0).unwrap().len(),
            8
        );
        let (stored, _) = load_verified_with_seal(&archive).unwrap();
        let missing = stored
            .model
            .rows
            .keys()
            .find(|key| key.table == Table::Computes && key.term != stored.model.root)
            .unwrap()
            .clone();
        let saved = tempfile::tempdir().unwrap();
        let incomplete = saved.path().join("incomplete.graph");
        crate::term_graph_tests::copy_dir(&archive, &incomplete);
        let sqlite = incomplete.join(fabric_engine::model_store::MODEL_FILE);
        let db = rusqlite::Connection::open(&sqlite).unwrap();
        assert_eq!(
            db.execute(
                "delete from physical_fact where term = ?1 and collection = 'computes' and key = ?2",
                rusqlite::params![i64::from(missing.term.0), missing.key],
            )
            .unwrap(),
            1
        );
        drop(db);
        let resealed = fabric_engine::model_store::physical::seal(&sqlite).unwrap();
        std::fs::write(
            incomplete.join(fabric_engine::model_store::SEAL_FILE),
            resealed.to_json().unwrap(),
        )
        .unwrap();
        let archive = incomplete;
        let (held, seal) = load_verified_with_seal(&archive).unwrap();
        let rows = local_graph_rows(&held).unwrap().unwrap();
        let local = LocalGraphs::from_rows(&rows, i64::from(held.model.root.0)).unwrap();
        assert_eq!(local.inferred_nic_incidence().attached, 8);
        for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
            assert!(reachability_from_model(&held, seal.graph.is_some(), policy)
                .unwrap()
                .is_none());
            for input in [
                &archive,
                &archive.join(fabric_engine::model_store::MODEL_FILE),
            ] {
                let error =
                    crate::cmd::cmd_analyze(input, true, false, false, None, policy).unwrap_err();
                assert!(
                    error
                        .to_string()
                        .contains("saved cable connection references undeclared terminal"),
                    "{error:#}"
                );
            }
        }
    }
    #[test]
    fn saved_rack_to_chip_reachability_matches_independent_routing_roles() {
        use crate::term_analyze::{load_verified_with_seal, reachability_from_model};
        use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
        use fabric_analysis::FailureSimulator;
        use std::io::Write as _;

        let original = design("rack-to-chip");
        let repo = original.ancestors().nth(4).unwrap();
        for tor_above_spines in [false, true] {
            let authoring = tempfile::tempdir().unwrap();
            for shared in ["libraries", "specifications"] {
                std::os::unix::fs::symlink(repo.join(shared), authoring.path().join(shared))
                    .unwrap();
            }
            let project = authoring.path().join("examples/designs/rack-to-chip");
            copy_dir(original.parent().unwrap(), &project);
            if tor_above_spines {
                let mut constraints = std::fs::OpenOptions::new()
                    .append(true)
                    .open(project.join("constraints.tcl"))
                    .unwrap();
                writeln!(constraints, "\nset_property RT_SWITCH_TIER core [get_cells {{rack/tor_a_switch}}]\nset_property RT_SWITCH_TIER core [get_cells {{rack/tor_b_switch}}]").unwrap();
            }
            let source = project.join("design.v");
            let (_saved_owner, archive) = term_project(&source);
            assert!(seal_of(&archive).graph.is_none());
            authoring.close().unwrap();
            assert!(!source.exists());
            let (_graph_dir, oracle) = query_graph(&archive);
            let (mut stored, _seal) = load_verified_with_seal(&archive).unwrap();
            assert!(stored.graph.row_count("tg_internal_link") > 0);
            let before = fabric_engine::model_store::flat_expansions_on_this_thread();
            for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
                let flat = FailureSimulator::with_routing(&oracle, policy).unwrap();
                let no_failures = fabric_graph::FailureSet::new();
                let counts = flat.required_pair_counts(&no_failures).unwrap();
                let partial = tor_above_spines && policy == RoutingPolicy::ValleyFree;
                assert_eq!(counts, (if partial { 56 } else { 120 }, 120));
                let longest = crate::cmd::longest_required_path(&oracle, policy).unwrap();
                if partial {
                    assert_eq!(
                        longest.0,
                        "none, rack/servers[0]/host/nic0 cannot reach rack/servers[0]/host/nic1"
                    );
                }
                let actual = reachability_from_model(&stored, false, policy)
                    .unwrap()
                    .unwrap_or_else(|| panic!("saved rack-to-chip lacks {policy:?} report (TOR above spines: {tor_above_spines})"));
                assert_eq!((actual.reachable_pairs, actual.required_pairs), counts);
                assert_eq!(
                    actual.report,
                    flat.compute_tier_reachability(&no_failures).unwrap()
                );
                assert_eq!(actual.longest, longest);
                for input in [&archive, &archive.join("model.sqlite")] {
                    crate::cmd::cmd_analyze(input, true, false, false, None, policy).unwrap();
                }
            }
            if !tor_above_spines {
                stored.graph.tamper_rows_mut("tg_internal_link").remove(0);
                for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
                    assert!(reachability_from_model(&stored, false, policy)
                        .unwrap()
                        .is_none());
                }
            }
            assert_eq!(
                fabric_engine::model_store::flat_expansions_on_this_thread(),
                before
            );
        }
    }
}
