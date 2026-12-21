//! Replay bridge findings for declared data scopes.
use anyhow::Result;
use fabric_analysis::check_summary::BRIDGE_SAMPLE;
use fabric_engine::{
    build::{
        design_rows::{
            saved_contract_bridge_summary, saved_direct_contract_bridge_summary,
            saved_power_bridge_summary,
        },
        domains::{
            domain_summaries, paired_bridges::direct_pair_cuts, stored_domain_member_kinds,
            SharedIsland,
        },
        power_budget::{saved_power_conductors_absent, wiring_variant_terms},
        routes::saved_passive_routes_are_inactive,
    },
    model_store::StoredModel,
    term_graph::{
        local_graph::{
            rows_with_logical_cut_names, rows_with_logical_incidence, separated_saved_nvlink,
            LocalGraphs,
        },
        physical_cuts::{
            bridge_domain_scopes, bridge_facts, compact_routed_optical_cuts, direct_bridge_facts,
            restore_family_route_units, restore_saved_route_units, scoped_bridge_facts,
            summarize_bridge_facts,
        },
    },
};
use fabric_model::{
    domain_words::{MemberKind, Vocabulary},
    isolation::ContractRecord,
    normalized::Table,
};

pub fn rederive_bridges(stored: &StoredModel) -> Result<Option<fabric_validate::CheckResult>> {
    Ok(rederive_bridges_and_isolation(stored)?.0)
}

/// Reuse one contract replay when the saved report only has partial coverage.
pub fn rederive_bridges_and_isolation(
    stored: &StoredModel,
) -> Result<(
    Option<fabric_validate::CheckResult>,
    Vec<fabric_validate::CheckResult>,
)> {
    use fabric_verify::producer_checks::{producer_checks, ISOLATION_INDEPENDENCE_CHECK};

    let disclosures = stored.disclosures()?;
    if !disclosures.isolation_contracts.is_empty() {
        let Some(disclosures) = super::composed_contracts::rederive_disclosures(stored)? else {
            return Ok((None, Vec::new()));
        };
        let bridge = rederive_bridges_with_contracts(stored, &disclosures.plane_contracts)?;
        let isolation = producer_checks(&disclosures)
            .into_iter()
            .filter(|check| check.check_name() == ISOLATION_INDEPENDENCE_CHECK.name())
            .collect();
        return Ok((bridge, isolation));
    }
    Ok((rederive_bridges_with_contracts(stored, &[])?, Vec::new()))
}

pub(super) fn rederive_bridges_with_contracts(
    stored: &StoredModel,
    contracts: &[ContractRecord],
) -> Result<Option<fabric_validate::CheckResult>> {
    Ok(bridge_check(stored, contracts, None)?.map(|(check, _)| check))
}

pub(super) fn rederive_routed_bridges(
    stored: &StoredModel,
    contracts: &[ContractRecord],
    reachability: &[fabric_validate::CheckResult],
) -> Result<Option<(fabric_validate::CheckResult, LocalGraphs)>> {
    Ok(bridge_check(stored, contracts, Some(reachability))?
        .and_then(|(check, graph)| graph.map(|graph| (check, graph))))
}

fn bridge_check(
    stored: &StoredModel,
    contracts: &[ContractRecord],
    reachability: Option<&[fabric_validate::CheckResult]>,
) -> Result<Option<(fabric_validate::CheckResult, Option<LocalGraphs>)>> {
    let derive_families = reachability.is_some();
    let model = &stored.model;
    if fabric_engine::build::design_rows::legacy_rack_unit_bridge_row(
        model,
        &stored.evidence_level,
        &stored.checks,
    )
    .is_some()
    {
        return Ok(None);
    }
    if stored.graph.row_count("tg_domain") == 0 {
        return Ok(None);
    }
    let logical = model
        .rows
        .keys()
        .any(|row| row.table == Table::TopoLogicalLinks);
    if logical && (!model.variant_contexts.is_empty() || !model.context_overrides.is_empty()) {
        return Ok(None);
    }

    if contracts.is_empty() {
        // A configured power cap reports draw and headroom. Every other
        // disclosure needs its own proof to judge physical cuts.
        let mut disclosures = stored.disclosures()?;
        disclosures.power_budgets.clear();
        if disclosures != Default::default() {
            return Ok(None);
        }
    }
    let domains = domain_summaries(model, model)?;
    let kinds = stored_domain_member_kinds(stored)?;
    let repeated = domains.iter().any(|domain| domain.count > 1);
    let repeated_singletons = repeated
        && !logical
        && !contracts.is_empty()
        && domains
            .iter()
            .all(|domain| domain.count == 1 || domain.members == 1);
    let repeated_multi = repeated && !repeated_singletons;
    if repeated_multi && (logical || !contracts.is_empty()) {
        return Ok(None);
    }
    let nic_pairs = domains.iter().all(|domain| {
        domain.members == 2
            && kinds
                .get(&domain.class)
                .and_then(Option::as_ref)
                .is_some_and(|kinds| kinds.len() == 1 && kinds.contains(&MemberKind::Nic))
    });
    // Switch-port pairs use the specialized named-member proof. NIC pairs use
    // the same per-placement physical cut fold as larger NIC domains.
    if repeated_multi && !nic_pairs && domains.iter().all(|domain| domain.members == 2) {
        let rows = rows_with_logical_incidence(model, &stored.graph)?;
        let graph = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0))?;
        let Some(cuts) = direct_pair_cuts(model, &graph, BRIDGE_SAMPLE)? else {
            return Ok(None);
        };
        let summary = summarize_bridge_facts(&cuts, |domain| {
            kinds
                .get(&(domain as usize))
                .and_then(Option::as_ref)
                .map(Vocabulary::of)
        })?;
        return Ok(summary.map(|summary| {
            (
                fabric_validate::graph::word_no_bridges(&summary),
                derive_families.then_some(graph),
            )
        }));
    }
    let nic_only = |kinds: &std::collections::BTreeSet<MemberKind>| {
        kinds.len() == 1 && kinds.contains(&MemberKind::Nic)
    };
    let mut all_nics = true;
    if domains.is_empty()
        || domains.iter().any(|domain| {
            domain.members == 0
                || kinds.get(&domain.class).is_none_or(|kinds| {
                    kinds.as_ref().is_none_or(|kinds| {
                        let nics = nic_only(kinds);
                        all_nics &= nics;
                        (!contracts.is_empty() && !nics)
                            || (logical
                                && (kinds.is_empty()
                                    || kinds.iter().any(|kind| {
                                        matches!(kind, MemberKind::Protocol(protocol)
                                            if !matches!(protocol.as_str(), "ethernet" | "infiniband"))
                                    })))
                    })
                })
        })
    {
        return Ok(None);
    }
    let mut rows = if logical {
        rows_with_logical_cut_names(model, &stored.graph)?
    } else {
        rows_with_logical_incidence(model, &stored.graph)?
    };
    let power_parts = model.rows.keys().any(|row| row.table == Table::PowerParts);
    let power_domains = kinds
        .values()
        .filter_map(Option::as_ref)
        .any(|kinds| Vocabulary::of(kinds).conductor == "power cord");
    // A proved packet contract can use the normal bridge fold beside power
    // parts that only consume or export. Keep the entire physical graph so
    // harmless internal cuts and the contract's witnesses are still counted.
    let packet_contract = power_parts
        && !contracts.is_empty()
        && all_nics
        && !logical
        && !repeated_multi
        && saved_power_conductors_absent(stored)?;
    if power_domains || (power_parts && !packet_contract) {
        if repeated_multi || logical || !contracts.is_empty() {
            return Ok(None);
        }
        return Ok(saved_power_bridge_summary(stored, &domains, &kinds, rows)?
            .as_ref()
            .map(|summary| (fabric_validate::graph::word_no_bridges(summary), None)));
    }
    let sample = BRIDGE_SAMPLE.max(contracts.iter().map(|contract| contract.cuts.len()).sum());
    // Both report paths restore the same route families for passive panels.
    let passive_routes = !logical
        && fabric_engine::build::power_budget::rack_unit_contexts_preserve_wiring(model)
        && (model.variant_contexts.is_empty() || wiring_variant_terms(model).is_some())
        && model.rows.keys().any(|row| row.table == Table::Panels)
        && !saved_passive_routes_are_inactive(model)?;
    // All lanes of a breakout cable fail as one physical unit, including when
    // they terminate on different switches covered by a plane contract.
    let routed = passive_routes
        || !contracts.is_empty()
            && model
                .rows
                .iter()
                .any(|(key, row)| key.table == Table::CableTypes && !row["harness"].is_null());
    // Lexical attachment order is also loss order when every domain is
    // connected and has the same number of members.
    let connected = reachability.is_some_and(|checks| {
        checks
            .iter()
            .any(|check| check.check_name() == "graph.fabric_only_reachability" && check.passed)
    });
    let compact = if logical
        && connected
        && all_nics
        && domains.iter().all(|d| d.members == domains[0].members)
    {
        let graph = LocalGraphs::from_rows(&rows, i64::from(model.root.0))?;
        let nic_count = domains.iter().map(|domain| domain.members).sum::<u128>();
        let cuts = compact_routed_optical_cuts(stored, &rows, &graph, sample)?;
        cuts.filter(|cuts| cuts.attachment == nic_count)
            .map(|cuts| (graph, cuts))
    } else {
        None
    };
    let (graph, mut cuts, direct) = if let Some((graph, cuts)) = compact {
        (graph, cuts, false)
    } else {
        if logical {
            let restored = if derive_families {
                restore_family_route_units(stored, &mut rows)?
            } else {
                restore_saved_route_units(model, &mut rows)?
            };
            if !restored {
                return Ok(None);
            }
        } else if routed && !restore_family_route_units(stored, &mut rows)? {
            return Ok(None);
        }
        if repeated_multi {
            let graph = LocalGraphs::from_rows(&rows, i64::from(model.root.0))?;
            let cuts = if let Some(scopes) = bridge_domain_scopes(model, &graph, &rows)? {
                scoped_bridge_facts(&graph, sample, !routed, &scopes)
            } else if all_nics && !routed && !derive_families {
                let Some(islands) = SharedIsland::prove(model, &graph)? else {
                    return Ok(None);
                };
                fabric_engine::term_graph::hold_to_derivation(stored)?;
                islands.cuts(model, &rows, sample)?
            } else {
                None
            };
            let Some(cuts) = cuts else {
                return Ok(None);
            };
            let summary = summarize_bridge_facts(&cuts, |domain| {
                kinds
                    .get(&(domain as usize))
                    .and_then(Option::as_ref)
                    .map(Vocabulary::of)
            })?;
            return Ok(summary.map(|summary| {
                (
                    fabric_validate::graph::word_no_bridges(&summary),
                    derive_families.then_some(graph),
                )
            }));
        }
        let graph = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0))?;
        if repeated_singletons {
            let expected = domains
                .iter()
                .map(|domain| Ok((u32::try_from(domain.class)?, (domain.members, domain.count))))
                .collect::<Result<_>>()?;
            if super::fabric::domain_component_sizes(&graph.physical_components(), &expected)?
                .is_none()
            {
                return Ok(None);
            }
        }
        if logical && !separated_saved_nvlink(stored, &graph)? {
            return Ok(None);
        }
        // The display still needs its full sample after judged degraded
        // cable units have been removed from the list of losing bridges.
        let possible = contracts
            .iter()
            .flat_map(|record| &record.cuts)
            .filter(|cut| matches!(cut.element_kind.as_str(), "assembly" | "cable"))
            .count();
        let direct = (!logical && (!routed || !contracts.is_empty()))
            .then(|| {
                direct_bridge_facts(&graph, sample.max(BRIDGE_SAMPLE.saturating_add(possible)))
            })
            .flatten()
            .filter(|cuts| cuts.shared_segments == 0);
        if let Some(cuts) = direct {
            (graph, cuts, true)
        } else if logical || routed {
            // GraphIR judges the complete route as a bridge unit. A segment shared
            // by multiple units is counted separately and has no cut verdict.
            let Some(cuts) = bridge_facts(&graph, sample, &[]) else {
                return Ok(None);
            };
            (graph, cuts, false)
        } else {
            return Ok(None);
        }
    };
    if !contracts.is_empty() {
        cuts.attachment_sample.truncate(BRIDGE_SAMPLE);
        let summary = if direct {
            saved_direct_contract_bridge_summary(&cuts, contracts)?
        } else {
            saved_contract_bridge_summary(&cuts, contracts)?
        };
        return Ok(summary.as_ref().map(|summary| {
            (
                fabric_validate::graph::word_no_bridges(summary),
                derive_families.then_some(graph),
            )
        }));
    }
    let Some(summary) = summarize_bridge_facts(&cuts, |domain| {
        kinds
            .get(&(domain as usize))
            .and_then(Option::as_ref)
            .map(Vocabulary::of)
    })?
    else {
        return Ok(None);
    };
    Ok(Some((
        fabric_validate::graph::word_no_bridges(&summary),
        derive_families.then_some(graph),
    )))
}
