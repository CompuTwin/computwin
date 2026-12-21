//! RT-ARCH-1036: the route ranges of a cable row (`term_graph::route_ranges`) against the routes
//! of the placements one by one.
use fabric_engine::term_graph::derive::ordered_closed_families_of;
use fabric_engine::term_graph::route_ranges::{route_ranges_or_why, route_rows, SavedRouteRanges};
use fabric_model::normalized::{Table, TermKey};
use fabric_reconcile::term_runs::PlacementIndex;
use std::path::Path;

const DESIGNS: [&str; 3] = [
    "lane-shuffle-800g",
    "lane-shuffle-two-stage",
    "striped-row-800g",
];

/// The links a placement's cable says, as the shapes of the links it owns.
fn shapes(session: &dyn fabric_reconcile::term_plan::TermSession, cable: &str) -> Vec<String> {
    session
        .of_cable(cable)
        .unwrap()
        .iter()
        .filter(|c| c.owner() == Some(cable))
        .map(fabric_reconcile::term_diff::shape_of)
        .collect()
}

/// Every range holds placements whose cable runs one shape (soundness against the walk), and the
/// ranges cover every placement of the term in order.
#[test]
fn ranges_hold_placements_of_one_shape_and_cover_the_term() {
    let (mut some, mut none) = (0usize, 0usize);
    let mut causes: std::collections::BTreeMap<String, usize> = Default::default();
    for name in DESIGNS {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs")
            .join(name)
            .join("design.json");
        let scratch = tempfile::tempdir().unwrap();
        crate::snapshot_compiler::build_archive(&path, scratch.path(), Default::default(), false)
            .unwrap();
        let (_, db) = fabric_engine::model_store::physical::open_archive(scratch.path()).unwrap();
        let stored = fabric_engine::model_store::physical::load_for_graph(&db).unwrap();
        let families = ordered_closed_families_of(&stored).unwrap();
        let saved_ranges = SavedRouteRanges::read(std::sync::Arc::new(stored.clone())).unwrap();
        let resolver = crate::term_resolver::resolver_of(stored.clone());
        let session = resolver.session();
        let index = PlacementIndex::new(&stored.model);
        let rows: Vec<(TermKey, String)> = stored
            .model
            .rows
            .keys()
            .filter(|k| k.table == Table::Cables)
            .map(|k| (k.term, k.key.clone()))
            .collect();
        for (term, row) in rows {
            let total = index.total(term);
            let cable = |n: u128| {
                let chain = index.unrank(n, term).unwrap();
                format!("{}/{row}", index.names_of(&chain).join("/"))
            };
            let check_partition = |ranges: &[fabric_engine::term_graph::route_ranges::Range],
                                   label: &str| {
                let mut at = 0u128;
                for range in ranges {
                    assert_eq!(
                        range.start, at,
                        "{name} {row} ({label}): ranges are in order and disjoint"
                    );
                    at += range.len;
                    let first = shapes(&*session, &cable(range.start));
                    for n in range.start + 1..range.start + range.len {
                        assert_eq!(
                            shapes(&*session, &cable(n)),
                            first,
                            "{name} {row} ({label}): range at {}",
                            range.start
                        );
                    }
                }
                assert_eq!(
                    at, total,
                    "{name} {row} ({label}): the ranges cover every placement"
                );
            };
            let expected = route_ranges_or_why(&stored.model, &families, term, &row).unwrap();
            match &expected {
                Ok(unbundled) => check_partition(unbundled, "unbundled"),
                Err(why) => {
                    assert_ne!(
                        name, "striped-row-800g",
                        "{row}: every cable row of the striped row has unbundled ranges: {why:?}"
                    );
                }
            }
            let saved = saved_ranges.classify(term, &row);
            if expected.is_err() {
                assert!(
                    saved.is_err(),
                    "{name} {row}: bundled saved ranges succeeded where unbundled ranges refused"
                );
            }
            let ranges = match saved {
                Ok((ranges, owners)) => {
                    assert!(
                        route_rows(&stored.model, &families, term, &row)
                            .unwrap()
                            .is_some(),
                        "{name} {row}"
                    );
                    assert!(
                        owners.contains(&(term, row.clone())),
                        "{name} {row}: owners must include the classified row itself"
                    );
                    for (owner_term, owner_key) in &owners {
                        assert!(
                            stored
                                .model
                                .rows
                                .contains_key(&fabric_model::normalized::RowKey {
                                    table: Table::Cables,
                                    term: *owner_term,
                                    key: owner_key.clone(),
                                }),
                            "{name} {row}: non-cable owner ({owner_term:?}, {owner_key})"
                        );
                    }
                    for range in &ranges {
                        let cable_path = cable(range.start);
                        for conn in session.of_cable(&cable_path).unwrap() {
                            for seg in &conn.cables {
                                assert!(
                                    owners.iter().any(|(_, key)| {
                                        seg == key || seg.ends_with(&format!("/{key}"))
                                    }),
                                    "{name} {row}: segment {seg} missing from owners {owners:?}"
                                );
                            }
                        }
                    }
                    ranges
                }
                Err(why) => {
                    none += 1;
                    *causes.entry(format!("{why:?}")).or_default() += 1;
                    eprintln!("no ranges: {name} {row}: {why:?}");
                    continue;
                }
            };
            some += 1;
            check_partition(&ranges, "saved");
        }
    }
    eprintln!("route ranges: {some} rows with ranges, {none} rows to walk: {causes:?}");
    assert!(some > 0, "some row of the corpus gets ranges");
}
