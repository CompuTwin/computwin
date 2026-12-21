//! Boundary pins connected by forwarding inside an installed component.
use anyhow::{Context, Result};
use fabric_engine::term_graph::{
    local_graph::Relation,
    physical_hops::{Distances, Terminal},
    trace_evidence::TraceEvidence,
};
use std::collections::{BTreeSet, VecDeque};
use std::path::Path;

pub fn port_peers(input: &Path, owner: &str, source: &str) -> Result<()> {
    let boundary: BTreeSet<String> = serde_json::from_reader(std::io::stdin().lock())?;
    let dir =
        crate::cmd::term_model_input_dir(input)?.context("port query requires a sealed model")?;
    let (seal, stored) = crate::term_graph::load_model_pair(dir, "ports")?;
    let graphs = crate::term_trace::local_graphs(dir, &seal, &stored)?
        .context("the model has no forwarding topology")?;
    let at = crate::term_trace::resolve_port(&graphs, source)
        .map_err(|_| anyhow::anyhow!("unknown port {source}"))?;
    let topology = Distances::new(&graphs);
    let mut evidence = TraceEvidence::new(&graphs, &stored.model);
    let start = topology
        .owned(Terminal {
            path: at.path,
            vertex: at.vertex,
        })
        .context("unresolved port")?;
    let mut seen = BTreeSet::from([start.clone()]);
    let mut pending = VecDeque::from([start]);
    let mut reached = BTreeSet::new();
    let inside = |path: &str| {
        owner.is_empty()
            || path == owner
            || path
                .strip_prefix(owner)
                .is_some_and(|tail| tail.starts_with(['/', '#']))
    };
    while let Some(at) = pending.pop_front() {
        let from = topology.name(&at).context("unresolved port name")?;
        for hop in topology
            .complete_forwarding(&at, false)
            .context("incomplete physical adjacency")?
        {
            if seen.contains(&hop.terminal) {
                continue;
            }
            let to = topology
                .name(&hop.terminal)
                .context("unresolved adjacent port")?;
            if !inside(&to) && !boundary.contains(&to) {
                continue;
            }
            let term = topology.term_at(&hop.owner);
            let scope = graphs.name_of(&hop.owner);
            let contained = if graphs.is_cable(term, hop.edge) {
                evidence
                    .cable((term, hop.edge), &scope, &from, &to)?
                    .is_some_and(|c| {
                        !c.segments.is_empty() && c.segments.iter().all(|name| inside(name))
                    })
            } else {
                let attrs = graphs.edge_attrs[term].get(&hop.edge);
                let local = attrs.and_then(|a| a.owner.as_deref()).unwrap_or("");
                let path = match (scope.is_empty(), local.is_empty()) {
                    (true, _) => local.to_owned(),
                    (_, true) => scope,
                    _ => format!("{scope}/{local}"),
                };
                inside(&path)
                    || (attrs.and_then(|a| a.relation) == Some(Relation::InternalLink)
                        && to.strip_suffix("#net") == Some(owner))
            };
            if contained {
                if boundary.contains(&to) && to != source {
                    reached.insert(to);
                }
                seen.insert(hop.terminal.clone());
                pending.push_back(hop.terminal);
            }
        }
    }
    println!("{}", serde_json::to_string(&reached)?);
    Ok(())
}
