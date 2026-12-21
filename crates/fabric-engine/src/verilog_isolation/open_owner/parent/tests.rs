use super::super::{Evidence, Placement};
use super::*;
use crate::verilog_plane_resilience::{
    self as flat,
    End::{Endpoint, Switch},
};
use fabric_model::{isolation::IsolationSeverity, normalized::TermKey};

#[test]
fn weighted_branch_and_transit_cuts_match_every_flat_witness() {
    for width in [3, 9] {
        for ring in [false, true] {
            for redundant_branch in [false, true] {
                for minimum in [1, 2] {
                    for mode in 0..=2 {
                        for multi in [false, true] {
                            for homing in 0..=2 {
                                compare(
                                    width,
                                    ring,
                                    redundant_branch,
                                    minimum,
                                    mode,
                                    multi,
                                    homing,
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

fn compare(
    width: usize,
    ring: bool,
    redundant_branch: bool,
    minimum: u32,
    mode: u32,
    multi: bool,
    homing: u8,
) {
    let contract = ContractSpec {
        name: "connected",
        planes: vec!["observer".into(), "routed".into()],
        allow: Vec::new(),
        disjoint: BTreeSet::new(),
        severity: IsolationSeverity::Warning,
        judge_endpoint_local: true,
        min_planes: Some(minimum),
        max_planes_lost: Some(0),
        endpoints: Vec::new(),
        failure_kinds: BTreeSet::from([Kind::Cable, Kind::Switch]),
        clauses: Vec::new(),
    };
    let placed: Vec<_> = (0..width)
        .map(|i| Placement {
            roots: vec![(format!("b{i}"), TermKey(0))],
            members: BTreeMap::new(),
            allowances: Vec::new(),
        })
        .collect();
    let class = Class {
        placed,
        evidence: Evidence::default(),
        record: ContractRecord {
            contract: String::new(),
            planes: Vec::new(),
            min_planes: None,
            max_planes_lost: None,
            endpoints: 0,
            pairs: 0,
            classes: 0,
            min_connected: 0,
            endpoint_local_cuts: 0,
            recomputed_elements: 0,
            cuts: Vec::new(),
            plane_switches: BTreeMap::new(),
        },
    };
    let mut routes = vec![
        ("lead", Switch(0), Switch(1)),
        ("ca", Switch(0), Endpoint(0)),
        ("cz", Switch(0), Endpoint(1)),
        ("tap", Switch(1), Endpoint(2)),
    ];
    if homing != 0 {
        routes.push((
            "spare",
            Switch(if homing == 2 { 1 } else { 0 }),
            Endpoint(0),
        ));
    }
    if redundant_branch {
        routes.push(("otherlead", Switch(0), Switch(1)));
    }
    let layers = |c: &str| {
        if mode == 0 || (mode == 2 && c == "cz") {
            vec![1]
        } else {
            vec![0, 1]
        }
    };
    let branch = Branch {
        switches: vec!["b0/leaf".into(), "b0/outer".into()],
        endpoints: vec!["b0/a".into(), "b0/m".into(), "b0/z".into()],
        routes: routes
            .iter()
            .map(|(c, a, b)| Route {
                cable: format!("b0/{c}"),
                ends: [*a, *b],
                planes: layers(c),
            })
            .collect(),
        allowed: BTreeSet::new(),
    };
    let mut transits: Vec<_> = (0..(width - usize::from(!ring)))
        .map(|i| Transit {
            ports: Default::default(),
            cable: format!("b{i}/path"),
            switches: [format!("b{i}/outer"), format!("b{}/outer", (i + 1) % width)],
            planes: layers("path"),
            allowed: false,
        })
        .collect();
    if multi {
        for i in 0..width - 1 {
            transits.push(Transit {
                cable: format!("b{i}/mesh"),
                ports: Default::default(),
                switches: [
                    format!("b{i}/leaf"),
                    format!("b{}/{}", i + 1, if i % 2 == 0 { "outer" } else { "leaf" }),
                ],
                planes: layers("mesh"),
                allowed: false,
            });
        }
    }
    let (record, findings) = evaluate(&contract, &[class], &[branch], &transits).unwrap();
    let mut ordered = BTreeMap::new();
    for i in 0..width {
        let shift = |v| match v {
            Switch(s) => Switch(s + (2 * i) as u32),
            Endpoint(e) => Endpoint(e + (3 * i) as u32),
        };
        for &(c, a, b) in &routes {
            ordered.insert(format!("b{i}/{c}"), (shift(a), shift(b)));
        }
    }
    let sw: Vec<_> = (0..width)
        .flat_map(|i| ["leaf", "outer"].map(|s| format!("b{i}/{s}")))
        .collect();
    for t in &transits {
        ordered.insert(
            t.cable.clone(),
            (
                Switch(sw.binary_search(&t.switches[0]).unwrap() as u32),
                Switch(sw.binary_search(&t.switches[1]).unwrap() as u32),
            ),
        );
    }
    let ep: Vec<_> = (0..width)
        .flat_map(|i| ["a", "m", "z"].map(|s| format!("b{i}/{s}")))
        .collect();
    let mut names = ordered.keys().cloned().collect::<Vec<_>>();
    names.sort_by_key(|n| (layers(n.rsplit('/').next().unwrap())[0], n.clone()));
    let ids: BTreeMap<_, _> = names
        .iter()
        .enumerate()
        .map(|(i, n)| (n, i as u32))
        .collect();
    let net = flat::Net {
        switches: sw.len(),
        endpoints: ep.len(),
        elements: names.len(),
        judged: vec![true; ep.len()],
        planes: (0..2)
            .map(|p| {
                ordered
                    .iter()
                    .filter(|(n, _)| layers(n.rsplit('/').next().unwrap()).contains(&p))
                    .map(|(n, &(a, b))| flat::Link {
                        a,
                        b,
                        elements: vec![ids[n]],
                    })
                    .collect()
            })
            .collect(),
    };
    let oracle = flat::analyze(
        &net,
        flat::Params {
            min_planes: minimum,
            force_recompute: false,
            broken_bridge_count: false,
        },
    );
    assert_eq!(
        (
            record.endpoints,
            record.pairs,
            record.classes,
            record.min_connected
        ),
        (
            oracle.judged_endpoints,
            oracle.pairs,
            oracle.classes as u64,
            oracle.min_connected
        )
    );
    assert_eq!(
        record.endpoint_local_cuts,
        oracle.cuts.iter().filter(|cut| cut.local).count() as u64
    );
    assert_eq!(record.recomputed_elements, oracle.recomputes as u64);
    assert_eq!(findings.below.len(), oracle.below_min.len());
    for (below, group) in findings.below.iter().zip(&oracle.below_min) {
        assert_eq!(
            (below.pairs, &below.sample),
            (
                group.pairs,
                &[
                    ep[group.sample.0 as usize].clone(),
                    ep[group.sample.1 as usize].clone()
                ]
            )
        );
    }
    let mut expected = Vec::new();
    for cut in &oracle.cuts {
        let (kind, name, attachment) = match cut.failing {
            flat::Failing::Switch(s) => (Kind::Switch, &sw[s as usize], false),
            flat::Failing::Element(e) => {
                let name = &names[e as usize];
                let (a, b) = ordered[name];
                (
                    Kind::Cable,
                    name,
                    matches!(a, Endpoint(_)) || matches!(b, Endpoint(_)),
                )
            }
        };
        if !cut.local || (kind == Kind::Cable && !attachment) {
            expected.push(ElementCut {
                element_kind: kind.name().into(),
                element: name.clone(),
                planes: cut
                    .planes
                    .iter()
                    .map(|p| contract.planes[*p].clone())
                    .collect(),
                pairs_affected: cut.pairs_affected,
                pairs_below_min: cut.pairs_below_min,
                max_lost: cut.max_lost,
                local: cut.local,
            });
        }
    }
    expected.sort_by(|a, b| (&a.element_kind, &a.element).cmp(&(&b.element_kind, &b.element)));
    assert_eq!(record.cuts, expected);
    assert_eq!(findings.failures.len(), oracle.cuts.len());
    for (f, c) in findings.failures.iter().zip(oracle.cuts) {
        let name = match c.failing {
            flat::Failing::Switch(s) => &sw[s as usize],
            flat::Failing::Element(e) => &names[e as usize],
        };
        assert_eq!(
            (&f.name, f.affected, &f.sample),
            (
                name,
                c.pairs_affected,
                &[
                    ep[c.sample.0 as usize].clone(),
                    ep[c.sample.1 as usize].clone()
                ]
            ),
            "width {width}, ring {ring}, redundant {redundant_branch}"
        );
    }
}
