//! The count and ordered fault sample for compute NICs without a connection.

use super::connectivity::{Engine, Summary, TermId, KIND_ENDPOINT};
use super::local_graph::{rows_for_nic_coverage, LocalGraphs, Path, Relation};
use crate::model_store::StoredModel;
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{absolutize_str, join, RowKey, Table, TermKey};
use fabric_model::PortDef;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

const NIC: (u8, u32) = (KIND_ENDPOINT, 0);
const ATTACHED: (u8, u32) = (4, 0);
const SELECTED: (u8, u32) = (5, 0);

/// E2 observes closed cable links and two-ended conductors. Terminal aliases
/// identify their actual port, while device forwarding contributes no incidence.
pub(crate) fn sample(stored: &StoredModel) -> Result<(usize, Vec<String>)> {
    let model = &stored.model;
    let mut rows = rows_for_nic_coverage(model, &stored.graph)?;
    for row in &mut rows {
        row.domains.clear();
    }
    let mut graph = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0))?;
    let nics = ordered_ports(stored, &graph)?;
    let mut terms = std::mem::take(&mut graph.terms);
    for (index, term) in terms.iter_mut().enumerate() {
        term.weights = nics[index]
            .iter()
            .map(|(vertex, _)| (*vertex, NIC.0, NIC.1, 1))
            .collect();
        term.weight_runs.clear();
        term.edges.retain(|&(a, b, id)| {
            if graph.is_alias_edge(index, id) {
                return true;
            }
            let conductor = graph.edge_attrs[index]
                .get(&id)
                .is_some_and(|attrs| attrs.relation == Some(Relation::Conductor));
            if graph.is_cable(index, id) || conductor {
                term.weights.extend([
                    (a, ATTACHED.0, ATTACHED.1, 1),
                    (b, ATTACHED.0, ATTACHED.1, 1),
                ]);
            }
            false
        });
        for edge in term.edge_runs.drain(..) {
            if edge.unit.is_some() {
                term.weight_runs
                    .extend(edge.incidence_weights(ATTACHED.0, ATTACHED.1, 1));
            }
        }
        for edge in term.ranked_edges.drain(..) {
            term.weight_runs
                .extend(edge.weights(ATTACHED.0, ATTACHED.1, 1));
        }
    }
    terms[graph.root].ports.clear();
    let mut engine = Engine::default();
    let missing = unattached(&engine.summarize(&terms, graph.root, &[]), NIC);
    let missing = usize::try_from(missing).context("unconnected NIC count exceeds usize")?;
    let wanted = missing.min(fabric_model::check_words::NIC_NAMES_LISTED);
    let mut names = Vec::with_capacity(wanted);
    let mut pending = BinaryHeap::from([Reverse((String::new(), Path::new(), graph.root))]);
    while names.len() < wanted {
        let Some(Reverse((name, path, term))) = pending.pop() else {
            break;
        };
        let selected = engine.probe_subtree_members(&terms, graph.root, &path, NIC, SELECTED);
        if unattached(&selected, SELECTED) == 0 {
            continue;
        }
        let probes: Vec<_> = nics[term]
            .iter()
            .map(|(vertex, _)| (path.as_slice(), *vertex))
            .collect();
        if !probes.is_empty() {
            let counts = engine.probe_components(&terms, graph.root, &[], &probes);
            names.extend(
                nics[term]
                    .iter()
                    .zip(counts)
                    .filter(|(_, counts)| !counts.contains_key(&ATTACHED))
                    .map(|((_, port), _)| join(&name, port))
                    .take(wanted - names.len()),
            );
        }
        for (cell, &child) in graph.cell_child[term].iter().enumerate() {
            let mut child_path = path.clone();
            child_path.push(graph.cell_at[term][cell]);
            pending.push(Reverse((
                join(&name, &graph.cell_names[term][cell]),
                child_path,
                child,
            )));
        }
    }
    ensure!(
        names.len() == wanted,
        "unconnected NIC fold found an incomplete sample"
    );
    Ok((missing, names))
}

fn unattached(summary: &Summary, members: (u8, u32)) -> u128 {
    summary
        .closed_by_counts
        .iter()
        .filter(|(counts, _)| !counts.contains_key(&ATTACHED))
        .map(|(counts, copies)| counts.get(&members).copied().unwrap_or_default() * copies)
        .sum()
}

/// The compute record's logical port order, located at the graph's own vertex.
/// A primitive device's compute record belongs to its parent term.
fn ordered_ports(stored: &StoredModel, graph: &LocalGraphs) -> Result<Vec<Vec<(u32, String)>>> {
    #[derive(serde::Deserialize)]
    struct ComputePorts {
        path: String,
        ports: Vec<PortDef>,
    }

    let model = &stored.model;
    let mut nics = vec![Vec::new(); graph.terms.len()];
    let compute_rows = |term| {
        model
            .rows
            .range(
                RowKey {
                    term,
                    table: Table::Computes,
                    key: String::new(),
                }..,
            )
            .take_while(move |(key, _)| key.term == term && key.table == Table::Computes)
            .map(|(_, row)| row)
    };
    for (&id, &term) in &graph.ids {
        let key = TermKey(u32::try_from(id)?);
        let rows_term = if compute_rows(key).next().is_some() {
            key
        } else {
            model.terms[&key].variant_of.unwrap_or(key)
        };
        for row in compute_rows(rows_term) {
            let compute: ComputePorts = serde_json::from_value(row.clone())?;
            let owner = absolutize_str(&compute.path, "");
            let owner = owner.trim_start_matches('/');
            let part: TermId = if owner.is_empty() {
                term
            } else {
                let child = graph.cell_names[term]
                    .iter()
                    .position(|name| name == owner)
                    .with_context(|| format!("compute {owner} names no cell of term {id}"))?;
                graph.cell_child[term][child]
            };
            let ports = compute
                .ports
                .iter()
                .map(|port| {
                    let name = port
                        .path
                        .rsplit('/')
                        .next()
                        .context("compute NIC has no name")?;
                    let vertex = graph.info[part]
                        .iter()
                        .position(|info| !info.proxy && info.pin_name.as_deref() == Some(name))
                        .with_context(|| {
                            format!("compute NIC {} has no terminal vertex", port.path)
                        })?;
                    Ok((u32::try_from(vertex)?, name.to_owned()))
                })
                .collect::<Result<Vec<_>>>()?;
            ensure!(
                nics[part].is_empty() || nics[part] == ports,
                "compute NIC order varies within one term"
            );
            nics[part] = ports;
        }
    }
    Ok(nics)
}
