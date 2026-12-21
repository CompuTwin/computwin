use anyhow::Result;
use fabric_engine::model_store::StoredModel;
use fabric_engine::term_graph::failure_checks::{FailureCheck, FailureQuotient};
use fabric_graph::VertexId;
use fabric_validate::graph::FabricOnlyNMinus1Resilience as Finding;
use fabric_validate::{CheckResult, CheckSeverity};
use serde_json::{json, Value};
use std::sync::Arc;

pub(crate) fn recompute(
    stored: Arc<StoredModel>,
    requested: [bool; 2],
) -> Result<Option<Vec<CheckResult>>> {
    let selected = [false, true]
        .into_iter()
        .zip(requested)
        .filter_map(|(per_nic, requested)| requested.then_some(per_nic));
    let Some(check) = FailureCheck::prepare(Arc::clone(&stored))? else {
        if let Some((_, members)) = fabric_engine::term_graph::inferred_nics_without_peers(&stored)?
        {
            let domains = usize::try_from(members)?;
            return Ok(Some(
                selected
                    .map(|mode| {
                        let descriptor = Finding::descriptor_for(mode);
                        if members == 0 {
                            Finding::no_nics(descriptor)
                        } else {
                            Finding::vacuous(descriptor, domains)
                        }
                    })
                    .collect(),
            ));
        }
        let Some(member) = invalid_packet_scope_member(&stored)? else {
            return Ok(None);
        };
        return Ok(Some(
            selected
                .map(|mode| {
                    Finding::descriptor_for(mode).fail(
                        CheckSeverity::Error,
                        format!(
                            "required compute NIC {member} must be directly owned by a Compute"
                        ),
                    )
                })
                .collect(),
        ));
    };
    let simple = |word: fn(fabric_validate::CheckDescriptor) -> CheckResult| {
        selected
            .clone()
            .map(|mode| word(Finding::descriptor_for(mode)))
            .collect()
    };
    if check.nics == 0 {
        return Ok(Some(simple(Finding::no_nics)));
    }
    let domains = check.domain_count();
    if check.domain_classes().all(|(members, _)| members < 2) {
        return Ok(Some(
            selected
                .map(|mode| Finding::vacuous(Finding::descriptor_for(mode), domains))
                .collect(),
        ));
    }
    let full = match affordable_work(&check, requested) {
        Ok(full) => full,
        Err(findings) => return Ok(Some(findings)),
    };

    let Some(quotient) = check.quotient()? else {
        return Ok(None);
    };
    let baseline = quotient.disconnected(None, false);
    if !baseline.is_empty() {
        let witnesses = witnesses(&quotient, &baseline);
        return Ok(Some(
            selected
                .map(|mode| {
                    Finding::baseline_failed(
                        Finding::descriptor_for(mode),
                        domains,
                        witnesses.clone(),
                    )
                })
                .collect(),
        ));
    }
    Ok(Some(
        selected
            .map(|mode| {
                let result = quotient.removals(mode);
                let samples = result
                    .samples
                    .into_iter()
                    .map(|failure| {
                        json!({
                            "switch": failure.owner,
                            "switch_id": format!("{:016x}", failure.id.raw()),
                            "ports_removed": failure.ports,
                            "vertices_removed": failure.vertices,
                            "sample_unreachable": witnesses(&quotient, &failure.pairs),
                        })
                    })
                    .collect();
                Finding::switch_result(mode, check.switches, domains, full, result.failed, samples)
            })
            .collect(),
    ))
}

/// An over-budget finding depends only on an exact census of the installed wiring.
pub(crate) fn primary_budget_refusal(
    stored: Arc<StoredModel>,
    requested: [bool; 2],
) -> Result<Option<Vec<CheckResult>>> {
    let Some(check) = FailureCheck::prepare(stored)? else {
        return Ok(None);
    };
    // Empty and singleton domains have a verdict before the work limit applies.
    if check.nics == 0 || check.domain_classes().all(|(members, _)| members < 2) {
        return Ok(None);
    }
    Ok(affordable_work(&check, requested).err())
}

fn affordable_work(check: &FailureCheck, requested: [bool; 2]) -> Result<u128, Vec<CheckResult>> {
    let baseline = Finding::estimated_work_for_domain_classes(
        0,
        check.vertices,
        check.edges,
        check.domain_classes(),
    );
    let full = Finding::estimated_work_for_domain_classes(
        check.switches,
        check.vertices,
        check.edges,
        check.domain_classes(),
    );
    let (work, switches) = if baseline > Finding::MAX_ESTIMATED_WORK {
        (baseline, None)
    } else if full > Finding::MAX_ESTIMATED_WORK {
        (full, Some(check.switches))
    } else {
        return Ok(full);
    };
    Err([false, true]
        .into_iter()
        .zip(requested)
        .filter(|(_, selected)| *selected)
        .map(|(mode, _)| Finding::budget_failure(Finding::descriptor_for(mode), work, switches))
        .collect())
}

/// The independent graph checks its physical work cap and any earlier
/// disconnected NIC pairs before it reports this scope error. Prove the
/// earlier obligations from the same normalized graph used for validation.
fn invalid_packet_scope_member(stored: &StoredModel) -> Result<Option<VertexId>> {
    use fabric_engine::{
        build::{
            domains::{domain_summaries, first_non_nic_domain_member},
            power_budget::wiring_variant_terms,
        },
        term_graph::{
            hold_to_derivation,
            local_graph::{rows_with_logical_incidence, LocalGraphs},
        },
    };
    use fabric_model::{
        internal_topology::{ComponentKind, InternalTopologyInstance},
        normalized::Table,
    };

    let model = &stored.model;
    // The presence flags also record an explicitly empty table.
    let has_materialized_connectivity = model
        .rows
        .keys()
        .any(|key| matches!(key.table, Table::Connections | Table::Connectors));
    if !model.placements.is_empty()
        || !model.context_overrides.is_empty()
        || !model.placement_overrides.is_empty()
        || has_materialized_connectivity
        || !model.rows.keys().any(|key| key.table == Table::DomainDecls)
        || model.root_facts.contains_key("internal_topology")
        || model
            .root_facts
            .get("groups")
            .is_some_and(|rows| rows.as_array().is_none_or(|rows| !rows.is_empty()))
    {
        return Ok(None);
    }
    // Domain roles read the base binding. A metadata-only variant may
    // share that role when its effective wiring, ports and binding agree.
    let has_variants = !model.variant_contexts.is_empty()
        || model.terms.values().any(|term| term.variant_of.is_some());
    if has_variants
        && (wiring_variant_terms(model).is_none()
            || model.terms.iter().any(|(key, term)| {
                term.variant_of.is_some_and(|base| {
                    stored
                        .bindings
                        .terms
                        .get(key)
                        .is_some_and(|binding| stored.bindings.terms.get(&base) != Some(binding))
                })
            }))
    {
        return Ok(None);
    }
    let Some((member, needs_nic_pair_proof)) = first_non_nic_domain_member(stored)? else {
        return Ok(None);
    };
    let domains = domain_summaries(model, model)?;
    if domains.iter().all(|domain| domain.members < 2) {
        // GraphIR does not inspect the member roles of an entirely singleton scope.
        return Ok(None);
    }
    hold_to_derivation(stored)?;
    let rows = rows_with_logical_incidence(model, &stored.graph)?;
    let graph = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0))?;
    let Ok(degrees) = graph.physical_degrees(&[]) else {
        return Ok(None);
    };
    let (vertices, incidences) =
        degrees
            .histogram
            .into_iter()
            .fold((0u128, 0u128), |(v, e), (degree, copies)| {
                (
                    v.saturating_add(copies),
                    e.saturating_add(copies.saturating_mul(u128::from(degree))),
                )
            });
    let (Ok(vertices), Ok(edges)) = (u32::try_from(vertices), u32::try_from(incidences / 2)) else {
        return Ok(None);
    };
    if incidences % 2 != 0 {
        return Ok(None);
    }

    // A removal group is an owned Switch hierarchy node. Use an upper
    // bound on that population, counting every possible internal child.
    let mut switch_bound = 0u128;
    for (key, value) in &model.rows {
        let local = match key.table {
            Table::GraphHierarchy => u128::from(value["kind"] == "switch"),
            Table::Switches => 1,
            Table::TopoInstances => {
                let instance: InternalTopologyInstance = serde_json::from_value(value.clone())?;
                // Switch removal groups are typed switch ancestors. A pin,
                // internal link or forwarding component is not such a group.
                instance
                    .topology
                    .components
                    .iter()
                    .filter(|component| component.kind == ComponentKind::Switch)
                    .count() as u128
            }
            _ => continue,
        };
        switch_bound =
            switch_bound.saturating_add(local.saturating_mul(model.placement_counts[&key.term]));
    }
    let Ok(switch_bound) = usize::try_from(switch_bound) else {
        return Ok(None);
    };
    let work = Finding::estimated_work_for_domain_classes(
        switch_bound,
        u64::from(vertices),
        u64::from(edges),
        domains.iter().map(|domain| (domain.members, domain.count)),
    );
    if work > Finding::MAX_ESTIMATED_WORK {
        return Ok(None);
    }
    if needs_nic_pair_proof {
        let reachable = crate::term_certificate::rederive_reachability(stored)?;
        let packet_domains_connected = reachable
            .iter()
            .any(|row| row.check_name() == "graph.fabric_only_reachability" && row.passed);
        if !packet_domains_connected {
            return Ok(None);
        }
    }
    Ok(Some(VertexId::from_path(&member)))
}

fn witnesses(quotient: &FailureQuotient, pairs: &[(u32, usize, usize)]) -> Vec<Value> {
    pairs
        .iter()
        .map(|&(domain, source, member)| {
            let source = quotient.nic_path(source);
            let member = quotient.nic_path(member);
            json!({
                "domain": domain,
                "source": VertexId::from_path(source).to_string(),
                "unreachable": VertexId::from_path(member).to_string(),
                "source_path": source,
                "unreachable_path": member,
            })
        })
        .collect()
}
