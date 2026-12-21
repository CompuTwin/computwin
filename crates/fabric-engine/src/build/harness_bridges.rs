//! Contracted cable units for harnesses. A route is identified by its physical segment set.
//! One harness can have several logical lanes and join more than one pair of switching sites.
use super::constraints::Whole;
use super::domains::{DomainSet, Domains};
use super::flat_order::{FlatVertexKey, Seq, VertexOrder};
use super::graph_bridges::{paths_from_site, pin_site, site_of, NamedBridge};
use super::hop_runs::composite_of;
use super::paths::shared_closed_flat;
use super::skeleton::{site_path, Component, SkeletonAll};
use super::wiring::{render_chain, render_terminal, terms_along, CableMap, Locator, Pinned};
use super::BuildCx;
use anyhow::{Context, Result};
use fabric_analysis::cable_cuts::{cable_bridges, CableBridgeKind, CableGraph};
use fabric_model::internal_graph::component_path;
use std::collections::{BTreeMap, BTreeSet};

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Node {
    Hub(u32),
    Port(String),
    Link(u32, u32, usize),
    Terminal(String),
}

#[derive(Default)]
struct Incidence {
    nodes: BTreeMap<Node, usize>,
    switching: Vec<bool>,
    members: BTreeMap<usize, u32>,
    units: Vec<(String, Vec<usize>)>,
}

impl Incidence {
    fn node(&mut self, node: Node, switching: bool) -> usize {
        *self.nodes.entry(node).or_insert_with(|| {
            let index = self.switching.len();
            self.switching.push(switching);
            index
        })
    }

    fn pair(&mut self, name: String, a: usize, b: usize) {
        self.units.push((name, vec![a, b]));
    }
}

pub(super) struct Bridges {
    pub(super) fabric: Vec<NamedBridge>,
    pub(super) attachments: Vec<String>,
    pub(super) shared_segments: usize,
}

fn terminal_node(
    cx: &BuildCx<'_>,
    order: &VertexOrder,
    domains: &DomainSet,
    components: &[Component],
    incidence: &mut Incidence,
    end: &Pinned,
) -> Result<(String, usize)> {
    let root = cx.ids().root();
    let terms = terms_along(cx, root, &end.chain);
    let term = *terms.last().expect("a routed terminal belongs to a term");
    let device = order
        .device(term)
        .context("a harness route ends outside a switching or compute device")?;
    let path = render_terminal(cx, root, end)?;
    let terminal = path
        .rsplit_once('/')
        .map_or(path.as_str(), |(_, tail)| tail);
    if device.seq == Seq::Switch {
        let site = pin_site(cx, end)?
            .with_context(|| format!("switch terminal {path} has no hub site"))?;
        let node = if device.composite {
            incidence.node(Node::Port(path.clone()), true)
        } else {
            incidence.node(Node::Hub(site), true)
        };
        return Ok((path, node));
    }
    let node = incidence.node(Node::Terminal(path.clone()), false);
    if domains.is_empty() {
        if device
            .slots
            .get(terminal)
            .is_some_and(|&slot| slot < device.ports)
        {
            incidence.members.insert(node, 0);
        }
    } else {
        #[cfg(test)]
        MEMBER_CANDIDATES.with(|count| count.set(count.get() + domains.classes.len()));
        for member in domains.locate(cx, &path)? {
            let key = domains.instance_key(cx, member.class, member.instance);
            // SkeletonAll supplies every physical component in claim-key
            // order. Its actual cut index belongs to this same domain key.
            let component = components
                .binary_search_by(|component| component.key.cmp(&key))
                .ok()
                .and_then(|index| components.get(index))
                .with_context(|| format!("harness terminal {path} names unknown domain {key}"))?;
            let domain = u32::try_from(component.domain)?;
            anyhow::ensure!(
                incidence
                    .members
                    .insert(node, domain)
                    .is_none_or(|previous| previous == domain),
                "terminal {path} belongs to more than one reachability domain"
            );
        }
    }
    Ok((path, node))
}

fn chip_units(
    cx: &BuildCx<'_>,
    device: &str,
    locator: &Locator<'_, '_>,
    graph: &mut Incidence,
) -> Result<()> {
    let root = cx.ids().root();
    let part = locator.locate(device)?;
    let terms = terms_along(cx, root, &part);
    let term = *terms.last().expect("a hub site belongs to a term");
    let Some(composite) = composite_of(cx, term)? else {
        return Ok(());
    };
    let base = site_of(cx, &part)?;
    for (terminal, label) in &composite.port_links {
        let port = graph.node(Node::Port(component_path(device, terminal)), true);
        let chip = graph.node(
            Node::Hub(base + composite.chip_site(device, terminal)?),
            true,
        );
        graph.pair(component_path(device, label), port, chip);
    }
    for (&(first, second), labels) in &composite.link_attachments {
        let lo = base + first;
        let hi = base + second;
        let a = graph.node(Node::Hub(lo), true);
        let b = graph.node(Node::Hub(hi), true);
        for (number, pair) in labels.chunks_exact(2).enumerate() {
            let link = graph.node(Node::Link(lo, hi, number), false);
            graph.pair(component_path(device, &pair[0]), a, link);
            graph.pair(component_path(device, &pair[1]), link, b);
        }
    }
    Ok(())
}

/// For a design with harnesses, compose incidence over physical cable identities and owned chip
/// links. Check that every closed lane was represented before reporting any bridge.
pub(super) fn for_design(cx: &BuildCx<'_>) -> Result<Option<Result<Bridges, String>>> {
    let mut has_harness = false;
    for term in cx.ids().keys() {
        if cx
            .get::<CableMap>(term)?
            .as_ref()
            .as_ref()
            .is_some_and(|map| map.harness)
        {
            has_harness = true;
            break;
        }
    }
    if !has_harness {
        return Ok(None);
    }
    Ok(Some(contract(cx).map_err(|error| format!("{error:#}"))))
}

fn contract(cx: &BuildCx<'_>) -> Result<Bridges> {
    let root = cx.ids().root();
    let skeleton = cx.get::<SkeletonAll>(Whole)?;
    anyhow::ensure!(
        skeleton.unsupported.is_none(),
        "the cable-unit skeleton is uncomposed: {:?}",
        skeleton.unsupported
    );
    for component in &skeleton.components {
        if let Some(reason) = &component.unsupported {
            anyhow::bail!(
                "the cable-unit skeleton for {} is uncomposed: {reason}",
                component.key
            );
        }
    }
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let domains = cx.get::<Domains>(Whole)?;
    let domain_count = domains.classes.iter().try_fold(0usize, |count, class| {
        count
            .checked_add(usize::try_from(class.count)?)
            .context("the harness domain population overflows")
    })?;
    let locator = Locator::new(cx);
    let sites: BTreeSet<_> = skeleton
        .components
        .iter()
        .flat_map(|c| c.hubs.iter().copied())
        .collect();
    let mut incidence = Incidence::default();
    let mut devices = BTreeSet::new();
    let mut routes = BTreeMap::<Vec<String>, BTreeSet<usize>>::new();
    let mut lanes = BTreeSet::new();
    for site in sites {
        let device = site_path(cx, u64::from(site))?;
        if devices.insert(device.clone()) {
            chip_units(cx, &device, &locator, &mut incidence)?;
        }
        for path in paths_from_site(cx, &locator, site)? {
            let (start_name, a) = terminal_node(
                cx,
                &order,
                &domains,
                &skeleton.components,
                &mut incidence,
                &path.start,
            )?;
            let (end_name, b) = terminal_node(
                cx,
                &order,
                &domains,
                &skeleton.components,
                &mut incidence,
                &path.end,
            )?;
            let mut segments: Vec<_> = path
                .cables()
                .map(|cable| render_chain(cx, root, cable))
                .collect();
            anyhow::ensure!(!segments.is_empty(), "a closed lane has no physical cable");
            segments.sort_unstable();
            let terminals = if start_name <= end_name {
                (start_name, end_name)
            } else {
                (end_name, start_name)
            };
            lanes.insert((segments.clone(), terminals));
            routes.entry(segments).or_default().extend([a, b]);
        }
    }
    let closed: u128 = shared_closed_flat(cx)?.values().sum();
    anyhow::ensure!(
        lanes.len() as u128 == closed,
        "the harness cable units account for {} of {closed} closed lanes",
        lanes.len()
    );
    let mut used = BTreeMap::<String, usize>::new();
    for (segments, nodes) in routes {
        let label = segments.join(" -> ");
        for segment in segments {
            *used.entry(segment).or_default() += 1;
        }
        incidence.units.push((label, nodes.into_iter().collect()));
    }
    let shared_segments = used.values().filter(|&&n| n > 1).count();
    let graph = CableGraph::from_contracted(
        incidence.switching,
        incidence.units,
        incidence.members.into_iter().collect(),
        domain_count.max(1),
        shared_segments,
    );
    let mut fabric = Vec::new();
    let mut attachments = Vec::new();
    for bridge in cable_bridges(&graph) {
        match bridge.kind {
            CableBridgeKind::Fabric => fabric.push(NamedBridge {
                label: bridge.label,
                by_domain: bridge
                    .lost_pairs_by_domain
                    .into_iter()
                    .map(|(domain, pairs)| (domain as usize, u128::from(pairs)))
                    .collect(),
            }),
            CableBridgeKind::EndpointAttachment => attachments.push(bridge.label),
        }
    }
    Ok(Bridges {
        fabric,
        attachments,
        shared_segments: graph.shared_segment_count(),
    })
}

#[cfg(test)]
thread_local! {
    static MEMBER_CANDIDATES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_harness_domains_are_resolved_by_class_for_each_routed_terminal() {
        use crate::{build::scoped, verilog};
        use fabric_verilog::{elaborate::Elaborator, project::Project};
        use std::{fs, path::Path};

        let donor = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/cable-harness");
        for copies in [3, 12] {
            let dir = tempfile::tempdir().unwrap();
            let base = dir.path();
            fs::copy(donor.join("devices.json"), base.join("devices.json")).unwrap();
            let mut manifest: serde_json::Value =
                serde_json::from_slice(&fs::read(donor.join("design.json")).unwrap()).unwrap();
            manifest["constraints"] = serde_json::json!(["constraints.tcl"]);
            let input = base.join("design.json");
            fs::write(&input, manifest.to_string()).unwrap();
            let hdl = fs::read_to_string(donor.join("design.v"))
                .unwrap()
                .replace("module design;", "module unit;");
            fs::write(
                base.join("design.v"),
                format!(
                    "{hdl}
module design; genvar i; for (i=0; i<{copies}; i=i+1) begin : banks unit cell(); end endmodule
"
                ),
            )
            .unwrap();
            fs::write(
                base.join("constraints.tcl"),
                r#"current_block unit {
    create_network_domain clients
    set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^hosts\[[0-3]\]/server/uplink$}] [get_domains clients]
}"#,
            )
            .unwrap();
            let project = Project::load(&input).unwrap();
            let (registry, _) = verilog::read_specifications(&project).unwrap();
            let mut elaborator = Elaborator::default();
            elaborator.omit_index_copies = true;
            let blocks = elaborator
                .elaborate_blocks(&project, &Default::default())
                .unwrap();
            let constraints = scoped::evaluate(&project, &blocks).unwrap();
            let cx = BuildCx::new(&blocks, &registry)
                .unwrap()
                .with_scoped(&constraints);
            let model = crate::build::term_lower(&cx).unwrap();
            let expanded = crate::build::expand::expand_derived(&model, &cx).unwrap();
            let scope = crate::native_reachability_scope_contract(&expanded).unwrap();
            let (graph, _graph_dir) =
                fabric_verify::generators::build_graph_from_def_with_scope(&expanded, scope)
                    .unwrap();
            use fabric_validate::{GraphCheck, GraphContext};
            let want = fabric_validate::graph::NoBridges.check(&GraphContext { graph: &graph });
            let parts = crate::build::unit_graph::unit_parts(&cx, &model)
                .unwrap()
                .unwrap();
            MEMBER_CANDIDATES.with(|visited| visited.set(0));
            let row = crate::build::design_rows::bridges_row_of(&cx, &model, &parts)
                .unwrap()
                .unwrap();
            let row = fabric_validate::graph::word_no_bridges(&row);
            assert_eq!(row.message, want.message);
            assert_eq!(row.details, want.details);
            assert_eq!((row.severity, row.passed), (want.severity, want.passed));
            let candidates = MEMBER_CANDIDATES.with(|visited| visited.get());
            eprintln!("HARNESS-MEMBERS copies={copies} candidates={candidates}");
            assert_eq!(candidates, copies * 4);
        }
    }
}
