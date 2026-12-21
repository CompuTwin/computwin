//! Compare failures of tier vertices against the same intact saved topology.
use super::*;
mod emit;
mod placements;
use fabric_engine::term_graph::local_graph::{
    PhysicalKind, PortNode, TierRole, VClass, VertexInfo,
};
use fabric_graph::Tier;
use placements::RankedPlacements;

fn tier_of(info: &VertexInfo) -> Option<Tier> {
    if info.proxy || info.node != PortNode::Plain {
        return None;
    }
    match (info.physical_kind, info.class, info.tier) {
        (PhysicalKind::Port, VClass::Endpoint, _) => Some(Tier::Compute),
        (PhysicalKind::Port | PhysicalKind::Crossbar, _, Some(TierRole::Leaf)) => Some(Tier::Leaf),
        (PhysicalKind::Port | PhysicalKind::Crossbar, _, Some(TierRole::Spine)) => {
            Some(Tier::Spine)
        }
        (PhysicalKind::Port | PhysicalKind::Crossbar, _, Some(TierRole::Core)) => Some(Tier::Core),
        _ => None,
    }
}

fn candidates(
    graphs: &LocalGraphs,
    tier: Tier,
    mut f: impl FnMut(Terminal) -> Result<()>,
) -> Result<()> {
    let mut vertices = BTreeMap::new();
    for (term, &count) in graphs.own_vertices.iter().enumerate() {
        let mut own = (0..count)
            .filter(|&v| tier_of(&graphs.info[term][v as usize]) == Some(tier))
            .collect::<Vec<_>>();
        if !own.is_empty() {
            own.sort_by_key(|&v| graphs.info[term][v as usize].pin.unwrap_or(u32::MAX));
            vertices.insert(term, own);
        }
    }
    let placements = RankedPlacements::new(graphs, vertices.keys().copied().collect())?;
    placements.visit(|term, path| {
        for &vertex in &vertices[&term] {
            f(Terminal {
                path: path.clone(),
                vertex,
            })?;
        }
        Ok(true)
    })
}

#[derive(Debug)]
struct Row {
    name: String,
    lost: u64,
    failed: u64,
    isolated: u64,
}

/// A pendant NIC cannot lie on a simple path between two surviving vertices.
fn declared_endpoint_count(
    stored: &StoredModel,
    members: u128,
    routing: RoutingPolicy,
) -> Result<Option<u64>> {
    let classes = fabric_engine::build::domains::domain_summaries(&stored.model, &stored.model)?;
    let total = classes
        .iter()
        .try_fold(0u128, |sum, c| {
            sum.checked_add(c.count.checked_mul(c.members)?)
        })
        .context("declared population overflow")?;
    if total != members {
        return Ok(None);
    }
    let Some(coverage) = crate::term_analyze::reachability_from_model(stored, false, routing)?
    else {
        return Ok(None);
    };
    anyhow::ensure!(
        u128::from(coverage.report.compute_count) == members,
        "policy and incidence count different terminal populations"
    );
    let singletons = classes
        .iter()
        .filter(|c| c.members == 1)
        .map(|c| c.count)
        .sum::<u128>();
    // Single-member domains are fully reachable by convention but lose no pairs.
    let count = members
        .checked_sub(singletons)
        .and_then(|n| n.checked_sub(coverage.report.isolated.into()))
        .context("isolated population exceeds the multi-member domain count")?;
    Ok(Some(count.try_into()?))
}
fn pendant_endpoint_losses(
    membership: Option<u128>,
    index: &CableCutIndex,
    stored: &fabric_engine::model_store::StoredModel,
    topology: &Distances<'_>,
    before: &Summary,
    ranked: bool,
) -> Result<Option<u64>> {
    let graphs = &index.graphs;
    let Some(members) = membership else {
        return Ok(None);
    };
    if let Some(nics) = index.inferred_nics {
        if nics != members {
            return Ok(None);
        }
    } else {
        let classes =
            fabric_engine::build::domains::domain_summaries(&stored.model, &stored.model)?;
        let total = classes
            .iter()
            .try_fold(0u128, |sum, c| {
                sum.checked_add(c.count.checked_mul(c.members)?)
            })
            .context("declared population overflow")?;
        if total != members {
            return Ok(None);
        }
        if classes.iter().any(|c| c.count != 1) {
            return Ok(None);
        }
    }
    let routed;
    let components = if ranked {
        let Some(terms) = topology.peak_rank_terms()? else {
            return Ok(None);
        };
        routed = Engine::default().summarize(&terms, graphs.root, &[]);
        &routed
    } else {
        before
    };
    let mut count = 0u128;
    for (&(kind, _, size), &copies) in &components.closed_components {
        if kind == KIND_ENDPOINT && size > 1 {
            count = count
                .checked_add(
                    size.checked_mul(copies)
                        .context("endpoint population overflow")?,
                )
                .context("endpoint total overflow")?;
        }
    }
    Ok(Some(count.try_into()?))
}

/// Resolve the normalized declarations in their own placement contexts. The
/// physical incidence independently attests membership of every terminal.
pub(super) fn domain_terminals(
    graphs: &LocalGraphs,
    inferred_nics: Option<u128>,
    stored: &StoredModel,
    baseline: &Summary,
) -> Result<Vec<Vec<Terminal>>> {
    let topology = Distances::new(graphs);
    let mut domains = Vec::new();
    let mut distinct = BTreeSet::new();
    if let Some(nics) = inferred_nics {
        let mut members = Vec::new();
        candidates(graphs, Tier::Compute, |at| {
            if terminal_member(graphs, &topology, &at)?.is_some() {
                anyhow::ensure!(
                    distinct.insert(at.clone()),
                    "duplicate inferred domain terminal"
                );
                members.push(at);
            }
            Ok(())
        })?;
        anyhow::ensure!(
            members.len() as u128 == nics,
            "inferred physical domain has a different member count"
        );
        domains.push(members);
    } else {
        use fabric_engine::build::domains::{domain_member_prefix, domain_summaries};
        for class in domain_summaries(&stored.model, &stored.model)? {
            let domain = u32::try_from(class.class)?;
            for ordinal in 0..class.count {
                let paths = domain_member_prefix(
                    &stored.model,
                    class.class,
                    ordinal,
                    class.members.try_into()?,
                )?;
                anyhow::ensure!(
                    paths.len() as u128 == class.members,
                    "declared domain has a different physical member count"
                );
                let mut members = Vec::new();
                for name in paths {
                    let (path, _, vertex) = graphs
                        .resolve_terminal(&name)
                        .with_context(|| format!("unresolved reachability terminal {name}"))?;
                    let at = topology
                        .owned(Terminal { path, vertex })
                        .context("missing reachability terminal owner")?;
                    anyhow::ensure!(
                        terminal_member(graphs, &topology, &at)?
                            .is_some_and(|(id, _)| id == domain)
                            && distinct.insert(at.clone()),
                        "terminal {name} is duplicated or disagrees with its declared domain"
                    );
                    members.push(at);
                }
                domains.push(members);
            }
        }
    }
    let weighted: u128 = baseline
        .closed_counts
        .iter()
        .filter(|((k, _), _)| *k == KIND_ENDPOINT)
        .map(|(_, n)| *n)
        .sum();
    anyhow::ensure!(
        weighted == distinct.len() as u128,
        "domain and physical terminal counts disagree"
    );
    Ok(domains)
}

pub(super) fn rank(
    stored: Arc<StoredModel>,
    tier: Tier,
    max: usize,
    routing: RoutingPolicy,
) -> Result<Ranking> {
    let start = std::time::Instant::now();
    let mut index = CableCutIndex::new(&stored)?;
    let ranked = routing == RoutingPolicy::ValleyFree;
    if ranked {
        valley::prepare_roles(&mut index.graphs, &stored.model)?;
    }
    let graphs = &index.graphs;
    let topology = Distances::new(graphs);
    // Every placed vertex comes from a stored term. An absent tier can be
    // answered after policy validation without composing the intact components.
    let empty_ranking = |endpoint_only| -> Result<Ranking> {
        let contracts =
            crate::cmd::ContractView::from_records(stored.disclosures()?.plane_contracts);
        Ok(Ranking {
            tier,
            routing,
            max,
            endpoint_only,
            total: 0,
            rows: Vec::new(),
            owners: 0,
            cutting: Vec::new(),
            thin: 0,
            harmless: 0,
            contracts,
            elapsed: start.elapsed(),
        })
    };
    if index.inferred_nics.is_none()
        && !graphs
            .info
            .iter()
            .zip(&graphs.own_vertices)
            .any(|(vertices, &owned)| {
                vertices[..owned as usize]
                    .iter()
                    .any(|info| tier_of(info) == Some(tier))
            })
    {
        return empty_ranking(0);
    }
    let bidirectional = !graphs.has_directed_edges();
    if bidirectional && tier == Tier::Leaf && stored.disclosures()?.plane_contracts.is_empty() {
        if let Some(losses) =
            fabric_engine::term_graph::analyze::uniform_leaf_failures(&stored, graphs, routing)?
        {
            let mut result =
                emit::from_uniform_leaves(graphs, &topology, losses, empty_ranking(0)?)?;
            result.elapsed = start.elapsed();
            return Ok(result);
        }
    }
    let role = match tier {
        Tier::Leaf => Some(TierRole::Leaf),
        Tier::Spine => Some(TierRole::Spine),
        Tier::Core => Some(TierRole::Core),
        _ => None,
    };
    if let Some(role) = role.filter(|_| bidirectional) {
        if fabric_engine::term_graph::analyze::unaffected_switch_tier(
            &stored, graphs, role, routing,
        )? {
            return empty_ranking(0);
        }
    }
    let members = if bidirectional && tier == Tier::Compute {
        graphs.pendant_nic_domain_membership()
    } else {
        None
    };
    if let Some(members) = members.filter(|_| index.inferred_nics.is_none()) {
        if let Some(count) = declared_endpoint_count(&stored, members, routing)? {
            return empty_ranking(count);
        }
    }
    let mut terms = graphs.physical_terms();
    terms[graphs.root].ports.clear();
    let mut engine = Engine::default();
    let before = engine.summarize(&terms, graphs.root, &[]);
    verify_inferred_members(&before, index.inferred_nics)?;
    let mut batch = None;
    let mut rows = Vec::new();
    let mut endpoint_only = 0;
    let pendant = if tier == Tier::Compute {
        pendant_endpoint_losses(members, &index, &stored, &topology, &before, ranked)?
    } else {
        None
    };
    if let Some(count) = pendant {
        endpoint_only = count;
    } else {
        candidates(graphs, tier, |terminal| {
            let physical_impact = || {
                let selected = [Addr {
                    path: terminal.path.clone(),
                    target: Target::Vertex(terminal.vertex),
                }];
                NamedCableImpact::new(graphs, &terms, &selected)
                    .context("ranked vertex lacks complete physical incidence")
            };
            let mut physical = None;
            let (lost, failed) = if ranked {
                if batch.is_none() {
                    let domains =
                        domain_terminals(&index.graphs, index.inferred_nics, &stored, &before)?;
                    batch = Some(
                        topology
                            .single_failure_pairs(&domains)
                            .context("incomplete policy incidence for ranked failures")?,
                    );
                }
                batch
                    .as_ref()
                    .and_then(|map| map.get(&terminal))
                    .copied()
                    .unwrap_or_default()
            } else {
                let impact = physical.insert(physical_impact()?);
                let after = engine.summarize(&terms, graphs.root, &impact.cuts);
                let removed = impact.removed(&mut engine, &index.suppliers, false)?;
                match impact.forwarding_loss(&index.suppliers)? {
                    Some(loss) => (loss.lost_pairs, loss.failed_pairs),
                    None => (
                        lost_required_pairs(&before, &after, &removed)?,
                        removed.required_pairs,
                    ),
                }
            };
            if lost > 0 {
                let impact = match physical {
                    Some(impact) => impact,
                    None => physical_impact()?,
                };
                let original = probe(graphs, &terms, &mut engine, &[], &impact.adjacent);
                rows.push(Row {
                    name: topology
                        .name(&terminal)
                        .context("ranked vertex has no physical name")?,
                    lost: lost.try_into()?,
                    failed: failed.try_into()?,
                    isolated: impact.newly_isolated(&mut engine, &original).try_into()?,
                });
            } else if failed > 0 {
                endpoint_only += 1;
            }
            Ok(())
        })?;
    }
    // The tier list already has the native device/port order. A stable sort retains equal witnesses.
    rows.sort_by_key(|r| std::cmp::Reverse((r.lost, r.isolated)));
    let selector = vertex::Selector::new(graphs, &stored.model)?;
    let mut seen = BTreeSet::new();
    let mut cutting = Vec::new();
    let mut thin = 0;
    let mut harmless = 0;
    for row in &rows {
        let Some(name) = selector.owner_of_vertex(&row.name) else {
            continue;
        };
        if !seen.insert(name) || seen.len() > crate::cmd::CRITICAL_DEVICES_JUDGED {
            continue;
        }
        let cuts = selector.cuts(name);
        anyhow::ensure!(
            !cuts.is_empty(),
            "ranked device has no owned vertices: {name}"
        );
        let impact = NamedCableImpact::new(graphs, &terms, &cuts)
            .context("incomplete physical device incidence")?;
        let after = engine.summarize(&terms, graphs.root, &impact.cuts);
        let removed = impact.removed(&mut engine, &index.suppliers, false)?;
        let original = probe(graphs, &terms, &mut engine, &[], &impact.adjacent);
        let DeviceImpact::Complete(devices) = affected_devices(
            &impact,
            &mut engine,
            &before,
            &after,
            &original,
            &index.suppliers,
            &removed,
            impact.forwarding_loss(&index.suppliers)?.as_ref(),
        )?
        else {
            anyhow::bail!("incomplete ranked device impact");
        };
        if !devices.cut_off.is_empty() {
            cutting.push((
                name.to_string(),
                devices.cut_off.len(),
                devices.degraded.len(),
            ));
        } else if !devices.degraded.is_empty() {
            thin += 1;
        } else {
            harmless += 1;
        }
    }
    let mut contracts =
        crate::cmd::ContractView::from_records(stored.disclosures()?.plane_contracts);
    contracts.index_ranked_ports(stored, rows.iter().map(|r| r.name.as_str()))?;
    let owners = seen.len();
    let elapsed = start.elapsed();
    Ok(Ranking {
        tier,
        routing,
        max,
        endpoint_only,
        total: rows.len(),
        rows,
        owners,
        cutting,
        thin,
        harmless,
        contracts,
        elapsed,
    })
}
pub(super) struct Ranking {
    tier: Tier,
    routing: RoutingPolicy,
    max: usize,
    endpoint_only: u64,
    total: usize,
    rows: Vec<Row>,
    owners: usize,
    cutting: Vec<(String, usize, usize)>,
    thin: usize,
    harmless: usize,
    contracts: crate::cmd::ContractView,
    elapsed: std::time::Duration,
}
impl Ranking {
    pub(super) fn print(self) {
        let Ranking {
            tier,
            routing,
            max,
            endpoint_only,
            total,
            rows,
            owners,
            cutting,
            thin,
            harmless,
            contracts,
            elapsed,
        } = self;

        crate::cmd::print_ranked_devices(
            &format!("{tier:?}"),
            owners,
            owners.min(crate::cmd::CRITICAL_DEVICES_JUDGED),
            &cutting,
            thin,
            harmless,
        );
        crate::cmd::print_ranked_vertices(
            tier,
            routing,
            total,
            max,
            endpoint_only,
            rows.iter().take(max).map(|r| {
                (
                    crate::cmd::critical_vertex_label(&r.name),
                    r.lost,
                    r.failed,
                    r.isolated,
                )
            }),
        );
        crate::cmd::print_named_contract_judgement(
            &contracts,
            rows.iter().map(|r| (r.name.clone(), r.lost)),
            max,
        );
        println!("  Time: {:.2}s", elapsed.as_secs_f64());
    }
}
