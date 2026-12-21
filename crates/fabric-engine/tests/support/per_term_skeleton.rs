#![allow(dead_code)]
//! RT-ARCH-891: the per-term reference of the skeleton, and its gluing law.
//!
//! The local skeleton of a distinct term T is `HopRuns(T)`: the chains closed inside T (between two
//! hubs, and from a hub to a terminal), relative to T's sites. Its reference is the contraction of
//! the flat hop graph restricted to the chains whose closing term is T, read in every placement of
//! T in a minimal copy (every repeated module placed at least twice): each placement of T must hold
//! exactly the chains `HopRuns(T)` states, shifted to the placement's path. A design's skeleton is
//! the union of the local skeletons over the placements, so equality for every term is the claim;
//! the size of the design never enters it.
//!
//! The gluing law is the composition: a chain closed at T joins a hub of one child placement to a
//! hub of another, and its hop length is the chain's own length however many terms it leaves and
//! enters (3 between two hubs, 2 from a hub to a terminal). The identity of a hub across the
//! boundary is the child's offset in T plus the site inside the child; it must name the same device
//! as the placement walk of the whole design.
use fabric_engine::build::{
    constraints::{render_chain, Whole},
    hop_runs::{decode, HopRuns, Sites},
    paths::{flat_of, PathSigs},
    skeleton::{site_path, strands_of},
    BuildCx,
};
use fabric_engine::verilog_hops::{flat_hop_graph, FlatHops};
use fabric_model::normalized::TermKey;
use fabric_model::FabricDef;
use std::collections::BTreeMap;

/// What a set of placements closes, by the paths of the devices.
#[derive(Debug, Default, PartialEq, Eq, Clone)]
pub struct Closed {
    /// Chains between two hubs, by the pair of device paths (sorted): the strands in all.
    pub pairs: BTreeMap<(String, String), u64>,
    /// Terminals behind one hub, by the device path of the hub.
    pub terminals: BTreeMap<String, u64>,
}

/// The hop lengths of the chains the flat graph holds: `(hub to hub, hub to terminal)`.
#[derive(Debug, Default)]
pub struct FlatClosed {
    pub closed: Closed,
    pub hub_hub_hops: BTreeMap<u32, u64>,
    pub hub_terminal_hops: BTreeMap<u32, u64>,
}

fn device_of(path: &str) -> String {
    path.strip_suffix("#crossbar").unwrap_or(path).to_owned()
}

/// The contraction of a flat hop graph by hubs (a crossbar of two or more ports), the chains of
/// degree-two vertices between them: every chain closed between two hubs and from a hub to a
/// terminal (a vertex of one neighbour), counted once.
pub fn flat_closed(hops: &FlatHops, hub_devices: &std::collections::HashSet<&str>) -> FlatClosed {
    let n = hops.paths.len();
    let mut adj: Vec<Vec<(u32, u64)>> = vec![Vec::new(); n];
    for (a, b) in &hops.edges {
        for (x, y) in [(*a, *b), (*b, *a)] {
            let list = &mut adj[x as usize];
            match list.iter_mut().find(|(o, _)| *o == y) {
                Some((_, count)) => *count += 1,
                None => list.push((y, 1)),
            }
            if a == b {
                break;
            }
        }
    }
    // A hub is the crossbar of a switch (a computer's crossbar belongs to its NVLink chips, which
    // the hop fold does not walk).
    let hub = |v: u32| {
        let path = &hops.paths[v as usize];
        path.ends_with("#crossbar")
            && adj[v as usize].len() >= 2
            && hub_devices.contains(device_of(path).as_str())
    };
    let stopper = |v: u32| hub(v) || adj[v as usize].len() != 2;
    let mut out = FlatClosed::default();
    for h in 0..n as u32 {
        if !hub(h) {
            continue;
        }
        for (first, count) in &adj[h as usize] {
            let (mut prev, mut cur, mut strands, mut length) = (h, *first, *count, 1u32);
            while !stopper(cur) {
                let next = adj[cur as usize]
                    .iter()
                    .find(|(o, _)| *o != prev)
                    .expect("a vertex of two neighbours");
                prev = cur;
                cur = next.0;
                strands *= next.1;
                length += 1;
            }
            if hub(cur) {
                if h == cur {
                    continue;
                }
                // Counted from the end with the smaller path (the strands of a chain are the
                // product of the multiplicities along it, the same from both ends).
                let (pa, pb) = (&hops.paths[h as usize], &hops.paths[cur as usize]);
                if pa > pb {
                    continue;
                }
                *out.closed
                    .pairs
                    .entry((device_of(pa), device_of(pb)))
                    .or_default() += strands;
                *out.hub_hub_hops.entry(length).or_default() += strands;
            } else if adj[cur as usize].len() == 1 && length >= 2 {
                // (A chain of one edge is a port with no cable: it reaches nothing.)
                *out.closed
                    .terminals
                    .entry(device_of(&hops.paths[h as usize]))
                    .or_default() += 1;
                *out.hub_terminal_hops.entry(length).or_default() += 1;
            }
        }
    }
    out
}

fn join(prefix: &str, rel: &str) -> String {
    if prefix.is_empty() {
        rel.to_owned()
    } else {
        format!("{prefix}/{rel}")
    }
}

/// One placement of a term in the design: its term, the path of the placement and its first site.
pub struct Placement {
    pub term: TermKey,
    pub path: String,
    pub base: u64,
}

/// Every placement of every block type below the root (depth first), each cell of a type with the
/// path of its own name.
pub fn placements(cx: &BuildCx<'_>) -> Vec<Placement> {
    let ids = cx.ids();
    let mut out = Vec::new();
    let mut stack = vec![(ids.root(), String::new(), 0u64)];
    while let Some((term, path, base)) = stack.pop() {
        let sites = cx.get::<Sites>(term).expect("sites");
        let paths = ids.paths(term);
        // A device is one site: whatever cells its module holds are not sites.
        let cells = if sites.offset.is_empty() {
            0
        } else {
            ids.block(term).cells.len()
        };
        for c in 0..cells {
            let cell = fabric_engine::build::ids::LocalCell(c as u32);
            let child = ids.child(term, cell);
            stack.push((
                child,
                join(&path, &paths.render(cell)),
                base + sites.offset[c],
            ));
        }
        out.push(Placement { term, path, base });
    }
    out
}

/// What every placement closes according to its term's `HopRuns`, with the term that closes each
/// chain (by name) for the report. `identity` checks that the hub named by the term's site number
/// is the device the whole design's walk names at the placement's base plus that site.
pub fn local_closed(
    cx: &BuildCx<'_>,
    placed: &[Placement],
    identity: bool,
) -> Result<(Closed, BTreeMap<String, u64>), String> {
    let table = cx.get::<PathSigs>(Whole).map_err(|e| format!("{e:#}"))?;
    let mut closed = Closed::default();
    let mut by_term: BTreeMap<String, u64> = BTreeMap::new();
    for p in placed {
        let runs = cx.get::<HopRuns>(p.term).map_err(|e| format!("{e:#}"))?;
        if let Some(why) = &runs.unsupported {
            return Err(format!("{} is unsupported: {why}", cx.ids().name(p.term)));
        }
        let name = |site: u32| -> Result<String, String> {
            let chain = decode(cx, p.term, u64::from(site)).map_err(|e| format!("{e:#}"))?;
            let rel = render_chain(cx.ids(), &chain);
            let abs = join(&p.path, &rel);
            if identity {
                let whole =
                    site_path(cx, p.base + u64::from(site)).map_err(|e| format!("{e:#}"))?;
                if whole != abs {
                    return Err(format!(
                        "hub identity across the boundary: site {site} of {} at {} is {abs} by the term and {whole} by the walk",
                        cx.ids().name(p.term),
                        p.path
                    ));
                }
            }
            Ok(abs)
        };
        for c in runs.classes() {
            let sig = table.link_sig(c.link);
            let flat = flat_of(&table, &sig);
            let strands = u64::from(strands_of(cx, &flat).map_err(|e| format!("{e:#}"))?);
            let (a, b) = (name(c.lo)?, name(c.hi)?);
            let key = if a <= b { (a, b) } else { (b, a) };
            *closed.pairs.entry(key).or_default() += c.lanes * strands;
            *by_term.entry(cx.ids().name(p.term).to_owned()).or_default() += c.lanes * strands;
        }
        for g in runs.groups() {
            *closed.terminals.entry(name(g.anchor)?).or_default() += g.count;
            *by_term.entry(cx.ids().name(p.term).to_owned()).or_default() += g.count;
        }
    }
    Ok((closed, by_term))
}

/// The first differences of two closed sets, worded.
pub fn differences(local: &Closed, flat: &Closed) -> Vec<String> {
    let mut out = Vec::new();
    for key in local.pairs.keys().chain(flat.pairs.keys()) {
        let (l, f) = (local.pairs.get(key), flat.pairs.get(key));
        if l != f {
            out.push(format!(
                "chains {} - {}: terms say {l:?}, flat {f:?}",
                key.0, key.1
            ));
        }
    }
    for key in local.terminals.keys().chain(flat.terminals.keys()) {
        let (l, f) = (local.terminals.get(key), flat.terminals.get(key));
        if l != f {
            out.push(format!("terminals at {key}: terms say {l:?}, flat {f:?}"));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The flat hop graph of the minimal copy.
pub fn flat_of_copy(
    cx: &BuildCx<'_>,
    placed: &[Placement],
    flat: &FabricDef,
) -> Result<FlatClosed, String> {
    let hops = flat_hop_graph(flat).map_err(|e| format!("{e:#}"))?;
    // The hubs are the devices the term track's shapes call hubs, by their placement paths.
    let shapes = cx
        .get::<fabric_engine::build::hop_runs::Shapes>(Whole)
        .map_err(|e| format!("{e:#}"))?;
    let hubs: std::collections::HashSet<&str> = placed
        .iter()
        .filter(|p| shapes[p.term.0 as usize] == fabric_engine::build::hop_runs::Shape::Hub)
        .map(|p| p.path.as_str())
        .collect();
    Ok(flat_closed(&hops, &hubs))
}

/// Both laws on one design and its flat build: every placement of every term closes what its
/// `HopRuns` states (hub identity across the boundary included), and every chain has its own hop
/// length (3 between two hubs, 2 from a hub to a terminal). Returns the chains and terminals
/// compared, by term name.
pub fn check_laws(
    cx: &BuildCx<'_>,
    flat: &FabricDef,
) -> Result<(Closed, BTreeMap<String, u64>), String> {
    let placed = placements(cx);
    let (local, by_term) = local_closed(cx, &placed, true)?;
    let flat = flat_of_copy(cx, &placed, flat)?;
    let diffs = differences(&local, &flat.closed);
    if !diffs.is_empty() {
        return Err(format!(
            "{} differences, first: {:#?}",
            diffs.len(),
            &diffs[..diffs.len().min(8)]
        ));
    }
    if flat.hub_hub_hops.keys().any(|h| *h != 3) || flat.hub_terminal_hops.keys().any(|h| *h != 2) {
        return Err(format!(
            "hop lengths {:?} (hubs), {:?} (terminals)",
            flat.hub_hub_hops, flat.hub_terminal_hops
        ));
    }
    Ok((local, by_term))
}

/// The block types that appear as a cell of a term that holds a hub chain, with how many
/// placements each has in the copy: the gluing law needs every such child placed twice.
pub fn placement_counts(placed: &[Placement]) -> BTreeMap<TermKey, usize> {
    let mut counts: BTreeMap<TermKey, usize> = BTreeMap::new();
    for p in placed {
        *counts.entry(p.term).or_default() += 1;
    }
    counts
}
