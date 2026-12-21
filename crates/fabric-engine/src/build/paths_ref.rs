//! `PathsRef`: the per-bit reference fold of the paths of a term (RT-ARCH-814 step 4b.5c).
//!
//! One node per net bit, one hash map entry per bit: correct and simple, and too big for the full
//! 2GW. It is kept as the test-only reference of the run-level fold in `paths.rs` (the way
//! `tally_per_terminal` is the reference of the latency tally): the oracle compares the closed
//! links of both, per term, on every design where this one fits.
use super::internal::{End, LocalNet, LocalPin};
use super::paths::{reversed, PathSigs, StepSig};
use super::wiring::{ends_a_cable, is_end, CableMap, PanelMap, Structure, WireSource};
use super::{BuildCx, Fact, LocalCell};
use anyhow::{bail, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::specification::ComponentKind;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// What lies behind a range of exposed net bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RKind {
    /// A device end behind every bit of the range, with the same steps.
    Half(u32),
    /// The bits lead through the same steps to the bits of `target` (class, first offset),
    /// bit `i` of the range to bit `i` of the target.
    Bridge { steps: u32, target: (u32, u64) },
}

/// A range of the net bits of a class and what lies behind them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RRun {
    pub lo: u64,
    pub hi: u64,
    pub kind: RKind,
}

/// What a term did, for the report.
#[derive(Debug, Default, Clone, Copy)]
pub struct RefStats {
    pub exposed_runs: usize,
    pub edges: usize,
    pub nodes: usize,
    pub closed_links: u64,
    pub closed_tuples: usize,
}

/// The value of [`Paths`].
#[derive(Debug, Default)]
pub struct RefOf {
    /// Per net class, sorted disjoint runs over the exposed bits.
    pub exposed: Vec<Vec<RRun>>,
    /// The paths that close in this term, counted per placement of the term, by interned link.
    pub closed: Vec<(u32, u64)>,
    pub stats: RefStats,
}

type Node = (u32, u64);

#[derive(Debug, Clone)]
struct Edge {
    a: Node,
    b: Node,
    /// The steps from `a` to `b`.
    steps: Arc<[StepSig]>,
}

#[derive(Default)]
struct Items {
    halves: Vec<u32>,
    /// (edge, end): end 0 is `a`, end 1 is `b`.
    edges: Vec<(usize, u8)>,
    port: bool,
}

/// What the walk leaves at a node that is a port.
enum Out {
    Half(u32),
    Bridge { steps: Arc<[StepSig]>, target: Node },
}

/// `Paths`: see the module.
pub struct PathsRef;

impl Fact for PathsRef {
    type Key = TermKey;
    type Value = RefOf;
    const NAME: &'static str = "PathsRef";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<RefOf> {
        let table = cx.get::<PathSigs>(super::constraints::Whole)?;
        let pins = cx.pins(term)?;
        let below = cx.get::<super::reach::BelowDevice>(super::constraints::Whole)?;
        let (some_below, some_free) = below[term.0 as usize];
        let device = cx
            .kind(term)?
            .is_some_and(|device_kind| device_kind.is_device());
        let inside = device || (some_below && !some_free);
        let root = term == cx.root();
        let mut nodes: HashMap<Node, Items> = HashMap::new();
        let mut edges: Vec<Edge> = Vec::new();
        let exports = cx.exports(term)?;
        let _ = exports;

        // Ports.
        if !root {
            for stub in &pins.stubs {
                for k in 0..stub.len {
                    nodes
                        .entry((stub.net.0, stub.net_offset + k))
                        .or_default()
                        .port = true;
                }
            }
        }
        // The ends of the term's own parts and the exposures of its children.
        for (class, net) in pins.nets.iter().enumerate() {
            let class = class as u32;
            for e in &net.ends {
                match e.end {
                    End::Part { cell, pin } => {
                        let child = cx.child(term, cell);
                        let Some(kind) = cx.kind(child)? else {
                            continue;
                        };
                        if !is_end(kind)
                            || matches!(kind, ComponentKind::Cable | ComponentKind::Panel)
                        {
                            continue;
                        }
                        let child_exports = cx.exports(child)?;
                        let seed = kind.is_device() || (ends_a_cable(kind) && !inside);
                        if !seed {
                            continue;
                        }
                        for k in 0..e.len {
                            let p = pin.0 + k as u32;
                            if child_exports.contains_key(&p) {
                                continue; // an alias: the terminal it exports is the end
                            }
                            let id = table.half((child, p), &[]);
                            nodes
                                .entry((class, e.offset + k))
                                .or_default()
                                .halves
                                .push(id);
                        }
                    }
                    End::Stub {
                        cell,
                        class: child_class,
                        offset,
                    } => {
                        let child = cx.child(term, cell);
                        let theirs = cx.get::<PathsRef>(child)?;
                        let Some(runs) = theirs.exposed.get(child_class.0 as usize) else {
                            continue;
                        };
                        let start = runs.partition_point(|r| r.hi <= offset);
                        for r in &runs[start..] {
                            if r.lo >= offset + e.len {
                                break;
                            }
                            let (a, b) = (r.lo.max(offset), r.hi.min(offset + e.len));
                            for bit in a..b {
                                let here = (class, e.offset + (bit - offset));
                                match r.kind {
                                    RKind::Half(h) => {
                                        nodes.entry(here).or_default().halves.push(h);
                                    }
                                    RKind::Bridge { steps, target } => {
                                        let tbit = (target.0, target.1 + (bit - r.lo));
                                        // One edge per bridge: the smaller end owns it.
                                        if (child_class.0, bit) >= tbit {
                                            continue;
                                        }
                                        let Some((tnet, toff)) =
                                            pins.net_above(cell, LocalNet(tbit.0), tbit.1)
                                        else {
                                            continue;
                                        };
                                        edges.push(Edge {
                                            a: here,
                                            b: (tnet.0, toff),
                                            steps: table.steps_of(steps),
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        // A device's own terminals that export a leaf are the ends of that leaf.
        if device {
            for (class, offset, pin) in super::internal::own_terminal_bits(cx, term)? {
                if !cx.exports(term)?.contains_key(&pin) {
                    continue;
                }
                let (ty, _) = super::reach::canonical_below(cx, term, pin)?;
                if !cx.kind(ty)?.is_some_and(is_end) {
                    continue;
                }
                let id = table.half((term, pin), &[]);
                nodes.entry((class, offset)).or_default().halves.push(id);
            }
        }
        // The cables and passive parts of the term: one edge per lane.
        for index in 0..cx.ids().block(term).cells.len() {
            let cell = LocalCell(index as u32);
            let child = cx.child(term, cell);
            match cx.kind(child)? {
                Some(ComponentKind::Cable) => {
                    let map = cx.get::<CableMap>(child)?;
                    let Some(map) = map.as_ref() else { continue };
                    for (p, q) in &map.pairs {
                        let (Some(a), Some(b)) =
                            (pins.net_of_pin(cell, *p), pins.net_of_pin(cell, *q))
                        else {
                            continue;
                        };
                        edges.push(Edge {
                            a: (a.0 .0, a.1),
                            b: (b.0 .0, b.1),
                            steps: Arc::from(vec![StepSig {
                                cable: true,
                                ty: child,
                                pin_in: p.0,
                                pin_out: q.0,
                            }]),
                        });
                    }
                }
                Some(ComponentKind::Panel) if !inside => {
                    let map = cx.get::<PanelMap>(child)?;
                    let Some(map) = map.as_ref() else { continue };
                    for (i, j) in map.mapping.iter().enumerate() {
                        let (f, b) = (map.front[i], map.back[*j as usize]);
                        let (Some(a), Some(c)) =
                            (pins.net_of_pin(cell, f), pins.net_of_pin(cell, b))
                        else {
                            continue;
                        };
                        edges.push(Edge {
                            a: (a.0 .0, a.1),
                            b: (c.0 .0, c.1),
                            steps: Arc::from(vec![StepSig {
                                cable: false,
                                ty: child,
                                pin_in: f.0,
                                pin_out: b.0,
                            }]),
                        });
                    }
                }
                _ => {}
            }
        }
        for (i, e) in edges.iter().enumerate() {
            nodes.entry(e.a).or_default().edges.push((i, 0));
            nodes.entry(e.b).or_default().edges.push((i, 1));
        }

        let mut closed: HashMap<u32, u64> = HashMap::new();
        let mut out: BTreeMap<Node, Out> = BTreeMap::new();
        let mut stats = RefStats {
            edges: edges.len(),
            nodes: nodes.len(),
            ..RefStats::default()
        };
        let mut keys: Vec<Node> = nodes.keys().copied().collect();
        keys.sort_unstable();
        for node in keys {
            let items = &nodes[&node];
            if items.edges.is_empty() {
                match (items.halves.len(), items.port) {
                    (2, _) => {
                        let id = table.link(items.halves[0], &[], items.halves[1]);
                        *closed.entry(id).or_default() += 1;
                    }
                    (1, true) => {
                        out.insert(node, Out::Half(items.halves[0]));
                    }
                    _ => {}
                }
                continue;
            }
            // A chain starts at an edge end whose node holds no other edge end.
            for (edge, side) in &items.edges {
                if items.edges.len() > 1 {
                    continue; // a junction of two edges: the chain starts elsewhere
                }
                let mut steps: Vec<StepSig> = Vec::new();
                let (mut e, mut s) = (*edge, *side);
                let mut guard = 0usize;
                let (end_node, end_ref) = loop {
                    guard += 1;
                    if guard > 4096 {
                        bail!("loop in passive cable path");
                    }
                    let edge = &edges[e];
                    if s == 0 {
                        steps.extend_from_slice(&edge.steps);
                    } else {
                        steps.extend(edge.steps.iter().rev().map(|x| x.reversed()));
                    }
                    let far = if s == 0 { edge.b } else { edge.a };
                    let far_side = 1 - s;
                    let here = &nodes[&far];
                    let next: Vec<&(usize, u8)> = here
                        .edges
                        .iter()
                        .filter(|(i, side)| !(*i == e && *side == far_side))
                        .collect();
                    match next.as_slice() {
                        [(i, side)] => {
                            e = *i;
                            s = *side;
                        }
                        _ => break (far, (e, far_side)),
                    }
                };
                if (node, (*edge, *side)) > (end_node, end_ref) {
                    continue; // found from the other end
                }
                let start = &nodes[&node];
                let end = &nodes[&end_node];
                let a_half = (start.halves.len() == 1).then(|| start.halves[0]);
                let b_half = (end.halves.len() == 1).then(|| end.halves[0]);
                match (a_half, b_half) {
                    (Some(a), Some(b)) => {
                        let id = table.link(a, &steps, b);
                        *closed.entry(id).or_default() += 1;
                    }
                    _ => {
                        if let Some(a) = a_half {
                            if end.port && end.halves.is_empty() {
                                out.insert(end_node, Out::Half(table.extend(a, &steps)));
                            }
                        }
                        if let Some(b) = b_half {
                            if start.port && start.halves.is_empty() {
                                out.insert(node, Out::Half(table.extend(b, &reversed(&steps))));
                            }
                        }
                        if a_half.is_none()
                            && b_half.is_none()
                            && start.port
                            && end.port
                            && start.halves.is_empty()
                            && end.halves.is_empty()
                        {
                            out.insert(
                                node,
                                Out::Bridge {
                                    steps: steps.clone().into(),
                                    target: end_node,
                                },
                            );
                            out.insert(
                                end_node,
                                Out::Bridge {
                                    steps: reversed(&steps).into(),
                                    target: node,
                                },
                            );
                        }
                    }
                }
            }
        }
        // The runs: consecutive bits of a class that continue each other.
        let mut exposed: Vec<Vec<RRun>> = vec![Vec::new(); pins.nets.len()];
        for ((class, offset), item) in out {
            let kind = match item {
                Out::Half(h) => RKind::Half(h),
                Out::Bridge { steps, target } => RKind::Bridge {
                    steps: table.steps(&steps),
                    target,
                },
            };
            let runs = &mut exposed[class as usize];
            if let Some(last) = runs.last_mut() {
                let joins = last.hi == offset
                    && match (last.kind, kind) {
                        (RKind::Half(x), RKind::Half(y)) => x == y,
                        (
                            RKind::Bridge {
                                steps: s1,
                                target: t1,
                            },
                            RKind::Bridge {
                                steps: s2,
                                target: t2,
                            },
                        ) => s1 == s2 && t1.0 == t2.0 && t1.1 + (last.hi - last.lo) == t2.1,
                        _ => false,
                    };
                if joins {
                    last.hi += 1;
                    continue;
                }
            }
            runs.push(RRun {
                lo: offset,
                hi: offset + 1,
                kind,
            });
        }
        let closed: Vec<(u32, u64)> = {
            let mut v: Vec<_> = closed.into_iter().collect();
            v.sort_unstable();
            v
        };
        stats.exposed_runs = exposed.iter().map(Vec::len).sum();
        stats.closed_links = closed.iter().map(|(_, n)| n).sum();
        stats.closed_tuples = closed.len();
        let _ = (LocalPin(0), ComponentKind::Cable);
        Ok(RefOf {
            exposed,
            closed,
            stats,
        })
    }
}

/// The closed links of the reference fold over every placement, by interned link.
pub fn closed_links_ref(cx: &BuildCx<'_>) -> Result<BTreeMap<u32, u128>> {
    let counts = super::paths::placements(cx);
    let mut out: BTreeMap<u32, u128> = BTreeMap::new();
    for term in cx.ids().keys() {
        let paths = cx.get::<PathsRef>(term)?;
        for (link, n) in &paths.closed {
            *out.entry(*link).or_default() += u128::from(*n) * counts[term.0 as usize];
        }
    }
    Ok(out)
}
