//! Failure accounting for a switch whose access ports each serve a pendant NIC.
use crate::term_graph::{
    connectivity::{Domain, KIND_ENDPOINT},
    local_graph::TermRows,
    network::complete_declared_nic_partition,
};
use fabric_model::normalized::{Model, TermKey};
use std::collections::BTreeMap;

/// Each host can have NICs on many switches, but losing a NIC cuts off its
/// service in a domain only if no other NIC on that host serves the same domain.
pub(super) fn distinct_host_domains(
    model: &Model,
    rows: &[TermRows],
) -> Option<BTreeMap<Domain, u128>> {
    if !complete_declared_nic_partition(&model.placement_counts, rows) {
        return None;
    }
    let mut sizes = BTreeMap::<Domain, u128>::new();
    for term in rows {
        let copies = model
            .placement_counts
            .get(&TermKey(u32::try_from(term.id).ok()?))?;
        let mut groups = BTreeMap::<Domain, Vec<&crate::term_graph::local_graph::DomainRow>>::new();
        for row in &term.domains {
            if row.kind != KIND_ENDPOINT || !row.protocol.is_empty() || row.pin != row.pin_last {
                return None;
            }
            let peers = groups.entry(row.domain).or_default();
            if peers.iter().any(|other| {
                row.first.len() == other.first.len()
                    && row
                        .first
                        .iter()
                        .zip(&row.last)
                        .zip(other.first.iter().zip(&other.last))
                        .all(|((&lo, &hi), (&other_lo, &other_hi))| {
                            lo <= other_hi && other_lo <= hi
                        })
            }) {
                return None;
            }
            peers.push(row);
            let members = row
                .first
                .iter()
                .zip(&row.last)
                .try_fold(*copies, |n, (&lo, &hi)| {
                    n.checked_mul(u128::from(hi.checked_sub(lo)?) + 1)
                })?;
            let total = sizes.entry(row.domain).or_default();
            *total = total.checked_add(members)?;
        }
    }
    Some(sizes)
}

/// All stranded endpoints survive the failure. Each loses the endpoints in
/// the connected remainder, and each pair of stranded endpoints loses each other.
pub(super) fn stranded_pairs(total: u128, stranded: u128) -> Option<u64> {
    let rest = total.checked_sub(stranded)?;
    let cross = stranded.checked_mul(rest)?;
    let pairs = stranded.checked_mul(stranded.saturating_sub(1))? / 2;
    u64::try_from(cross.checked_add(pairs)?).ok()
}
