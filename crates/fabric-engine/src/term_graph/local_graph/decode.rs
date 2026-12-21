//! Stored term-graph and normalized-model row decoding.
use super::super::PackedRows;
use super::*;

/// The flag of a switch's vertices in `tg_vertex.flags`.
pub const SWITCHING: i64 = 4;

pub(super) fn int(v: &Val, what: &str) -> Result<i64> {
    match v {
        Val::Int(n) => Ok(*n),
        other => bail!("{what} is {other:?}, not an integer"),
    }
}

pub(super) fn text<'a>(v: &'a Val, what: &str) -> Result<&'a str> {
    match v {
        Val::Text(t) => Ok(t),
        other => bail!("{what} is {other:?}, not a text"),
    }
}

/// A cell path as stored: `""` for the term's own part, else cell indices joined by `/`.
pub(super) fn path_of(v: &Val, what: &str) -> Result<Vec<u32>> {
    let t = text(v, what)?;
    if t.is_empty() {
        return Ok(Vec::new());
    }
    t.split('/')
        .map(|c| {
            c.parse::<u32>()
                .map_err(|_| anyhow::anyhow!("{what} has the cell index '{c}'"))
        })
        .collect()
}

/// Read just the held domain member boxes before constructing local graphs.
pub fn stored_domain_rows(
    graph: &TermGraphs,
) -> impl Iterator<Item = Result<(i64, DomainRow)>> + '_ {
    graph.rows("tg_domain").iter().map(|r| {
        Ok((
            int(&r[0], "tg_domain.term")?,
            DomainRow {
                domain: int(&r[1], "tg_domain.domain")? as Domain,
                kind: int(&r[3], "tg_domain.kind")? as Kind,
                class: int(&r[4], "tg_domain.class")? as u32,
                first: path_of(&r[5], "tg_domain.path")?,
                last: path_of(&r[6], "tg_domain.last")?,
                pin: int(&r[7], "tg_domain.pin")? as u32,
                pin_last: int(&r[8], "tg_domain.pin_last")? as u32,
                weight: int(&r[9], "tg_domain.weight")? as u64,
                protocol: text(&r[10], "tg_domain.protocol")?.to_owned(),
            },
        ))
    })
}

/// Read the stored graph tables into the rows the adapter takes. `terms` lists each term and its
/// cells as `(name, child term)` in cell order (`Model::cells_of`). The tables read are
/// `tg_vertex`, the forwarding rows of `tg_edge`, `tg_name` (kind `link` or `conductor`: a closed
/// link's public name, the link key as target; a `conductor` is passive), `tg_chain` and
/// `tg_domain`; a table that is absent reads as empty.
pub fn rows_from_graph(
    graph: &TermGraphs,
    terms: &[(i64, Vec<(String, i64)>)],
) -> Result<Vec<TermRows>> {
    rows_from_graph_with_variants(graph, terms, &BTreeMap::new(), &|_, comps| {
        comps
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join("/")
    })
}

/// The refusal of a design lowered from connectors: the flat lowering takes its physical edges
/// from the connections, and only when there are none from the connectors, whose panel ports are
/// vertices of their own (the `PatchPanel` class of the routing views). The stored tables hold no
/// panel vertex yet, so a reader of the structure would miss them (RT-ARCH-1008, before V1).
pub fn require_no_connector_panels(has_connectors: bool, has_connections: bool) -> Result<()> {
    ensure!(
        !(has_connectors && !has_connections),
        "panel ports are not stored vertices yet: RT-ARCH-1008 (this design is lowered from \
         connectors, not from connections)"
    );
    Ok(())
}

pub(super) fn declares_domains(model: &fabric_model::normalized::Model) -> bool {
    model
        .rows
        .keys()
        .any(|key| key.table == fabric_model::normalized::Table::DomainDecls)
}

/// The refusal of a reader that needs the members of the reachability domains (`simulate`,
/// `analyze --reachability` and `--find-bridges`): a design that declares domains and has no
/// stored `tg_domain` rows is refused by name, never read as having no members. The readers that
/// need only the structure (`--find-ap`, `ports`) do not call it.
pub fn require_domains(model: &fabric_model::normalized::Model, graph: &TermGraphs) -> Result<()> {
    if graph.row_count("tg_domain") > 0 {
        return Ok(());
    }
    // Declared domains have `domain_decls` rows; a design that declares none has the domains the
    // flat build infers (the NIC ports some cable reaches), which are not stored either: a design
    // with compute endpoints and no `tg_domain` rows is refused, never read as having no member.
    let declared = declares_domains(model);
    let mut endpoints = false;
    for row in graph.rows("tg_vertex") {
        let flags = int(
            row.get(6).context("tg_vertex row has no flags")?,
            "tg_vertex.flags",
        )?;
        if flags & super::super::classes::CLASS_ENDPOINT != 0 {
            endpoints = true;
            break;
        }
    }
    ensure!(
        !(declared || endpoints),
        "domains are not stored yet: RT-ARCH-1037 tg_domain (the design {} and has no tg_domain \
         rows)",
        if declared {
            "declares reachability domains"
        } else {
            "has compute endpoints whose domains the flat build infers"
        }
    );
    Ok(())
}

/// The rows of every term of a model, variants included: a variant term has no cells of its
/// own and reads those of its base (`Model::cells_of`), and per table the rows of the term it
/// is a variant of when it stores none of its own (its overrides are its own rows).
pub fn rows_from_model(
    model: &fabric_model::normalized::Model,
    graph: &TermGraphs,
) -> Result<Vec<TermRows>> {
    model_rows(model, graph, LogicalIncidence::Omit)
}

/// Rows for E2, with a local incidence at each physical conductor endpoint.
pub(crate) fn rows_for_nic_coverage(
    model: &fabric_model::normalized::Model,
    graph: &TermGraphs,
) -> Result<Vec<TermRows>> {
    model_rows(model, graph, LogicalIncidence::Conductors)
}

/// Rows for the GraphIR degree fold, including its authored logical incidences.
/// A logical link with unknown physical realization still joins two ports in
/// GraphIR, but it contributes no conductor to the physical route readers.
pub fn rows_with_logical_incidence(
    model: &fabric_model::normalized::Model,
    graph: &TermGraphs,
) -> Result<Vec<TermRows>> {
    model_rows(model, graph, LogicalIncidence::Adjacency)
}

/// GraphIR rows for a cable cut, with authored logical links as individually named cuts.
pub fn rows_with_logical_cut_names(
    model: &fabric_model::normalized::Model,
    graph: &TermGraphs,
) -> Result<Vec<TermRows>> {
    model_rows(model, graph, LogicalIncidence::NamedCuts)
}

/// Every authored logical link has a separate typed NVLink endpoint at both ends.
pub fn separated_saved_nvlink(
    stored: &crate::model_store::StoredModel,
    graph: &LocalGraphs,
) -> Result<bool> {
    separated_nvlink(&stored.model, graph)
}

pub(crate) fn separated_nvlink(
    model: &fabric_model::normalized::Model,
    graph: &LocalGraphs,
) -> Result<bool> {
    use fabric_model::{
        internal_topology::{InternalPhysicalRealization, LogicalInternalLink},
        normalized::Table,
    };

    for (key, row) in &model.rows {
        if key.table != Table::TopoLogicalLinks {
            continue;
        }
        let link: LogicalInternalLink = serde_json::from_value(row.clone())?;
        let node = |port| stored_pin_info(graph, key.term, port).map(|info| info.node);
        if link.mode.protocol != "nvlink"
            || link.physical_realization != InternalPhysicalRealization::Unknown
            || !matches!(
                (node(link.from_port.as_str()), node(link.to_port.as_str())),
                (Some(PortNode::NvlinkPort), Some(PortNode::NvSwitchPort))
                    | (Some(PortNode::NvSwitchPort), Some(PortNode::NvlinkPort))
            )
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn stored_pin_info<'a>(
    graph: &'a LocalGraphs,
    owner: fabric_model::normalized::TermKey,
    full: &str,
) -> Option<&'a VertexInfo> {
    use fabric_model::normalized::absolutize_str;
    let path = absolutize_str(full, "");
    let path = path.trim_start_matches('/');
    let (device, pin) = path.rsplit_once('/').unwrap_or(("", path));
    let &start = graph.ids.get(&i64::from(owner.0))?;
    let resolved = graph.resolve_scope_from(start, device).ok()?;
    let (index, own) = (resolved.term, graph.own_vertices[resolved.term] as usize);
    graph.info[index][..own].iter().find(|vertex| {
        vertex.pin_name.as_deref() == Some(pin)
            && vertex.physical_kind == PhysicalKind::Port
            && vertex.tier.is_none()
    })
}

/// Prove that the external packet routes cannot traverse the internal topology.
/// Typed logical endpoints and declared fabric bindings are necessary, and
/// the component fold also checks actual cable edges, aliases and forwarding.
pub fn separated_saved_packet_incidence(
    stored: &crate::model_store::StoredModel,
    graph: &LocalGraphs,
) -> Result<bool> {
    use fabric_model::{
        internal_topology::{ComponentKind, InternalTopologyInstance},
        normalized::Table,
    };

    if !separated_saved_nvlink(stored, graph)? {
        return Ok(false);
    }
    for (key, row) in &stored.model.rows {
        if key.table != Table::TopoInstances {
            continue;
        }
        let instance: InternalTopologyInstance = serde_json::from_value(row.clone())?;
        for binding in &instance.bindings {
            let Some(info) = stored_pin_info(graph, key.term, &binding.fabric_port_path) else {
                return Ok(false);
            };
            match (info.node, info.class) {
                (PortNode::NvlinkPort | PortNode::NvSwitchPort, _) => {}
                (PortNode::Plain, VClass::Endpoint) => {
                    let Some(pin) = &binding.endpoint.port else {
                        return Ok(false);
                    };
                    // A tray can expose packet NIC faces alongside its NVLink faces.
                    let is_packet_nic = instance.topology.components.iter().any(|component| {
                        component.id == binding.endpoint.component
                            && component.kind == ComponentKind::Nic
                            && component.ports.contains(pin)
                            && component.port_modes.get(pin).is_some_and(|modes| {
                                !modes.is_empty()
                                    && modes.iter().all(|mode| {
                                        matches!(mode.protocol.as_str(), "ethernet" | "infiniband")
                                    })
                            })
                    });
                    if !is_packet_nic {
                        return Ok(false);
                    }
                }
                _ => return Ok(false),
            }
        }
    }
    Ok(packet_and_internal_components_are_disjoint(graph))
}

pub(super) fn packet_and_internal_components_are_disjoint(graph: &LocalGraphs) -> bool {
    packet_components_are_disjoint(graph, None)
}

/// No effective topology in `owners` can contribute to a physical packet route.
pub(crate) fn packet_components_avoid_terms(
    graph: &LocalGraphs,
    owners: &BTreeSet<TermId>,
) -> bool {
    packet_components_are_disjoint(graph, Some(owners))
}

pub(super) fn packet_components_are_disjoint(
    graph: &LocalGraphs,
    owners: Option<&BTreeSet<TermId>>,
) -> bool {
    const PACKET: (Kind, Domain) = (KIND_ENDPOINT, 0);
    const INTERNAL: (Kind, Domain) = (KIND_ENDPOINT, 1);
    let mut terms = graph.terms.clone();
    for (term, row) in terms.iter_mut().enumerate() {
        row.weights.clear();
        row.weight_runs.clear();
        let owned = owners.is_some_and(|owners| owners.contains(&term));
        for (vertex, info) in graph.info[term][..graph.own_vertices[term] as usize]
            .iter()
            .enumerate()
        {
            let internal = owned
                || owners.is_none()
                    && (matches!(info.node, PortNode::NvlinkPort | PortNode::NvSwitchPort)
                        || matches!(
                            info.physical_kind,
                            PhysicalKind::Net | PhysicalKind::Terminal
                        ));
            if internal {
                row.weights.push((vertex as u32, INTERNAL.0, INTERNAL.1, 1));
            }
            if (!internal || owners.is_some())
                && info.node == PortNode::Plain
                && matches!(info.class, VClass::Endpoint | VClass::Switching)
            {
                row.weights.push((vertex as u32, PACKET.0, PACKET.1, 1));
            }
        }
        for &(a, b, id) in &row.edges {
            let cable = graph.is_cable(term, id);
            if cable {
                row.weights
                    .extend([(a, PACKET.0, PACKET.1, 1), (b, PACKET.0, PACKET.1, 1)]);
            }
            if owned
                || owners.is_none()
                    && !cable
                    && graph.edge_attrs[term]
                        .get(&id)
                        .is_some_and(|attrs| attrs.relation.is_some())
            {
                // A topology wire whose ends alias external ports has no private vertex.
                row.weights.extend([
                    (a, INTERNAL.0, INTERNAL.1, 1),
                    (b, INTERNAL.0, INTERNAL.1, 1),
                ]);
            }
        }
        for run in &row.edge_runs {
            if run.unit.is_some() {
                row.weight_runs
                    .extend(run.incidence_weights(PACKET.0, PACKET.1, 1));
            }
            if owned {
                row.weight_runs
                    .extend(run.incidence_weights(INTERNAL.0, INTERNAL.1, 1));
            }
        }
        for run in &row.ranked_edges {
            row.weight_runs.extend(run.weights(PACKET.0, PACKET.1, 1));
            if owned {
                row.weight_runs
                    .extend(run.weights(INTERNAL.0, INTERNAL.1, 1));
            }
        }
    }
    terms[graph.root].ports.clear();
    Engine::default()
        .summarize(&terms, graph.root, &[])
        .closed_by_counts
        .keys()
        .all(|counts| !(counts.contains_key(&PACKET) && counts.contains_key(&INTERNAL)))
}

#[derive(Clone, Copy)]
pub(super) enum LogicalIncidence {
    Omit,
    Conductors,
    Adjacency,
    NamedCuts,
}

/// GraphIR rows for a physical cut. With no authored or stored domain, mark the
/// candidate global NIC scope. The caller must prove every marked NIC has a cable
/// attachment before using that scope to count required pairs.
pub fn rows_for_physical_cuts(
    model: &fabric_model::normalized::Model,
    graph: &TermGraphs,
) -> Result<(Vec<TermRows>, bool)> {
    let inferred = graph.row_count("tg_domain") == 0 && !declares_domains(model);
    if !inferred {
        require_domains(model, graph)?;
    }
    let mut rows = rows_with_logical_incidence(model, graph)?;
    if inferred {
        super::super::network::mark_inferred_nics(&mut rows);
    }
    Ok((rows, inferred))
}

pub(super) fn model_rows(
    model: &fabric_model::normalized::Model,
    graph: &TermGraphs,
    logical_incidence: LogicalIncidence,
) -> Result<Vec<TermRows>> {
    model_rows_with_chains(model, graph, logical_incidence, None)
}

pub(super) fn model_rows_with_chains<'a>(
    model: &fabric_model::normalized::Model,
    graph: &'a TermGraphs,
    logical_incidence: LogicalIncidence,
    borrowed: Option<&mut BorrowedChainRows<'a>>,
) -> Result<Vec<TermRows>> {
    let terms = physical_term_structure(model)?;
    let variants: BTreeMap<_, _> = model
        .terms
        .iter()
        .filter_map(|(&key, term)| {
            term.variant_of
                .map(|base| (i64::from(key.0), i64::from(base.0)))
        })
        .collect();
    let end_variants = variants
        .iter()
        .filter_map(|(&variant, &base)| {
            crate::build::terminal_ends::has_end_contexts(
                model,
                fabric_model::normalized::TermKey(base as u32),
            )
            .then_some(variant)
        })
        .collect();
    {
        use fabric_model::normalized::Table;
        let has = |table: Table| model.rows.keys().any(|key| key.table == table);
        require_no_connector_panels(has(Table::Connectors), has(Table::Connections))?;
    }
    decode_graph_rows(
        graph,
        &terms,
        &variants,
        &end_variants,
        Some(model),
        logical_incidence,
        borrowed,
    )
}

/// The effective physical child at each stored cell after applying terminal-end variants.
pub(crate) fn physical_term_structure(
    model: &fabric_model::normalized::Model,
) -> Result<Vec<(i64, Vec<(String, i64)>)>> {
    let mut terms = Vec::new();
    let mut end_bases = BTreeSet::new();
    let mut effective = BTreeMap::new();
    for (&variant, contexts) in &model.variant_contexts {
        let Some(base) = model.terms[&variant].variant_of else {
            continue;
        };
        if crate::build::terminal_ends::has_end_contexts(model, base) {
            end_bases.insert(base);
            effective.extend(contexts.iter().map(|&context| ((base, context), variant)));
        }
    }
    for (&key, term) in &model.terms {
        let base = term.variant_of.unwrap_or(key);
        let context = model
            .variant_contexts
            .get(&key)
            .map_or(0, |contexts| contexts[0]);
        let cells = model
            .cells_of(key)
            .iter()
            .enumerate()
            .map(|(index, cell)| {
                let child = if end_bases.contains(&cell.child) {
                    let ordinal = model
                        .child_context(base, context, index as u32, cell.child)
                        .with_context(|| {
                            format!(
                                "term {} context {context} has no end context for cell {index}",
                                base.0
                            )
                        })?;
                    effective
                        .get(&(cell.child, ordinal))
                        .copied()
                        .unwrap_or(cell.child)
                } else {
                    cell.child
                };
                Ok((cell.name.clone(), i64::from(child.0)))
            })
            .collect::<Result<_>>()?;
        terms.push((i64::from(key.0), cells));
    }
    Ok(terms)
}

/// [`rows_from_graph`] with the variant terms: `variant_of` maps a variant term to its base. A
/// variant inherits, table by table, the rows of its base when it stores none of its own.
pub fn rows_from_graph_with_variants(
    graph: &TermGraphs,
    terms: &[(i64, Vec<(String, i64)>)],
    variant_of: &BTreeMap<i64, i64>,
    _spell: &dyn Fn(i64, &[i64]) -> String,
) -> Result<Vec<TermRows>> {
    decode_graph_rows(
        graph,
        terms,
        variant_of,
        &BTreeSet::new(),
        None,
        LogicalIncidence::Omit,
        None,
    )
}

/// Ordinary rows keep their packed backing. Consecutive rows of one term share a range,
/// including when ranked rows or a later term interrupt physical row order.
pub(super) struct BorrowedChainRows<'a> {
    pub(super) table: PackedRows<'a>,
    pub(super) ranges: BTreeMap<i64, Vec<std::ops::Range<usize>>>,
}

impl<'a> BorrowedChainRows<'a> {
    pub(super) fn record(&mut self, term: i64, index: usize) {
        let ranges = self.ranges.entry(term).or_default();
        if let Some(previous) = ranges.last_mut().filter(|range| range.end == index) {
            previous.end += 1;
        } else {
            ranges.push(index..index + 1);
        }
    }

    pub(super) fn for_term(&self, term: i64) -> impl Iterator<Item = PackedRow<'a>> + '_ {
        self.ranges
            .get(&term)
            .into_iter()
            .flatten()
            .flat_map(|r| self.table.range(r.clone()))
    }
}

pub(super) fn ordinary_chain(r: PackedRow<'_>) -> Result<ChainRun> {
    let steps = |v: &Val| -> Vec<i64> {
        match v {
            Val::Text(x) if !x.is_empty() => x.split('/').map(|c| c.parse().unwrap_or(0)).collect(),
            _ => Vec::new(),
        }
    };
    let end = |path: &Val, pin: &Val, ps: &Val, vs: &Val, po: &Val, vo: &Val| -> Result<RunEnd> {
        Ok(RunEnd {
            path: path_of(path, "tg_chain path")?
                .into_iter()
                .map(i64::from)
                .collect(),
            pstep: steps(ps),
            pouter: steps(po),
            pin: int(pin, "tg_chain pin")?,
            vstep: int(vs, "tg_chain vstep")?,
            vouter: int(vo, "tg_chain vouter")?,
        })
    };
    Ok(ChainRun {
        n: int(r.val("n"), "tg_chain.n")?,
        outer: int(r.val("outer"), "tg_chain.outer")?,
        link: int(r.val("link"), "tg_chain.link")?,
        l_step: int(r.val("l_step"), "tg_chain.l_step")?,
        l_outer: int(r.val("l_outer"), "tg_chain.l_outer")?,
        lane: int(r.val("lane"), "tg_chain.lane")?,
        ln_step: int(r.val("ln_step"), "tg_chain.ln_step")?,
        ln_outer: int(r.val("ln_outer"), "tg_chain.ln_outer")?,
        a: end(
            r.val("a_path"),
            r.val("a_pin"),
            r.val("a_pstep"),
            r.val("a_vstep"),
            r.val("a_pouter"),
            r.val("a_vouter"),
        )?,
        b: end(
            r.val("b_path"),
            r.val("b_pin"),
            r.val("b_pstep"),
            r.val("b_vstep"),
            r.val("b_pouter"),
            r.val("b_vouter"),
        )?,
    })
}

pub(super) fn decode_chain_rows<'a>(
    graph: &'a TermGraphs,
    rows: &mut BTreeMap<i64, TermRows>,
    mut borrowed: Option<&mut BorrowedChainRows<'a>>,
) -> Result<()> {
    let table = graph.packed("tg_chain");
    for (index, row) in table.iter().enumerate() {
        let term = of(rows, row.val("term"))?;
        decode_chain_row(term, row, borrowed.as_deref_mut().map(|rows| (rows, index)))?;
    }
    Ok(())
}

pub(super) fn decode_chain_row(
    t: &mut TermRows,
    r: PackedRow<'_>,
    borrowed: Option<(&mut BorrowedChainRows<'_>, usize)>,
) -> Result<()> {
    if matches!(r.val("n"), Val::Text(_)) {
        let a = path_of(r.val("a_path"), "tg_chain a_path")?;
        let b = path_of(r.val("b_path"), "tg_chain b_path")?;
        let a_width = a.len() + 1;
        let axes = runs::ChainAxes::read(r.val("n"), a_width + b.len() + 3)?
            .context("missing ranked chain axes")?;
        let bases = [
            int(r.val("link"), "tg_chain.link")?,
            int(r.val("lane"), "tg_chain.lane")?,
        ]
        .into_iter()
        .chain(a.into_iter().map(i64::from))
        .chain([int(r.val("a_pin"), "tg_chain.a_pin")?])
        .chain(b.into_iter().map(i64::from))
        .chain([int(r.val("b_pin"), "tg_chain.b_pin")?]);
        let mut columns = axes.columns(bases);
        let link = columns.next().context("ranked chain has no unit")?;
        let lane = columns.next().context("ranked chain has no lane")?;
        let a: Vec<_> = columns.by_ref().take(a_width).collect();
        let b: Vec<_> = columns.collect();
        ensure!(
            link.bounds(&axes.dim)?.is_some_and(|(lo, _)| lo >= 0),
            "tg_chain unit goes outside its range"
        );
        for column in std::iter::once(&lane).chain(&a).chain(&b) {
            ensure!(
                column
                    .bounds(&axes.dim)?
                    .is_some_and(|(lo, hi)| lo >= 0 && hi <= i64::from(u32::MAX)),
                "tg_chain column goes outside its range"
            );
        }
        t.ranked_chains.push(RankedChain {
            dim: axes.dim,
            link,
            lane,
            ends: [a, b],
        });
        return Ok(());
    }
    if let Some((chain_rows, index)) = borrowed {
        chain_rows.record(t.id, index);
    } else {
        t.chain_runs.push(ordinary_chain(r)?);
    }
    Ok(())
}

pub(super) fn decode_graph_rows<'a>(
    graph: &'a TermGraphs,
    terms: &[(i64, Vec<(String, i64)>)],
    variant_of: &BTreeMap<i64, i64>,
    end_variants: &BTreeSet<i64>,
    model: Option<&fabric_model::normalized::Model>,
    logical_incidence: LogicalIncidence,
    borrowed: Option<&mut BorrowedChainRows<'a>>,
) -> Result<Vec<TermRows>> {
    let mut rows: BTreeMap<i64, TermRows> = BTreeMap::new();
    for (id, cells) in terms {
        rows.insert(
            *id,
            TermRows {
                id: *id,
                cells: cells.iter().map(|(_, c)| *c).collect(),
                cell_names: cells.iter().map(|(n, _)| n.clone()).collect(),
                ..TermRows::default()
            },
        );
    }
    for r in graph.rows("tg_vertex") {
        let t = of(&mut rows, &r[0])?;
        let idx = int(&r[1], "tg_vertex.idx")?;
        ensure!(
            idx == t.vertices.len() as i64,
            "tg_vertex of term {} skips an index",
            t.id
        );
        let pin = match &r[4] {
            Val::Null => None,
            v => Some(int(v, "tg_vertex.pin")? as u32),
        };
        let flags = int(&r[6], "tg_vertex.flags")?;
        t.vertices.push(VertexRow {
            idx: idx as u32,
            physical_kind: match text(&r[2], "tg_vertex.kind")? {
                "forwarding" => PhysicalKind::Crossbar,
                "internal" if flags & super::super::derive::HUB != 0 => PhysicalKind::Net,
                "internal" | "terminal" => PhysicalKind::Terminal,
                _ => PhysicalKind::Port,
            },
            pin,
            switching: pin.is_none() && flags & SWITCHING != 0,
            tier: if flags & super::super::classes::TIER_LEAF != 0 {
                Some(TierRole::Leaf)
            } else if flags & super::super::classes::TIER_SPINE != 0 {
                Some(TierRole::Spine)
            } else if flags & super::super::classes::TIER_CORE != 0 {
                Some(TierRole::Core)
            } else if flags & super::super::classes::TIER_GENERIC != 0 {
                Some(TierRole::Other)
            } else {
                None
            },
            class: if flags & super::super::classes::CLASS_ENDPOINT != 0 {
                VClass::Endpoint
            } else if flags & super::super::classes::CLASS_BLOCKED != 0 {
                VClass::Blocked
            } else if flags & SWITCHING != 0 {
                VClass::Switching
            } else {
                VClass::Unclassified
            },
            node: if flags & super::super::derive::NVSWITCH_PORT != 0 {
                PortNode::NvSwitchPort
            } else if flags & super::super::derive::NVLINK_PORT != 0 {
                PortNode::NvlinkPort
            } else {
                PortNode::Plain
            },
            ..VertexRow::default()
        });
    }
    // A design with cables and no stored chains is not read as "no chains": the closed links are
    // not stored (RT-ARCH-1008), and every answer built on them would be wrong.
    if graph.packed("tg_chain").is_empty() {
        let cables = graph.rows("tg_count").iter().any(|r| {
            matches!(&r[1], Val::Text(what) if what.starts_with("cable:"))
                && matches!(&r[3], Val::Int(n) if *n > 0)
        });
        ensure!(
            !cables,
            "chains are not stored yet: RT-ARCH-1008 run-level join (the design has cables and no tg_chain rows)"
        );
    }
    // Packed forwarding endpoints use physical vertex indexes. A local run stays a
    // direct edge run; a scoped run flows through typed boundary vertices.
    let mut next_edge: BTreeMap<i64, i64> = BTreeMap::new();
    let mut edge_rows: Vec<PackedRow> = graph
        .packed("tg_edge")
        .iter()
        .filter(|r| matches!(r.val("kind"), Val::Text(k) if k == "forwarding"))
        .collect();
    edge_rows.sort_by_key(|row| {
        (
            int(row.val("term"), "a term column").unwrap_or(0),
            int(row.val("idx"), "tg_edge.idx").unwrap_or(0),
        )
    });
    for row in edge_rows {
        let term = row.int("term")?;
        let (idx, n, outer) = (row.int("idx")?, row.int("n")?, row.int("outer")?);
        let at = next_edge.entry(term).or_default();
        ensure!(idx == *at, "forwarding edges of term {term} skip an index");
        ensure!(n > 0 && outer > 0, "an empty forwarding run in term {term}");
        *at += n * outer;
        let rows = rows
            .get_mut(&term)
            .with_context(|| format!("a forwarding edge names unknown term {term}"))?;
        let end = |path, step, outer, vertex, vstep, vouter| -> Result<RunEnd> {
            let numbers = |field| -> Result<Vec<i64>> {
                Ok(path_of(row.val(field), field)?
                    .into_iter()
                    .map(i64::from)
                    .collect())
            };
            let signed_steps = |field| -> Result<Vec<i64>> {
                let text = row.text(field)?;
                if text.is_empty() {
                    return Ok(Vec::new());
                }
                text.split('/')
                    .map(|item| {
                        item.parse()
                            .with_context(|| format!("{field} has bad step '{item}'"))
                    })
                    .collect()
            };
            Ok(RunEnd {
                path: numbers(path)?,
                pstep: signed_steps(step)?,
                pouter: signed_steps(outer)?,
                pin: row.int(vertex)?,
                vstep: row.int(vstep)?,
                vouter: row.int(vouter)?,
            })
        };
        let a = end(
            "a_path", "a_pstep", "a_pouter", "a_vertex", "a_vstep", "a_vouter",
        )?;
        let b = end(
            "b_path", "b_pstep", "b_pouter", "b_vertex", "b_vstep", "b_vouter",
        )?;
        if !a.path.is_empty() || !b.path.is_empty() {
            rows.scoped_forwarding
                .push(ScopedForwardingRun { n, outer, a, b });
            continue;
        }
        let id_base = rows.forwarding_runs.last().map_or(0, |previous| {
            previous.id_base + (previous.count * previous.outer) as i64
        });
        rows.forwarding_runs.push(EdgeRun {
            count: n as u64,
            outer: outer as u64,
            a_base: a.pin,
            a_step: a.vstep,
            a_outer: a.vouter,
            b_base: b.pin,
            b_step: b.vstep,
            b_outer: b.vouter,
            id_base,
            id_step: 1,
            id_outer: n,
            unit: None,
        });
    }
    // Link names: a run of cable cells named by their cell names, spelled by the caller.
    let mut pin_names: BTreeMap<(i64, i64), String> = BTreeMap::new();
    let mut named_vertices = BTreeMap::new();
    for r in graph.packed("tg_name").iter() {
        let kind = text(r.val("kind"), "tg_name.kind")?;
        if kind == "pin" {
            pin_names.insert(
                (
                    int(r.val("term"), "a term column")?,
                    int(r.val("target"), "tg_name.target")?,
                ),
                text(r.val("name"), "tg_name.name")?.to_owned(),
            );
            continue;
        }
        if kind == "vertex" {
            named_vertices.insert(
                (r.int("term")?, r.text("name")?.to_owned()),
                u32::try_from(r.int("target")?)?,
            );
            continue;
        }
        if kind != "link" && kind != "conductor" {
            continue;
        }
        let t = of(&mut rows, r.val("term"))?;
        let single = matches!(r.val("path"), Val::Null)
            || path_of(r.val("path"), "tg_name.path")?.is_empty();
        if single {
            t.link_names.push(LinkName {
                link: int(r.val("target"), "tg_name.target")? as u64,
                name: text(r.val("name"), "tg_name.name")?.to_owned(),
                passive: kind == "conductor",
            });
        } else {
            let steps = |v: &Val| -> Vec<i64> {
                match v {
                    Val::Text(x) if !x.is_empty() => {
                        x.split('/').map(|c| c.parse().unwrap_or(0)).collect()
                    }
                    _ => Vec::new(),
                }
            };
            let path: Vec<i64> = path_of(r.val("path"), "tg_name.path")?
                .into_iter()
                .map(i64::from)
                .collect();
            let target = int(r.val("target"), "tg_name.target")?;
            if let Some(axes) = runs::ChainAxes::read(r.val("n"), path.len() + 1)? {
                let mut steps_list = axes.steps;
                let l_steps = steps_list.pop().context("tg_name missing link steps")?;
                let target_aff = AffN {
                    base: target,
                    coef: l_steps.clone(),
                };
                let (lo, _) = target_aff
                    .bounds(&axes.dim)?
                    .context("empty tg_name axis")?;
                ensure!(lo >= 0, "tg_name unit goes outside its range");
                for (base, coef) in path.iter().zip(&steps_list) {
                    let col = AffN {
                        base: *base,
                        coef: coef.clone(),
                    };
                    let (clo, _) = col.bounds(&axes.dim)?.context("empty tg_name axis")?;
                    ensure!(clo >= 0, "tg_name path goes outside its range");
                }
                t.link_name_runs.push(NameRun {
                    n: 1,
                    outer: 1,
                    path,
                    pstep: Vec::new(),
                    pouter: Vec::new(),
                    target,
                    l_step: 0,
                    l_outer: 0,
                    passive: kind == "conductor",
                    axes: Some(Box::new(RankedNameAxes {
                        dim: axes.dim,
                        psteps: steps_list,
                        l_steps,
                    })),
                });
            } else {
                t.link_name_runs.push(NameRun {
                    n: int(r.val("n"), "tg_name.n")?,
                    outer: int(r.val("outer"), "tg_name.outer")?,
                    path,
                    pstep: steps(r.val("pstep")),
                    pouter: steps(r.val("pouter")),
                    target,
                    l_step: int(r.val("l_step"), "tg_name.l_step")?,
                    l_outer: int(r.val("l_outer"), "tg_name.l_outer")?,
                    passive: kind == "conductor",
                    axes: None,
                });
            }
        }
    }
    decode_chain_rows(graph, &mut rows, borrowed)?;
    for row in stored_domain_rows(graph) {
        let (term, row) = row?;
        of(&mut rows, &Val::Int(term))?.domains.push(row);
    }
    // The names of the pins (`tg_name` kind `pin`): the terminal names a port vertex is called by.
    for ((term, pin), name) in pin_names {
        if let Some(t) = rows.get_mut(&term) {
            for v in &mut t.vertices {
                if v.pin == Some(pin as u32) {
                    v.pin_name = Some(name.clone());
                }
            }
        }
    }
    // A variant inherits what it does not override: a base may itself be a variant, so the chain
    // is followed to the first term that stores the table.
    let stored_internal: BTreeSet<_> = graph
        .packed("tg_internal_link")
        .iter()
        .map(|row| row.int("term"))
        .collect::<Result<_>>()?;
    let mut internal_source = BTreeMap::new();
    for (&variant, _) in variant_of {
        let mut base = variant;
        let mut seen = vec![variant];
        while let Some(&next) = variant_of.get(&base) {
            ensure!(
                !seen.contains(&next),
                "the variants of term {variant} are cyclic"
            );
            seen.push(next);
            base = next;
        }
        let chain: Vec<i64> = seen[1..].to_vec();
        for table in 0..5 {
            // In a terminal-end variant no vertices can be an explicit result, such as
            // an outlet that no cable reaches. Those rows are never inherited from the base.
            if table == 0 && end_variants.contains(&variant) {
                continue;
            }

            let own_empty = {
                let r = &rows[&variant];
                match table {
                    0 => {
                        r.vertices.is_empty()
                            && r.forwarding.is_empty()
                            && r.forwarding_runs.is_empty()
                            && r.scoped_forwarding.is_empty()
                    }
                    1 => r.link_names.is_empty() && r.link_name_runs.is_empty(),
                    2 => !r.has_any_chains(),
                    3 => r.domains.is_empty(),
                    _ => r.cell_names.is_empty(),
                }
            };
            if !own_empty {
                continue;
            }
            let Some(donor) = chain.iter().find(|b| {
                let r = &rows[*b];
                match table {
                    0 => {
                        !(r.vertices.is_empty()
                            && r.forwarding.is_empty()
                            && r.forwarding_runs.is_empty()
                            && r.scoped_forwarding.is_empty())
                    }
                    1 => !(r.link_names.is_empty() && r.link_name_runs.is_empty()),
                    2 => r.has_any_chains(),
                    3 => !r.domains.is_empty(),
                    _ => !r.cell_names.is_empty(),
                }
            }) else {
                continue;
            };
            let donor_id = *donor;
            let donor = rows[donor].clone();
            let r = rows.get_mut(&variant).expect("a variant is a term");
            match table {
                0 => {
                    if let Some(model) = model {
                        let same_topology = same_internal_topology(model, variant, donor_id);
                        if same_topology && !stored_internal.contains(&variant) {
                            let names: Vec<_> = named_vertices
                                .range((donor_id, String::new())..)
                                .take_while(|((term, _), _)| *term == donor_id)
                                .map(|((_, name), &vertex)| ((variant, name.clone()), vertex))
                                .collect();
                            if !names.is_empty() {
                                named_vertices.extend(names);
                                let source =
                                    internal_source.get(&donor_id).copied().unwrap_or(donor_id);
                                internal_source.insert(variant, source);
                            }
                        }
                    }
                    r.vertices = donor.vertices;
                    r.forwarding = donor.forwarding;
                    r.forwarding_runs = donor.forwarding_runs;
                    r.scoped_forwarding = donor.scoped_forwarding;
                }
                1 => {
                    r.link_names = donor.link_names;
                    r.link_name_runs = donor.link_name_runs;
                }
                2 => {
                    r.chains = donor.chains;
                    r.chain_runs = donor.chain_runs;
                    r.ranked_chains = donor.ranked_chains;
                }
                3 => r.domains = donor.domains,
                _ => r.cell_names = donor.cell_names,
            }
        }
    }
    let pins = rows
        .iter()
        .map(|(&term, row)| {
            let names = row.vertices.iter().filter_map(|vertex| {
                let name = vertex.pin_name.as_deref()?;
                Some((fabric_model::identifier_escape::escape(name), vertex.pin?))
            });
            (term, names.collect())
        })
        .collect();
    if let Some(model) = model {
        bind_internal_vertices(model, &mut rows, &mut named_vertices, &pins)?;
        for (key, row) in &model.rows {
            if key.table != fabric_model::normalized::Table::CableTypes {
                continue;
            }
            let facts: crate::build::routes::CableTypeRow = serde_json::from_value(row.clone())?;
            rows.get_mut(&i64::from(key.term.0))
                .context("a cable type has no stored term")?
                .cable_trace = Some(CableTraceFacts {
                strands: crate::build::skeleton::cable_strands(&facts),
                medium: match facts.medium {
                    fabric_model::CableMedium::Copper => Medium::Copper,
                    fabric_model::CableMedium::Fiber => Medium::Fiber,
                },
                length_nm: facts.length_nm.map(fabric_model::Length::nm),
                length_unknown: facts.length_unknown,
            });
        }
    }
    for ((term, name), &index) in &named_vertices {
        let vertex = &mut rows
            .get_mut(term)
            .context("a vertex name has no term")?
            .vertices[index as usize];
        vertex.pin_name = Some(name.clone());
    }
    read_internal_edges(
        model,
        graph,
        &mut rows,
        &named_vertices,
        &pins,
        &internal_source,
    )?;
    if let Some(model) = model {
        match logical_incidence {
            LogicalIncidence::Omit => {}
            LogicalIncidence::Conductors => {
                read_conductor_incidence(model, &mut rows, &pins, &internal_source)?;
            }
            LogicalIncidence::Adjacency | LogicalIncidence::NamedCuts => {
                read_logical_incidence(model, &mut rows, &pins, logical_incidence)?;
            }
        }
    }
    Ok(rows.into_values().collect())
}

/// A data-only variant can reuse the parent's packed physical topology when the
/// normalized instances are identical. A topology variation needs its own rows.
pub(super) fn same_internal_topology(
    model: &fabric_model::normalized::Model,
    a: i64,
    b: i64,
) -> bool {
    use fabric_model::normalized::{Table, TermKey};
    let instances = |term: i64| {
        model
            .rows
            .iter()
            .filter(move |(key, _)| {
                key.term == TermKey(term as u32) && key.table == Table::TopoInstances
            })
            .map(|(key, row)| (&key.key, row))
    };
    instances(a).eq(instances(b))
}

/// Resolve a name along authored cell paths, longest match at each term.
pub(crate) fn step_named<'a>(names: &[String], rest: &'a str) -> Option<(usize, &'a str)> {
    let mut best: Option<(usize, &'a str)> = None;
    for (i, name) in names.iter().enumerate() {
        let left = if rest == name {
            Some("")
        } else {
            rest.strip_prefix(name.as_str())
                .and_then(|r| r.strip_prefix('/'))
        };
        if let Some(left) = left {
            if best.is_none_or(|(_, b)| left.len() < b.len()) {
                best = Some((i, left));
            }
        }
    }
    best
}

pub(super) type PinsByName = BTreeMap<i64, BTreeMap<String, u32>>;

pub(super) fn terminal_end(
    rows: &BTreeMap<i64, TermRows>,
    pins: &PinsByName,
    start: i64,
    mut rest: &str,
) -> Option<End> {
    let mut at = start;
    let mut cells = Vec::new();
    loop {
        let row = rows.get(&at)?;
        if let Some(&pin) = pins.get(&at)?.get(rest) {
            return Some(End { path: cells, pin });
        }
        let (cell, tail) = step_named(&row.cell_names, rest)?;
        at = row.cells[cell];
        cells.push(cell as u32);
        rest = tail;
    }
}

pub(super) fn read_conductor_incidence(
    model: &fabric_model::normalized::Model,
    rows: &mut BTreeMap<i64, TermRows>,
    pins: &PinsByName,
    inherited: &BTreeMap<i64, i64>,
) -> Result<()> {
    use fabric_model::internal_topology::InternalTopologyInstance;
    use fabric_model::normalized::{absolutize_str, join, Table};

    let mut contacts = BTreeMap::<i64, BTreeSet<End>>::new();
    for (key, value) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::TopoInstances)
    {
        let instance: InternalTopologyInstance = serde_json::from_value(value.clone())?;
        let source = i64::from(key.term.0);
        let targets = std::iter::once(source).chain(
            inherited
                .iter()
                .filter(|(_, donor)| **donor == source)
                .map(|(&term, _)| term),
        );
        let ends: Vec<_> = instance
            .conductor_ends()
            .into_iter()
            .flat_map(|conductor| conductor.ends)
            .collect();
        for term in targets {
            for (part, port) in &ends {
                let part = absolutize_str(part, "");
                let name = join(
                    part.trim_start_matches('/'),
                    &fabric_model::identifier_escape::escape(port),
                );
                if let Some(end) = terminal_end(rows, pins, term, &name) {
                    contacts.entry(term).or_default().insert(end);
                }
            }
        }
    }
    for (term, ends) in contacts {
        let row = rows
            .get_mut(&term)
            .context("a conductor contact has no term")?;
        // The self-edge exports the endpoint's proxy for the incidence fold.
        row.internal_edges
            .extend(ends.into_iter().map(|end| InternalEdge {
                a: InternalEnd::Terminal(end.clone()),
                b: InternalEnd::Terminal(end),
                attrs: EdgeAttrs {
                    relation: Some(Relation::Conductor),
                    ..EdgeAttrs::default()
                },
            }));
    }
    Ok(())
}

pub(super) fn read_logical_incidence(
    model: &fabric_model::normalized::Model,
    rows: &mut BTreeMap<i64, TermRows>,
    pins: &PinsByName,
    logical_incidence: LogicalIncidence,
) -> Result<()> {
    use fabric_model::internal_topology::LogicalInternalLink;
    use fabric_model::normalized::{absolutize_str, Table, REL};

    let mut names = BTreeSet::new();
    for (key, value) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::TopoLogicalLinks)
    {
        let link: LogicalInternalLink = serde_json::from_value(value.clone())?;
        let term = i64::from(key.term.0);
        let end = |port: &str| {
            let port = absolutize_str(port, "");
            terminal_end(rows, pins, term, port.trim_start_matches('/'))
                .map(InternalEnd::Terminal)
                .with_context(|| {
                    format!("logical link in term {term} names no device port at {port}")
                })
        };
        let (a, b) = (end(&link.from_port)?, end(&link.to_port)?);
        let attrs = match logical_incidence {
            LogicalIncidence::NamedCuts => {
                let name = absolutize_str(&link.id, "");
                let name = name.strip_prefix('/').unwrap_or(&name);
                ensure!(
                    link.id.starts_with(REL)
                        && !name.contains(['\r', '\n', REL])
                        && name.split('/').all(|part| !part.is_empty()),
                    "logical cut in term {term} has a malformed identity"
                );
                ensure!(
                    names.insert((term, name.to_owned())),
                    "logical cut in term {term} has a duplicate identity {name}"
                );
                EdgeAttrs {
                    relation: Some(Relation::InternalLink),
                    link_identity: Some(name.to_owned()),
                    ..EdgeAttrs::default()
                }
            }
            _ => EdgeAttrs::default(),
        };
        rows.get_mut(&term)
            .context("a logical link has no stored term")?
            .internal_edges
            .push(InternalEdge { a, b, attrs });
    }
    Ok(())
}

pub(super) fn bind_internal_vertices(
    model: &fabric_model::normalized::Model,
    rows: &mut BTreeMap<i64, TermRows>,
    named_vertices: &mut BTreeMap<(i64, String), u32>,
    pins: &PinsByName,
) -> Result<()> {
    use fabric_model::normalized::{Table, TermKey};
    let mut faces: BTreeMap<i64, BTreeMap<String, u32>> = BTreeMap::new();
    for (key, row) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::Faces)
    {
        let pin = row["pin"].as_u64().context("a face has no pin index")?;
        faces.entry(i64::from(key.term.0)).or_default().insert(
            fabric_model::identifier_escape::escape(&key.key),
            u32::try_from(pin)?,
        );
    }
    let mut aliases = Vec::new();
    let mut duplicates: BTreeMap<i64, BTreeSet<u32>> = BTreeMap::new();
    for ((term, path), &vertex) in named_vertices.iter() {
        if terminal_end(rows, pins, *term, path).is_some() {
            duplicates.entry(*term).or_default().insert(vertex);
            continue;
        }
        let mut rest = path.as_str();
        let mut at = *term;
        let mut cells = Vec::new();
        while let Some((cell, tail)) = step_named(&rows[&at].cell_names, rest) {
            at = rows[&at].cells[cell];
            rest = tail;
            cells.push(cell as u32);
        }
        let key = TermKey(u32::try_from(at)?);
        let base = model.terms[&key].variant_of.unwrap_or(key);
        if let Some(pin) = faces
            .get(&i64::from(base.0))
            .and_then(|pins| pins.get(rest))
        {
            aliases.push((
                *term,
                End {
                    path: cells,
                    pin: *pin,
                },
                vertex,
            ));
        }
    }
    // The internal topology names some terminals already present as descendant port vertices.
    // They are one physical vertex. The internal rows follow the device vertices, so removing
    // these duplicates leaves all stored device-forwarding indices unchanged.
    let mut new_index: BTreeMap<i64, BTreeMap<u32, u32>> = BTreeMap::new();
    for (term, removed) in duplicates {
        let row = rows
            .get_mut(&term)
            .context("terminal duplicate names no term")?;
        let map = new_index.entry(term).or_default();
        let mut next = 0u32;
        row.vertices.retain_mut(|vertex| {
            if removed.contains(&vertex.idx) {
                return false;
            }
            map.insert(vertex.idx, next);
            vertex.idx = next;
            next += 1;
            true
        });
    }
    named_vertices.retain(|(term, _), vertex| {
        let Some(map) = new_index.get(term) else {
            return true;
        };
        let Some(&current) = map.get(vertex) else {
            return false;
        };
        *vertex = current;
        true
    });
    for (term, end, vertex) in aliases {
        let vertex = new_index.get(&term).map_or(vertex, |map| map[&vertex]);
        rows.get_mut(&term)
            .context("internal terminal alias names no term")?
            .vertex_aliases
            .insert(end, vertex);
    }
    Ok(())
}

/// The stored vertices owned by a topology component. A terminal exported on its parent
/// remains that parent's own vertex when the component is removed.
pub(super) fn internal_vertices_owned_by(
    named: &BTreeMap<(i64, String), u32>,
    term: i64,
    component: &str,
) -> BTreeSet<u32> {
    let hub = format!("{component}{}", fabric_model::internal_graph::NET_SUFFIX);
    let terminal = format!("{component}/");
    named
        .range((term, component.to_owned())..)
        .take_while(|((at, name), _)| *at == term && name.starts_with(component))
        .filter(|((_, name), _)| name == &hub || name.starts_with(&terminal))
        .map(|(_, &vertex)| vertex)
        .collect()
}

pub(super) type FlowByOwner =
    BTreeMap<(i64, String), BTreeMap<String, fabric_model::internal_topology::EdgeFlow>>;

pub(super) fn internal_edge_directions(
    model: &fabric_model::normalized::Model,
    mut visit: impl FnMut(
        i64,
        &str,
        &[fabric_model::internal_topology::TopologyComponent],
    ) -> Result<()>,
) -> Result<FlowByOwner> {
    use fabric_model::{
        internal_topology::InternalTopologyInstance,
        normalized::{Table, REL},
    };
    let mut directions = BTreeMap::new();
    let mut power = BTreeMap::new();
    for (key, row) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::PowerParts && key.key.is_empty())
    {
        let part: fabric_model::conductors::PowerPart = serde_json::from_value(row.clone())?;
        power.insert(key.term, part.terminals);
    }
    for (key, row) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::TopoInstances)
    {
        let instance: InternalTopologyInstance = serde_json::from_value(row.clone())?;
        let owner = instance
            .owner_path
            .strip_prefix(REL)
            .unwrap_or(&instance.owner_path)
            .trim_start_matches('/');
        let mut edges = instance.topology.directed_edges();
        let id = i64::from(key.term.0);
        visit(id, owner, &instance.topology.components)?;
        let base = model.terms[&key.term].variant_of.unwrap_or(key.term);
        for part in &instance.topology.components {
            let path = fabric_model::internal_graph::component_path(owner, &part.id);
            let path = path.trim_start_matches('/');
            if power.is_empty() || !part.joins_terminals() {
                continue;
            }
            if let Some(chain) = model.chain_of_path_from(base, path) {
                let term = chain
                    .into_iter()
                    .fold(base, |at, cell| model.cells_of(at)[cell as usize].child);
                if let Some(terminals) = power.get(&term) {
                    use fabric_model::conductors::TerminalDirection;
                    use fabric_model::internal_topology::EdgeFlow;
                    part.set_hub_directions(&mut edges, |port| {
                        match terminals.get(port)?.direction {
                            TerminalDirection::Input => Some(EdgeFlow::Forward),
                            TerminalDirection::Output => Some(EdgeFlow::Reverse),
                            _ => None,
                        }
                    });
                }
            }
        }
        if !edges.is_empty() {
            directions.insert((i64::from(key.term.0), owner.to_owned()), edges);
        }
    }
    Ok(directions)
}

/// Historical GraphIR retains undirected incidence. Its accompanying normalized
/// model can additionally prescribe which way a physical step may forward.
pub fn has_declared_directions(model: &fabric_model::normalized::Model) -> Result<bool> {
    Ok(!internal_edge_directions(model, |_, _, _| Ok(()))?.is_empty())
}

pub(super) fn read_internal_edges(
    model: Option<&fabric_model::normalized::Model>,
    graph: &TermGraphs,
    rows: &mut BTreeMap<i64, TermRows>,
    named: &BTreeMap<(i64, String), u32>,
    pins: &PinsByName,
    inherited: &BTreeMap<i64, i64>,
) -> Result<()> {
    let directions = model
        .map(|model| {
            internal_edge_directions(model, |term, owner, parts| {
                let term_rows = rows.get_mut(&term).context("topology owner has no term")?;
                for part in parts.iter().filter(|p| {
                    p.kind == fabric_model::internal_topology::ComponentKind::NetworkAsic
                }) {
                    let path = fabric_model::internal_graph::component_path(owner, &part.id);
                    let path = path.trim_start_matches('/');
                    let vertices = internal_vertices_owned_by(named, term, path);
                    if !vertices.is_empty() {
                        term_rows
                            .internal_switches
                            .insert(path.to_owned(), vertices);
                    }
                }
                Ok(())
            })
        })
        .transpose()?
        .unwrap_or_default();
    let mut resolved = Vec::new();
    let mut conductors = Vec::new();
    for packed in graph.packed("tg_internal_link").iter() {
        let source = packed.int("term")?;
        let targets = std::iter::once(source).chain(
            inherited
                .iter()
                .filter(|(_, donor)| **donor == source)
                .map(|(&term, _)| term),
        );
        for term in targets {
            let owner = packed.text("owner")?;
            let directed = directions.get(&(source, owner.to_owned()));
            let end =
                |path: &str| {
                    terminal_end(rows, pins, term, path)
                .map(InternalEnd::Terminal)
                .or_else(|| {
                    named
                        .get(&(term, path.to_owned()))
                        .copied()
                        .map(InternalEnd::Vertex)
                })
                .with_context(|| {
                    format!("internal topology of term {term} ({owner}) names no vertex at {path}")
                })
                };
            for link in packed.internal_link_items()? {
                if link.what == "conductor" {
                    let path = if owner.is_empty() {
                        link.id
                    } else {
                        fabric_model::internal_graph::component_path(owner, &link.id)
                    };
                    let vertices = internal_vertices_owned_by(named, term, &path);
                    conductors.push((
                        term,
                        path,
                        Conductor {
                            vertices,
                            medium: link.medium,
                            length_nm: link.length_nm,
                            length_unknown: link.length_unknown,
                        },
                    ));
                    continue;
                }
                let a = end(&link.a)?;
                let b = end(&link.b)?;
                // A net-to-external-terminal edge is an internal link in the flat graph.
                // Only a spoke owned by the hub itself is forwarding and contracts away.
                let spoke = link.what == "spoke";
                let attrs = EdgeAttrs {
                    flow: directed
                        .and_then(|edges| edges.get(&link.id))
                        .copied()
                        .unwrap_or_default(),
                    relation: Some(if spoke {
                        Relation::Forwarding
                    } else {
                        Relation::InternalLink
                    }),
                    owner: Some(if spoke {
                        link.b
                            .strip_suffix(fabric_model::internal_graph::NET_SUFFIX)
                            .unwrap_or(owner)
                            .to_owned()
                    } else {
                        owner.to_owned()
                    }),
                    link_identity: (!spoke).then_some(link.id),
                    ..EdgeAttrs::default()
                };
                resolved.push((term, InternalEdge { a, b, attrs }));
            }
        }
    }
    for (term, path, conductor) in conductors {
        rows.get_mut(&term)
            .with_context(|| format!("conductor names unknown term {term}"))?
            .conductors
            .insert(path, conductor);
    }
    for (term, edge) in resolved {
        rows.get_mut(&term)
            .with_context(|| format!("an internal link names unknown term {term}"))?
            .internal_edges
            .push(edge);
    }
    Ok(())
}

pub(super) fn of<'a>(
    rows: &'a mut BTreeMap<i64, TermRows>,
    term: &Val,
) -> Result<&'a mut TermRows> {
    let id = int(term, "a term column")?;
    rows.get_mut(&id)
        .ok_or_else(|| anyhow::anyhow!("a stored row names term {id}, which is not a term"))
}
