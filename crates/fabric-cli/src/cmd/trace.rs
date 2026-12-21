use super::*;

#[path = "trace_cable_order.rs"]
mod cable_order;
use crate::ports::term::TermModel;
pub(crate) use cable_order::traversal_orders;
use fabric_engine::term_graph::vertex_order;

/// A non-cable trace relation in plain words with the owning device's
/// hierarchy label (RT-ARCH-771), falling back to the raw identity when the
/// graph has no label for it.
fn relation_label(
    graph: &fabric_graph::GraphColumns,
    relation: &fabric_graph::EdgeRelation,
) -> String {
    let owner_label = |owner: fabric_graph::HierarchyNodeId| {
        graph
            .hierarchy_node(owner)
            .ok()
            .flatten()
            .map(|node| node.label().to_owned())
            .unwrap_or_else(|| format!("#{}", owner.raw()))
    };
    match relation {
        fabric_graph::EdgeRelation::PhysicalCable => "physical-cable".to_owned(),
        fabric_graph::EdgeRelation::InternalForwarding { owner } => {
            format!("internal-forwarding owner={}", owner_label(*owner))
        }
        fabric_graph::EdgeRelation::InternalLink { owner, identity } => {
            format!(
                "internal-link owner={} link={identity}",
                owner_label(*owner)
            )
        }
    }
}

/// Each hop carries the physical identities used by the trace, including each
/// cable when a logical link crosses panels.
#[derive(serde::Serialize)]
struct ForwardingStep {
    source: String,
    target: String,
    owner: String,
    kind: &'static str,
    identity: String,
    strand: Option<u32>,
    bidirectional: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    segments: Vec<String>,
}

enum TraceOutput<'a> {
    Text { verbose: bool },
    Witness(&'a mut Option<Vec<ForwardingStep>>),
}

pub(crate) fn cmd_reach(input: &Path, from: &str, to: &str) -> Result<()> {
    let dir = super::term_model_input_dir(input)?.context("reach requires a sealed model")?;
    let (seal, stored) = crate::term_graph::load_model_pair(dir, "reach")?;
    let model = TermModel::from_shared(std::sync::Arc::new(stored))?;
    let mut witness = None;
    trace_on_the_term_model(
        dir,
        &seal,
        &model,
        from,
        to,
        || &[],
        fabric_analysis::RoutingPolicy::Any,
        TraceOutput::Witness(&mut witness),
    )?;
    let outcome = if witness.is_some() {
        "satisfied"
    } else {
        "unknown"
    };
    println!(
        "{}",
        serde_json::json!({"from_vertex":from, "to_vertex":to, "outcome":outcome,
        "witness":witness.unwrap_or_default()})
    );
    Ok(())
}

pub(crate) fn cmd_trace(
    graph_path: &PathBuf,
    from: &str,
    to: &str,
    fail_cables: &[String],
    routing: fabric_analysis::RoutingPolicy,
    verbose: bool,
) -> Result<()> {
    let deduplicated = std::cell::OnceCell::new();
    let unique_failures = || {
        deduplicated
            .get_or_init(|| unique_fail_cables(fail_cables))
            .as_slice()
    };
    if let Some(dir) = crate::cmd::term_model_input_dir(graph_path)? {
        let (seal, stored) = crate::term_graph::load_model_pair(dir, "trace")?;
        let model = TermModel::from_shared(std::sync::Arc::new(stored))?;
        if trace_on_the_term_model(
            dir,
            &seal,
            &model,
            from,
            to,
            &unique_failures,
            routing,
            TraceOutput::Text { verbose },
        )? {
            return Ok(());
        }
        let columns = crate::term_graph::verify_trace_columns(dir, &seal)?.with_context(|| {
            format!(
                "the sealed model at {} has no companion graph for this trace",
                dir.display()
            )
        })?;
        return trace_in_view(
            dir,
            fabric_analysis::RoutingView::for_trace(&columns, routing),
            Some(&model),
            from,
            to,
            &unique_failures,
            routing,
            verbose,
        );
    }
    let graph = open_graph(graph_path)?;
    trace_in_view(
        graph_path,
        fabric_analysis::RoutingView::new(&graph, routing),
        None,
        from,
        to,
        &unique_failures,
        routing,
        verbose,
    )
}

fn trace_in_view<'a, G: AsRef<fabric_graph::GraphColumns>>(
    graph_path: &Path,
    view: Result<fabric_analysis::RoutingView<'_, G>, fabric_analysis::RoutingError>,
    model: Option<&TermModel>,
    from: &str,
    to: &str,
    unique_failures: impl Fn() -> &'a [String],
    routing: fabric_analysis::RoutingPolicy,
    verbose: bool,
) -> Result<()> {
    let view = view.with_context(|| format!("cannot trace under {} routing", routing.name()))?;
    let graph = view.graph().as_ref();
    let fail_cables = unique_failures();
    let mut failed = fabric_graph::FailureSet::new();
    for cable in fail_cables {
        failed.merge(
            &graph
                .fail_connection_by_name(cable)
                .with_context(|| format!("unknown public cable '{cable}'"))?,
        );
    }

    let trace = match fabric_analysis::trace_between_explained(
        &view,
        from,
        to,
        &failed,
        fail_cables,
        "cable",
    ) {
        Ok(trace) => trace,
        Err(
            fabric_analysis::TraceDiagnosis::Failures(message)
            | fabric_analysis::TraceDiagnosis::NoValleyFreePath(message),
        ) => anyhow::bail!("{message}"),
        Err(fabric_analysis::TraceDiagnosis::EndpointNotFound { endpoint }) => {
            if let Some(hint) = port_not_found_hint(graph, graph_path, &endpoint, model) {
                anyhow::bail!("{hint}");
            }
            let ports = fabric_analysis::ports_under(graph, &endpoint);
            if !ports.is_empty() {
                anyhow::bail!(
                    "trace endpoint not found: '{endpoint}' names a device, not a port; trace a port path under it, for example {}",
                    ports.join(", ")
                );
            }
            // The part above the port is not a part of the model: name the parts that look
            // like it (RT-ARCH-808).
            let part = endpoint
                .rsplit_once('/')
                .map_or(endpoint.as_str(), |(part, _)| part);
            let hint = match model {
                Some(model) => crate::ports::term_hint_of(model, part),
                None => crate::ports::candidate_hint(graph, graph_path, part),
            };
            return Err(unknown_endpoint(&endpoint, part, &hint, from, to));
        }
        Err(fabric_analysis::TraceDiagnosis::Other(error)) => {
            return Err(error)
                .with_context(|| format!("failed to trace path from '{from}' to '{to}'"))
        }
    };

    // RT-ARCH-799: a conductor of the internal topology (a board trace, a bond wire) is one hop
    // of the trace with its medium and length, as a cable is. The system model is read only when
    // the path crosses one.
    let owners: BTreeSet<String> = trace
        .segments
        .iter()
        .filter_map(|segment| conductor_owner(graph, &segment.relation))
        .collect();
    let conductors = if owners.is_empty() {
        BTreeMap::new()
    } else {
        internal_conductors(graph_path, &owners)?
    };
    let hops = trace_hops(graph, &trace.segments, &conductors);
    println!("Path trace: {} -> {}", trace.source.path, trace.target.path);
    println!("  Routing: {}", routing_label(routing));
    if !fail_cables.is_empty() {
        println!("  Excluding failed cables: {}", fail_cables.join(", "));
    }
    let cable_segments = trace.cable_segment_count();
    println!(
        "  Logical hops: {} ({} cable segments, {} internal hops)",
        trace.hop_count(),
        cable_segments,
        trace.hop_count() - cable_segments
    );
    match trace.cable_length_nm {
        // A path with no cable (a board's own conductors) has no length: in metres, as a
        // cable path's is, not as the unit of its smallest figure.
        Some(0) => println!("  Cable length: 0 m"),
        Some(length) => println!("  Cable length: {}", fabric_model::Length::from_nm(length)),
        None => println!("  Cable length: unknown (a cable segment's length is unknown)"),
    }
    if let Some(total) = conductor_total(&hops) {
        println!("  {total}");
    }

    if trace.is_zero_length() {
        println!("  Source and target are the same endpoint.");
        return Ok(());
    }

    let unknown_reasons: BTreeMap<String, String> = BTreeMap::new();
    // One line per cable or conductor; the attachment and internal hops between them are
    // printed with --verbose (RT-ARCH-808). The total above reads every hop either way.
    let traversal = traversal_orders(graph_path, &trace.segments);
    let shown: Vec<&TraceHop<'_>> = hops
        .iter()
        .filter(|hop| verbose || hop.is_conductor_or_cable())
        .collect();
    let prefix = common_prefix(shown.iter().flat_map(|hop| hop.ends()));
    println!();
    if verbose {
        println!("Segments:");
    } else {
        println!(
            "Segments (cables and conductors; --verbose adds the attachment and internal hops):"
        );
    }
    if !prefix.is_empty() {
        println!("  Paths are relative to {prefix}");
    }
    let relative = |path: &str| -> String {
        path.strip_prefix(prefix.as_str())
            .unwrap_or(path)
            .to_owned()
    };
    for (line, hop) in shown.iter().enumerate() {
        let number = line + 1;
        let segment = match hop {
            TraceHop::Conductor {
                from,
                to,
                owner,
                medium,
                length,
                ..
            } => {
                println!(
                    "  {number:>2}. {} -> {}  conductor={} medium={medium} length={length}",
                    relative(from),
                    relative(to),
                    relative(owner),
                );
                continue;
            }
            TraceHop::Segment(segment) => *segment,
        };
        if segment.relation != fabric_graph::EdgeRelation::PhysicalCable {
            print_internal_trace_line(
                number,
                &relative(&segment.from.path),
                &relative(&segment.to.path),
                &relation_label(graph, &segment.relation),
            );
            continue;
        }
        let cable = flat_trace_cable_label(
            &segment.public_cable_ids,
            traversal.get(&segment.edge_id).map(Vec::as_slice),
        )
        .with_context(|| {
            format!(
                "trace edge '{}' has no exact operator-facing cable identity",
                segment.edge_id
            )
        })?;
        println!(
            "  {number:>2}. {} -> {}  cable={} medium={} strand={} length={} status={:?}",
            relative(&segment.from.path),
            relative(&segment.to.path),
            cable,
            cable_medium_label(segment.medium),
            segment.strand_index.expect("physical trace strand"),
            // RT-ARCH-794: an explicitly unknown length prints as unknown,
            // with its authored reason when the system model is beside the graph.
            length_text(
                segment.length_nm,
                segment
                    .public_cable_ids
                    .iter()
                    .find_map(|id| unknown_reasons.get(id))
                    .map(String::as_str)
            ),
            segment.status.expect("physical trace status")
        );

        if let (true, Some(physical)) = (verbose, &segment.physical) {
            let conn_a = physical
                .connector_a
                .name
                .as_deref()
                .map(str::to_string)
                .unwrap_or_else(|| physical.connector_a.id.to_string());
            let conn_b = physical
                .connector_b
                .name
                .as_deref()
                .map(str::to_string)
                .unwrap_or_else(|| physical.connector_b.id.to_string());
            let bundle = physical
                .bundle_name
                .as_deref()
                .map(str::to_string)
                .or_else(|| physical.bundle_id.map(|id| format!("{id:?}")))
                .unwrap_or_else(|| "none".to_string());
            println!(
                "      physical: strand={:?} {}[{}] -> {}[{}] bundle={}",
                physical.strand_id,
                conn_a,
                physical.connector_a.position,
                conn_b,
                physical.connector_b.position,
                bundle
            );
        }
    }

    Ok(())
}

fn print_internal_trace_line(number: usize, from: &str, to: &str, relation: &str) {
    println!("  {number:>2}. {from} -> {to}  relation={relation}");
}

/// The longest run of whole leading path components, with its trailing `/`, that every path in
/// `paths` shares as a directory (the last component of a path is never part of it); empty when
/// they share none.
fn common_prefix<'p>(paths: impl Iterator<Item = &'p str>) -> String {
    let mut prefix: Option<Vec<&str>> = None;
    for path in paths {
        let mut parts: Vec<&str> = path.split('/').collect();
        parts.pop();
        prefix = Some(match prefix {
            None => parts,
            Some(common) => common
                .into_iter()
                .zip(parts)
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a)
                .collect(),
        });
    }
    match prefix {
        Some(parts) if !parts.is_empty() => format!("{}/", parts.join("/")),
        _ => String::new(),
    }
}

/// A length as trace prints it: exact, or `unknown` with its authored reason when it has one
/// (RT-ARCH-794). One text for a cable and for an internal link (RT-ARCH-799).
fn length_text(length_nm: Option<u64>, unknown_reason: Option<&str>) -> String {
    match (length_nm, unknown_reason) {
        (Some(nm), _) => fabric_model::Length::from_nm(nm).to_string(),
        (None, Some(reason)) => format!("unknown ({reason})"),
        (None, None) => "unknown".to_string(),
    }
}

/// The path of the conductor whose forwarding `relation` crosses: the owner of a forwarding edge
/// when the model classifies that owner as a conductor, a link or a bus (RT-ARCH-799). A
/// conductor's length belongs to the hop through it, not to the attachments that join its
/// terminals to what it joins.
fn conductor_owner(
    graph: &fabric_graph::GraphColumns,
    relation: &fabric_graph::EdgeRelation,
) -> Option<String> {
    let fabric_graph::EdgeRelation::InternalForwarding { owner } = relation else {
        return None;
    };
    let node = graph.hierarchy_node(*owner).ok().flatten()?;
    fabric_model::internal_graph::is_conductor_kind_name(node.kind_name())
        .then(|| node.label().to_owned())
}

/// What a conductor states: its medium and its length, as the sealed system model beside the
/// graph holds them.
struct Conductor {
    medium: String,
    length_nm: Option<u64>,
    length: String,
}

/// The traversed conductors, read at their paths from the sealed model beside the graph.
fn internal_conductors(
    graph_dir: &Path,
    owners: &BTreeSet<String>,
) -> Result<BTreeMap<String, Conductor>> {
    if crate::term_graph::is_sealed_term_model(graph_dir) {
        let Some(graphs) = crate::term_trace::open_graphs(graph_dir)? else {
            return Ok(BTreeMap::new());
        };
        return Ok(owners
            .iter()
            .filter_map(|owner| {
                let (_, _, conductor) = graphs.resolve_conductor(owner)?;
                Some((
                    owner.clone(),
                    Conductor {
                        medium: conductor.medium.clone(),
                        length_nm: conductor.length_nm,
                        length: length_text(
                            conductor.length_nm,
                            conductor.length_unknown.as_deref(),
                        ),
                    },
                ))
            })
            .collect());
    }
    Ok(BTreeMap::new())
}

/// One line of a trace: a hop, or the run of forwarding hops through one conductor (into its
/// hub and out of it), which is one line with the conductor's length once.
enum TraceHop<'a> {
    Segment(&'a fabric_analysis::trace::FiberTraceSegment),
    Conductor {
        from: &'a str,
        to: &'a str,
        owner: String,
        medium: String,
        length_nm: Option<u64>,
        length: String,
    },
}

impl TraceHop<'_> {
    /// Whether the hop is a line of the default trace: a cable or a conductor, not an
    /// attachment or an internal hop between them.
    fn is_conductor_or_cable(&self) -> bool {
        match self {
            TraceHop::Conductor { .. } => true,
            TraceHop::Segment(segment) => {
                segment.relation == fabric_graph::EdgeRelation::PhysicalCable
            }
        }
    }

    /// The endpoint paths the hop prints, and the conductor's own path.
    fn ends(&self) -> Vec<&str> {
        match self {
            TraceHop::Conductor {
                from, to, owner, ..
            } => vec![from, to, owner],
            TraceHop::Segment(segment) => vec![&segment.from.path, &segment.to.path],
        }
    }
}

fn trace_hops<'a>(
    graph: &fabric_graph::GraphColumns,
    segments: &'a [fabric_analysis::trace::FiberTraceSegment],
    conductors: &BTreeMap<String, Conductor>,
) -> Vec<TraceHop<'a>> {
    let mut hops = Vec::new();
    let mut at = 0;
    while at < segments.len() {
        let owner = conductor_owner(graph, &segments[at].relation);
        let Some(owner) = owner else {
            hops.push(TraceHop::Segment(&segments[at]));
            at += 1;
            continue;
        };
        let mut end = at + 1;
        while end < segments.len()
            && conductor_owner(graph, &segments[end].relation).as_deref() == Some(&owner)
        {
            end += 1;
        }
        let stated = conductors.get(&owner);
        hops.push(TraceHop::Conductor {
            from: &segments[at].from.path,
            to: &segments[end - 1].to.path,
            medium: stated.map_or_else(|| "unknown".to_owned(), |c| c.medium.clone()),
            length_nm: stated.and_then(|c| c.length_nm),
            length: stated.map_or_else(|| "unknown".to_owned(), |c| c.length.clone()),
            owner,
        });
        at = end;
    }
    hops
}

/// The total over every conductor of the path, when the path crosses any besides cables: the sum
/// of every length that is known, and how many conductors have none (not counted).
fn conductor_total(hops: &[TraceHop<'_>]) -> Option<String> {
    if !hops
        .iter()
        .any(|hop| matches!(hop, TraceHop::Conductor { .. }))
    {
        return None;
    }
    let lengths = hops.iter().filter_map(|hop| match hop {
        TraceHop::Conductor { length_nm, .. } => Some(*length_nm),
        TraceHop::Segment(segment)
            if segment.relation == fabric_graph::EdgeRelation::PhysicalCable =>
        {
            Some(segment.length_nm)
        }
        TraceHop::Segment(_) => None,
    });
    Some(conductor_lengths_total(lengths))
}

fn conductor_lengths_total(lengths: impl Iterator<Item = Option<u64>>) -> String {
    let (mut count, mut unknown, mut total) = (0usize, 0usize, 0u64);
    for length in lengths {
        count += 1;
        match length {
            Some(nm) => total = total.saturating_add(nm),
            None => unknown += 1,
        }
    }
    let unknown = match unknown {
        0 => "0 of unknown length".to_owned(),
        n => format!("{n} of unknown length, not counted"),
    };
    format!(
        "Conductor length: {} ({count} conductors, {unknown})",
        fabric_model::Length::from_nm(total)
    )
}

pub(super) fn routing_label(routing: fabric_analysis::RoutingPolicy) -> &'static str {
    match routing {
        fabric_analysis::RoutingPolicy::Any => "any path",
        fabric_analysis::RoutingPolicy::ValleyFree => {
            "valley-free (up/down over leaf/spine/core tiers)"
        }
    }
}

fn cable_medium_label(medium: Option<fabric_graph::physical::CableMedium>) -> &'static str {
    match medium {
        Some(fabric_graph::physical::CableMedium::Fiber) => "fiber",
        Some(fabric_graph::physical::CableMedium::Copper) => "copper",
        Some(fabric_graph::physical::CableMedium::Unknown) | None => "unknown",
    }
}

fn flat_trace_cable_label(
    public_cable_ids: &[String],
    traversal: Option<&[String]>,
) -> Result<String> {
    if let Some(traversal) = traversal {
        return public_trace_cable_label(traversal);
    }
    if public_cable_ids.len() <= 1 {
        return public_trace_cable_label(public_cable_ids);
    }
    require_public_trace_cable_ids(public_cable_ids)?;
    Ok(format!("{} [unordered]", public_cable_ids.join(", ")))
}

fn public_trace_cable_label(public_cable_ids: &[String]) -> Result<String> {
    require_public_trace_cable_ids(public_cable_ids)?;
    Ok(public_cable_ids.join(" -> "))
}

fn require_public_trace_cable_ids(public_cable_ids: &[String]) -> Result<()> {
    if public_cable_ids.is_empty() {
        anyhow::bail!("public cable segment identity set is empty");
    }
    if public_cable_ids
        .iter()
        .any(|identity| identity.trim().is_empty() || identity.trim() != identity)
    {
        anyhow::bail!("public cable segment identity is missing or non-canonical");
    }
    Ok(())
}

#[cfg(test)]
mod trace_public_identity_tests {
    use super::public_trace_cable_label;

    struct DerivedTraceOracle {
        _dir: tempfile::TempDir,
        graph: fabric_graph::FabricGraph,
        model: super::TermModel,
        model_dir: std::path::PathBuf,
    }

    impl DerivedTraceOracle {
        fn open(saved: &std::path::Path) -> Self {
            let (_, stored) = crate::term_graph::load_model_pair(saved, "trace-oracle").unwrap();
            let stored = std::sync::Arc::new(stored);
            let (dir, graph) = crate::term_query_graph::open(stored.clone()).unwrap();
            let model = super::TermModel::from_shared(stored).unwrap();
            Self {
                _dir: dir,
                graph,
                model,
                model_dir: saved.to_path_buf(),
            }
        }

        fn trace(
            &self,
            from: &str,
            to: &str,
            fail_cables: &[String],
            routing: fabric_analysis::RoutingPolicy,
            verbose: bool,
        ) -> anyhow::Result<()> {
            let unique = super::super::unique_fail_cables(fail_cables);
            super::trace_in_view(
                &self.model_dir,
                fabric_analysis::RoutingView::new(&self.graph, routing),
                Some(&self.model),
                from,
                to,
                || unique.as_slice(),
                routing,
                verbose,
            )
        }
    }

    #[test]
    fn sealed_trace_names_unknown_parts_and_ports_like_the_derived_graph_reader() {
        use crate::term_graph_tests::{design, term_project};
        let source = design("lane-shuffle-800g");
        let (_term_root, sealed) = term_project(&source);
        assert!(!sealed.join("meta.json").exists());
        let oracle_view = DerivedTraceOracle::open(&sealed);
        let (_, stored) = crate::term_graph::load_model_pair(&sealed, "trace-test").unwrap();
        let leaf = crate::ports::FlatReader::from_stored(&oracle_view.graph, &stored)
            .component_paths()
            .into_iter()
            .find(|part| part.ends_with("leaves[0]/leaf"))
            .unwrap();
        let unknown_port = format!("{leaf}/unwired-typo");
        for (endpoint, expected) in [
            (unknown_port.as_str(), "its ports are"),
            ("leaf/unwired-typo", "parts whose path"),
        ] {
            let oracle_err = oracle_view
                .trace(
                    endpoint,
                    endpoint,
                    &[],
                    fabric_analysis::RoutingPolicy::Any,
                    false,
                )
                .unwrap_err();
            let oracle = format!("{oracle_err:#}").replace(sealed.to_str().unwrap(), "MODEL");
            assert!(oracle.contains(expected), "{oracle}");
            let sealed_err = super::cmd_trace(
                &sealed,
                endpoint,
                endpoint,
                &[],
                fabric_analysis::RoutingPolicy::Any,
                false,
            )
            .unwrap_err();
            let actual = format!("{sealed_err:#}").replace(sealed.to_str().unwrap(), "MODEL");
            assert_eq!(actual, oracle);
        }
    }

    #[test]
    fn an_unrelated_cable_cut_keeps_the_wrong_plane_disconnected() {
        use crate::term_graph_tests::{design, term_project};
        use fabric_analysis::RoutingPolicy;
        use std::fs;

        let fixture = design("striped-planes");
        let stage = tempfile::tempdir().unwrap();
        let source = stage.path().join("design.v");
        for name in ["design.v", "specifications.json", "constraints-domains.tcl"] {
            fs::copy(fixture.with_file_name(name), source.with_file_name(name)).unwrap();
        }
        let manifest = source.with_file_name("design.json");
        let mut project: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.with_file_name("design.json")).unwrap())
                .unwrap();
        project["constraints"] = serde_json::json!(["constraints-domains.tcl"]);
        fs::write(manifest, serde_json::to_vec(&project).unwrap()).unwrap();

        let (_sealed_root, sealed) = term_project(&source);
        assert!(!sealed.join("meta.json").exists());
        stage.close().unwrap();
        let flat = DerivedTraceOracle::open(&sealed);

        let from = "nodes[0]/node/nic0";
        let connected = "nodes[1]/node/nic0";
        let other_plane = "nodes[1]/node/nic1";
        let unrelated = "nodes[7]/breakout".to_owned();
        let trace = |to, cuts| super::cmd_trace(&sealed, from, to, cuts, RoutingPolicy::Any, false);
        let oracle = flat
            .trace(
                from,
                other_plane,
                std::slice::from_ref(&unrelated),
                RoutingPolicy::Any,
                false,
            )
            .unwrap_err();
        assert_eq!(
            oracle.root_cause().to_string(),
            format!("no path between {from} and {other_plane}")
        );
        let error = trace(other_plane, std::slice::from_ref(&unrelated)).unwrap_err();
        assert_eq!(
            error.root_cause().to_string(),
            oracle.root_cause().to_string()
        );
        flat.trace(
            from,
            connected,
            std::slice::from_ref(&unrelated),
            RoutingPolicy::Any,
            false,
        )
        .unwrap();
        trace(connected, std::slice::from_ref(&unrelated)).unwrap();

        for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
            for cuts in [&[][..], std::slice::from_ref(&unrelated)] {
                let expected = flat
                    .trace(from, other_plane, cuts, policy, false)
                    .unwrap_err()
                    .to_string();
                let actual = super::cmd_trace(&sealed, from, other_plane, cuts, policy, false)
                    .unwrap_err()
                    .to_string();
                assert_eq!(actual, expected);
                flat.trace(from, connected, cuts, policy, false).unwrap();
                super::cmd_trace(&sealed, from, connected, cuts, policy, false).unwrap();
            }
        }

        let endpoint_cut = ["nodes[0]/breakout".to_owned()];
        let oracle = flat
            .trace(from, connected, &endpoint_cut, RoutingPolicy::Any, false)
            .unwrap_err();
        let error = trace(connected, &endpoint_cut).unwrap_err();
        assert_eq!(error.to_string(), oracle.to_string());

        let missing = ["nodes[0]/unknown-cable".to_owned()];
        for target in [connected, "nodes[1]/node/unwired-typo"] {
            let oracle = flat
                .trace(from, target, &missing, RoutingPolicy::Any, false)
                .unwrap_err();
            assert_eq!(
                oracle.to_string(),
                "unknown public cable 'nodes[0]/unknown-cable'"
            );
            assert_eq!(
                oracle.root_cause().to_string(),
                "Cable not found: nodes[0]/unknown-cable"
            );
            let saved = trace(target, &missing).unwrap_err();
            assert_eq!(format!("{saved:#}"), format!("{oracle:#}"));
        }
    }

    #[test]
    fn sealed_ranked_policy_denial_needs_no_companion_graph() {
        use crate::term_graph::companion_open_attempts_on_this_thread;
        use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
        use fabric_analysis::RoutingPolicy;
        use fabric_engine::term_graph::physical_hops::{Distances, Terminal};

        let stage = tempfile::tempdir().unwrap();
        let fixture = design("lane-shuffle-800g");
        let original = fixture.parent().unwrap();
        let repository = original.join("../../..");
        for inputs in ["libraries", "specifications"] {
            std::os::unix::fs::symlink(
                repository.join(inputs).canonicalize().unwrap(),
                stage.path().join(inputs),
            )
            .unwrap();
        }
        let authored = stage.path().join("examples/designs/lane-shuffle-800g");
        copy_dir(original, &authored);
        let source = authored.join("design.v");
        let (_term_root, saved) = term_project(&source);
        assert!(seal_of(&saved).graph.is_none());
        stage.close().unwrap();
        let flat = DerivedTraceOracle::open(&saved);

        let spine = [
            "plane/halls[0]/spines[0]/spine/p0_0",
            "plane/halls[0]/spines[1]/spine/p0_0",
        ];
        let hosts = [
            "plane/leaves[0]/hosts[0]/node/nic0",
            "plane/leaves[1]/hosts[0]/node/nic0",
        ];
        let cut = ["plane/frames[0]/positions[0]/patch".to_owned()];
        let (graphs, stored) = crate::term_trace::open_graphs_and_model(&saved)
            .unwrap()
            .unwrap();
        let [a, b] = spine.map(|name| crate::term_trace::resolve_port(&graphs, name).unwrap());
        assert!(!crate::term_trace::endpoints_are_disconnected(
            &graphs, &stored, &a, &b
        ));
        let distances = Distances::new(&graphs);
        assert!(distances.has_ranked_forwarding());
        let policy_reaches = |pair: [&str; 2]| {
            let [a, b] = pair.map(|name| {
                let port = crate::term_trace::resolve_port(&graphs, name).unwrap();
                Terminal {
                    path: port.path,
                    vertex: port.vertex,
                }
            });
            distances.bounded_valley_reaches(&a, &b)
        };
        assert_eq!(policy_reaches(spine), Some(false));
        assert_eq!(policy_reaches(hosts), Some(true));

        let before = companion_open_attempts_on_this_thread();
        flat.trace(spine[0], spine[1], &[], RoutingPolicy::Any, false)
            .unwrap();
        super::cmd_trace(&saved, spine[0], spine[1], &[], RoutingPolicy::Any, false).unwrap();
        for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
            for cuts in [&[][..], &cut] {
                flat.trace(hosts[0], hosts[1], cuts, policy, false).unwrap();
                super::cmd_trace(&saved, hosts[0], hosts[1], cuts, policy, false).unwrap();
            }
        }
        assert_eq!(companion_open_attempts_on_this_thread(), before);
        for pair in [spine, [spine[1], spine[0]]] {
            for cuts in [&[][..], &cut] {
                let expected = flat
                    .trace(pair[0], pair[1], cuts, RoutingPolicy::ValleyFree, false)
                    .unwrap_err()
                    .to_string();
                assert_eq!(
                    expected,
                    format!(
                        "no valley-free path between '{}' and '{}'",
                        pair[0], pair[1]
                    )
                );
                let actual = super::cmd_trace(
                    &saved,
                    pair[0],
                    pair[1],
                    cuts,
                    RoutingPolicy::ValleyFree,
                    false,
                )
                .unwrap_err()
                .to_string();
                assert_eq!(actual, expected);
                assert_eq!(
                    companion_open_attempts_on_this_thread(),
                    before,
                    "a complete ranked ValleyFree denial opened its declared GraphIR"
                );
            }
        }
    }

    #[test]
    fn detached_clos_source_trace_proves_disconnection_in_both_policies() {
        use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
        use fabric_analysis::{RoutingPolicy, RoutingView};
        use fabric_engine::term_graph::physical_hops::RouteFailures;

        let stage = tempfile::tempdir().unwrap();
        let fixture = design("clos-source");
        let original = fixture.parent().unwrap();
        let repository = original.join("../../..");
        for inputs in ["libraries", "specifications"] {
            std::os::unix::fs::symlink(
                repository.join(inputs).canonicalize().unwrap(),
                stage.path().join(inputs),
            )
            .unwrap();
        }
        let authored = stage.path().join("examples/designs/clos-source");
        copy_dir(original, &authored);
        let source = authored.join("design.v");
        let (_term_root, saved) = term_project(&source);
        assert!(seal_of(&saved).graph.is_none());
        stage.close().unwrap();
        let flat = DerivedTraceOracle::open(&saved);

        let from = "DC/HALL/rows[0]/row/racks[0]/rack/nodes[0]/node/nic0";
        let other_plane = "DC/HALL/rows[1]/row/racks[7]/rack/nodes[7]/node/nic3";
        let neighbor = "DC/HALL/rows[0]/row/racks[0]/rack/nodes[1]/node/nic0";
        let cut = ["DC/HALL/planes[0]/rows[0]/leaves[0]/ports[0]/cable".to_owned()];
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        for policy in [RoutingPolicy::ValleyFree, RoutingPolicy::Any] {
            for (src, target) in [(from, other_plane), (other_plane, from)] {
                for cuts in [&[][..], &cut] {
                    let expected = format!(
                        "{:#}",
                        flat.trace(src, target, cuts, policy, false).unwrap_err()
                    );
                    let actual = format!(
                        "{:#}",
                        super::cmd_trace(&saved, src, target, cuts, policy, false).unwrap_err()
                    );
                    assert_eq!(actual, expected);
                }
            }
            flat.trace(from, neighbor, &[], policy, false).unwrap();
            super::cmd_trace(&saved, from, neighbor, &[], policy, false).unwrap();
        }

        let far = "DC/HALL/rows[1]/row/racks[7]/rack/nodes[7]/node/nic0";
        let to_cut = "DC/HALL/planes[0]/rows[1]/leaves[3]/ports[1]/cable";
        let named = [to_cut.to_owned()];
        let graph = &flat.graph;
        let routing = RoutingView::new(graph, RoutingPolicy::Any).unwrap();
        let intact = fabric_analysis::trace_between_explained(
            &routing,
            from,
            far,
            &fabric_graph::FailureSet::new(),
            &[],
            "cable",
        )
        .unwrap();
        assert!(intact
            .segments
            .iter()
            .any(|segment| segment.public_cable_ids.contains(&named[0])));
        let expected = fabric_analysis::trace_between_explained(
            &routing,
            from,
            far,
            &graph.fail_connection_by_name(to_cut).unwrap(),
            &named,
            "cable",
        )
        .unwrap();
        assert_eq!(expected.hop_count(), 10);
        assert_eq!(expected.cable_length_nm, Some(88_000_000_000));
        assert!(expected
            .segments
            .iter()
            .all(|segment| !segment.public_cable_ids.contains(&named[0])));

        let (graphs, stored) = crate::term_trace::open_graphs_and_model(&saved)
            .unwrap()
            .unwrap();
        let mut failures = RouteFailures::default();
        failures
            .add_named_cables(&graphs, &stored.model, &named)
            .unwrap();
        let actual = crate::term_trace::canonical_nearby_route(
            &graphs,
            &stored,
            [from, far],
            crate::term_trace::Policy::Any,
            &named,
            &failures,
        )
        .expect("the surviving exact Any route is within the stored neighborhoods");
        assert_eq!(actual.len(), expected.segments.len());
        for (hop, segment) in actual.iter().zip(&expected.segments) {
            assert_eq!((&hop.from, &hop.to), (&segment.from.path, &segment.to.path));
        }
        super::cmd_trace(&saved, from, far, &named, RoutingPolicy::Any, true).unwrap();

        let isolated = ["DC/HALL/rows[0]/row/racks[0]/rack/nodes[0]/patches[0]/cable".to_owned()];
        let expected = format!(
            "{:#}",
            flat.trace(from, far, &isolated, RoutingPolicy::Any, true)
                .unwrap_err()
        );
        assert!(expected.contains("uses a failed cable"));
        let actual = format!(
            "{:#}",
            super::cmd_trace(&saved, from, far, &isolated, RoutingPolicy::Any, true).unwrap_err()
        );
        assert_eq!(actual, expected);
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn source_free_trace_hints_include_ancestor_owned_physical_terminals() {
        use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
        use fabric_analysis::RoutingPolicy;

        let stage = tempfile::tempdir().unwrap();
        let authored = stage.path().join("authored");
        let fixture = design("site-to-die");
        copy_dir(fixture.parent().unwrap(), &authored);
        let source = authored.join("design.v");
        let (_sealed_root, sealed) = term_project(&source);
        assert!(seal_of(&sealed).graph.is_none());
        std::fs::rename(&authored, stage.path().join("hidden")).unwrap();
        let flat = DerivedTraceOracle::open(&sealed);

        let node = "SITE/hall/row/racks[0]/rack/nodes[0]/node";
        let die = format!("{node}/board/pkg/die");
        let target = format!("{die}/tx");
        let control = format!("{node}/board/pkg/die/absent");
        let trace_oracle = |from: &str| {
            flat.trace(from, &target, &[], RoutingPolicy::Any, false)
                .unwrap_err()
                .to_string()
                .replace(sealed.to_str().unwrap(), "<model>")
        };
        let trace_sealed = |from: &str| {
            super::cmd_trace(&sealed, from, &target, &[], RoutingPolicy::Any, false)
                .unwrap_err()
                .to_string()
                .replace(sealed.to_str().unwrap(), "<model>")
        };
        let expected = trace_oracle(node);
        assert!(
            expected.ends_with(&format!(
            "{node}/ac, {node}/board/bridge#net, {node}/board/bridge/clk, {node}/board/bridge/rst_n"
        )),
            "{expected}"
        );
        let expected = trace_oracle(&die);
        assert!(
            expected.contains(&format!(
                "is not a port of '{node}/board/pkg'; its ports are:"
            )),
            "{expected}"
        );
        assert!(
            expected.contains(&format!("{node}/board/pkg/B2")),
            "{expected}"
        );
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        for from in [node, &die, &control] {
            assert_eq!(trace_sealed(from), trace_oracle(from), "{from}");
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn source_free_trace_missing_port_hints_include_switch_power_terminals() {
        use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
        use fabric_analysis::RoutingPolicy;

        let stage = tempfile::tempdir().unwrap();
        for fixture in ["site-to-die", "site-to-die-fursoy"] {
            copy_dir(
                design(fixture).parent().unwrap(),
                &stage.path().join(fixture),
            );
        }
        let source = stage.path().join("site-to-die-fursoy/design.v");
        let (_sealed_root, sealed) = term_project(&source);
        assert!(seal_of(&sealed).graph.is_none());
        stage.close().unwrap();
        let flat = DerivedTraceOracle::open(&sealed);

        let tor = "SITE/hall/row/racks[0]/rack/tor";
        let missing = format!("{tor}/absent");
        let port = format!("{tor}/p0");
        let cable = ["SITE/hall/row/racks[0]/rack/nodes[0]/nic_to_tor".to_owned()];
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
            for (from, to) in [(&missing, &port), (&port, &missing)] {
                for cuts in [&[][..], &cable] {
                    let expected = format!(
                        "{:#}",
                        flat.trace(from, to, cuts, policy, false).unwrap_err()
                    )
                    .replace(sealed.to_str().unwrap(), "<model>");
                    if policy == RoutingPolicy::Any {
                        assert!(
                            expected.contains(&format!("{tor}/ac  from port ac  modes tor_ac_in")),
                            "{expected}"
                        );
                        assert!(!expected.contains("#crossbar"), "{expected}");
                    }
                    let actual = format!(
                        "{:#}",
                        super::cmd_trace(&sealed, from, to, cuts, policy, false).unwrap_err()
                    )
                    .replace(sealed.to_str().unwrap(), "<model>");
                    assert_eq!(actual, expected);
                }
            }
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn detached_trace_accepts_only_canonical_terminal_and_crossbar_paths() {
        use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
        use fabric_analysis::RoutingPolicy;

        let stage = tempfile::tempdir().unwrap();
        let fixture = design("lane-shuffle-800g");
        let authored = stage.path().join("authored");
        copy_dir(fixture.parent().unwrap(), &authored);
        let specification = fixture
            .parent()
            .unwrap()
            .join("../../../specifications/configured/lane-shuffle-800g.json");
        std::fs::copy(specification, authored.join("specification.json")).unwrap();
        let manifest = authored.join("design.json");
        let mut project: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        project["specifications"] = serde_json::json!(["specification.json"]);
        std::fs::write(manifest, project.to_string()).unwrap();

        let source = authored.join("design.v");
        let (_sealed_root, saved) = term_project(&source);
        assert!(seal_of(&saved).graph.is_none());
        std::fs::remove_dir_all(authored).unwrap();
        let flat = DerivedTraceOracle::open(&saved);

        let crossbar = "plane/leaves[0]/leaf#crossbar";
        let nic = "plane/leaves[1]/hosts[0]/node/nic0";
        let no_crossbar = "plane/leaves[0]/hosts[0]/node#crossbar";
        let cut = ["plane/frames[0]/positions[0]/patch".to_owned()];
        let doubled = nic.replace("/nic0", "//nic0");
        let separate_crossbar = crossbar.replace("#crossbar", "/#crossbar");
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
            for (from, to) in [(crossbar, nic), (nic, crossbar), (crossbar, crossbar)] {
                for failures in [&[][..], &cut] {
                    flat.trace(from, to, failures, policy, true).unwrap();
                    super::cmd_trace(&saved, from, to, failures, policy, true)
                        .unwrap_or_else(|error| panic!("{from} -> {to}: {error:#}"));
                }
            }
            let expected_hint = flat
                .trace(no_crossbar, nic, &[], policy, false)
                .unwrap_err()
                .to_string();
            let actual_hint = super::cmd_trace(&saved, no_crossbar, nic, &[], policy, false)
                .unwrap_err()
                .to_string();
            assert_eq!(actual_hint, expected_hint);
            for endpoint in [&doubled, &separate_crossbar] {
                for (from, to) in [(endpoint.as_str(), nic), (nic, endpoint.as_str())] {
                    for failures in [&[][..], &cut] {
                        let expected = format!(
                            "{:#}",
                            flat.trace(from, to, failures, policy, false).unwrap_err()
                        )
                        .replace(saved.to_str().unwrap(), "<model>");
                        assert!(expected.contains("its ports are:"), "{expected}");
                        let actual = format!(
                            "{:#}",
                            super::cmd_trace(&saved, from, to, failures, policy, false)
                                .unwrap_err()
                        )
                        .replace(saved.to_str().unwrap(), "<model>");
                        assert_eq!(actual, expected, "{from} -> {to}");
                    }
                }
            }
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn a_switch_parent_prevents_inference_of_an_unranked_compute_interior() {
        use crate::term_graph_tests::{design, term_project};
        use crate::term_trace::{
            classify_unranked_compute_interiors, open_graphs_and_model, resolve_port,
        };
        use fabric_engine::term_graph::local_graph::VClass;
        use fabric_model::normalized::Table;

        let (_root, archive) = term_project(&design("rack-to-chip"));
        let (graphs, mut stored) = open_graphs_and_model(&archive).unwrap().unwrap();
        let port = resolve_port(
            &graphs,
            "rack/servers[7]/host/hardware/sockets[1]/socket/upstream#net",
        )
        .unwrap();
        let classify = |mut graphs: fabric_engine::term_graph::local_graph::LocalGraphs,
                        model: &_| {
            classify_unranked_compute_interiors(&mut graphs, model);
            graphs.info[port.term][port.vertex as usize].class
        };
        let control = fabric_engine::term_graph::local_graph::LocalGraphs::from_physical_model(
            &stored.model,
            &stored.graph,
        )
        .unwrap();
        assert_eq!(classify(control, &stored.model), VClass::Blocked);
        // Only the explicit physical parent changes. Its spelling does not put the
        // rack inside the switch, so a string-prefix ancestry check would miss it.
        for table in [Table::GraphHierarchy, Table::TopoHierarchy] {
            let (_, rack) = stored
                .model
                .rows
                .iter_mut()
                .find(|(key, row)| key.table == table && row["path"] == "rack")
                .unwrap();
            rack["parent_path"] = "spine_a".into();
        }
        assert_eq!(classify(graphs, &stored.model), VClass::Unclassified);
    }

    fn xiao_carrier_with_nvl72_racks(racks: usize) -> (tempfile::TempDir, std::path::PathBuf) {
        use crate::term_graph_tests::{copy_dir, design};
        use std::fs;

        let stage = tempfile::tempdir().unwrap();
        let author = stage.path().join("authored");
        copy_dir(design("xiao-uart-cluster").parent().unwrap(), &author);
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let source = author.join("design.v");
        let verilog = fs::read_to_string(&source).unwrap();
        assert!(verilog.contains("cluster_carrier carrier();"));
        let mut children = String::from("cluster_carrier carrier();");
        for rack in 0..racks {
            children.push_str(&format!(
                "\n    rt_nvl72_logical_rack #(.PRODUCT(200)) rack{rack}();"
            ));
        }
        fs::write(
            &source,
            verilog.replace("cluster_carrier carrier();", &children),
        )
        .unwrap();
        let manifest = author.join("design.json");
        let mut document: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        document["constraints"] = serde_json::json!([]);
        for (kind, path) in [
            ("sources", "libraries/devices/nvidia_nvl72.v"),
            ("sources", "libraries/topologies/nvidia_nvl72_logical.v"),
            ("specifications", "specifications/nvidia/nvl72.json"),
            (
                "specifications",
                "specifications/illustrative/nvl72-logical.json",
            ),
        ] {
            let name = path.rsplit('/').next().unwrap();
            fs::copy(repo.join(path), author.join(name)).unwrap();
            document[kind].as_array_mut().unwrap().push(name.into());
        }
        fs::write(&manifest, serde_json::to_vec(&document).unwrap()).unwrap();
        (stage, source)
    }

    #[test]
    fn detached_nvlink_trace_accepts_the_asic_crossbar_as_an_endpoint() {
        use crate::term_graph_tests::{seal_of, term_project, words};
        use fabric_analysis::{RoutingPolicy, RoutingView, TraceEndpoint};

        let (source_root, source) = xiao_carrier_with_nvl72_racks(1);
        let (_archive_root, archive) = term_project(&source);
        assert!(seal_of(&archive).graph.is_none());
        source_root.close().unwrap();
        assert!(!source.exists());
        let flat = DerivedTraceOracle::open(&archive);

        let gpu = "rack0/computes[0]/gb200/tray/nvlink0";
        let switch = "rack0/switches[0]/gb200/tray/nvlink0";
        let chip = "rack0/switches[0]/gb200/tray/asics[0]/chip";
        let bar = "rack0/switches[0]/gb200/tray/asics[0]/chip#crossbar";
        let wrong = "rack0/switches[0]/gb200/tray/asics[1]/chip#crossbar";
        let cut = ["carrier/sockets[0]/rx_trace".to_owned()];
        let graph = &flat.graph;
        let sqlite = archive.join(crate::term_graph::MODEL_FILE);
        let counters = || {
            (
                crate::term_graph::companion_open_attempts_on_this_thread(),
                fabric_engine::model_store::flat_expansions_on_this_thread(),
            )
        };
        let before = counters();
        for (from, to, policy, hops, forwarder) in [
            (gpu, bar, RoutingPolicy::Any, Some(2), None),
            (bar, gpu, RoutingPolicy::Any, Some(2), None),
            (gpu, bar, RoutingPolicy::ValleyFree, None, Some(chip)),
            (bar, gpu, RoutingPolicy::ValleyFree, None, None),
            (switch, bar, RoutingPolicy::ValleyFree, Some(1), None),
            (bar, switch, RoutingPolicy::ValleyFree, Some(1), None),
            (gpu, wrong, RoutingPolicy::Any, None, None),
            (wrong, gpu, RoutingPolicy::Any, None, None),
            (gpu, wrong, RoutingPolicy::ValleyFree, None, None),
            (wrong, gpu, RoutingPolicy::ValleyFree, None, None),
        ] {
            let routing = RoutingView::new(graph, policy).unwrap();
            for failures in [&[][..], &cut] {
                let fail = failures
                    .iter()
                    .map(|name| graph.fail_connection_by_name(name).unwrap())
                    .fold(fabric_graph::FailureSet::new(), |mut a, b| {
                        a.merge(&b);
                        a
                    });
                let reference = fabric_analysis::trace_between_with_routing(
                    &routing,
                    TraceEndpoint::Path(from),
                    TraceEndpoint::Path(to),
                    &fail,
                );
                let expected = match hops {
                    Some(count) => {
                        let actual = reference.unwrap();
                        assert_eq!(actual.hop_count(), count);
                        assert_eq!(actual.cable_segment_count(), 0);
                        None
                    }
                    None => {
                        reference.unwrap_err();
                        let error = words(flat.trace(from, to, failures, policy, true));
                        assert_eq!(
                            error.contains("forwards but has no persisted tier"),
                            forwarder.is_some(),
                            "{error}"
                        );
                        if let Some(owner) = forwarder {
                            assert!(error.contains(&format!("'{owner}' forwards")), "{error}");
                        }
                        Some(error)
                    }
                };
                for input in [&archive, &sqlite] {
                    let actual = super::cmd_trace(input, from, to, failures, policy, true);
                    if let Some(expected) = &expected {
                        assert_eq!(&words(actual), expected);
                    } else {
                        actual.unwrap();
                    }
                }
            }
        }
        assert_eq!(counters(), before);
    }

    #[test]
    fn detached_nvlink_trace_survives_an_unrelated_board_cut() {
        use crate::term_graph_tests::{seal_of, term_project};
        use fabric_analysis::RoutingPolicy;
        use std::collections::BTreeSet;

        let (stage, source) = xiao_carrier_with_nvl72_racks(1);
        let (_archive_root, archive) = term_project(&source);
        assert!(seal_of(&archive).graph.is_none());
        stage.close().unwrap();
        assert!(!source.exists());
        let reference = DerivedTraceOracle::open(&archive);

        let graph = &reference.graph;
        let a = "rack0/computes[0]/gb200/tray/nvlink0";
        let b = "rack0/computes[1]/gb200/tray/nvlink0";
        let chip = "rack0/switches[0]/gb200/tray/asics[0]/chip";
        let cut = ["carrier/sockets[0]/rx_trace".to_owned()];
        let failure = graph.fail_connection_by_name(&cut[0]).unwrap();
        let sqlite = archive.join(fabric_engine::model_store::MODEL_FILE);
        {
            use fabric_engine::term_graph::physical_hops::Terminal;
            let (graphs, stored) = crate::term_trace::open_graphs_and_model(&archive)
                .unwrap()
                .unwrap();
            let ports = [a, b].map(|name| crate::term_trace::resolve_port(&graphs, name).unwrap());
            let star = crate::term_trace::nvlink_switch_path(
                &graphs,
                &stored,
                [&ports[0], &ports[1]],
                [a, b],
            )
            .unwrap();
            let owner = graphs.resolve_scope(chip).unwrap();
            let vertex = (0..graphs.own_vertices[owner.term])
                .find(|&vertex| {
                    use fabric_engine::term_graph::local_graph::PhysicalKind;
                    graphs.info[owner.term][vertex as usize].physical_kind == PhysicalKind::Crossbar
                })
                .unwrap();
            let interior_failure = BTreeSet::from([Terminal {
                path: owner.path,
                vertex,
            }]);
            assert!(!star.survives_conductor_cut(&graphs, &interior_failure));
        }
        let counters = || {
            (
                crate::term_graph::companion_open_attempts_on_this_thread(),
                fabric_engine::model_store::flat_expansions_on_this_thread(),
            )
        };
        let before = counters();
        for (from, to) in [(a, b), (b, a)] {
            let route = fabric_analysis::trace_between(
                graph,
                fabric_analysis::TraceEndpoint::Path(from),
                fabric_analysis::TraceEndpoint::Path(to),
                &failure,
            )
            .unwrap();
            assert_eq!(route.hop_count(), 4);
            assert_eq!(route.cable_segment_count(), 0);
            assert_eq!(route.segments[1].to.path, format!("{chip}#crossbar"));
            for cuts in [&[][..], &cut] {
                reference
                    .trace(from, to, cuts, RoutingPolicy::Any, true)
                    .unwrap();
                let oracle = reference
                    .trace(from, to, cuts, RoutingPolicy::ValleyFree, true)
                    .unwrap_err()
                    .to_string();
                assert!(oracle.contains(&format!("'{chip}' forwards")), "{oracle}");
                for input in [&archive, &sqlite] {
                    super::cmd_trace(input, from, to, cuts, RoutingPolicy::Any, true).unwrap();
                    let actual =
                        super::cmd_trace(input, from, to, cuts, RoutingPolicy::ValleyFree, true)
                            .unwrap_err()
                            .to_string();
                    assert_eq!(actual, oracle);
                }
            }
        }

        // The same cut really interrupts the UART route and removes the
        // conductor's own port. The proof above cannot waive either failure.
        let from = "carrier/host/tx0";
        let target = "carrier/sockets[0]/node/D7";
        let conductor = "carrier/sockets[0]/rx_trace/a";
        let policy = RoutingPolicy::Any;
        reference.trace(from, target, &[], policy, true).unwrap();
        reference.trace(from, conductor, &[], policy, true).unwrap();
        let oracle =
            crate::term_graph_tests::words(reference.trace(from, target, &cut, policy, true));
        assert!(oracle.contains("failed cable"), "{oracle}");
        let endpoint_oracle =
            crate::term_graph_tests::words(reference.trace(from, conductor, &cut, policy, true));
        let failed_endpoint = format!(
            "failed to trace path from '{from}' to '{conductor}': trace endpoint is failed: {conductor}"
        );
        assert!(
            endpoint_oracle.starts_with(&failed_endpoint),
            "{endpoint_oracle}"
        );
        for input in [&archive, &sqlite] {
            super::cmd_trace(input, from, target, &[], policy, true).unwrap();
            super::cmd_trace(input, from, conductor, &[], policy, true).unwrap();
            let cut_error = |to| {
                crate::term_graph_tests::words(super::cmd_trace(
                    input, from, to, &cut, policy, true,
                ))
            };
            assert_eq!(cut_error(target), oracle);
            assert_eq!(cut_error(conductor), endpoint_oracle);
        }
        assert_eq!(counters(), before);
    }

    #[test]
    fn failed_conductor_port_ranks_after_repeated_nvlink_projections() {
        use crate::term_graph_tests::{seal_of, term_project, words};
        use fabric_analysis::RoutingPolicy;

        let host = "carrier/host/tx0";
        let port = "carrier/sockets[0]/rx_trace/a";
        let cut = ["carrier/sockets[0]/rx_trace".to_owned()];
        for (racks, index) in [(1, 2618), (2, 5228)] {
            let (stage, source) = xiao_carrier_with_nvl72_racks(racks);
            let (_archive_root, archive) = term_project(&source);
            assert!(seal_of(&archive).graph.is_none());
            stage.close().unwrap();
            assert!(!source.exists());
            let reference = DerivedTraceOracle::open(&archive);

            let sqlite = archive.join(fabric_engine::model_store::MODEL_FILE);
            let opens = crate::term_graph::companion_open_attempts_on_this_thread();
            let expansions = fabric_engine::model_store::flat_expansions_on_this_thread();
            for (from, to) in [(host, port), (port, host)] {
                for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
                    let expected = format!(
                        "failed to trace path from '{from}' to '{to}': trace endpoint is failed: {port} (index {index})"
                    );
                    assert_eq!(
                        words(reference.trace(from, to, &cut, policy, true)),
                        expected,
                        "{racks} rack(s), {policy:?}"
                    );
                    for input in [&archive, &sqlite] {
                        assert_eq!(
                            words(super::cmd_trace(input, from, to, &cut, policy, true)),
                            expected,
                            "{racks} rack(s), {policy:?}"
                        );
                    }
                }
            }
            assert_eq!(
                crate::term_graph::companion_open_attempts_on_this_thread(),
                opens
            );
            assert_eq!(
                fabric_engine::model_store::flat_expansions_on_this_thread(),
                expansions
            );
        }
    }

    #[test]
    fn saved_device_interiors_preserve_valley_free_refusals() {
        use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
        use fabric_analysis::RoutingPolicy;

        let socket = "rack/servers[7]/host/hardware/sockets[1]/socket";
        for (name, a, b, forwarder) in [
            (
                "rack-to-chip",
                format!("{socket}/upstream#net"),
                format!("{socket}/with_gpu/gpu_link#net"),
                Some(format!("{socket}/pcie_switch")),
            ),
            (
                "nanodc-mixed-media",
                "lab/bench/operator_station/hub#net".to_owned(),
                "lab/bench/west_station/usb".to_owned(),
                None,
            ),
            (
                "c-layout-machine",
                "Lab/B/machine/host/nic0".to_owned(),
                "Lab/B/machine/host/cpu/io".to_owned(),
                None,
            ),
        ] {
            let project = tempfile::tempdir().unwrap();
            let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            for shared in ["libraries", "specifications"] {
                std::os::unix::fs::symlink(repo.join(shared), project.path().join(shared)).unwrap();
            }
            let author = project.path().join("examples/designs").join(name);
            copy_dir(design(name).parent().unwrap(), &author);
            let source = author.join("design.v");
            let (_archive_root, archive) = term_project(&source);
            assert!(seal_of(&archive).graph.is_none());
            drop(project);
            assert!(!source.exists());
            let reference = DerivedTraceOracle::open(&archive);
            let before = fabric_engine::model_store::flat_expansions_on_this_thread();
            for (from, to) in [(&a, &b), (&b, &a)] {
                let mut expected = format!("no valley-free path between '{from}' and '{to}'");
                if let Some(switch) = &forwarder {
                    let why = fabric_analysis::RoutingError::UntieredSwitch {
                        switch: switch.clone(),
                    };
                    expected.push_str(&format!(": {why}"));
                }
                reference
                    .trace(from, to, &[], RoutingPolicy::Any, true)
                    .unwrap();
                let oracle = reference
                    .trace(from, to, &[], RoutingPolicy::ValleyFree, true)
                    .unwrap_err()
                    .to_string();
                if name == "nanodc-mixed-media" && from == &b {
                    let hub = fabric_analysis::RoutingError::UntieredSwitch {
                        switch: "lab/bench/operator_station/hub".to_owned(),
                    };
                    expected.push_str(&format!(": {hub}"));
                }
                assert_eq!(oracle, expected);
                super::cmd_trace(&archive, from, to, &[], RoutingPolicy::Any, true).unwrap();
                let actual =
                    super::cmd_trace(&archive, from, to, &[], RoutingPolicy::ValleyFree, true)
                        .unwrap_err()
                        .to_string();
                assert_eq!(actual, oracle);
            }
            assert_eq!(
                fabric_engine::model_store::flat_expansions_on_this_thread(),
                before
            );
        }
    }

    #[test]
    fn a_saved_compute_interior_blocks_valley_free_transit() {
        use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
        use fabric_analysis::RoutingPolicy;

        let stage = tempfile::tempdir().unwrap();
        let author = stage.path().join("authored");
        copy_dir(design("xiao-uart-cluster").parent().unwrap(), &author);
        let source = author.join("design.v");
        let (_sealed_root, saved) = term_project(&source);
        assert!(seal_of(&saved).graph.is_none());
        std::fs::rename(author, stage.path().join("hidden")).unwrap();
        let flat = DerivedTraceOracle::open(&saved);

        let uart = ("carrier/host/tx0", "carrier/sockets[0]/node/D7");
        let ground = ("carrier/host/gnd", "carrier/sockets[0]/node/GND");
        let other = ("carrier/host/tx0", "carrier/sockets[1]/node/D7");
        let attachment = ("carrier/host/tx0", "carrier/sockets[0]/rx_trace/a");
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        for pair in [uart, ground] {
            flat.trace(pair.0, pair.1, &[], RoutingPolicy::Any, false)
                .unwrap();
            super::cmd_trace(&saved, pair.0, pair.1, &[], RoutingPolicy::Any, false).unwrap();
        }
        flat.trace(
            attachment.0,
            attachment.1,
            &[],
            RoutingPolicy::ValleyFree,
            false,
        )
        .unwrap();
        super::cmd_trace(
            &saved,
            attachment.0,
            attachment.1,
            &[],
            RoutingPolicy::ValleyFree,
            false,
        )
        .unwrap();
        let oracle = flat
            .trace(ground.0, ground.1, &[], RoutingPolicy::ValleyFree, false)
            .unwrap_err();
        assert!(
            oracle.to_string().contains("'carrier/ground' forwards"),
            "{oracle}"
        );
        let ground_denial = |dir: &std::path::PathBuf, pair: (&str, &str), cuts: &[String]| {
            super::cmd_trace(dir, pair.0, pair.1, cuts, RoutingPolicy::ValleyFree, false)
                .unwrap_err()
                .to_string()
        };
        let cut = ["carrier/host_return".to_owned()];
        for pair in [
            ground,
            (ground.1, ground.0),
            (ground.0, "carrier/sockets[1]/node/GND"),
        ] {
            for cuts in [&[][..], &cut] {
                let expected = flat
                    .trace(pair.0, pair.1, cuts, RoutingPolicy::ValleyFree, false)
                    .unwrap_err()
                    .to_string();
                assert!(expected.contains("'carrier/ground' forwards"), "{expected}");
                assert_eq!(ground_denial(&saved, pair, cuts), expected);
            }
        }
        for pair in [uart, ground, other] {
            let oracle = flat
                .trace(pair.0, pair.1, &[], RoutingPolicy::ValleyFree, false)
                .unwrap_err();
            assert!(
                oracle
                    .to_string()
                    .starts_with("no valley-free path between"),
                "{oracle}"
            );
            let actual = super::cmd_trace(
                &saved,
                pair.0,
                pair.1,
                &[],
                RoutingPolicy::ValleyFree,
                false,
            )
            .unwrap_err();
            assert_eq!(actual.to_string(), oracle.to_string(), "{pair:?}");
        }
        let tampered = stage.path().join("tampered.graph");
        copy_dir(&saved, &tampered);
        let file = tampered.join("model.sqlite");
        let mut bytes = std::fs::read(&file).unwrap();
        bytes.push(255);
        std::fs::write(file, bytes).unwrap();
        let invalid = ground_denial(&tampered, ground, &[]);
        assert!(
            invalid.contains("system model integrity mismatch"),
            "{invalid}"
        );
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn equal_length_ground_routes_prove_the_first_forwarder_from_saved_terms() {
        use crate::term_graph::companion_open_attempts_on_this_thread;
        use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
        use fabric_analysis::{RoutingPolicy, RoutingView};

        let stage = tempfile::tempdir().unwrap();
        let author = stage.path().join("authored");
        copy_dir(design("xiao-uart-cluster").parent().unwrap(), &author);
        let source = author.join("design.v");
        let original = std::fs::read_to_string(&source).unwrap();
        let alternate = original
            .replace(
                "wire [2:0] ground_branch;",
                "wire [2:0] ground_branch, split_branch, merge_branch;",
            )
            .replace(
                "cluster_copper host_return(.a(host_gnd), .b(ground_branch[2]));",
                "cluster_ground split(.t(split_branch));
                 cluster_ground merge(.t(merge_branch));
                 cluster_copper host_return(.a(host_gnd), .b(split_branch[2]));
                 cluster_copper route_a(.a(split_branch[0]), .b(merge_branch[0]));
                 cluster_copper route_b(.a(split_branch[1]), .b(merge_branch[1]));
                 cluster_copper merge_return(.a(merge_branch[2]), .b(ground_branch[2]));",
            );
        assert!(alternate.contains("cluster_ground merge(.t(merge_branch));"));
        std::fs::write(&source, alternate).unwrap();
        let (_detached_root, detached) = term_project(&source);
        assert!(seal_of(&detached).graph.is_none());
        stage.close().unwrap();

        let from = "carrier/split/t2";
        let to = "carrier/merge/t2";
        let oracle = DerivedTraceOracle::open(&detached);
        let graph = &oracle.graph;
        let view = RoutingView::new(graph, RoutingPolicy::Any).unwrap();
        for (cut, survives) in [
            ("carrier/route_a", "carrier/route_b/"),
            ("carrier/route_b", "carrier/route_a/"),
        ] {
            let path = fabric_analysis::trace_between_explained(
                &view,
                from,
                to,
                &graph.fail_connection_by_name(cut).unwrap(),
                &[cut.to_owned()],
                "cable",
            )
            .unwrap();
            assert_eq!(path.hop_count(), 8);
            assert!(path
                .segments
                .iter()
                .any(|hop| hop.from.path.starts_with(survives)));
        }
        let trace = |dir: &std::path::PathBuf, a, b| {
            super::cmd_trace(dir, a, b, &[], RoutingPolicy::ValleyFree, false)
                .unwrap_err()
                .to_string()
        };
        let distant = fabric_analysis::trace_between_explained(
            &view,
            "carrier/host/gnd",
            "carrier/sockets[0]/node/GND",
            &fabric_graph::FailureSet::new(),
            &[],
            "cable",
        )
        .unwrap();
        assert!(
            distant.hop_count() > 10,
            "the long route has {} hops",
            distant.hop_count()
        );
        let before = companion_open_attempts_on_this_thread();
        let cases = [
            (from, to, "carrier/split"),
            (to, from, "carrier/merge"),
            ("carrier/route_a/a", "carrier/route_b/b", "carrier/split"),
            ("carrier/route_b/b", "carrier/route_a/a", "carrier/merge"),
            (
                "carrier/host/gnd",
                "carrier/sockets[0]/node/GND",
                "carrier/split",
            ),
            (
                "carrier/sockets[0]/node/GND",
                "carrier/host/gnd",
                "carrier/ground",
            ),
        ];
        for (a, b, owner) in cases {
            let expected = oracle
                .trace(a, b, &[], RoutingPolicy::ValleyFree, false)
                .unwrap_err()
                .to_string();
            assert!(
                expected.contains(&format!("'{owner}' forwards")),
                "{expected}"
            );
            assert_eq!(trace(&detached, a, b), expected, "detached {a} -> {b}");
            assert_eq!(
                companion_open_attempts_on_this_thread(),
                before,
                "{a} -> {b}"
            );
        }
        crate::term_view_tests::assert_saved_valley_refusals(&detached, &cases);

        // A grouped inventory lacks an independently proved dense vertex order.
        // The common first junction still holds. The diagonal must defer.
        let (graphs, mut held) = crate::term_trace::open_graphs_and_model(&detached)
            .unwrap()
            .unwrap();
        held.model.root_facts.insert(
            "groups".into(),
            serde_json::json!([fabric_model::GroupDef {
                name: "additional group".into(),
                ..Default::default()
            }]),
        );
        use fabric_engine::term_graph::physical_hops::{Distances, Terminal};
        let distances = Distances::new(&graphs);
        let lookup = |name: &str| {
            let (path, _, vertex) = graphs.resolve_terminal(name).unwrap();
            Terminal { path, vertex }
        };
        let records =
            fabric_engine::scoped_records::ScopedRecords::new(std::sync::Arc::new(held)).unwrap();
        for (a, b, expected) in [
            (from, to, Some("carrier/split")),
            (cases[2].0, cases[2].1, None),
        ] {
            let actual = distances.nearby_unranked_forwarder(
                &records.stored().model,
                (&lookup(a), a),
                (&lookup(b), b),
                |part| records.switch_owns_part(part).ok(),
            );
            assert_eq!(actual.as_deref(), expected);
        }
        assert_eq!(companion_open_attempts_on_this_thread(), before);
    }

    fn stage_distant_ground_ring(source: &std::path::Path) {
        use std::fmt::Write as _;
        let original = std::fs::read_to_string(source).unwrap();
        let mut ring = String::new();
        for index in 0..6 {
            writeln!(ring, "wire [2:0] j{index}_bus;").unwrap();
        }
        for index in 0..6 {
            let next = (index + 1) % 6;
            writeln!(ring, "cluster_ground j{index}(.t(j{index}_bus));").unwrap();
            writeln!(
                ring,
                "cluster_copper side{index}(.a(j{index}_bus[1]), .b(j{next}_bus[0]));"
            )
            .unwrap();
        }
        ring.push_str("cluster_copper host_return(.a(host_gnd), .b(j0_bus[2]));\n");
        ring.push_str("cluster_copper merge_return(.a(j3_bus[2]), .b(ground_branch[2]));");
        let source_text = original.replace(
            "cluster_copper host_return(.a(host_gnd), .b(ground_branch[2]));",
            &ring,
        );
        assert_ne!(source_text, original);
        std::fs::write(source, source_text).unwrap();
    }

    #[test]
    fn a_disjoint_logical_rack_does_not_hide_the_distant_trace_forwarder() {
        use crate::term_graph_tests::{seal_of, term_project};
        use fabric_analysis::RoutingPolicy;
        use fabric_model::normalized::Table;

        let (root, source) = xiao_carrier_with_nvl72_racks(1);
        stage_distant_ground_ring(&source);
        let (_archive_root, archive) = term_project(&source);
        assert!(seal_of(&archive).graph.is_none());
        root.close().unwrap();

        let (graphs, stored) = crate::term_trace::open_graphs_and_model(&archive)
            .unwrap()
            .unwrap();
        assert!(stored
            .model
            .rows
            .keys()
            .any(|row| row.table == Table::TopoLogicalLinks));

        let a = "carrier/side0/a";
        let b = "carrier/side3/a";
        let sqlite = archive.join(crate::term_graph::MODEL_FILE);
        let complete = |from, to| {
            let from = crate::term_trace::resolve_port(&graphs, from).unwrap();
            let to = crate::term_trace::resolve_port(&graphs, to).unwrap();
            crate::term_trace::physical_route_scope_complete(
                &graphs,
                &stored.model,
                stored.graph.row_count("tg_chain") != 0,
                &from,
                &to,
            )
        };
        let nvlink_a = "rack0/computes[0]/gb200/tray/nvlink0";
        let nvlink_b = "rack0/computes[1]/gb200/tray/nvlink0";
        assert!(complete(a, b));
        assert!(!complete(a, nvlink_a));
        assert!(!complete(nvlink_a, nvlink_b));
        let oracle = DerivedTraceOracle::open(&archive);
        let graph = &oracle.graph;
        let any =
            |input, from, to| super::cmd_trace(input, from, to, &[], RoutingPolicy::Any, true);
        for (from, to) in [(a, b), (b, a)] {
            let trace = fabric_analysis::trace_between(
                graph,
                fabric_analysis::TraceEndpoint::Path(from),
                fabric_analysis::TraceEndpoint::Path(to),
                &fabric_graph::FailureSet::new(),
            )
            .unwrap();
            assert_eq!(trace.hop_count(), 18);
            for input in [&archive, &sqlite] {
                any(input, from, to).unwrap();
            }
        }
        // An interior which cannot forward may still be the selected endpoint.
        let contact = "carrier/j0/t1";
        let valley = fabric_analysis::RoutingView::new(graph, RoutingPolicy::ValleyFree).unwrap();
        for (from, to) in [(a, contact), (contact, a)] {
            let route = fabric_analysis::trace_between_with_routing(
                &valley,
                fabric_analysis::TraceEndpoint::Path(from),
                fabric_analysis::TraceEndpoint::Path(to),
                &fabric_graph::FailureSet::new(),
            )
            .unwrap();
            assert_eq!(route.hop_count(), 1);
            for input in [&archive, &sqlite] {
                super::cmd_trace(input, from, to, &[], RoutingPolicy::ValleyFree, true).unwrap();
            }
        }
        for (from, to, first) in [(a, b, "carrier/j0"), (b, a, "carrier/j3")] {
            let deny = |input, label| {
                super::cmd_trace(input, from, to, &[], RoutingPolicy::ValleyFree, false)
                    .expect_err(label)
                    .to_string()
            };
            let expected = oracle
                .trace(from, to, &[], RoutingPolicy::ValleyFree, false)
                .expect_err("derived graph must deny the path")
                .to_string();
            assert!(
                expected.contains(&format!("'{first}' forwards")),
                "{expected}"
            );
            for input in [&archive, &sqlite] {
                assert_eq!(
                    deny(input, "normalized archive must deny the path"),
                    expected,
                    "{from} -> {to}"
                );
            }
        }
    }

    #[test]
    fn distant_tied_ground_routes_use_the_first_flat_forwarder_in_both_directions() {
        use crate::term_graph::companion_open_attempts_on_this_thread;
        use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
        use fabric_analysis::{RoutingPolicy, RoutingView};

        let stage = tempfile::tempdir().unwrap();
        let author = stage.path().join("authored");
        copy_dir(design("xiao-uart-cluster").parent().unwrap(), &author);
        let source = author.join("design.v");
        stage_distant_ground_ring(&source);
        let (_detached_dir, detached) = term_project(&source);
        assert!(seal_of(&detached).graph.is_none());
        stage.close().unwrap();

        let a = "carrier/side0/a";
        let b = "carrier/side3/a";
        let oracle = DerivedTraceOracle::open(&detached);
        let graph = &oracle.graph;
        let any = RoutingView::new(graph, RoutingPolicy::Any).unwrap();
        // Either leg alone is a full 18-hop shortest path.
        for (cut, other) in [
            ("carrier/side1", "carrier/side4"),
            ("carrier/side4", "carrier/side1"),
        ] {
            let path = fabric_analysis::trace_between_explained(
                &any,
                a,
                b,
                &graph.fail_connection_by_name(cut).unwrap(),
                &[cut.to_owned()],
                "cable",
            )
            .unwrap();
            assert_eq!(path.hop_count(), 18);
            assert!(path
                .segments
                .iter()
                .any(|hop| hop.from.path.starts_with(&format!("{other}/"))));
        }
        let cases = [(a, b, "carrier/j0"), (b, a, "carrier/j3")];
        let denied = |dir, from, to| {
            super::cmd_trace(dir, from, to, &[], RoutingPolicy::ValleyFree, false)
                .unwrap_err()
                .to_string()
        };
        let opens = companion_open_attempts_on_this_thread();
        for (from, to, owner) in cases {
            let expected = oracle
                .trace(from, to, &[], RoutingPolicy::ValleyFree, false)
                .unwrap_err()
                .to_string();
            assert!(
                expected.contains(&format!("'{owner}' forwards")),
                "{expected}"
            );
            assert_eq!(
                denied(&detached, from, to),
                expected,
                "detached {from} -> {to}"
            );
            assert_eq!(companion_open_attempts_on_this_thread(), opens);
        }
        crate::term_view_tests::assert_saved_valley_refusals(&detached, &cases);
    }

    #[test]
    fn a_failed_saved_conductor_terminal_cannot_even_trace_to_itself() {
        use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
        use fabric_analysis::RoutingPolicy;

        let stage = tempfile::tempdir().unwrap();
        let author = stage.path().join("authored");
        copy_dir(design("xiao-uart-cluster").parent().unwrap(), &author);
        let source = author.join("design.v");
        let (_sealed_root, saved) = term_project(&source);
        assert!(seal_of(&saved).graph.is_none());
        std::fs::rename(author, stage.path().join("hidden")).unwrap();

        let derived = DerivedTraceOracle::open(&saved);
        let conductor = "carrier/sockets[0]/rx_trace";
        let first = "carrier/sockets[0]/rx_trace/a";
        let second = "carrier/sockets[0]/rx_trace/b";
        let hub = "carrier/sockets[0]/rx_trace#net";
        let attached = "carrier/host/tx0";
        let sibling = "carrier/sockets[1]/rx_trace/a";
        let cut = [conductor.to_owned()];
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
            let query = |dir, from, to, cuts: &[String]| {
                super::cmd_trace(dir, from, to, cuts, policy, false)
            };
            for (from, to, failed, index) in [
                (first, first, first, 8),
                (first, attached, first, 8),
                (attached, second, second, 10),
                (second, first, second, 10),
                (hub, hub, hub, 31),
            ] {
                let oracle = derived.trace(from, to, &cut, policy, false).unwrap_err();
                let actual = query(&saved, from, to, &cut).unwrap_err();
                let expected = format!("trace endpoint is failed: {failed} (index {index})");
                assert_eq!(oracle.root_cause().to_string(), expected);
                assert_eq!(actual.root_cause().to_string(), expected);
                assert_eq!(actual.to_string(), oracle.to_string());
            }
            derived.trace(first, first, &[], policy, false).unwrap();
            query(&saved, first, first, &[]).unwrap();
            // Electrically attached terminals are distinct vertices, even at zero length.
            derived
                .trace(attached, attached, &cut, policy, false)
                .unwrap();
            query(&saved, attached, attached, &cut).unwrap();
            derived
                .trace(sibling, sibling, &cut, policy, false)
                .unwrap();
            query(&saved, sibling, sibling, &cut).unwrap();
        }
        derived
            .trace(
                "carrier/host/tx1",
                "carrier/sockets[1]/node/D7",
                &cut,
                RoutingPolicy::Any,
                false,
            )
            .unwrap();
        super::cmd_trace(
            &saved,
            "carrier/host/tx1",
            "carrier/sockets[1]/node/D7",
            &cut,
            RoutingPolicy::Any,
            false,
        )
        .unwrap();
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn detached_trace_ranks_repeated_topology_owners_in_graphir_lexical_order() {
        use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
        use fabric_analysis::RoutingPolicy;

        let stage = tempfile::tempdir().unwrap();
        let author = stage.path().join("authored");
        copy_dir(design("xiao-uart-cluster").parent().unwrap(), &author);
        let source = author.join("design.v");
        let original = std::fs::read_to_string(&source).unwrap();
        let carrier = "    cluster_carrier carrier();";
        assert!(original.contains(carrier));
        std::fs::write(
            &source,
            original.replace(
                carrier,
                &format!(
                    "{carrier}\n    cluster_carrier ahead();\n\
                     genvar k;\n\
                     for (k = 2; k <= 10; k = k + 8) begin : carriers\n\
                         cluster_carrier carrier();\n\
                     end"
                ),
            ),
        )
        .unwrap();
        let (_sealed_root, saved) = term_project(&source);
        assert!(seal_of(&saved).graph.is_none());
        std::fs::rename(author, stage.path().join("hidden")).unwrap();

        let derived = DerivedTraceOracle::open(&saved);
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        for (owner, index) in [
            ("ahead", 8),
            ("carrier", 44),
            ("carriers[10]/carrier", 80),
            ("carriers[2]/carrier", 116),
        ] {
            let conductor = format!("{owner}/sockets[0]/rx_trace");
            let a = format!("{conductor}/a");
            let near = format!("{owner}/host/tx0");
            let cut = [conductor];
            for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
                let query = |dir, from, to| super::cmd_trace(dir, from, to, &cut, policy, false);
                let expected = format!("trace endpoint is failed: {a} (index {index})");
                let oracle = derived.trace(&near, &a, &cut, policy, false).unwrap_err();
                let actual = query(&saved, &near, &a).unwrap_err();
                assert_eq!(oracle.root_cause().to_string(), expected);
                assert_eq!(actual.root_cause().to_string(), expected);
                assert_eq!(actual.to_string(), oracle.to_string());
                derived.trace(&near, &near, &cut, policy, false).unwrap();
                query(&saved, &near, &near).unwrap();
            }
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn detached_trace_ranks_internal_conductors_after_ordinary_device_vertices() {
        use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
        use fabric_analysis::RoutingPolicy;

        let stage = tempfile::tempdir().unwrap();
        for fixture in ["site-to-die", "site-to-die-fursoy"] {
            copy_dir(
                design(fixture).parent().unwrap(),
                &stage.path().join(fixture),
            );
        }
        let source = stage.path().join("site-to-die-fursoy/design.v");
        let (_sealed_root, saved) = term_project(&source);
        assert!(seal_of(&saved).graph.is_none());
        stage.close().unwrap();

        let derived = DerivedTraceOracle::open(&saved);
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        for (rack, node, index) in [(0, 0, 32), (0, 1, 5579), (1, 0, 11136), (1, 1, 16683)] {
            let rack_path = format!("SITE/hall/row/racks[{rack}]/rack");
            let board = format!("{rack_path}/nodes[{node}]/node/board");
            let conductor = format!("{board}/clk_trace");
            let a = format!("{conductor}/a");
            let b = format!("{conductor}/b");
            let neighboring_pin = format!("{board}/bridge/clk");
            let mains = format!("{rack_path}/tor/ac");
            let cut = [conductor];
            for (from, to, name, index) in [
                (&a, &a, &a, index),
                (&a, &b, &a, index),
                (&neighboring_pin, &b, &b, index + 2),
            ] {
                let oracle = derived
                    .trace(from, to, &cut, RoutingPolicy::Any, false)
                    .unwrap_err();
                let actual = super::cmd_trace(&saved, from, to, &cut, RoutingPolicy::Any, false)
                    .unwrap_err();
                let expected = format!("trace endpoint is failed: {name} (index {index})");
                assert_eq!(oracle.root_cause().to_string(), expected);
                assert_eq!(actual.root_cause().to_string(), expected);
                assert_eq!(actual.to_string(), oracle.to_string());
            }
            for name in [&neighboring_pin, &mains] {
                derived
                    .trace(name, name, &cut, RoutingPolicy::Any, false)
                    .unwrap();
                super::cmd_trace(&saved, name, name, &cut, RoutingPolicy::Any, false).unwrap();
            }
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn detached_trace_ranks_conductors_inside_composite_switches() {
        use crate::term_graph_tests::{copy_dir, seal_of, term_project};
        use fabric_analysis::RoutingPolicy;

        let stage = tempfile::tempdir().unwrap();
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/composite-switch");
        let author = stage.path().join("composite");
        copy_dir(&fixture, &author);
        let source = author.join("design.v");
        let original = std::fs::read_to_string(&source).unwrap();
        let (body, _) = original.rsplit_once("endmodule").unwrap();
        std::fs::write(
            &source,
            format!(
                "{body}
                wire c_end, d_end;
                wire [1:0] second_port;
                host c(.nic(c_end));
                host d(.nic(d_end));
                tray second(.port(second_port));
                lead lead_c(.a(c_end), .b(second_port[0]));
                lead lead_d(.a(d_end), .b(second_port[1]));
                endmodule"
            ),
        )
        .unwrap();
        let manifest = author.join("design.json");
        let mut value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        value["constraints"] = serde_json::json!(["constraints.tcl"]);
        std::fs::write(manifest, value.to_string()).unwrap();
        std::fs::write(
            author.join("constraints.tcl"),
            "set_property RT_SWITCH_TIER leaf [get_cells t]
             set_property RT_SWITCH_TIER leaf [get_cells second]
             create_network_domain first
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins a/nic] [get_pins b/nic]] [get_domains first]
             create_network_domain second
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins c/nic] [get_pins d/nic]] [get_domains second]",
        )
        .unwrap();
        let (_sealed_root, saved) = term_project(&source);
        assert!(seal_of(&saved).graph.is_none());
        stage.close().unwrap();

        let derived = DerivedTraceOracle::open(&saved);
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        for (owner, index) in [("second", 8), ("t", 15)] {
            let conductor = format!("{owner}/link");
            let first = format!("{conductor}/a");
            let second = format!("{conductor}/b");
            let adjacent = format!("{owner}/h0/link");
            let exported = format!("{owner}/p0");
            let cut = [conductor];
            for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
                let query = |dir, from, to, cuts: &[String]| {
                    super::cmd_trace(dir, from, to, cuts, policy, false)
                };
                for (from, to, name, index) in [
                    (&first, &first, &first, index),
                    (&first, &second, &first, index),
                    (&adjacent, &second, &second, index + 2),
                ] {
                    let oracle = derived.trace(from, to, &cut, policy, false).unwrap_err();
                    let actual = query(&saved, from, to, &cut).unwrap_err();
                    let expected = format!("trace endpoint is failed: {name} (index {index})");
                    assert_eq!(oracle.root_cause().to_string(), expected);
                    assert_eq!(actual.root_cause().to_string(), expected);
                    assert_eq!(actual.to_string(), oracle.to_string());
                }
                derived
                    .trace(&adjacent, &adjacent, &cut, policy, false)
                    .unwrap();
                query(&saved, &adjacent, &adjacent, &cut).unwrap();
                derived
                    .trace(&exported, &exported, &cut, policy, false)
                    .unwrap();
                query(&saved, &exported, &exported, &cut).unwrap();
                derived.trace(&first, &first, &[], policy, false).unwrap();
                query(&saved, &first, &first, &[]).unwrap();
            }
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn trace_label_uses_every_public_segment_and_rejects_missing_evidence() {
        assert_eq!(
            public_trace_cable_label(&[
                "patch.source.public".into(),
                "trunk.public".into(),
                "patch.target.public".into(),
            ])
            .unwrap(),
            "patch.source.public -> trunk.public -> patch.target.public"
        );
        assert!(public_trace_cable_label(&[]).is_err());
        assert!(public_trace_cable_label(&[String::new()]).is_err());
    }

    #[test]
    fn trace_follows_the_authenticated_companion_declaration() {
        use crate::term_graph::companion_open_attempts_on_this_thread;
        use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
        use fabric_analysis::RoutingPolicy;

        let stage = tempfile::tempdir().unwrap();
        let author = stage.path().join("authored");
        copy_dir(design("xiao-uart-cluster").parent().unwrap(), &author);
        let (_sealed_root, saved) = term_project(&author.join("design.v"));
        assert!(seal_of(&saved).graph.is_none());
        std::fs::remove_dir_all(author).unwrap();
        let derived = DerivedTraceOracle::open(&saved);
        let query = |dir: &std::path::Path, from, to| {
            super::cmd_trace(
                &dir.join("model.sqlite"),
                from,
                to,
                &[],
                RoutingPolicy::Any,
                false,
            )
        };
        let (from, to) = ("carrier/host/tx1", "carrier/sockets[1]/node/D7");
        query(&saved, from, to).unwrap();
        let missing = "completely-unknown-terminal";
        let before = companion_open_attempts_on_this_thread();
        for (a, b) in [(missing, to), (from, missing)] {
            let independent = derived
                .trace(a, b, &[], RoutingPolicy::Any, false)
                .unwrap_err();
            let normalized = query(&saved, a, b).unwrap_err();
            assert_eq!(format!("{normalized:#}"), format!("{independent:#}"));
            assert!(matches!(
                normalized.root_cause().downcast_ref::<fabric_analysis::trace::TraceError>(),
                Some(fabric_analysis::trace::TraceError::EndpointNotFound { endpoint })
                    if endpoint == missing
            ));
        }
        assert_eq!(companion_open_attempts_on_this_thread(), before);
        std::fs::write(saved.join("meta.json"), "{}").unwrap();
        let error = query(&saved, from, to).unwrap_err();
        assert!(error
            .to_string()
            .contains("a graph is beside a model whose seal records none"));
    }

    #[test]
    fn missing_trace_port_uses_the_same_admitted_bytes_as_the_route() {
        use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
        use fabric_analysis::RoutingPolicy;

        let source = tempfile::tempdir().unwrap();
        copy_dir(design("xiao-uart-cluster").parent().unwrap(), source.path());
        let (_archive, dir) = term_project(&source.path().join("design.v"));
        source.close().unwrap();
        let database = dir.join(crate::term_graph::MODEL_FILE);
        let seal = seal_of(&dir);
        assert!(seal.graph.is_none());

        let from = "carrier/host/no_such_port";
        let to = "carrier/sockets[1]/node/D7";
        let query = || super::cmd_trace(&database, from, to, &[], RoutingPolicy::Any, false);
        let expected = query().unwrap_err().to_string();
        assert!(expected.contains("is not a port of 'carrier/host'"));
        assert!(expected.contains("carrier/host/tx1  from port tx[1]  modes uart"));

        let original = std::fs::read(&database).unwrap();
        for change_path in [false, true] {
            std::fs::write(&database, &original).unwrap();
            let (db, _snapshot) =
                fabric_engine::model_store::physical::capture(&database, &seal).unwrap();
            if change_path {
                let replacement = dir.join("replacement.sqlite");
                std::fs::write(&replacement, b"changed SQLite bytes").unwrap();
                std::fs::rename(replacement, &database).unwrap();
            } else {
                std::fs::write(&database, b"changed SQLite bytes").unwrap();
            }
            let existing_trace = super::trace_on_the_term_model(
                &dir,
                &seal,
                &super::TermModel::from_shared(std::sync::Arc::new(
                    fabric_engine::model_store::physical::load_for_graph(&db).unwrap(),
                ))
                .unwrap(),
                from,
                to,
                || &[],
                RoutingPolicy::Any,
                super::TraceOutput::Text { verbose: false },
            )
            .unwrap_err();
            assert_eq!(existing_trace.to_string(), expected);
            assert_eq!(
                query().unwrap_err().to_string(),
                "system model integrity mismatch"
            );
        }
    }
}

fn unknown_endpoint(endpoint: &str, part: &str, hint: &str, from: &str, to: &str) -> anyhow::Error {
    if hint.is_empty() {
        anyhow::Error::new(fabric_analysis::trace::TraceError::EndpointNotFound {
            endpoint: endpoint.to_owned(),
        })
        .context(format!("failed to trace path from '{from}' to '{to}'"))
    } else {
        anyhow::anyhow!("trace endpoint not found: '{endpoint}' has no part '{part}'{hint}")
    }
}

/// `trace` on a sealed term model, from the stored graph tables and the cell chain, with no flat
/// graph (RT-ARCH-1029). Returns `false` when the stored tables cannot answer yet (no stored cable
/// chains, or a hop whose cable facts are not stored), so the caller keeps its other reader.
fn trace_on_the_term_model<'a>(
    dir: &Path,
    seal: &fabric_engine::model_store::Seal,
    model: &TermModel,
    from: &str,
    to: &str,
    unique_failures: impl FnOnce() -> &'a [String],
    routing: fabric_analysis::RoutingPolicy,
    output: TraceOutput<'_>,
) -> Result<bool> {
    let verbose = matches!(output, TraceOutput::Text { verbose: true });
    use crate::term_trace::{EndpointError, Policy, Tracer};
    use fabric_engine::term_graph::physical_hops::{
        Distances, RouteFailures, Terminal, UnknownPublicCable,
    };
    let stored = model.records().stored();
    let Some(mut graphs) = crate::term_trace::local_graphs(dir, seal, stored)? else {
        return Ok(false);
    };
    let has_companion = seal.graph.is_some();
    let policy = match routing {
        fabric_analysis::RoutingPolicy::Any => Policy::Any,
        fabric_analysis::RoutingPolicy::ValleyFree => Policy::ValleyFree,
    };
    if policy == Policy::ValleyFree {
        crate::term_trace::classify_unranked_compute_interiors(&mut graphs, &stored.model);
    }
    let mut route_classes = (policy == Policy::ValleyFree).then(|| Distances::new(&graphs));
    if let Some(classes) = &route_classes {
        classes
            .check_valley_tiers(&stored.model)
            .with_context(|| format!("cannot trace under {} routing", routing.name()))?;
    }
    let tracer = Tracer::new(&graphs, policy);
    let fail_cables = unique_failures();
    let mut failed = Vec::new();
    let mut named_cables = Vec::new();
    let mut failed_terminals = BTreeSet::new();
    for cable in fail_cables {
        if let Some((path, _, conductor)) = graphs.resolve_conductor(cable) {
            failed_terminals.extend(conductor.vertices.iter().map(|&vertex| Terminal {
                path: path.clone(),
                vertex,
            }));
            failed.push(
                tracer
                    .fail_address(cable)
                    .with_context(|| format!("unknown public cable '{cable}'"))?,
            );
        } else {
            named_cables.push(cable.clone());
        }
    }
    let mut cuts = RouteFailures::default();
    if let Err(error) = cuts.add_named_cables(&graphs, &stored.model, &named_cables) {
        return match error.downcast::<UnknownPublicCable>() {
            // An authenticated historical companion can retain its own cable names.
            Ok(_) if has_companion => Ok(false),
            Ok(UnknownPublicCable(name)) => {
                let context = format!("unknown public cable '{name}'");
                Err(
                    anyhow::Error::new(fabric_graph::GraphError::CableNotFound(name))
                        .context(context),
                )
            }
            Err(error) => Err(error),
        };
    }
    failed.extend(
        cuts.edge_cuts()
            .map(|(path, edges)| (tracer.cell_path(path), edges.iter().copied().collect())),
    );
    let mut ends = Vec::new();
    for endpoint in [from, to] {
        match crate::term_trace::resolve_port(&graphs, endpoint) {
            Ok(port) => ends.push(port),
            Err(EndpointError::NamesDevice | EndpointError::NotFound) => {
                let part = if let Some((part, _)) = endpoint.rsplit_once('/') {
                    let held = model.ports_of(part)?;
                    if held.ports.iter().any(|port| port.path == endpoint) {
                        return Ok(false);
                    }
                    if let Some(hint) = super::ports::missing_port_hint(&held, dir, endpoint, part)
                    {
                        anyhow::bail!("{hint}");
                    }
                    part
                } else {
                    endpoint
                };
                let ports = tracer.ports_under(endpoint);
                if !ports.is_empty() {
                    anyhow::bail!(
                        "trace endpoint not found: '{endpoint}' names a device, not a port; trace a port path under it, for example {}",
                        ports.join(", ")
                    );
                }
                // A companion graph may still resolve aliases outside a known part's ports.
                if has_companion {
                    return Ok(false);
                }
                let hint = crate::ports::term_hint_of(model, part);
                return Err(unknown_endpoint(endpoint, part, &hint, from, to));
            }
        }
    }
    if !failed_terminals.is_empty() {
        let distances = Distances::new(&graphs);
        for (name, end) in [from, to].into_iter().zip(&ends) {
            let terminal = Terminal {
                path: end.path.clone(),
                vertex: end.vertex,
            };
            if let Some(failed) = distances
                .equivalents(&terminal)
                .into_iter()
                .find(|alias| failed_terminals.contains(alias))
            {
                let error = match vertex_order::vertex_index(&stored.model, &graphs, &failed, name)
                {
                    Some(index) => fabric_analysis::TraceError::EndpointFailed {
                        index,
                        path: name.to_owned(),
                    }
                    .into(),
                    None => anyhow::anyhow!("trace endpoint is failed: {name}"),
                };
                return Err(error)
                    .with_context(|| format!("failed to trace path from '{from}' to '{to}'"));
            }
        }
    }
    let ends_ref = [&ends[0], &ends[1]];
    let names = [from, to];
    let authored = crate::term_trace::direct_logical_link(&graphs, stored, ends_ref, names).map(
        |(owner, link)| {
            vec![crate::term_trace::LogicalTraceHop {
                from: from.to_owned(),
                to: to.to_owned(),
                owner,
                link: Some(link),
            }]
        },
    );
    let authored = if authored.is_some() {
        authored
    } else if let Some(path) =
        crate::term_trace::nvlink_switch_path(&graphs, stored, ends_ref, names)
            .filter(|path| path.survives_conductor_cut(&graphs, &failed_terminals))
    {
        match policy {
            Policy::Any => Some(path.hops),
            // One edge has no transit vertex, including when one end is the hub.
            Policy::ValleyFree if path.hops.len() == 1 => Some(path.hops),
            Policy::ValleyFree => {
                // A multi-hop route needs an eligible transit role in the star.
                // GraphIR names the ASIC only when a hop enters its crossbar.
                if let Some(switch) = path.unranked_owner {
                    let entered = path
                        .hops
                        .iter()
                        .any(|hop| hop.to.strip_suffix("#crossbar") == Some(switch.as_str()));
                    if entered {
                        let why = fabric_analysis::RoutingError::UntieredSwitch { switch };
                        anyhow::bail!("no valley-free path between '{from}' and '{to}': {why}");
                    }
                    anyhow::bail!("no valley-free path between '{from}' and '{to}'");
                }
                None
            }
        }
    } else {
        None
    };
    if let Some(hops) = authored {
        if let TraceOutput::Witness(result) = output {
            *result = Some(
                hops.into_iter()
                    .map(|hop| ForwardingStep {
                        source: hop.from,
                        target: hop.to,
                        owner: hop.owner,
                        kind: if hop.link.is_some() {
                            "link"
                        } else {
                            "forwarding"
                        },
                        identity: hop.link.unwrap_or_default(),
                        strand: None,
                        bidirectional: true,
                        segments: Vec::new(),
                    })
                    .collect(),
            );
            return Ok(true);
        }
        println!("Path trace: {from} -> {to}");
        println!("  Routing: {}", routing_label(routing));
        if !fail_cables.is_empty() {
            println!("  Excluding failed cables: {}", fail_cables.join(", "));
        }
        println!(
            "  Logical hops: {} (0 cable segments, {} internal hops)",
            hops.len(),
            hops.len()
        );
        println!("  Cable length: 0 m");
        println!();
        if verbose {
            println!("Segments:");
            let prefix = common_prefix(
                hops.iter()
                    .flat_map(|hop| [hop.from.as_str(), hop.to.as_str()]),
            );
            if !prefix.is_empty() {
                println!("  Paths are relative to {prefix}");
            }
            for (index, hop) in hops.iter().enumerate() {
                let a = hop.from.strip_prefix(&prefix).unwrap_or(&hop.from);
                let b = hop.to.strip_prefix(&prefix).unwrap_or(&hop.to);
                print_internal_trace_line(index + 1, a, b, &hop.relation_label());
            }
        } else {
            println!("Segments (cables and conductors; --verbose adds the attachment and internal hops):");
        }
        return Ok(true);
    }
    let cells: Vec<Vec<u32>> = ends.iter().map(|e| tracer.cell_path(&e.path)).collect();
    let (source, target) = (
        (&cells[0][..], ends[0].vertex),
        (&cells[1][..], ends[1].vertex),
    );
    let physical = policy == Policy::Any
        && failed.is_empty()
        && graphs
            .edge_attrs
            .iter()
            .any(|edges| edges.values().any(|edge| edge.relation.is_some()));
    let healthy_any = policy == Policy::Any && failed.is_empty();
    let nearby =
        |radius| crate::term_trace::nearby_endpoint_route(&graphs, &ends[0], &ends[1], radius);
    // An endpoint is two hops from its leaf crossbar and five from a spine crossbar.
    // Try the common leaf first, then rule out disjoint fabrics before opening the spine.
    let leaf_route = healthy_any.then(|| nearby(2)).flatten();
    // Removing edges cannot make endpoints in distinct healthy components
    // reachable. Validate the requested failures above before using the proof.
    if leaf_route.is_none()
        && policy == Policy::Any
        && crate::term_trace::endpoints_are_disconnected(&graphs, stored, &ends[0], &ends[1])
    {
        fabric_model::stage_timing::mark("trace_disconnected_components");
        if matches!(output, TraceOutput::Witness(_)) {
            return Ok(true);
        }
        return Err(anyhow::anyhow!("no path between {from} and {to}"))
            .with_context(|| format!("failed to trace path from '{from}' to '{to}'"));
    }
    let nearby_route = leaf_route.or_else(|| healthy_any.then(|| nearby(5)).flatten());
    if nearby_route.is_some() {
        fabric_model::stage_timing::mark("trace_nearby_route");
    }
    let isolated_by_cut = if named_cables.is_empty() {
        false
    } else {
        let live = Distances::with_failures(&graphs, &cuts);
        let endpoint = |index: usize| {
            live.owned(Terminal {
                path: ends[index].path.clone(),
                vertex: ends[index].vertex,
            })
        };
        match (endpoint(0), endpoint(1)) {
            (Some(a), Some(b)) if a != b => {
                [&a, &b].iter().any(|end| live.incidents(end).is_empty())
            }
            _ => false,
        }
    };
    let nearby_route = nearby_route.or_else(|| {
        // The nearby proof includes authored logical links when choosing the minimum path.
        // A selected hop with no exact physical counterpart falls back to the general search.
        let uncut_switch_port = policy == Policy::Any
            && failed.is_empty()
            && ends
                .iter()
                .any(|end| crate::term_trace::ordinary_switch_port(&graphs, end));
        if !isolated_by_cut
            && named_cables.len() == fail_cables.len()
            && (policy == Policy::ValleyFree || !named_cables.is_empty() || uncut_switch_port)
        {
            let route = crate::term_trace::canonical_nearby_route(
                &graphs,
                stored,
                names,
                policy,
                &named_cables,
                &cuts,
            );
            if route.is_some() {
                fabric_model::stage_timing::mark(match policy {
                    Policy::Any if named_cables.is_empty() => "trace_nearby_switch_port",
                    Policy::Any => "trace_nearby_any_cut",
                    Policy::ValleyFree => "trace_nearby_valley_route",
                });
            }
            route
        } else {
            None
        }
    });
    let intact_valley_witness = isolated_by_cut
        && policy == Policy::ValleyFree
        && crate::term_trace::nearby_valley_free_witness(&graphs, &ends[0], &ends[1]);
    // A complete disconnected Any component also rules out ValleyFree and
    // any untiered forwarding witness, including for a model with a companion.
    // Keep the near-path and cut witnesses ahead of the broader fold for queries
    // they already answer.
    if policy == Policy::ValleyFree
        && nearby_route.is_none()
        && !intact_valley_witness
        && crate::term_trace::endpoints_are_disconnected(&graphs, stored, &ends[0], &ends[1])
    {
        fabric_model::stage_timing::mark("trace_disconnected_components");
        anyhow::bail!("no valley-free path between '{from}' and '{to}'");
    }
    let route = if isolated_by_cut {
        fabric_model::stage_timing::mark("trace_cut_endpoint_isolated");
        None
    } else {
        nearby_route
            .or_else(|| tracer.route_detail(source, target, &failed))
            .or_else(|| {
                physical
                    .then(|| crate::term_trace::physical_route(&graphs, &ends[0], &ends[1]))
                    .flatten()
            })
    };
    let Some(hops) = route else {
        if intact_valley_witness {
            fabric_model::stage_timing::mark("trace_cut_intact_valley_witness");
        }
        if !failed.is_empty()
            && (intact_valley_witness
                || (policy == Policy::Any && nearby(2).or_else(|| nearby(5)).is_some())
                || tracer.route_detail(source, target, &[]).is_some())
        {
            anyhow::bail!(
                "{}",
                match routing {
                    fabric_analysis::RoutingPolicy::Any => format!(
                        "every path between '{from}' and '{to}' uses a failed cable (failed: {})",
                        fail_cables.join(", ")
                    ),
                    fabric_analysis::RoutingPolicy::ValleyFree => format!(
                        "no valley-free path between '{from}' and '{to}' avoids the failed cables (failed: {})",
                        fail_cables.join(", ")
                    ),
                }
            );
        }
        if let Some(classes) = route_classes.as_mut() {
            let [a, b] = [0, 1].map(|index| Terminal {
                path: ends[index].path.clone(),
                vertex: ends[index].vertex,
            });
            let ranked = classes.has_ranked_forwarding();
            let has_chains = stored.graph.row_count("tg_chain") != 0;
            // A cut cannot create a qualifying path. Prove the physical
            // topology includes all incidence reachable from these endpoints.
            let switch_owns_part = |part: &str| model.records().switch_owns_part(part).ok();
            let model = &stored.model;
            let physical_complete = crate::term_trace::physical_route_scope_complete(
                &graphs, model, has_chains, &ends[0], &ends[1],
            );
            let proved_denial = has_companion
                && physical_complete
                && classes.bounded_valley_reaches(&a, &b) == Some(false);
            if (proved_denial || !has_companion) && ranked {
                anyhow::bail!("no valley-free path between '{from}' and '{to}'");
            }
            if !proved_denial
                && (has_companion
                    || !classes
                        .valley_free_paths(&a, &b, 0)
                        .is_ok_and(|paths| paths.complete && paths.paths.is_empty()))
            {
                return Ok(false);
            }
            let ends = ((&a, from), (&b, to));
            let ordered = if physical_complete {
                classes.unranked_forwarder_on_shortest_path(model, ends.0, ends.1, switch_owns_part)
            } else {
                classes.nearby_unranked_forwarder(model, ends.0, ends.1, switch_owns_part)
            };
            let explanation = if ordered.is_none() && !has_companion {
                classes.unranked_forwarder_on_unique_path((&a, from), (&b, to), switch_owns_part)
            } else {
                ordered
            };
            if has_companion && explanation.is_none() {
                return Ok(false);
            }
            let why = explanation
                .map(|switch| {
                    format!(
                        ": {}",
                        fabric_analysis::RoutingError::UntieredSwitch { switch }
                    )
                })
                .unwrap_or_default();
            anyhow::bail!("no valley-free path between '{from}' and '{to}'{why}");
        }
        if matches!(output, TraceOutput::Witness(_)) {
            return Ok(true);
        }
        if !has_companion && graphs.has_directed_edges() {
            anyhow::bail!("no path between '{from}' and '{to}'");
        }
        return Ok(false);
    };
    use fabric_engine::term_graph::local_graph::Relation;
    let attrs = |hop: &crate::term_trace::Hop| graphs.edge_attrs[hop.term].get(&hop.edge);
    let scoped = |scope: &str, name: &str| {
        if scope.is_empty() {
            name.to_owned()
        } else {
            format!("{scope}/{name}")
        }
    };
    let mut evidence =
        fabric_engine::term_graph::trace_evidence::TraceEvidence::new(&graphs, &stored.model);
    let cables = hops
        .iter()
        .map(|hop| {
            let Some(cable) =
                evidence.cable((hop.term, hop.edge), &hop.scope, &hop.from, &hop.to)?
            else {
                return Ok(None);
            };
            let label = public_trace_cable_label(&cable.segments).with_context(|| {
                format!(
                    "trace edge '{}' has no exact operator-facing cable identity",
                    hop.edge
                )
            })?;
            Ok(Some((label, cable)))
        })
        .collect::<Result<Vec<_>>>()?;
    if let Some((hop, _)) = hops
        .iter()
        .zip(&cables)
        .find(|(hop, cable)| hop.cable && cable.is_none())
    {
        if has_companion {
            return Ok(false);
        }
        anyhow::bail!(
            "the sealed link from '{}' to '{}' has no exact physical segment witness",
            hop.from,
            hop.to
        );
    }
    if has_companion
        && cables
            .iter()
            .flatten()
            .any(|(_, cable)| cable.status.is_none())
    {
        return Ok(false);
    }
    let conductor_of = |hop: &crate::term_trace::Hop| {
        let a = attrs(hop)?;
        if a.relation != Some(Relation::Forwarding) {
            return None;
        }
        let owner = a.owner.as_deref()?;
        let conductor = graphs.conductors[hop.term].get(owner)?;
        Some((scoped(&hop.scope, owner), conductor))
    };
    if let TraceOutput::Witness(result) = output {
        *result = Some(
            hops.iter()
                .zip(cables)
                .map(|(hop, cable)| {
                    let facts = attrs(hop);
                    let owner = facts
                        .and_then(|a| a.owner.as_deref())
                        .filter(|path| !path.is_empty())
                        .map_or_else(|| hop.scope.clone(), |path| scoped(&hop.scope, path));
                    let identity = facts
                        .and_then(|a| a.link_identity.as_deref())
                        .map(|id| scoped(&owner, id))
                        .unwrap_or_default();
                    let (kind, owner, strand, segments) = match cable {
                        Some((_, c)) => ("cable", c.segments[0].clone(), c.strand, c.segments),
                        None => match conductor_of(hop) {
                            Some((path, _)) => ("conductor", path, None, Vec::new()),
                            None => (
                                if identity.is_empty() {
                                    "forwarding"
                                } else {
                                    "link"
                                },
                                owner,
                                None,
                                Vec::new(),
                            ),
                        },
                    };
                    ForwardingStep {
                        source: hop.from.clone(),
                        target: hop.to.clone(),
                        owner,
                        kind,
                        identity,
                        strand,
                        segments,
                        bidirectional: facts.is_none_or(|a| a.flow == Default::default()),
                    }
                })
                .collect(),
        );
        return Ok(true);
    }
    println!("Path trace: {from} -> {to}");
    println!("  Routing: {}", routing_label(routing));
    if !fail_cables.is_empty() {
        println!("  Excluding failed cables: {}", fail_cables.join(", "));
    }
    let cable_segments = hops.iter().filter(|hop| hop.cable).count();
    println!(
        "  Logical hops: {} ({} cable segments, {} internal hops)",
        hops.len(),
        cable_segments,
        hops.len() - cable_segments
    );
    let lengths = || cables.iter().flatten().map(|(_, cable)| cable.length_nm);
    match lengths().sum::<Option<u64>>() {
        Some(0) => println!("  Cable length: 0 m"),
        Some(length) => println!("  Cable length: {}", fabric_model::Length::from_nm(length)),
        None => println!("  Cable length: unknown (a cable segment's length is unknown)"),
    }
    if hops.is_empty() {
        println!("  Source and target are the same endpoint.");
        return Ok(true);
    }
    let mut shown = Vec::new();
    let mut at = 0;
    while let Some(hop) = hops.get(at) {
        let mut end = at;
        if let Some((owner, conductor)) = conductor_of(hop) {
            while hops
                .get(end + 1)
                .and_then(conductor_of)
                .is_some_and(|(name, _)| name == owner)
            {
                end += 1;
            }
            shown.push((at, end, Some((owner, conductor))));
        } else if hop.cable || verbose {
            shown.push((at, end, None));
        }
        at = end + 1;
    }
    let conductor_lengths = || {
        shown
            .iter()
            .filter_map(|(_, _, conductor)| conductor.as_ref().map(|(_, facts)| facts.length_nm))
    };
    if conductor_lengths().next().is_some() {
        println!(
            "  {}",
            conductor_lengths_total(lengths().chain(conductor_lengths()))
        );
    }
    let prefix = common_prefix(shown.iter().flat_map(|(first, last, conductor)| {
        [hops[*first].from.as_str(), hops[*last].to.as_str()]
            .into_iter()
            .chain(conductor.as_ref().map(|(owner, _)| owner.as_str()))
    }));
    println!();
    if verbose {
        println!("Segments:");
    } else {
        println!(
            "Segments (cables and conductors; --verbose adds the attachment and internal hops):"
        );
    }
    if !prefix.is_empty() {
        println!("  Paths are relative to {prefix}");
    }
    let relative = |path: &str| {
        path.strip_prefix(prefix.as_str())
            .unwrap_or(path)
            .to_owned()
    };
    for (line, (first, last, conductor)) in shown.iter().enumerate() {
        let hop = &hops[*first];
        if let Some((owner, conductor)) = conductor {
            println!(
                "  {:>2}. {} -> {}  conductor={} medium={} length={}",
                line + 1,
                relative(&hop.from),
                relative(&hops[*last].to),
                relative(owner),
                conductor.medium,
                length_text(conductor.length_nm, conductor.length_unknown.as_deref()),
            );
            continue;
        }
        if !hop.cable {
            let attrs = attrs(hop);
            let own_forwarding = graphs.is_own_forwarding(hop.term, hop.edge);
            let relation = match attrs.and_then(|a| a.relation) {
                Some(Relation::Forwarding) => "internal-forwarding",
                Some(Relation::InternalLink) => "internal-link",
                Some(Relation::Conductor) => "conductor",
                None if own_forwarding => "internal-forwarding",
                None => "attachment",
            };
            print!(
                "  {:>2}. {} -> {}  relation={relation}",
                line + 1,
                relative(&hop.from),
                relative(&hop.to),
            );
            if let Some(owner) = attrs.and_then(|a| a.owner.as_deref()) {
                let owner = if owner.is_empty() {
                    hop.scope.clone()
                } else {
                    scoped(&hop.scope, owner)
                };
                print!(" owner={owner}");
                if let Some(link) = attrs.and_then(|a| a.link_identity.as_deref()) {
                    print!(" link={}", scoped(&owner, link));
                }
            } else if own_forwarding {
                print!(" owner={}", hop.scope);
            }
            println!();
            continue;
        }
        let (cable, a) = cables[*first]
            .as_ref()
            .expect("a cable hop has a checked label");
        let strand = a
            .strand
            .map_or_else(|| "unknown".to_owned(), |strand| strand.to_string());
        let medium = match a.medium {
            fabric_engine::term_graph::local_graph::Medium::Fiber => "fiber",
            fabric_engine::term_graph::local_graph::Medium::Copper => "copper",
            fabric_engine::term_graph::local_graph::Medium::Unknown => "unknown",
        };
        println!(
            "  {:>2}. {} -> {}  cable={} medium={} strand={} length={} status={}",
            line + 1,
            relative(&hop.from),
            relative(&hop.to),
            cable,
            medium,
            strand,
            length_text(a.length_nm, a.unknown_reason.as_deref()),
            a.status.as_deref().unwrap_or("unknown"),
        );
    }
    Ok(true)
}
