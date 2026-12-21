use super::{ReachabilityAnswer, StoredModel};
use anyhow::Result;
use fabric_analysis::failure::TierReachabilityReport;

pub(super) fn report(
    stored: &StoredModel,
    rows: &[fabric_engine::term_graph::local_graph::TermRows],
    classes: &[fabric_engine::build::domains::DomainSummary],
    required_pairs: u64,
    compute_count: u64,
    routing: fabric_analysis::RoutingPolicy,
) -> Result<Option<ReachabilityAnswer>> {
    let Some(domains) = fabric_engine::term_graph::physical_hops::switch_domain_routes(
        &stored.model,
        rows,
        classes,
        routing,
    )?
    else {
        return Ok(None);
    };
    let mut report = TierReachabilityReport {
        compute_count,
        fully_reachable: 0,
        partially_reachable: 0,
        isolated: 0,
        avg_reachability: 0.0,
    };
    let mut pairs = 0u128;
    let mut missing = None;
    let mut longest = None;
    for domain in domains {
        let size = domain.peers.len() as u64;
        for peers in domain.peers {
            if peers + 1 == size {
                report.fully_reachable += 1;
            } else if peers == 0 {
                report.isolated += 1;
            } else {
                report.partially_reachable += 1;
            }
            pairs += u128::from(peers);
            report.avg_reachability += if size > 1 {
                peers as f64 / (size - 1) as f64
            } else {
                1.0
            };
        }
        if let Some((a, b, hops)) = domain.witness {
            match hops {
                None if missing.is_none() => missing = Some((a, b)),
                Some(h) if longest.as_ref().is_none_or(|(max, _, _)| h > *max) => {
                    longest = Some((h, a, b))
                }
                _ => {}
            }
        }
    }
    if report.fully_reachable + report.partially_reachable + report.isolated != compute_count
        || pairs % 2 != 0
    {
        return Ok(None);
    }
    if compute_count > 0 {
        report.avg_reachability /= compute_count as f64;
    }
    let longest = if let Some((a, b)) = missing {
        (format!("none, {a} cannot reach {b}"), None)
    } else if let Some((h, a, b)) = longest {
        (
            format!("{h} graph-edge hops"),
            Some(format!("between {a} and {b}")),
        )
    } else {
        ("no required pairs".to_owned(), None)
    };
    fabric_model::stage_timing::mark("analyze_switch_domain_routes");
    Ok(Some(ReachabilityAnswer {
        report,
        required_pairs,
        reachable_pairs: (pairs / 2).try_into()?,
        longest,
    }))
}
