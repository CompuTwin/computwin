use super::*;
use crate::term_analyze::BridgeAnswer;

pub(crate) fn cmd_analyze(
    graph_path: &PathBuf,
    reachability: bool,
    find_ap: bool,
    find_bridges: bool,
    ec: Option<String>,
    routing: fabric_analysis::RoutingPolicy,
) -> Result<()> {
    if routing != fabric_analysis::RoutingPolicy::Any && !reachability {
        anyhow::bail!("--routing applies to --reachability only");
    }

    let listing_counts = || {
        (
            fabric_engine::build::expand::placement_listings_in_process(),
            fabric_engine::term_graph::connectivity::materialized_context_cells(),
        )
    };
    let baseline = fabric_model::stage_timing::enabled().then(listing_counts);
    let endpoints = ec
        .as_deref()
        .map(|spec| {
            let mut parts = spec.split(',');
            match (parts.next(), parts.next(), parts.next()) {
                (Some(a), Some(b), None) => Ok([a, b]),
                _ => {
                    anyhow::bail!("Edge connectivity requires two vertex paths separated by comma")
                }
            }
        })
        .transpose()?;
    let sealed = crate::cmd::term_model_input_dir(graph_path)?;
    let graph_path = sealed.unwrap_or(graph_path);
    let reachability_start = Instant::now();
    let term_model =
        if sealed.is_some() && (reachability || find_ap || find_bridges || endpoints.is_some()) {
            let (stored, seal) = crate::term_analyze::load_verified_with_seal(graph_path)?;
            Some((std::sync::Arc::new(stored), seal))
        } else {
            None
        };
    let term_reachability = match &term_model {
        Some((model, seal)) if reachability => {
            crate::term_analyze::reachability_from_model(model, seal.graph.is_some(), routing)?
        }
        _ => None,
    };
    let cuts_start = Instant::now();
    let term_cuts = match &term_model {
        Some((model, _)) if find_ap || find_bridges => {
            crate::term_analyze::cuts_from_model(model, find_ap, find_bridges)?
        }
        _ => None,
    };
    let ec_start = Instant::now();
    let declared_companion = match (&term_model, endpoints) {
        (Some((_, seal)), Some(_)) if seal.graph.is_some() => {
            crate::term_graph::verify_graph_opened(graph_path, seal)?
        }
        _ => None,
    };
    let term_ec = match (&term_model, endpoints) {
        (Some((model, _)), Some(names)) => {
            match crate::term_analyze::edge_connectivity_from_model(model, names) {
                // A historical companion can authenticate a different endpoint namespace.
                Err(error)
                    if declared_companion.is_some()
                        && matches!(
                            error.downcast_ref::<fabric_graph::GraphError>(),
                            Some(fabric_graph::GraphError::VertexNotFound(_))
                        ) =>
                {
                    None
                }
                result => result?,
            }
        }
        _ => None,
    };
    let _query_directory;
    let graph = if (reachability && term_reachability.is_none())
        || ((find_ap || find_bridges) && term_cuts.is_none())
        || (endpoints.is_some() && term_ec.is_none())
    {
        Some(if let Some(verified) = declared_companion {
            verified
        } else if let Some((stored, seal)) = &term_model {
            if let Some(graph) = crate::term_graph::verify_graph_opened(graph_path, seal)? {
                graph
            } else {
                let (directory, graph) = crate::term_query_graph::open(stored.clone())?;
                _query_directory = directory;
                graph
            }
        } else {
            open_graph(graph_path)?
        })
    } else {
        None
    };

    if let Some(answer) = term_reachability {
        print_reachability(&answer, routing, reachability_start);
    } else if reachability {
        let graph = graph.as_ref().expect("the graph is open for reachability");
        info!("Computing exact reachability from every compute vertex");
        let start = Instant::now();
        let failed = fabric_graph::FailureSet::new();
        let simulator = FailureSimulator::with_routing(graph, routing)
            .with_context(|| format!("cannot analyze under {} routing", routing.name()))?;
        let report = simulator
            .compute_tier_reachability(&failed)
            .context("Failed to evaluate persisted compute reachability domains")?;
        let (reachable_pairs, required_pairs) = simulator
            .required_pair_counts(&failed)
            .context("Failed to evaluate persisted compute reachability domains")?;

        let answer = crate::term_analyze::ReachabilityAnswer {
            reachable_pairs,
            required_pairs,
            report,
            longest: longest_required_path(graph, routing)?,
        };
        print_reachability(&answer, routing, start);
    }

    if let Some(answers) = term_cuts {
        if let Some((count, first)) = answers.articulation {
            print_articulation(count, &first, cuts_start);
        }
        if let Some(bridges) = answers.bridges {
            print_bridges(&bridges, cuts_start);
        }
    } else if find_ap || find_bridges {
        let graph = graph.as_ref().expect("the graph is open for cuts");
        if find_ap {
            info!("Finding GraphIR articulation vertices...");
            let start = Instant::now();

            let (count, first) = articulation_answer(graph);
            print_articulation(count, &first, start);
        }
        if find_bridges {
            info!("Finding cable bridges...");
            let start = Instant::now();
            print_bridges(&bridge_answer(graph)?, start);
        }
    }

    if let Some(parts) = endpoints {
        let (cut, shared_segments) = if let Some(answer) = term_ec {
            answer
        } else {
            let graph = graph
                .as_ref()
                .expect("the graph is open for edge connectivity");
            let resolve = |name: &str| {
                graph
                    .vertex_by_path(name)
                    .map(|v| v.index())
                    .ok_or_else(|| fabric_graph::GraphError::VertexNotFound(name.to_owned()))
            };
            let (a, b) = (resolve(parts[0])?, resolve(parts[1])?);
            let cables = fabric_analysis::CableGraph::new(graph)
                .context("cannot build the cable-contracted graph")?;
            let cut = fabric_analysis::cable_connectivity(&cables, a, b).with_context(|| {
                format!(
                    "cannot count cable-disjoint paths between '{}' and '{}'",
                    parts[0], parts[1]
                )
            })?;
            (cut, cables.shared_segment_count() as u128)
        };
        println!(
            "Cable-disjoint paths between {} and {}: {}",
            parts[0], parts[1], cut.count
        );
        if !cut.cut.is_empty() {
            println!("  Minimum cut: {}", cut.cut.join(", "));
        }
        println!(
            "  Units: one per cable route (all strands) or internal link; switch crossbars contracted"
        );
        if shared_segments > 0 {
            println!(
                "  {} physical segments carry several routes; shared-risk cuts are not counted (RT-ARCH-742)",
                shared_segments
            );
        }
        println!("  Time: {:.2}s", ec_start.elapsed().as_secs_f64());
    }

    if let Some((listed_before, outside_before)) = baseline {
        let (listed, outside) = listing_counts();
        eprintln!(
            "analyze_work placement_listings={} outside_context_rows={}",
            listed - listed_before,
            outside - outside_before
        );
    }
    Ok(())
}

fn print_reachability(
    answer: &crate::term_analyze::ReachabilityAnswer,
    routing: fabric_analysis::RoutingPolicy,
    start: Instant,
) {
    let report = &answer.report;
    let (longest, witness) = &answer.longest;
    println!("Required compute reachability within declared domains:");
    println!("  Routing: {}", routing_label(routing));
    println!(
        "  Required in-domain pairs reachable: {} of {}",
        answer.reachable_pairs, answer.required_pairs
    );
    println!("  Compute vertices analyzed: {}", report.compute_count);
    println!(
        "  Fully reachable within domain: {} ({:.1}%)",
        report.fully_reachable,
        report.full_reachability_percent()
    );
    println!(
        "  Partially reachable within domain: {}",
        report.partially_reachable
    );
    println!("  Isolated within domain: {}", report.isolated);
    println!(
        "  Avg required in-domain peer reachability: {:.1}%",
        report.avg_reachability * 100.0
    );
    println!(
        "  Longest required in-domain shortest path: {} (routing: {})",
        longest,
        routing.name()
    );
    if let Some(witness) = witness {
        println!("    {witness}");
    }
    println!("  Time: {:.2}s", start.elapsed().as_secs_f64());
}

/// The longest required in-domain shortest path over every declared domain
/// under `routing`, or the first pair it cannot route (RT-ARCH-772), and the
/// pair at that distance.
pub(crate) fn longest_required_path(
    graph: &FabricGraph,
    routing: fabric_analysis::RoutingPolicy,
) -> Result<(String, Option<String>)> {
    let view = fabric_analysis::RoutingView::new(graph, routing)
        .with_context(|| format!("cannot analyze under {} routing", routing.name()))?;
    let scope = graph
        .reachability_scope()
        .context("Failed to evaluate persisted compute reachability domains")?;
    let path = |vertex: u32| {
        graph
            .vertex(vertex)
            .map(|v| v.path().to_string())
            .unwrap_or_default()
    };
    let mut longest = None::<(u32, (u32, u32))>;
    for domain in 0..scope.domain_count() as u32 {
        let members = scope
            .domain(domain)
            .expect("persisted domain offsets were checked at graph open");
        match view.longest_terminal_path(members) {
            fabric_analysis::LongestTerminalPath::Empty => {}
            fabric_analysis::LongestTerminalPath::Longest { hops, endpoints } => {
                if longest.is_none_or(|(most, _)| hops > most) {
                    longest = Some((hops, endpoints));
                }
            }
            fabric_analysis::LongestTerminalPath::Unreachable { endpoints: (a, b) } => {
                return Ok((format!("none, {} cannot reach {}", path(a), path(b)), None));
            }
        }
    }
    Ok(match longest {
        Some((hops, (a, b))) => (
            format!("{hops} graph-edge hops"),
            Some(format!("between {} and {}", path(a), path(b))),
        ),
        None => ("no required pairs".to_string(), None),
    })
}

/// The articulation vertices of a flat graph as `analyze --find-ap` prints them: the count and the
/// first ten paths in term order (the text order of the path).
pub(crate) fn articulation_answer(graph: &FabricGraph) -> (u128, Vec<String>) {
    let aps = articulation_points(graph);
    let mut paths: Vec<String> = aps
        .iter()
        .filter_map(|&v| graph.vertex(v).map(|vertex| vertex.path().to_string()))
        .collect();
    paths.sort();
    paths.truncate(10);
    (aps.len() as u128, paths)
}

fn print_articulation(count: u128, first: &[String], start: Instant) {
    println!("GraphIR articulation vertices: {count}");
    println!(
        "  These are graph vertices (ports, internal crossbars and terminals included), not devices; a device with two NICs on two switches is not a failure domain here."
    );
    println!(
        "  For device failure domains use `computwin simulate GRAPH --fail-vertex DEVICE` (what each device failure cuts off) or `--find-critical TIER`."
    );
    if !first.is_empty() {
        println!("  First 10:");
        for path in first {
            println!("    {path}");
        }
    }
    println!("  Time: {:.2}s", start.elapsed().as_secs_f64());
}

pub(crate) fn bridge_answer(graph: &FabricGraph) -> Result<BridgeAnswer> {
    let cables = fabric_analysis::CableGraph::new(graph)
        .map_err(|error| anyhow::anyhow!("cable bridges need typed cable evidence: {error}"))?;
    let bridges = fabric_analysis::cable_bridges(&cables);
    let fabric = bridges
        .iter()
        .filter(|bridge| bridge.kind == fabric_analysis::CableBridgeKind::Fabric)
        .count();
    Ok(BridgeAnswer {
        fabric: fabric as u128,
        attachment: (bridges.len() - fabric) as u128,
        shared: cables.shared_segment_count() as u128,
        first: bridges
            .into_iter()
            .take(10)
            .map(|bridge| {
                (
                    bridge.label,
                    bridge.kind,
                    u128::from(bridge.lost_required_pairs),
                )
            })
            .collect(),
    })
}

fn print_bridges(answer: &BridgeAnswer, start: Instant) {
    let BridgeAnswer {
        fabric,
        attachment,
        shared,
        first,
    } = answer;
    println!(
        "Cable bridges: {} (fabric: {fabric}, endpoint attachment: {attachment})",
        fabric + attachment,
    );
    println!(
        "  Units: one per physical cable, one per internal link (graph edges, not devices); forwarding inside a device is contracted."
    );
    println!(
        "  For device failure domains use `computwin simulate GRAPH --fail-vertex DEVICE` or `--find-critical TIER`."
    );
    if *shared > 0 {
        println!(
            "  {shared} physical segment(s) carry several routes; shared-risk cuts are not assessed (RT-ARCH-742)."
        );
    }
    if !first.is_empty() {
        println!("  First 10 (fabric first, most required pairs lost first):");
        for (label, kind, pairs) in first {
            let kind = match kind {
                fabric_analysis::CableBridgeKind::Fabric => "fabric",
                fabric_analysis::CableBridgeKind::EndpointAttachment => "endpoint attachment",
            };
            println!("    {label} ({kind}, {pairs} required pairs lost)");
        }
    }
    println!("  Time: {:.2}s", start.elapsed().as_secs_f64());
}

#[cfg(test)]
mod reachability_tests {
    use super::*;
    use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
    use fabric_analysis::RoutingPolicy;
    use std::sync::Arc;

    #[test]
    fn analyze_and_trace_require_the_advertised_sqlite_model() {
        use crate::term_graph::{MODEL_FILE, SEAL_FILE};
        let stage = tempfile::tempdir().unwrap();
        let author = stage.path().join("source");
        copy_dir(design("xiao-uart-cluster").parent().unwrap(), &author);
        let (_saved_root, saved) = term_project(&author.join("design.v"));
        assert!(seal_of(&saved).graph.is_none());
        std::fs::remove_dir_all(author).unwrap();
        let analyze =
            |path: &PathBuf| cmd_analyze(path, true, false, false, None, RoutingPolicy::Any);
        let trace = |path: &PathBuf| {
            crate::cmd::cmd_trace(
                path,
                "carrier/host/tx1",
                "carrier/sockets[1]/node/D7",
                &[],
                RoutingPolicy::Any,
                false,
            )
        };
        for input in [&saved, &saved.join(MODEL_FILE)] {
            analyze(input).unwrap();
            trace(input).unwrap();
        }
        let advertised = stage.path().join("advertised");
        let mut builder = GraphBuilder::new(
            &advertised,
            TopologyMetadata {
                name: "advertised".into(),
                num_vertices: 0,
                estimated_edges: 0,
            },
        )
        .unwrap();
        builder
            .set_typed_identity(
                vec![fabric_graph::HierarchyNodeSpec::new(
                    fabric_graph::HierarchyNodeId::from_stable_name("root"),
                    None,
                    fabric_graph::HierarchyKind::Datacenter,
                    0,
                    0,
                    "root",
                )],
                fabric_graph::ReachabilityScopeContract::Global,
            )
            .unwrap();
        builder.vertices_complete().unwrap();
        builder.finish().unwrap();
        std::fs::create_dir_all(advertised.join("trust")).unwrap();
        std::fs::copy(
            saved.join("trust/authority.json"),
            advertised.join("trust/authority.json"),
        )
        .unwrap();
        std::fs::copy(saved.join(SEAL_FILE), advertised.join(SEAL_FILE)).unwrap();
        assert!(advertised.join(SEAL_FILE).is_file());
        assert!(FabricGraph::open(&advertised).is_ok());
        for input in [&advertised, &advertised.join(MODEL_FILE)] {
            assert!(analyze(input)
                .unwrap_err()
                .to_string()
                .contains("analyze input has no sealed term model"));
            assert!(trace(input)
                .unwrap_err()
                .to_string()
                .contains("trace input has no sealed term model"));
        }
        let model = saved.join(MODEL_FILE);
        std::fs::remove_file(saved.join(SEAL_FILE)).unwrap();
        for input in [&saved, &model] {
            assert!(analyze(input)
                .unwrap_err()
                .to_string()
                .contains("analyze input has no model integrity seal"));
            assert!(trace(input)
                .unwrap_err()
                .to_string()
                .contains("trace input has no model integrity seal"));
        }
    }

    #[test]
    fn sealed_xiao_root_domains_match_analytical_reachability_and_diameter() {
        let stage = tempfile::tempdir().unwrap();
        let author = stage.path().join("authored");
        copy_dir(design("xiao-uart-cluster").parent().unwrap(), &author);
        let source = author.join("design.v");
        let (_sealed_root, sealed) = term_project(&source);
        assert!(seal_of(&sealed).graph.is_none());
        std::fs::rename(author, stage.path().join("hidden")).unwrap();

        let (loaded, _) = crate::term_analyze::load_verified_with_seal(&sealed).unwrap();
        let (_graph_dir, graph) = crate::term_query_graph::open(Arc::new(loaded)).unwrap();
        let host = "carrier/host/tx1";
        let board = "carrier/sockets[1]/node/D7";
        crate::term_graph_tests::assert_saved_edge_cuts(
            &sealed,
            &graph,
            &[
                (host, board),
                (board, host),
                (board, "carrier/host/gnd"),
                (host, host),
            ],
        );
        let simulator = FailureSimulator::new(&graph).unwrap();
        let failure = fabric_graph::FailureSet::new();
        let report = simulator.compute_tier_reachability(&failure).unwrap();
        let (reachable, required) = simulator.required_pair_counts(&failure).unwrap();
        let longest = longest_required_path(&graph, RoutingPolicy::Any).unwrap();
        assert_eq!((reachable, required), (7, 7));
        assert_eq!(report.compute_count, 11);
        assert_eq!(
            longest,
            (
                "10 graph-edge hops".to_owned(),
                Some("between carrier/host/gnd and carrier/sockets[0]/node/GND".to_owned()),
            )
        );
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let saved = crate::term_analyze::reachability_answer(&sealed)
            .unwrap()
            .unwrap();
        assert_eq!(
            (saved.reachable_pairs, saved.required_pairs),
            (reachable, required)
        );
        assert_eq!(saved.report, report);
        assert_eq!(saved.longest, longest);
        let held_cuts = crate::term_analyze::cut_answers(&sealed, true, true)
            .unwrap()
            .unwrap();
        assert_eq!(held_cuts.articulation, Some(articulation_answer(&graph)));
        assert_eq!(held_cuts.bridges, Some(bridge_answer(&graph).unwrap()));
        cmd_analyze(&sealed, true, false, false, None, RoutingPolicy::Any).unwrap();
        cmd_analyze(
            &sealed.join("model.sqlite"),
            true,
            true,
            true,
            None,
            RoutingPolicy::Any,
        )
        .unwrap();
        let routing = RoutingPolicy::ValleyFree;
        let policy = FailureSimulator::with_routing(&graph, routing).unwrap();
        let pairs = policy.required_pair_counts(&failure).unwrap();
        assert_eq!(pairs, (0, 7));
        let (mut held, _) = crate::term_analyze::load_verified_with_seal(&sealed).unwrap();
        let answer = crate::term_analyze::reachability_from_model(&held, false, routing)
            .unwrap()
            .expect("the saved compute hierarchy proves the routing roles");
        assert_eq!((answer.reachable_pairs, answer.required_pairs), pairs);
        assert_eq!(
            answer.report,
            policy.compute_tier_reachability(&failure).unwrap()
        );
        assert_eq!(
            answer.longest,
            longest_required_path(&graph, routing).unwrap()
        );
        cmd_analyze(&sealed, true, false, false, None, routing).unwrap();
        held.model
            .rows
            .retain(|key, _| key.table != fabric_model::normalized::Table::GraphHierarchy);
        assert!(
            crate::term_analyze::reachability_from_model(&held, false, routing)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }
}
