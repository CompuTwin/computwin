//! Saved findings for named domains with several terminals in each closed owner.
use super::super::fabric;
use anyhow::{Context, Result};
use fabric_analysis::check_summary as cs;
use fabric_engine::{
    build::domains::{stored_domain_member_facts, DomainListing, DomainSummary, SharedIsland},
    model_store::StoredModel,
    term_graph::{
        connected_saved_nic_graph, connected_saved_nics,
        local_graph::{LocalGraphs, TermRows},
        physical_cuts::separated_repeated_domain_scopes,
    },
};
use fabric_model::{disclosures::ProducerDisclosures, domain_words::Vocabulary, normalized::Table};
use fabric_validate::{
    graph::{word_no_partitions, word_reachability},
    CheckResult,
};
use std::collections::BTreeMap;

pub(super) fn rows(
    stored: &StoredModel,
    domains: &[DomainSummary],
    rows: &[TermRows],
    graph: &LocalGraphs,
    contracts: Option<&ProducerDisclosures>,
) -> Result<Vec<CheckResult>> {
    let model = &stored.model;
    if contracts.is_some()
        || model
            .rows
            .keys()
            .any(|row| row.table == Table::TopoLogicalLinks)
        || !graph.terms[graph.root].ports.is_empty()
    {
        return Ok(Vec::new());
    }
    let isolated = separated_repeated_domain_scopes(model, graph, rows)?.is_some();
    let shared = if isolated {
        None
    } else {
        SharedIsland::prove(model, graph)?
    };
    if !isolated && shared.is_none() {
        return Ok(Vec::new());
    }
    if shared.is_some() {
        fabric_engine::term_graph::hold_to_derivation(stored)?;
    }
    let members = stored_domain_member_facts(stored)?;
    let mut physical_counts = BTreeMap::new();
    let mut nic_counts = BTreeMap::new();
    let mut declared = 0u128;
    for domain in domains {
        let id = u32::try_from(domain.class)?;
        let Some(Some(facts)) = members.get(&domain.class) else {
            return Ok(Vec::new());
        };
        // The packet graph is a subgraph of the proved physical owners.
        // Other placements cannot supply any NICs to this owner's census.
        if !(2..=domain.members).contains(&facts.nics)
            || (shared.is_some() && facts.nics != domain.members)
            || !domain.first_key.starts_with("domain:")
        {
            return Ok(Vec::new());
        }
        declared = declared
            .checked_add(domain.count)
            .context("domain population overflow")?;
        physical_counts.insert(id, (domain.members, domain.count));
        nic_counts.insert(id, (facts.nics, domain.count));
    }
    if let Some(island) = &shared {
        let Some(network) = connected_saved_nic_graph(model, rows)? else {
            return Ok(Vec::new());
        };
        if !island.packet_connected(&network) {
            return Ok(Vec::new());
        }
    } else {
        let Some(network) = connected_saved_nics(model, rows)? else {
            return Ok(Vec::new());
        };
        if !fabric::connected(&network, &nic_counts) {
            return Ok(Vec::new());
        }
    }
    let listing = DomainListing::for_report(model)?;
    let sample = listing.first_matching(
        model,
        cs::REACHABILITY_SAMPLE_DOMAINS.max(cs::PARTITION_SAMPLE_DOMAINS),
        |_| true,
    )?;
    let declared = usize::try_from(declared)?;
    let partition = if let Some(island) = shared {
        island.partitions(model)?
    } else {
        let Some(partition) = fabric::declared_partitions(
            &graph.physical_components(),
            &physical_counts,
            declared,
            0,
            sample
                .iter()
                .take(cs::PARTITION_SAMPLE_DOMAINS)
                .map(|domain| report_name(&domain.reference.name))
                .collect(),
        )?
        else {
            return Ok(Vec::new());
        };
        partition
    };

    let reachability = |row, nic_only| -> Result<CheckResult> {
        let assessed_sample = sample
            .iter()
            .take(cs::REACHABILITY_SAMPLE_DOMAINS)
            .map(|domain| {
                let facts = members[&domain.position.0]
                    .as_ref()
                    .context("a sampled domain has no member roles")?;
                let (members, count) = if nic_only {
                    ("NICs".to_owned(), facts.nics)
                } else {
                    (Vocabulary::of(&facts.kinds).members, domain.members)
                };
                Ok(cs::DomainFacts {
                    name: Some(report_name(&domain.reference.name)),
                    members,
                    count: usize::try_from(count)?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(word_reachability(&cs::ReachabilitySummary {
            row,
            outcome: cs::ReachabilityOutcome::Reachable(cs::ReachablePass {
                global: false,
                origin: cs::SummaryOrigin::Authored,
                global_endpoints: None,
                assessed_total: declared,
                assessed_sample,
                alone_total: 0,
                alone_members: None,
                alone_sample_paths: Vec::new(),
                other_domains_total: 0,
                other_domains_sample: Vec::new(),
            }),
        }))
    };

    Ok(vec![
        reachability(cs::ReachabilityRow::FullMesh, false)?,
        reachability(cs::ReachabilityRow::FabricOnly, true)?,
        word_no_partitions(&partition),
    ])
}

fn report_name(key: &str) -> String {
    key.strip_prefix("domain:").unwrap_or(key).to_owned()
}
