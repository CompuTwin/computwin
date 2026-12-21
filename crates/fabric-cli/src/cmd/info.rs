use super::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term_graph::{MODEL_FILE, SEAL_FILE};

    #[test]
    fn saved_info_admits_an_advertised_term_model_before_opening_a_graph() {
        let (authored, source) =
            crate::source_validate_tests::variant("lane-shuffle-800g", |tcl| tcl);
        let root = tempfile::tempdir().unwrap();
        let detached = root.path().join("detached");
        crate::snapshot_compiler::build_archive(&source, &detached, Default::default(), false)
            .unwrap();
        authored.close().unwrap();
        assert!(!source.exists());
        assert!(!detached.join("meta.json").exists());
        for input in [&detached, &detached.join(MODEL_FILE)] {
            cmd_info(input).unwrap();
        }

        let advertised = root.path().join("advertised");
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
        std::fs::copy(detached.join(SEAL_FILE), advertised.join(SEAL_FILE)).unwrap();
        assert!(advertised.join(SEAL_FILE).is_file());
        assert!(FabricGraph::open(&advertised).is_ok());
        for input in [&advertised, &advertised.join(MODEL_FILE)] {
            let error = cmd_info(input).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("info input has no sealed term model"),
                "{error:#}"
            );
        }
    }
}

/// The opening lines of `info`: the graph's name, its vertices and its edges (shared by both
/// tracks, so their words are one).
pub(crate) fn info_header(name: &str, vertices: u64, edges: Option<u64>) -> Vec<String> {
    let mut lines = vec![format!("Graph: {name}"), format!("  Vertices: {vertices}")];
    lines.extend(edges.map(|edges| format!("  Edges: {edges}")));
    lines
}

/// The `Reachability` line (shared by both tracks).
pub(crate) fn reachability_line(domains: u64, endpoints: u64) -> String {
    format!("Reachability: domains {domains}, compute endpoints {endpoints}")
}

/// The three lines of the `Degree statistics (exact)` block after its title (shared by both
/// tracks).
pub(crate) fn degree_lines(min: u64, max: u64, average: f64) -> Vec<String> {
    vec![
        format!("  Min degree: {min}"),
        format!("  Max degree: {max}"),
        format!("  Avg degree: {average:.2}"),
    ]
}

/// One line of the `Vertex kinds` block (shared by both tracks).
pub(crate) fn kind_line(kind: &str, count: u64) -> String {
    format!("  {kind}: {count}")
}

/// One line of the `Switch tiers` block (shared by both tracks).
pub(crate) fn tier_line(
    ordinal: u32,
    name: &str,
    role: &str,
    switches: u64,
    vertices: u64,
) -> String {
    format!("  {ordinal} {name} ({role} role): switches {switches}, vertices {vertices}")
}

/// The lines of the `Vertex kinds` block of a flat graph.
pub(crate) fn flat_kind_lines(graph: &FabricGraph) -> Vec<String> {
    let mut kinds = [0u64; NodeType::ALL.len()];
    let mut custom = std::collections::BTreeMap::<&str, u64>::new();
    for vertex in graph.vertices() {
        match vertex.node_type() {
            NodeType::Other => *custom.entry(vertex.kind_name()).or_default() += 1,
            kind => kinds[kind as usize] += 1,
        }
    }
    let mut lines = Vec::new();
    for (kind, &count) in NodeType::ALL.iter().zip(&kinds) {
        if count > 0 {
            lines.push(kind_line(&format!("{kind:?}"), count));
        }
    }
    for (name, count) in custom {
        lines.push(kind_line(name, count));
    }
    lines
}

/// The lines of the `Switch tiers` block of a flat graph.
pub(crate) fn flat_tier_lines(graph: &FabricGraph) -> Result<Vec<String>> {
    let tiers = graph
        .switch_tiers()
        .context("Failed to read switch tiers")?;
    let mut tier_switches = vec![0u64; tiers.len()];
    let mut tier_vertices = vec![0u64; tiers.len()];
    for node in graph
        .hierarchy_nodes()
        .context("Failed to read hierarchy")?
    {
        if let Some(ordinal) = node.switch_tier_ordinal() {
            tier_switches[ordinal as usize] += 1;
        }
    }
    // A vertex belongs to the tier of its nearest tiered Switch ancestor,
    // including ports on devices nested inside that switch, as
    // graph.n_minus_1_resilience groups them.
    for vertex in graph.vertices() {
        let mut current = Some(
            vertex
                .parent_device()
                .context("Failed to read vertex owner")?,
        );
        while let Some(node) = current {
            if let Some(ordinal) = node.switch_tier_ordinal() {
                tier_vertices[ordinal as usize] += 1;
                break;
            }
            current = node.parent();
        }
    }
    let mut lines = Vec::new();
    if tiers.is_empty() {
        lines.push("  none".to_owned());
    }
    for tier in &tiers {
        let ordinal = tier.ordinal as usize;
        lines.push(tier_line(
            tier.ordinal,
            &tier.name,
            &format!("{:?}", tier.role),
            tier_switches[ordinal],
            tier_vertices[ordinal],
        ));
    }
    Ok(lines)
}

/// The lines of the `Degree statistics (exact)` block of a flat graph, after its title.
pub(crate) fn flat_degree_lines(graph: &FabricGraph) -> Result<Vec<String>> {
    let vertex_count = u32::try_from(graph.num_vertices())
        .context("Graph vertex count exceeds the u32 index contract")?;
    let mut min_degree = None::<usize>;
    let mut max_degree = 0usize;
    let mut total_degree = 0u64;

    for v in 0..vertex_count {
        let deg = graph.degree(v);
        min_degree = Some(min_degree.map_or(deg, |minimum| minimum.min(deg)));
        max_degree = std::cmp::max(max_degree, deg);
        total_degree = total_degree
            .checked_add(u64::try_from(deg).context("Vertex degree exceeds u64")?)
            .context("Total graph degree overflow")?;
    }

    let avg_degree = if vertex_count > 0 {
        total_degree as f64 / f64::from(vertex_count)
    } else {
        0.0
    };
    Ok(degree_lines(
        min_degree.unwrap_or(0) as u64,
        max_degree as u64,
        avg_degree,
    ))
}

pub(crate) fn cmd_info(graph_path: &PathBuf) -> Result<()> {
    if let Some(dir) = term_model_input_dir(graph_path)? {
        crate::info::info_of_term_model(dir)?;
        print_cable_query(dir);
        return Ok(());
    }
    let graph = open_graph(graph_path)?;

    for line in info_header(
        graph.name(),
        graph.num_vertices() as u64,
        Some(graph.num_edges() as u64),
    ) {
        println!("{line}");
    }
    println!();

    // RT-ARCH-763: describe the graph by typed vertex kind, by the switch
    // tiers written in the design (with their typed roles) and by its
    // reachability endpoints, never by a fixed Clos tier list.
    // Built-in kinds print in their fixed order; custom registry kinds
    // (NodeType::Other, RT-ARCH-779) print by name after them.
    println!("Vertex kinds:");
    for line in flat_kind_lines(&graph) {
        println!("{line}");
    }
    println!();

    println!("Switch tiers:");
    for line in flat_tier_lines(&graph)? {
        println!("{line}");
    }
    println!();

    let scope = graph
        .reachability_scope()
        .context("Failed to read reachability scope")?;
    let endpoints = graph
        .vertices()
        .filter(|vertex| scope.domain_of(vertex.index()).is_some())
        .count();
    println!(
        "{}",
        reachability_line(scope.domain_count() as u64, endpoints as u64)
    );
    println!();

    println!("Degree statistics (exact):");
    for line in flat_degree_lines(&graph)? {
        println!("{line}");
    }
    println!();
    print_cable_query(graph_path);
    Ok(())
}

fn print_cable_query(graph_path: &Path) {
    println!("Next: list the cables, devices or connections of this graph:");
    println!(
        "  {exe} target query {graph} --operation list --arguments '{{\"kinds\":[\"cable\"]}}'",
        exe = shell_executable(),
        graph = shell_path(graph_path),
    );
    println!("  (kinds also: device, rack; `computwin target query --help` lists every operation)");
}
