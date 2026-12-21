//! Independent multiset oracle: linear consumption of input occurrences, with
//! no production key/index/projection helpers. Fixtures are semantic relation
//! inputs, not deployable physical designs (duplicates are deliberately legal).
use chrono::{Duration, TimeZone, Utc};
use fabric_model::schema::NodeKind;
use fabric_model::{CableMedium, ComputeDef, ConnectionDef, FabricDef, PortDef, SwitchDef};
use fabric_reconcile::{
    reconcile_at, Diff, DiffSummary, Evidence, EvidenceKind, Lens, ObservedLink, ObservedTopology,
    ReconcileLinkScope, ReconcileOptions, ReconcilePlan,
};

type Row = (u8, String, String, String);
/// Declared NVLink terminals of the fixture, listed explicitly so the oracle
/// never shares the product's role selection: compute `a` NVLink ports and
/// every port of auxiliary NVSwitch `b`.
const COMPUTE_NVLINK_PORTS: [&str; 3] = ["a4", "a5", "a7"];
const NVSWITCH_PORTS: [&str; 2] = ["b4", "b5"];
fn is_nvlink_terminal(port: &str) -> bool {
    COMPUTE_NVLINK_PORTS.contains(&port) || NVSWITCH_PORTS.contains(&port)
}
fn both_nvlink(a: &str, b: &str) -> bool {
    is_nvlink_terminal(a) && is_nvlink_terminal(b)
}
fn endpoints(a: &str, b: &str) -> (String, String) {
    if a < b {
        (a.into(), b.into())
    } else {
        (b.into(), a.into())
    }
}
fn row(kind: u8, a: &str, b: &str, occurrence: &str) -> Row {
    let (a, b) = endpoints(a, b);
    (kind, a, b, occurrence.into())
}
fn actual(plan: &ReconcilePlan) -> Vec<Row> {
    let mut rows: Vec<_> = plan
        .diffs
        .iter()
        .map(|diff| match diff {
            Diff::Missing {
                desired_src,
                desired_dst,
                ..
            } => row(0, desired_src, desired_dst, ""),
            Diff::Unexpected {
                observed_src,
                observed_dst,
                evidence,
                ..
            } => row(1, observed_src, observed_dst, &evidence.source),
            Diff::Conflict {
                desired_src,
                desired_dst,
                evidence,
                field,
                ..
            } => {
                assert_eq!(field, "length_m");
                row(2, desired_src, desired_dst, &evidence.source)
            }
            Diff::Stale {
                observed_src,
                observed_dst,
                evidence,
                days_since_seen,
                ..
            } => {
                assert_eq!(*days_since_seen, 91);
                row(3, observed_src, observed_dst, &evidence.source)
            }
        })
        .collect();
    rows.sort();
    rows
}
fn oracle(
    desired: &FabricDef,
    observed: &ObservedTopology,
    lens: Lens,
    scope: ReconcileLinkScope,
) -> (DiffSummary, Vec<Row>) {
    let external = scope == ReconcileLinkScope::ExternalOnly;
    let wanted: Vec<_> = desired
        .connections
        .iter()
        .filter(|d| !external || !both_nvlink(&d.src_path, &d.dst_path))
        .collect();
    let seen: Vec<_> = observed
        .links
        .iter()
        .filter(|o| !external || !both_nvlink(&o.src_port, &o.dst_port))
        .collect();
    let mut summary = DiffSummary {
        total_desired: wanted.len(),
        total_observed: seen.len(),
        ..Default::default()
    };
    let mut used = vec![false; seen.len()];
    let mut rows = vec![];
    for d in wanted {
        let paired = seen.iter().enumerate().position(|(i, o)| {
            !used[i] && endpoints(&d.src_path, &d.dst_path) == endpoints(&o.src_port, &o.dst_port)
        });
        if let Some(i) = paired {
            used[i] = true;
            let o = seen[i];
            // Generated observations use only exact whole-metre lengths or
            // absence. Conflict has priority over stale evidence; a desired
            // length that is explicitly unknown (RT-ARCH-794) cannot conflict.
            if d.length_nm
                .is_some_and(|desired| o.length_m.is_some_and(|m| m != desired.meters()))
            {
                summary.conflicts += 1;
                rows.push(row(2, &d.src_path, &d.dst_path, &o.evidence.source));
            } else if o.evidence.last_seen < observed.gathered_at - Duration::days(90) {
                summary.stale += 1;
                rows.push(row(3, &o.src_port, &o.dst_port, &o.evidence.source));
            } else {
                summary.matched += 1;
            }
        } else if lens != Lens::ObservedOnly {
            summary.missing += 1;
            rows.push(row(0, &d.src_path, &d.dst_path, ""));
        }
    }
    for (i, o) in seen.iter().enumerate().filter(|(i, _)| !used[*i]) {
        let _ = i;
        summary.unexpected += 1;
        rows.push(row(1, &o.src_port, &o.dst_port, &o.evidence.source));
    }
    rows.sort();
    (summary, rows)
}
fn fixture(
    dc: usize,
    oc: usize,
    attributes: usize,
    reverse: bool,
) -> (FabricDef, ObservedTopology) {
    let now = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
    let mut desired = FabricDef::new("native-oracle");
    let mut observed = ObservedTopology {
        name: "native-oracle".into(),
        gathered_at: now,
        devices: vec![],
        links: vec![],
    };
    // NVLink terminals are declared for every dc, so with dc == 0 keys 4 and 5
    // become observation-only NVLink keys.
    let ports = |paths: &[&str]| -> Vec<PortDef> {
        paths
            .iter()
            .enumerate()
            .map(|(index, path)| PortDef {
                index: index as u32,
                path: (*path).into(),
                direction: Default::default(),
            })
            .collect()
    };
    desired.add_compute(ComputeDef {
        name: "a".into(),
        path: "a".into(),
        num_nvlink_ports: COMPUTE_NVLINK_PORTS.len() as u32,
        nvlink_ports: ports(&COMPUTE_NVLINK_PORTS),
        ..Default::default()
    });
    desired.add_switch(SwitchDef {
        name: "b".into(),
        path: "b".into(),
        tier: "nvlink".into(),
        num_ports: NVSWITCH_PORTS.len() as u32,
        ports: ports(&NVSWITCH_PORTS),
        ..Default::default()
    });
    desired
        .auxiliary_switch_kinds
        .insert("b".into(), NodeKind::NvSwitch);
    // Keys: 0-1 shared, 2 desired-only, 3 observed-only, 4 copper NVLink with
    // a CopperNvlink-labeled observation, 5 fiber NVLink with an unlabeled
    // observation, 6 copper network link observed with the CopperNvlink label
    // and copper medium, 7 fiber link with only one NVLink end.
    for key in 0..8 {
        for i in 0..if key == 3 { 0 } else { dc } {
            desired.add_connection(ConnectionDef {
                src_path: format!("a{key}"),
                dst_path: format!("b{key}"),
                positions: 2,
                length_nm: Some(
                    fabric_model::Length::from_cm(if i % 2 == 0 { 300 } else { 400 }).unwrap(),
                ),
                length_unknown: None,
                cable_name: None,
                bundle_name: None,
                medium: if key == 4 || key == 6 {
                    CableMedium::Copper
                } else {
                    CableMedium::Fiber
                },
                mate_key: None,
                polarity: None,
                segment_cable_ids: vec![],
            });
        }
        for i in 0..if key == 2 { 0 } else { oc } {
            let code = (attributes >> (i * 2)) & 3;
            let (a, b) = if reverse {
                (format!("b{key}"), format!("a{key}"))
            } else {
                (format!("a{key}"), format!("b{key}"))
            };
            observed.links.push(ObservedLink {
                src_device: "a".into(),
                dst_device: "b".into(),
                src_port: a,
                dst_port: b,
                cable_id: Some(format!("c{key}-{i}")),
                connector_type: if key == 4 || key == 6 {
                    Some("CopperNvlink".into())
                } else {
                    None
                },
                medium: if key == 6 {
                    Some(CableMedium::Copper)
                } else {
                    None
                },
                length_m: match code {
                    0 => None,
                    1 => Some(if i % 2 == 0 { 3.0 } else { 4.0 }),
                    _ => Some(9.0),
                },
                evidence: Evidence {
                    source: format!("row:{key}:{i}"),
                    kind: EvidenceKind::Import,
                    last_seen: now - Duration::days(if code == 0 || code == 3 { 91 } else { 90 }),
                    confidence: 1.0,
                },
            });
        }
    }
    (desired, observed)
}
#[test]
fn native_reconciliation_matches_independent_multiset_partition_oracle() {
    let mut covered = [false; 5];
    for dc in 0..=3 {
        for oc in 0..=3 {
            for attributes in 0..64 {
                for reverse in [false, true] {
                    let (desired, observed) = fixture(dc, oc, attributes, reverse);
                    for lens in [Lens::DesiredOnly, Lens::ObservedOnly, Lens::Mixed] {
                        for scope in [ReconcileLinkScope::ExternalOnly, ReconcileLinkScope::All] {
                            let plan = reconcile_at(
                                &desired,
                                &observed,
                                &ReconcileOptions {
                                    lens,
                                    stale_days: 90,
                                },
                                scope,
                                observed.gathered_at,
                            );
                            let (summary, rows) = oracle(&desired, &observed, lens, scope);
                            assert_eq!(plan.summary, summary, "dc={dc} oc={oc} attrs={attributes} reverse={reverse} lens={lens:?} scope={scope:?}");
                            assert_eq!(actual(&plan), rows);
                            for (flag, n) in covered.iter_mut().zip([
                                summary.missing,
                                summary.unexpected,
                                summary.conflicts,
                                summary.stale,
                                summary.matched,
                            ]) {
                                *flag |= n > 0;
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(
        covered, [true; 5],
        "every partition must have a positive witness"
    );
}
