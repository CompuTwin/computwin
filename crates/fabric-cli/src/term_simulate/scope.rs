use super::{connection_cuts, vertex::Selector, Addr, CutOutput, Distances, LocalGraphs};
use super::{Result, RouteFailures, RoutingPolicy, StoredModel, Target, Terminal};
use anyhow::Context;
use fabric_engine::term_graph::physical_hops::{ScopeWiring, UnknownPublicCable};
use std::collections::BTreeSet;

/// The companion graph owns its own hierarchy. SQLite supplies only panel names
/// and the cables physically mated to faces in the requested scope.
pub(crate) struct HistoricalPanels {
    records: fabric_engine::scoped_records::ScopedRecords,
    names: Vec<String>,
}

impl HistoricalPanels {
    pub(crate) fn new(stored: std::sync::Arc<StoredModel>) -> Result<Self> {
        let records = fabric_engine::scoped_records::ScopedRecords::new(stored)?;
        Ok(Self {
            names: Self::names(&records)?,
            records,
        })
    }

    pub(crate) fn names(
        records: &fabric_engine::scoped_records::ScopedRecords,
    ) -> Result<Vec<String>> {
        use fabric_model::normalized::Table;
        use fabric_reconcile::term_runs::PlacementIndex;
        let index = PlacementIndex::new(records.model());
        let families: BTreeSet<_> = records
            .model()
            .rows
            .keys()
            .filter(|key| key.table == Table::Panels)
            .map(|key| index.base(key.term))
            .collect();
        let mut names = BTreeSet::new();
        for family in families {
            for rank in 0..index.total(family) {
                let chain = index
                    .unrank(rank, family)
                    .context("invalid panel owner rank")?;
                let address = index.names_of(&chain).join("/");
                names.extend(records.panel_ids_at(&records.placement(&address)?)?);
            }
        }
        Ok(names.into_iter().collect())
    }

    pub(crate) fn fail_scope(
        &self,
        graph: &fabric_graph::FabricGraph,
        path: &str,
    ) -> Result<fabric_graph::scope_failure::ScopeFailure> {
        self.records.historical_scope(graph, &self.names, path)
    }
}

pub(super) struct Unit<'a> {
    pub name: &'a str,
    pub devices: usize,
    pub passive_parts: usize,
    pub cables: usize,
}

pub(super) fn select<'a>(
    graphs: &LocalGraphs,
    stored: &StoredModel,
    scopes: &'a [String],
    routing: RoutingPolicy,
) -> Result<(Vec<Addr>, Option<RouteFailures>, CutOutput<'a>)> {
    let names: Vec<_> = scopes
        .iter()
        .map(|name| name.trim_end_matches('/'))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(str::to_owned)
        .collect();
    match connection_cuts(graphs, &stored.model, &names) {
        Ok((cuts, failures)) => {
            let edges = connection_edge_count(graphs, stored, &cuts)?;
            return Ok((
                cuts,
                Some(failures),
                CutOutput::Scopes {
                    units: scopes
                        .iter()
                        .map(|name| Unit {
                            name,
                            devices: 0,
                            passive_parts: 0,
                            cables: 1,
                        })
                        .collect(),
                    cable_count: names.len(),
                    edges,
                    failed_parts: Vec::new(),
                },
            ));
        }
        Err(error) if error.is::<UnknownPublicCable>() => {}
        Err(error) => return Err(error),
    }

    // A saved internal switch has its existing chip-removal semantics.
    if routing == RoutingPolicy::Any {
        let special = scopes
            .iter()
            .map(|name| graphs.resolve_internal_switch(name));
        if let Some(chips) = special.collect::<Option<Vec<_>>>() {
            let cuts = chips
                .into_iter()
                .flat_map(|(path, _, vertices)| {
                    vertices.iter().map(move |&vertex| Addr {
                        path: path.clone(),
                        target: Target::Vertex(vertex),
                    })
                })
                .collect();
            return Ok((cuts, None, CutOutput::Switches(scopes)));
        }
    }

    let selector = Selector::new(graphs, &stored.model)?;
    let topology = Distances::new(graphs);
    let mut all_cables = BTreeSet::new();
    let mut failed_vertices = BTreeSet::new();
    let mut units = Vec::with_capacity(scopes.len());
    for requested in scopes {
        let name = requested.trim_end_matches('/');
        let ScopeWiring {
            placements,
            mut cables,
            passive_parts,
        } = ScopeWiring::read(graphs, &stored.model, name)?;
        let mut owners = BTreeSet::new();
        for cut in selector.scope_cuts(name, &placements) {
            let Target::Vertex(vertex) = cut.target else {
                unreachable!()
            };
            let terminal = topology
                .owned(Terminal {
                    path: cut.path,
                    vertex,
                })
                .context("scope selects a vertex without a physical owner")?;
            let path = topology
                .name(&terminal)
                .context("scope selects an unnamed vertex")?;
            let owner = selector
                .scope_owner(topology.term_at(&terminal.path), &terminal, &path)
                .with_context(|| {
                    format!("scope '{requested}' has no stored owner for vertex '{path}'")
                })?;
            if graphs.resolve_conductor(&owner).is_some() {
                cables.insert(owner);
            } else {
                owners.insert(owner);
            }
            failed_vertices.insert(terminal);
        }
        // Older sealed cable bodies can carry their public name without a placed cell.
        if owners.is_empty() && cables.is_empty() && passive_parts == 0 {
            match connection_cuts(graphs, &stored.model, &[name.to_owned()]) {
                Ok(_) => {
                    cables.insert(name.to_owned());
                }
                Err(error) if error.is::<UnknownPublicCable>() => {
                    return Err(anyhow::anyhow!(
                        "cannot fail scope '{requested}': {}",
                        ScopeWiring::not_found(graphs, name)
                    ));
                }
                Err(error) => return Err(error),
            }
        }
        units.push(Unit {
            name: requested,
            devices: owners.len(),
            passive_parts,
            cables: cables.len(),
        });
        all_cables.extend(cables);
    }
    let cable_count = all_cables.len();
    let (mut cuts, mut failures) = connection_cuts(
        graphs,
        &stored.model,
        &all_cables.into_iter().collect::<Vec<_>>(),
    )?;
    let edges = connection_edge_count(graphs, stored, &cuts)?;
    for terminal in &failed_vertices {
        failures.remove_vertex(&topology, terminal);
        cuts.push(Addr {
            path: terminal.path.clone(),
            target: Target::Vertex(terminal.vertex),
        });
    }
    let failed_parts = selector.failed_parts(&failed_vertices);
    Ok((
        cuts,
        Some(failures),
        CutOutput::Scopes {
            units,
            cable_count,
            edges,
            failed_parts,
        },
    ))
}

/// A stored cable edge represents one connected lane. The displayed GraphIR count includes
/// each of its parallel strands, even when connectivity needs only a single edge.
fn connection_edge_count(
    graphs: &LocalGraphs,
    stored: &StoredModel,
    cuts: &[Addr],
) -> Result<u128> {
    let topology = Distances::new(graphs);
    let wires = fabric_engine::build::routes::PanelWires::new(&stored.model);
    let mut count = 0;
    for cut in cuts {
        let Target::Edge(edge) = cut.target else {
            continue;
        };
        let (a, b) = topology
            .edge_ends(&cut.path, edge)
            .context("scope cable has no stored endpoints")?;
        let from = topology
            .name(&a)
            .context("scope cable endpoint has no stored name")?;
        let to = topology
            .name(&b)
            .context("scope cable endpoint has no stored name")?;
        let lane = wires
            .closed_link_between(&from, &to)?
            .with_context(|| format!("scope cable has no stored lane from '{from}' to '{to}'"))?;
        count += u128::from(lane.strands);
    }
    Ok(count)
}
