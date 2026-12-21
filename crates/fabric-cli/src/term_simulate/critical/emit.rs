use super::*;

/// Enumerate only the ranked names the public report will actually display.
/// Authored order breaks ties between identical physical switch placements.
pub(super) fn from_uniform_leaves(
    graph: &LocalGraphs,
    topology: &Distances<'_>,
    losses: fabric_engine::term_graph::analyze::LeafFailures,
    mut ranking: Ranking,
) -> Result<Ranking> {
    let placements = RankedPlacements::new(graph, BTreeSet::from([losses.term]))?;
    let count = losses.access.len();
    ranking.total = losses
        .copies
        .checked_mul(count + 1)
        .context("leaf ranking count overflow")?;
    ranking.owners = losses.copies;
    // One score class can contain both the crossbar and access pins, as
    // happens when a leaf has a single NIC. Native tie order is placement,
    // then pin, with the crossbar after the pins of the same switch.
    let mut classes = BTreeMap::<std::cmp::Reverse<(u64, u64)>, Vec<u32>>::new();
    let access = classes
        .entry(std::cmp::Reverse((losses.access_pairs, 1)))
        .or_default();
    access.extend(losses.access.iter().copied());
    access.sort_by_key(|&v| graph.info[losses.term][v as usize].pin);
    classes
        .entry(std::cmp::Reverse((
            losses.crossbar_pairs,
            losses.unused_ports,
        )))
        .or_default()
        .push(losses.crossbar);
    for (i, (std::cmp::Reverse((lost, isolated)), vertices)) in classes.into_iter().enumerate() {
        placements.visit(|_, path| {
            if i == 0 && ranking.cutting.len() < crate::cmd::CRITICAL_DEVICES_JUDGED {
                ranking
                    .cutting
                    .push((graph.name_of(path), losses.cut_off_devices, 0));
            }
            for &vertex in &vertices {
                if ranking.rows.len() == ranking.max {
                    break;
                }
                let name = topology
                    .name(&Terminal {
                        path: path.clone(),
                        vertex,
                    })
                    .context("missing ranked leaf name")?;
                ranking.rows.push(Row {
                    name,
                    lost,
                    failed: 0,
                    isolated,
                });
            }
            Ok(ranking.rows.len() < ranking.max
                || (i == 0
                    && ranking.cutting.len()
                        < crate::cmd::CRITICAL_DEVICES_JUDGED.min(ranking.owners)))
        })?;
    }
    Ok(ranking)
}
