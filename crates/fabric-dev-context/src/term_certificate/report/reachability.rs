//! Positive reachability and partition findings rederived from a sealed model.
use anyhow::{Context, Result};
use fabric_engine::build::domains::{DomainSummary, StoredDomainMemberFacts};
use fabric_engine::model_store::StoredModel;
use fabric_engine::term_graph::{
    local_graph::{LocalGraphs, TermRows},
    physical_cuts::WiredComponents,
};
use fabric_model::domain_words::MemberKind;
use std::collections::{BTreeMap, BTreeSet};

type SavedDomainMembers = BTreeMap<usize, Option<StoredDomainMemberFacts>>;

mod partition_cut;
mod repeated_scope;

/// Recompute positive reachability and partition cases from saved terms.
/// Shorted or split domains need additional witnesses.
pub fn rederive_reachability(stored: &StoredModel) -> Result<Vec<fabric_validate::CheckResult>> {
    use fabric_model::normalized::Table;
    if stored.is_physical()
        && stored.graph.row_count("tg_domain") == 0
        && stored.model.present.contains(&Table::DomainDecls)
    {
        if let Some(wiring) =
            fabric_engine::term_graph::physical_cuts::wired_optical_partition(stored, 0)?
        {
            return checked_wiring_domains(stored, &wiring);
        }
    }
    if stored.graph.row_count("tg_domain") == 0
        && stored.graph.row_count("tg_internal_link") != 0
        && !stored
            .model
            .rows
            .keys()
            .any(|key| key.table == Table::DomainDecls)
        && stored.disclosures()?.plane_contracts.is_empty()
    {
        return Ok(inferred_partition(stored, None)?
            .as_ref()
            .map(fabric_validate::graph::word_no_partitions)
            .into_iter()
            .collect());
    }
    rederive_with_contracts(stored, None)
}

pub(super) fn rederive_with_contracts(
    stored: &StoredModel,
    contracts: Option<&fabric_model::disclosures::ProducerDisclosures>,
) -> Result<Vec<fabric_validate::CheckResult>> {
    use fabric_engine::{
        build::domains::domain_summaries,
        term_graph::local_graph::{rows_with_logical_incidence, LocalGraphs},
    };

    if stored.graph.row_count("tg_domain") == 0 {
        return Ok(Vec::new());
    }
    let model = &stored.model;
    let domains = domain_summaries(model, model)?;
    fabric_model::stage_timing::mark("validate_saved_domain_census");
    if domains.is_empty() || domains.iter().any(|class| class.members == 0) {
        return Ok(Vec::new());
    }
    let repeated = domains.iter().any(|class| class.count > 1);
    let rows = rows_with_logical_incidence(model, &stored.graph)?;
    fabric_model::stage_timing::mark("validate_saved_term_rows");
    let graph = LocalGraphs::from_rows(&rows, i64::from(model.root.0))?;
    fabric_model::stage_timing::mark("validate_saved_local_graph");
    if repeated
        && domains
            .iter()
            .any(|domain| domain.count > 1 && domain.members != 1)
    {
        return repeated_scope::rows(stored, &domains, &rows, &graph, contracts);
    }
    if repeated {
        use fabric_analysis::check_summary as cs;
        use fabric_validate::graph::{word_no_partitions, word_reachability};
        let nics = graph.inferred_nic_incidence();
        if nics.unattached != 0 {
            return Ok(Vec::new());
        }
        let Some(([full, fabric], partition)) =
            super::fabric::declared_packet_scope(stored, &rows, &graph, nics.attached)?
        else {
            return Ok(Vec::new());
        };
        return Ok(vec![
            word_reachability(&cs::ReachabilitySummary {
                row: cs::ReachabilityRow::FullMesh,
                outcome: full,
            }),
            word_reachability(&cs::ReachabilitySummary {
                row: cs::ReachabilityRow::FabricOnly,
                outcome: fabric,
            }),
            word_no_partitions(&partition),
        ]);
    }
    individual_domains(
        stored,
        &domains,
        DomainConnections::Routes(&graph, &rows),
        contracts,
    )
}

pub(super) fn checked_wiring_domains(
    stored: &StoredModel,
    wiring: &WiredComponents,
) -> Result<Vec<fabric_validate::CheckResult>> {
    individual_domains(
        stored,
        wiring.domains(),
        DomainConnections::Wiring(wiring),
        None,
    )
}

enum DomainConnections<'a> {
    Routes(&'a LocalGraphs, &'a [TermRows]),
    Wiring(&'a WiredComponents),
}

fn individual_domains(
    stored: &StoredModel,
    domains: &[DomainSummary],
    connections: DomainConnections<'_>,
    contracts: Option<&fabric_model::disclosures::ProducerDisclosures>,
) -> Result<Vec<fabric_validate::CheckResult>> {
    use fabric_analysis::check_summary::{
        PartitionSummary, SummaryOrigin, PARTITION_SAMPLE_DOMAINS,
    };
    use fabric_engine::term_graph::connectivity::{
        Engine, KIND_ENDPOINT, KIND_SWITCH, KIND_VERTEX,
    };
    let model = &stored.model;
    let graph = match connections {
        DomainConnections::Routes(graph, _) => graph,
        DomainConnections::Wiring(w) => &w.graph,
    };
    let mut terms = graph.physical_terms();
    let mut packet_owners = partition_cut::PacketOwners::default();
    let switch_owners = mark_saved_switch_owners(stored, graph, &mut terms, &mut packet_owners)?;
    let packet_proof = switch_owners
        && model.variant_contexts.is_empty()
        && model.context_overrides.is_empty()
        && packet_owners.mark(graph, &mut terms);
    fabric_model::stage_timing::mark("validate_saved_switch_owners");
    terms[graph.root].ports.clear();
    let summary = Engine::default().summarize(&terms, graph.root, &[]);
    fabric_model::stage_timing::mark("validate_saved_physical_components");
    let mut sizes = vec![0; domains.len()];
    let mut owner_counts = vec![0; domains.len()];
    let mut islands = BTreeMap::<u64, u128>::new();
    let mut admitted_cut = packet_proof;
    let mut aligned = true;
    let mut idle = 0u128;
    for (counts, &copies) in &summary.closed_by_counts {
        let vertices = counts.get(&(KIND_VERTEX, 0)).copied().unwrap_or_default();
        let has_switch = counts.contains_key(&(KIND_SWITCH, 0));
        let packet_switches = counts
            .get(&(partition_cut::PACKET_OWNER, 0))
            .copied()
            .unwrap_or(0);
        let mut domains_in_component = 0;
        for (&(kind, index), &count) in counts {
            if kind != KIND_ENDPOINT {
                continue;
            }
            let Some(size) = sizes.get_mut(index as usize) else {
                return Ok(Vec::new());
            };
            if vertices == 0
                || copies != 1
                || *size != 0
                || count != domains[index as usize].members
            {
                return Ok(Vec::new());
            }
            *size = u64::try_from(vertices)?;
            owner_counts[index as usize] = packet_switches;
            domains_in_component += 1;
        }
        if vertices != 0 {
            match domains_in_component {
                1 => {}
                0 if switch_owners && !has_switch => idle += copies,
                0 if packet_proof && has_switch && packet_switches == 0 => {
                    *islands.entry(u64::try_from(vertices)?).or_default() += copies;
                    aligned = false;
                }
                _ => {
                    aligned = false;
                    admitted_cut = false;
                }
            }
        }
    }
    if sizes.contains(&0) {
        return Ok(Vec::new());
    }
    let members = fabric_engine::build::domains::stored_domain_member_facts(stored)?;
    fabric_model::stage_timing::mark("validate_saved_member_kinds");
    let mut ordered: Vec<_> = domains.iter().collect();
    ordered.sort_by_key(|class| &class.first_key);
    let mut checks: Vec<_> = word_connected_domains(
        model,
        &ordered,
        &members,
        fabric_analysis::check_summary::ReachabilityRow::FullMesh,
    )?
    .into_iter()
    .collect();
    if let DomainConnections::Routes(_, rows) = connections {
        checks.extend(saved_fabric_only(
            model, &ordered, &members, rows, &summary,
        )?);
    } else {
        // This graph follows verification that each declared NIC reaches its
        // component through actual cables and switch forwarding.
        checks.extend(word_connected_domains(
            model,
            &ordered,
            &members,
            fabric_analysis::check_summary::ReachabilityRow::FabricOnly,
        )?);
    }
    fabric_model::stage_timing::mark("validate_saved_fabric_components");
    if aligned {
        let components_without_endpoints_or_switches = usize::try_from(idle)?;
        let partition = if sizes.len() == 1 {
            PartitionSummary::Connected {
                num_components: 1,
                vertices: sizes[0],
                components_without_endpoints_or_switches,
            }
        } else {
            sizes.sort_unstable_by(|a, b| b.cmp(a));
            PartitionSummary::Aligned {
                num_components: sizes.len(),
                component_sizes: sizes,
                declared_domains: domains.len(),
                origin: SummaryOrigin::Authored,
                named_sample: domains
                    .iter()
                    .take(PARTITION_SAMPLE_DOMAINS)
                    .map(|class| {
                        class
                            .first_key
                            .strip_prefix("domain:")
                            .unwrap_or(&class.first_key)
                            .to_owned()
                    })
                    .collect(),
                alone_domains: domains.iter().filter(|class| class.members == 1).count(),
                components_without_endpoints_or_switches,
            }
        };
        checks.push(fabric_validate::graph::word_no_partitions(&partition));
    } else if let Some(disclosures) = contracts.filter(|_| {
        domains.len() > 1
            && switch_owners
            && summary
                .closed_by_counts
                .iter()
                .filter(|(counts, _)| {
                    counts
                        .get(&(KIND_VERTEX, 0))
                        .is_some_and(|count| *count > 0)
                })
                .map(|(_, copies)| *copies)
                .sum::<u128>()
                == 1
    }) {
        // Every domain member was accounted for above in a single physical component.
        // Its first domain terminal is consequently the first witness of the short.
        let mut named = Vec::with_capacity(domains.len());
        for domain in domains {
            let name = domain
                .first_key
                .strip_prefix("domain:")
                .unwrap_or(&domain.first_key);
            let Some(first) =
                fabric_engine::build::domains::domain_member_prefix(model, domain.class, 0, 1)?
                    .pop()
            else {
                return Ok(checks);
            };
            named.push((name.to_owned(), first));
        }
        let mut short = PartitionSummary::Shorts {
            num_components: 1,
            declared_domains: domains.len(),
            shorts: vec![fabric_analysis::check_summary::PartitionShort {
                domains: named,
                vertices: sizes[0],
                accepted_by_plane_contract: None,
            }],
        };
        fabric_engine::verilog_isolation::annotate_contract_shorts(
            &mut short,
            &disclosures.contract_domains,
            &disclosures.plane_contracts,
        );
        checks.push(fabric_validate::graph::word_no_partitions(&short));
    } else if admitted_cut && !islands.is_empty() && owner_counts.iter().all(|&count| count != 0) {
        // The flat partition row takes its vocabulary from the first authored
        // key. Physical component membership continues to use the class indices.
        let Some(Some(facts)) = members.get(&ordered[0].class) else {
            return Ok(checks);
        };
        let words = fabric_model::domain_words::Vocabulary::of(&facts.kinds);
        let cut = partition_cut::verify(
            stored,
            graph,
            &terms,
            &connections,
            &packet_owners,
            domains,
            &owner_counts,
            words,
        )?;
        fabric_model::stage_timing::mark("validate_saved_partition_witness");
        for (size, copies) in islands {
            sizes.extend(std::iter::repeat_n(size, usize::try_from(copies)?));
        }
        sizes.sort_unstable_by(|a, b| b.cmp(a));
        checks.push(fabric_validate::graph::word_no_partitions(
            &PartitionSummary::Mismatch {
                global: false,
                num_components: sizes.len(),
                component_sizes: sizes,
                declared_domains: domains.len(),
                origin: SummaryOrigin::Authored,
                components_without_endpoints_or_switches: usize::try_from(idle)?,
                cut: Some(cut),
            },
        ));
    }
    Ok(checks)
}

/// Count a single active physical component and any components containing
/// neither a switch nor a reachability endpoint. Every inferred NIC must be
/// accounted for in that active component.
pub(super) fn single_active_inferred_partition(
    stored: &StoredModel,
    members: u128,
) -> Result<Option<fabric_analysis::check_summary::PartitionSummary>> {
    inferred_partition(stored, Some(members))
}

fn inferred_partition(
    stored: &StoredModel,
    expected_members: Option<u128>,
) -> Result<Option<fabric_analysis::check_summary::PartitionSummary>> {
    use fabric_engine::term_graph::{
        connectivity::{Engine, KIND_ENDPOINT, KIND_SWITCH, KIND_VERTEX},
        local_graph::{rows_for_physical_cuts, LocalGraphs},
    };
    let (rows, inferred) = rows_for_physical_cuts(&stored.model, &stored.graph)?;
    if !inferred {
        return Ok(None);
    }
    let graph = LocalGraphs::from_owned_rows(rows, i64::from(stored.model.root.0))?;
    let members = if let Some(members) = expected_members {
        members
    } else {
        let incidence = graph.inferred_nic_incidence();
        if incidence.unattached != 0 {
            return Ok(None);
        }
        incidence.attached
    };
    if members == 0 {
        return Ok(None);
    }
    let mut terms = graph.physical_terms();
    if !mark_saved_switch_owners(stored, &graph, &mut terms, &mut Default::default())? {
        return Ok(None);
    }
    terms[graph.root].ports.clear();
    let summary = Engine::default().summarize(&terms, graph.root, &[]);
    let mut active = None;
    let mut idle = 0u128;
    for (weights, copies) in summary.closed_by_counts {
        let vertices = weights.get(&(KIND_VERTEX, 0)).copied().unwrap_or(0);
        if vertices == 0 {
            continue;
        }
        let nics = weights.get(&(KIND_ENDPOINT, 0)).copied().unwrap_or(0);
        if nics == 0 && weights.get(&(KIND_SWITCH, 0)).copied().unwrap_or(0) == 0 {
            idle = idle
                .checked_add(copies)
                .context("idle component count overflow")?;
        } else if nics != members || copies != 1 || active.replace(vertices).is_some() {
            return Ok(None);
        }
    }
    let Some(vertices) = active else {
        return Ok(None);
    };
    Ok(Some(
        fabric_analysis::check_summary::PartitionSummary::Connected {
            num_components: 1,
            vertices: u64::try_from(vertices)?,
            components_without_endpoints_or_switches: usize::try_from(idle)?,
        },
    ))
}

/// Conservatively mark switch ownership. An extra marker withholds an idle component witness.
fn mark_saved_switch_owners(
    stored: &StoredModel,
    graph: &fabric_engine::term_graph::local_graph::LocalGraphs,
    terms: &mut [fabric_engine::term_graph::connectivity::LocalGraph],
    packet_owners: &mut partition_cut::PacketOwners,
) -> Result<bool> {
    use fabric_engine::term_graph::connectivity::KIND_SWITCH;
    use fabric_model::{
        internal_graph::component_path,
        internal_topology::{ComponentKind, InternalTopologyInstance},
        normalized::{absolutize_str, Table},
    };
    use std::collections::{BTreeMap, BTreeSet};

    let mut owners = BTreeSet::new();
    for (key, row) in &stored.model.rows {
        match key.table {
            Table::Switches | Table::GraphHierarchy | Table::TopoHierarchy => {
                let switching = key.table == Table::Switches
                    || matches!(
                        row["kind"].as_str(),
                        Some("switch" | "nv_switch" | "nvswitch")
                    );
                if switching {
                    let path = row["path"]
                        .as_str()
                        .context("switch hierarchy has no path")?;
                    owners.insert((
                        key.term,
                        absolutize_str(path, ""),
                        (key.table == Table::Switches && row["tier"].as_str() != Some("nvlink"))
                            || row["kind"].as_str() == Some("switch"),
                    ));
                }
            }
            Table::TopoInstances => {
                let topology: InternalTopologyInstance = serde_json::from_value(row.clone())?;
                for component in &topology.topology.components {
                    if matches!(
                        component.kind,
                        ComponentKind::Switch | ComponentKind::NvSwitch
                    ) {
                        let path = component_path(&topology.owner_path, &component.id);
                        owners.insert((
                            key.term,
                            absolutize_str(&path, ""),
                            component.kind == ComponentKind::Switch,
                        ));
                    }
                }
            }
            _ => {}
        }
    }

    let mut variants = BTreeMap::<_, Vec<_>>::new();
    for (&key, facts) in &stored.model.terms {
        if let Some(base) = facts.variant_of {
            variants.entry(base).or_default().push(key);
        }
    }
    let mut switch_terms = BTreeSet::new();
    for (owner, path, packet) in owners {
        let path = path.trim_start_matches('/');
        for term in
            std::iter::once(owner).chain(variants.get(&owner).into_iter().flatten().copied())
        {
            let Some(&start) = graph.ids.get(&i64::from(term.0)) else {
                return Ok(false);
            };
            let Ok(resolved) = graph.resolve_scope_from(start, path) else {
                return Ok(false);
            };
            if graph.own_vertices[resolved.term] == 0 {
                return Ok(false);
            }
            switch_terms.insert(resolved.term);
            if packet {
                packet_owners.insert(resolved.term);
            }
        }
    }
    for term in switch_terms {
        terms[term]
            .weights
            .extend((0..graph.own_vertices[term]).map(|vertex| (vertex, KIND_SWITCH, 0, 1)));
    }
    Ok(true)
}

fn lone_paths(
    model: &fabric_model::normalized::Model,
    domains: &[&DomainSummary],
) -> Result<Vec<String>> {
    domains
        .iter()
        .take(fabric_analysis::check_summary::REACHABILITY_SAMPLE_ALONE)
        .map(|domain| {
            fabric_engine::build::domains::domain_member_prefix(model, domain.class, 0, 1)?
                .pop()
                .context("single-member domain has no saved member")
        })
        .collect()
}

fn word_connected_domains(
    model: &fabric_model::normalized::Model,
    domains: &[&DomainSummary],
    members: &SavedDomainMembers,
    row: fabric_analysis::check_summary::ReachabilityRow,
) -> Result<Option<fabric_validate::CheckResult>> {
    use fabric_analysis::check_summary as cs;
    use fabric_model::domain_words::Vocabulary;

    let (alone, assessed): (Vec<_>, Vec<_>) = domains
        .iter()
        .copied()
        .partition(|class| class.members == 1);
    let alone_members = if let Some(first) = alone.first() {
        let Some(Some(facts)) = members.get(&first.class) else {
            return Ok(None);
        };
        Some(Vocabulary::of(&facts.kinds).members)
    } else {
        None
    };
    let mut assessed_sample = Vec::new();
    for class in assessed.iter().take(cs::REACHABILITY_SAMPLE_DOMAINS) {
        let Some(Some(facts)) = members.get(&class.class) else {
            return Ok(None);
        };
        assessed_sample.push(cs::DomainFacts {
            name: Some(
                class
                    .first_key
                    .strip_prefix("domain:")
                    .unwrap_or(&class.first_key)
                    .to_owned(),
            ),
            members: Vocabulary::of(&facts.kinds).members,
            count: usize::try_from(class.members)?,
        });
    }
    Ok(Some(fabric_validate::graph::word_reachability(
        &cs::ReachabilitySummary {
            row,
            outcome: cs::ReachabilityOutcome::Reachable(cs::ReachablePass {
                global: false,
                origin: cs::SummaryOrigin::Authored,
                global_endpoints: None,
                assessed_total: assessed.len(),
                assessed_sample,
                alone_total: alone.len(),
                alone_members,
                alone_sample_paths: lone_paths(model, &alone)?,
                other_domains_total: 0,
                other_domains_sample: Vec::new(),
            }),
        },
    )))
}

/// Prove the fabric-only check for individual domains with known terminal kinds. A connected
/// physical graph alone cannot prove this result: the network projection excludes host transit.
fn saved_fabric_only(
    model: &fabric_model::normalized::Model,
    domains: &[&DomainSummary],
    members: &SavedDomainMembers,
    rows: &[fabric_engine::term_graph::local_graph::TermRows],
    physical: &fabric_engine::term_graph::connectivity::Summary,
) -> Result<Option<fabric_validate::CheckResult>> {
    use fabric_analysis::check_summary as cs;
    use fabric_engine::term_graph::{
        connected_saved_nics, connectivity::KIND_ENDPOINT,
        physical_hops::proves_fabric_only_components,
    };
    use fabric_model::domain_words::Vocabulary;
    let nic = BTreeSet::from([MemberKind::Nic]);
    let mut assessed = Vec::new();
    let mut alone = Vec::new();
    let mut other = Vec::new();
    let mut assessed_members_are_nics = true;
    for &class in domains {
        let Some(Some(facts)) = members.get(&class.class) else {
            return Ok(None);
        };
        let name = class
            .first_key
            .strip_prefix("domain:")
            .unwrap_or(&class.first_key);
        if facts.nics > class.members {
            return Ok(None);
        }
        match facts.nics {
            0 => other.push(name.to_owned()),
            1 => {
                let Some(path) = &facts.lone_nic else {
                    return Ok(None);
                };
                alone.push(path.clone());
            }
            nics => {
                assessed_members_are_nics &= nics == class.members;
                assessed.push((class.class, nics, name.to_owned()));
            }
        }
    }

    if !assessed.is_empty() {
        if assessed_members_are_nics && proves_fabric_only_components(model, rows, physical)? {
            fabric_model::stage_timing::mark("validate_saved_fabric_switch_backbone");
        } else {
            let Some(summary) = connected_saved_nics(model, rows)? else {
                return Ok(None);
            };
            let mut counts = BTreeMap::<_, (u128, u128)>::new();
            for (weights, copies) in summary.closed_by_counts {
                for ((kind, domain), members) in weights {
                    if kind == KIND_ENDPOINT {
                        let (components, endpoints) = counts.entry(domain as usize).or_default();
                        *components += copies;
                        *endpoints += copies * members;
                    }
                }
            }
            if assessed
                .iter()
                .any(|(class, members, _)| counts.get(class) != Some(&(1, *members)))
            {
                return Ok(None);
            }
        }
    }
    let outcome = if assessed.is_empty() && alone.is_empty() {
        cs::ReachabilityOutcome::NoNicEndpoints
    } else {
        let nic_members = Vocabulary::of(&nic).members;
        cs::ReachabilityOutcome::Reachable(cs::ReachablePass {
            global: false,
            origin: cs::SummaryOrigin::Authored,
            global_endpoints: None,
            assessed_total: assessed.len(),
            assessed_sample: assessed
                .into_iter()
                .take(cs::REACHABILITY_SAMPLE_DOMAINS)
                .map(|(_, count, name)| {
                    Ok(cs::DomainFacts {
                        name: Some(name),
                        count: usize::try_from(count)?,
                        members: nic_members.clone(),
                    })
                })
                .collect::<Result<_>>()?,
            alone_total: alone.len(),
            alone_members: (!alone.is_empty()).then_some(nic_members),
            alone_sample_paths: alone
                .into_iter()
                .take(cs::REACHABILITY_SAMPLE_ALONE)
                .collect(),
            other_domains_total: other.len(),
            other_domains_sample: other
                .into_iter()
                .take(cs::REACHABILITY_SAMPLE_OTHER_DOMAINS)
                .collect(),
        })
    };
    Ok(Some(fabric_validate::graph::word_reachability(
        &cs::ReachabilitySummary {
            row: cs::ReachabilityRow::FabricOnly,
            outcome,
        },
    )))
}
