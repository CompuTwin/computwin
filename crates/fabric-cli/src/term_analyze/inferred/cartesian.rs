//! A closed rectangular product of independent, undirected bit-flip links.
use super::{ComputePorts, ReachabilityAnswer};
use fabric_analysis::failure::TierReachabilityReport;
use fabric_engine::term_graph::local_graph::{
    ChainRun, PhysicalKind, PortNode, RunEnd, TermRows, VClass,
};
use fabric_model::{
    affine::{match_keys, Aff},
    normalized::{absolutize_str, Model, Order, Table, TermKey, REL},
};
use fabric_verilog::identity::{cell_segments, elaborated_local_name};
use std::collections::{BTreeMap, BTreeSet};

/// Geometry alone is insufficient: every local router must be the same exact
/// port star and its NIC must be singly attached at a distinct router port.
pub(super) fn answer(model: &Model, rows: &[TermRows]) -> Option<ReachabilityAnswer> {
    if !model.placements.is_empty()
        || !matches!(
            model.orders.get(&Table::Computes),
            None | Some(Order::Sorted)
        )
        || rows.iter().any(|row| {
            !row.ranked_chains.is_empty()
                || !row.chains.is_empty()
                || !row.scoped_forwarding.is_empty()
                || !row.internal_edges.is_empty()
                || !row.vertex_aliases.is_empty()
        })
    {
        return None;
    }
    let by_id: BTreeMap<_, _> = rows.iter().map(|row| (row.id, row)).collect();
    let (key, compute) = only(
        model
            .rows
            .iter()
            .filter(|(key, _)| key.table == Table::Computes),
    )?;
    let compute: ComputePorts = serde_json::from_value(compute.clone()).ok()?;
    let [nic] = compute.ports.as_slice() else {
        return None;
    };
    let compute_scope = compute.path.strip_prefix(REL)?;
    if !(compute_scope.is_empty() || compute_scope.starts_with('/'))
        || !nic
            .path
            .strip_prefix(compute.path.as_str())?
            .starts_with('/')
        || compute.num_nvlink_ports != 0
        || !compute.nvlink_ports.is_empty()
    {
        return None;
    }
    let relative = model.chain_of_path_from(key.term, compute_scope.trim_start_matches('/'))?;
    let compute_path = relative.into_iter().map(i64::from).collect::<Vec<_>>();
    let compute_holder = i64::from(key.term.0);
    let compute_term = *by_id.get(&address_term(&by_id, compute_holder, &compute_path)?)?;
    let [endpoint] = compute_term.vertices.as_slice() else {
        return None;
    };
    if endpoint.class != VClass::Endpoint
        || endpoint.physical_kind != PhysicalKind::Port
        || endpoint.node != PortNode::Plain
        || nic
            .path
            .strip_prefix(compute.path.as_str())?
            .strip_prefix('/')
            != endpoint.pin_name.as_deref()
    {
        return None;
    }
    let router = only(
        rows.iter()
            .filter(|row| row.id != compute_term.id && !row.vertices.is_empty()),
    )?;
    let ports = star_ports(router)?;
    if rows.iter().any(|row| {
        row.id != router.id && (!row.forwarding.is_empty() || !row.forwarding_runs.is_empty())
    }) {
        return None;
    }
    let mut rack = None;
    let mut hall = None;
    for row in rows.iter().filter(|row| !row.chain_runs.is_empty()) {
        let attachment = (|| {
            let [link] = row.chain_runs.as_slice() else {
                return None;
            };
            if link.n != 1 || link.outer != 1 {
                return None;
            }
            for (a, b) in [(&link.a, &link.b), (&link.b, &link.a)] {
                if b.pin == i64::from(endpoint.pin?)
                    && address_term(&by_id, row.id, &a.path)? == router.id
                    && address_term(&by_id, row.id, &b.path)? == compute_term.id
                    && ports.contains(&a.pin)
                {
                    return Some((row, a, b));
                }
            }
            None
        })();
        if let Some(attachment) = attachment {
            if rack.replace(attachment).is_some() {
                return None;
            }
        } else if hall.replace(row).is_some() {
            return None;
        }
    }
    let hall = hall?;
    let (rack, router_end, nic_end) = rack?;
    if rack.id != compute_holder || nic_end.path != compute_path {
        return None;
    }
    let representative = &hall.chain_runs.first()?.a.path;
    let rack_depth = (1..representative.len())
        .find(|&depth| address_term(&by_id, hall.id, &representative[..depth]) == Some(rack.id))?;
    if representative[rack_depth..] != router_end.path {
        return None;
    }
    let mut layout = layout_of(&by_id, hall.id, &representative[..rack_depth])?;
    let sizes = [layout.axes[0].size, layout.axes[1].size];
    let population = u64::from(sizes[0]) * u64::from(sizes[1]);
    let targets = [hall.id, rack.id, router.id, compute_term.id];
    let counts = term_counts(
        &by_id,
        i64::from(model.root.0),
        targets,
        &mut BTreeMap::new(),
    )?;
    if counts != [1, population, population, population] {
        return None;
    }
    covers_cube(
        &hall.chain_runs,
        &layout,
        &representative[rack_depth..],
        &ports,
        router_end.pin,
    )?;

    let hall_term = TermKey(u32::try_from(hall.id).ok()?);
    let hall_path = model.family_path_at(hall_term, 0).ok()??;
    let hall_chain = model.chain_of_path(&hall_path)?;
    let hall_address = hall_chain
        .iter()
        .copied()
        .map(i64::from)
        .collect::<Vec<_>>();
    if address_term(&by_id, i64::from(model.root.0), &hall_address) != Some(hall.id) {
        return None;
    }
    let name = |relative: &[i64]| {
        let chain = hall_chain
            .iter()
            .copied()
            .map(Some)
            .chain(relative.iter().map(|&index| u32::try_from(index).ok()))
            .collect::<Option<Vec<_>>>()?;
        let path = model.chain_path(&chain).ok()?;
        Some(absolutize_str(&nic.path, &path))
    };
    for axis in layout.axes {
        if axis.size != 1 {
            layout.path[axis.depth] = axis.first + i64::from(axis.flat_first);
        }
    }
    let from = name(&layout.path)?;
    for axis in layout.axes {
        if axis.size != 1 {
            layout.path[axis.depth] = axis.first + i64::from(axis.flat_first ^ (axis.size - 1));
        }
    }
    let to = name(&layout.path)?;
    let flips: u32 = sizes.into_iter().map(u32::ilog2).sum();
    // The source and target each reach their router's crossbar in two hops.
    // Each bit flip uses two other spokes and one physical cable. Distinct
    // pinned ports rule out cable-to-cable forwarding past either spoke.
    let hops = 4 + 3 * flips;
    let pairs = u64::try_from(u128::from(population) * u128::from(population - 1) / 2).ok()?;
    Some(ReachabilityAnswer {
        reachable_pairs: pairs,
        required_pairs: pairs,
        report: TierReachabilityReport {
            compute_count: population,
            fully_reachable: population,
            partially_reachable: 0,
            isolated: 0,
            avg_reachability: 1.0,
        },
        longest: (
            format!("{hops} graph-edge hops"),
            Some(format!("between {from} and {to}")),
        ),
    })
}

fn only<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let item = items.next()?;
    items.next().is_none().then_some(item)
}

type Rows<'a> = BTreeMap<i64, &'a TermRows>;

fn address_term(rows: &Rows<'_>, mut at: i64, path: &[i64]) -> Option<i64> {
    for &cell in path {
        at = *rows.get(&at)?.cells.get(usize::try_from(cell).ok()?)?;
    }
    Some(at)
}

fn term_counts(
    rows: &Rows<'_>,
    at: i64,
    targets: [i64; 4],
    memo: &mut BTreeMap<i64, Option<[u64; 4]>>,
) -> Option<[u64; 4]> {
    if let Some(previous) = memo.get(&at) {
        return *previous;
    }
    memo.insert(at, None);
    let mut counts = targets.map(|target| u64::from(target == at));
    for child in &rows.get(&at)?.cells {
        let added = term_counts(rows, *child, targets, memo)?;
        for (total, n) in counts.iter_mut().zip(added) {
            *total = total.checked_add(n)?;
        }
    }
    memo.insert(at, Some(counts));
    Some(counts)
}

fn star_ports(router: &TermRows) -> Option<BTreeSet<i64>> {
    if !router.cells.is_empty() {
        return None;
    }
    let center = only(
        router
            .vertices
            .iter()
            .filter(|v| v.physical_kind == PhysicalKind::Crossbar && v.switching),
    )?;
    let mut ports = BTreeMap::new();
    for v in router.vertices.iter().filter(|v| v.idx != center.idx) {
        if v.physical_kind != PhysicalKind::Port || v.class != VClass::Switching {
            return None;
        }
        if ports.insert(i64::from(v.idx), i64::from(v.pin?)).is_some() {
            return None;
        }
    }
    let mut spokes = BTreeSet::new();
    let mut add = |a: i64, b: i64| {
        let port = if a == i64::from(center.idx) {
            b
        } else if b == i64::from(center.idx) {
            a
        } else {
            return None;
        };
        (ports.contains_key(&port) && spokes.insert(port)).then_some(())
    };
    for &(a, b) in &router.forwarding {
        add(a.into(), b.into())?;
    }
    for run in &router.forwarding_runs {
        if run.unit.is_some() || run.count.checked_mul(run.outer)? > ports.len() as u64 {
            return None;
        }
        for i in 0..i64::try_from(run.count).ok()? {
            for j in 0..i64::try_from(run.outer).ok()? {
                let at = |base: i64, step: i64, outer: i64| {
                    base.checked_add(step.checked_mul(i)?)?
                        .checked_add(outer.checked_mul(j)?)
                };
                add(
                    at(run.a_base, run.a_step, run.a_outer)?,
                    at(run.b_base, run.b_step, run.b_outer)?,
                )?;
            }
        }
    }
    let pins = ports.values().copied().collect::<BTreeSet<_>>();
    (spokes.len() == ports.len() && pins.len() == ports.len()).then_some(pins)
}

#[derive(Clone, Copy)]
struct Axis {
    depth: usize,
    first: i64,
    size: u32,
    flat_first: u32,
}

struct Layout {
    axes: [Axis; 2],
    path: Vec<i64>,
}

fn layout_of(rows: &Rows<'_>, mut parent: i64, path: &[i64]) -> Option<Layout> {
    let mut axes = Vec::new();
    for (depth, &point) in path.iter().enumerate() {
        let row = rows.get(&parent)?;
        let child = *row.cells.get(usize::try_from(point).ok()?)?;
        let siblings: Vec<_> = row
            .cells
            .iter()
            .enumerate()
            .filter_map(|(i, &kind)| (kind == child).then_some(i))
            .collect();
        if siblings.len() > 1 {
            let size = u32::try_from(siblings.len()).ok()?;
            if !size.is_power_of_two() {
                return None;
            }
            let first = *siblings.first()?;
            if siblings.windows(2).any(|p| p[0] + 1 != p[1]) {
                return None;
            }
            let authored = siblings
                .iter()
                .map(|&i| {
                    let canonical = row.cell_names.get(i)?;
                    let raw = elaborated_local_name(&cell_segments(canonical).ok()?)?;
                    Some((raw, i))
                })
                .collect::<Option<BTreeSet<_>>>()?;
            if authored
                .iter()
                .map(|(name, _)| name)
                .collect::<BTreeSet<_>>()
                .len()
                != siblings.len()
            {
                return None;
            }
            let flat_first = u32::try_from(authored.first()?.1 - first).ok()?;
            axes.push(Axis {
                depth,
                first: first as i64,
                size,
                flat_first,
            });
        }
        parent = child;
    }
    if axes.len() == 1 {
        axes.push(Axis {
            depth: usize::MAX,
            first: 0,
            size: 1,
            flat_first: 0,
        });
    }
    Some(Layout {
        axes: axes.try_into().ok()?,
        path: path.to_vec(),
    })
}

/// An injective bounded affine set projected onto one physical coordinate.
/// Two active source indices collide exactly when their first nonzero
/// lattice difference fits in the extent of both indices.
#[derive(Clone, Copy)]
struct CoordinateSet {
    values: Aff,
    dims: [u64; 2],
    bounds: (i64, i64),
}

impl CoordinateSet {
    fn new(values: Aff, dims: [u64; 2]) -> Option<Self> {
        let steps = [values.step.unsigned_abs(), values.outer.unsigned_abs()];
        let dims = std::array::from_fn(|i| if steps[i] == 0 { 1 } else { dims[i] });
        if dims[0] > 1 && dims[1] > 1 {
            let (mut x, mut y) = (steps[0], steps[1]);
            while y != 0 {
                (x, y) = (y, x % y);
            }
            if dims[0] > steps[1] / x && dims[1] > steps[0] / x {
                return None;
            }
        }
        let bounds = values.bounds(dims[0], dims[1]).ok()??;
        Some(Self {
            values,
            dims,
            bounds,
        })
    }

    fn intersects(self, other: Self) -> Option<bool> {
        if self.bounds.1 < other.bounds.0 || other.bounds.1 < self.bounds.0 {
            return Some(false);
        }
        let parts = match_keys(
            self.values,
            self.dims[0],
            self.dims[1],
            other.values,
            other.dims[0],
            other.dims[1],
        )
        .ok()?;
        Some(!parts.is_empty())
    }

    fn cardinality(self) -> Option<u64> {
        self.dims[0].checked_mul(self.dims[1])
    }
}

fn covers_cube(
    runs: &[ChainRun],
    layout: &Layout,
    suffix: &[i64],
    ports: &BTreeSet<i64>,
    attachment: i64,
) -> Option<()> {
    let mut partitions = BTreeMap::<(usize, u32), (i64, u64, Vec<[CoordinateSet; 2]>)>::new();
    let mut assigned = BTreeSet::from([attachment]);
    for run in runs {
        let (axis, bit, rectangle, cells) = rectangle(run, layout, suffix)?;
        let pin = run.a.pin;
        if !ports.contains(&pin) {
            return None;
        }
        if !partitions.contains_key(&(axis, bit)) && !assigned.insert(pin) {
            return None;
        }
        let (previous_pin, covered, boxes) =
            partitions
                .entry((axis, bit))
                .or_insert((pin, 0, Vec::new()));
        if *previous_pin != pin {
            return None;
        }
        for prior in boxes.iter() {
            if prior[0].intersects(rectangle[0])? && prior[1].intersects(rectangle[1])? {
                return None;
            }
        }
        *covered = covered.checked_add(cells)?;
        boxes.push(rectangle);
    }
    let half = u64::from(layout.axes[0].size) * u64::from(layout.axes[1].size) / 2;
    layout
        .axes
        .iter()
        .enumerate()
        .all(|(axis, form)| {
            (0..form.size.ilog2()).all(|bit| {
                partitions
                    .get(&(axis, 1 << bit))
                    .is_some_and(|(_, count, _)| *count == half)
            })
        })
        .then_some(())
}

fn rectangle(
    run: &ChainRun,
    layout: &Layout,
    suffix: &[i64],
) -> Option<(usize, u32, [CoordinateSet; 2], u64)> {
    let counts = [u64::try_from(run.n).ok()?, u64::try_from(run.outer).ok()?];
    if counts.contains(&0) || run.a.pin != run.b.pin {
        return None;
    }
    let address = |end: &RunEnd| {
        let depth = layout.path.len();
        if end.path.get(depth..)? != suffix || end.vstep != 0 || end.vouter != 0 {
            return None;
        }
        let step = |v: &[i64]| {
            layout
                .axes
                .map(|axis| v.get(axis.depth).copied().unwrap_or(0))
        };
        for (i, &point) in end.path.iter().enumerate() {
            if !layout
                .axes
                .iter()
                .any(|axis| axis.size != 1 && axis.depth == i)
            {
                if i < depth && point != layout.path[i]
                    || end.pstep.get(i).copied().unwrap_or(0) != 0
                    || end.pouter.get(i).copied().unwrap_or(0) != 0
                {
                    return None;
                }
            }
        }
        let offset = layout
            .axes
            .map(|axis| end.path.get(axis.depth).copied().unwrap_or(0) - axis.first);
        Some((offset, step(&end.pstep), step(&end.pouter)))
    };
    let (a, inner, outer) = address(&run.a)?;
    let (b, b_inner, b_outer) = address(&run.b)?;
    if inner != b_inner
        || outer != b_outer
        || inner.iter().filter(|&&v| v != 0).count() > 1
        || outer.iter().filter(|&&v| v != 0).count() > 1
    {
        return None;
    }
    let axis = only((0..2).filter(|&axis| a[axis] != b[axis]))?;
    let bit = u32::try_from((b[axis] as i128 - a[axis] as i128).abs()).ok()?;
    if !bit.is_power_of_two() || bit >= layout.axes[axis].size {
        return None;
    }
    let source = if a[axis] < b[axis] { a } else { b };
    // Each active index moves only one coordinate. Projecting the run
    // thus retains its whole product, rather than just bounding it.
    let coordinate = |c: usize| {
        let set = CoordinateSet::new(
            Aff {
                base: source[c],
                step: inner[c],
                outer: outer[c],
            },
            counts,
        )?;
        (set.bounds.0 >= 0 && set.bounds.1 < i64::from(layout.axes[c].size)).then_some(set)
    };
    let rectangle = [coordinate(0)?, coordinate(1)?];
    let bit_one = CoordinateSet::new(
        Aff {
            base: i64::from(bit),
            step: 1,
            outer: i64::from(bit * 2),
        },
        [
            u64::from(bit),
            u64::from(layout.axes[axis].size / (bit * 2)),
        ],
    )?;
    let cells = counts[0].checked_mul(counts[1])?;
    if rectangle[axis].intersects(bit_one)?
        || rectangle[0]
            .cardinality()?
            .checked_mul(rectangle[1].cardinality()?)?
            != cells
    {
        return None;
    }
    Some((axis, bit, rectangle, cells))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term_analyze::{load_verified_with_seal, local_graph_rows, reachability_from_model};
    use crate::term_graph_tests::{copy_dir, design, term_project};
    use fabric_analysis::{failure::FailureSimulator, RoutingError, RoutingPolicy};
    use fabric_graph::FailureSet;
    use std::path::Path;

    #[test]
    fn a_duplicate_rectangle_cannot_hide_a_missing_region_of_the_same_size() {
        let layout = Layout {
            axes: [
                Axis {
                    depth: 0,
                    first: 0,
                    size: 4,
                    flat_first: 0,
                },
                Axis {
                    depth: 1,
                    first: 0,
                    size: 2,
                    flat_first: 0,
                },
            ],
            path: vec![0, 0],
        };
        let edge =
            |[x, y]: [i64; 2], shift: [i64; 2], pin, [n, outer]: [i64; 2], step: [i64; 2]| {
                let end = |x, y| RunEnd {
                    path: vec![x, y],
                    pin,
                    pstep: step.to_vec(),
                    pouter: vec![0, 1],
                    ..RunEnd::default()
                };
                ChainRun {
                    n,
                    outer,
                    a: end(x, y),
                    b: end(x + shift[0], y + shift[1]),
                    ..ChainRun::default()
                }
            };
        let pins = BTreeSet::from([0, 1, 2, 3]);
        let mut runs = [
            edge([0, 0], [1, 0], 1, [1, 2], [0, 0]),
            edge([2, 0], [1, 0], 1, [1, 2], [0, 0]),
            edge([0, 0], [2, 0], 2, [2, 2], [1, 0]),
            edge([0, 0], [0, 1], 3, [4, 1], [1, 0]),
        ];
        assert!(covers_cube(&runs, &layout, &[], &pins, 0).is_some());
        runs[1] = runs[0].clone();
        assert!(covers_cube(&runs, &layout, &[], &pins, 0).is_none());
    }

    #[test]
    fn saved_cartesian_reachability_matches_flat_and_declines_non_cube_incidence() {
        for (dimensions, reversed, missing, wide) in [
            (4, false, false, false),
            (5, true, false, false),
            (4, false, true, false),
            (9, false, false, true),
        ] {
            let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let author = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(
                repo.join("specifications"),
                author.path().join("specifications"),
            )
            .unwrap();
            copy_dir(&repo.join("libraries"), &author.path().join("libraries"));
            let cm2 = author.path().join("libraries/devices/cm2_source.v");
            let mut layout = std::fs::read_to_string(&cm2).unwrap();
            if reversed {
                let original = "hc[r*GRID_X*12+:GRID_X*12]";
                assert_eq!(layout.matches(original).count(), 1);
                layout = layout.replace(original, "hc[(GRID_Y-1-r)*GRID_X*12+:GRID_X*12]");
            }
            if wide {
                assert_eq!(layout.matches("GRID_X=1<<(D/2)").count(), 1);
                assert_eq!(layout.matches("GRID_Y=1<<((D+1)/2)").count(), 1);
                layout = layout
                    .replace("GRID_X=1<<(D/2)", "GRID_X=256")
                    .replace("GRID_Y=1<<((D+1)/2)", "GRID_Y=2");
            }
            if missing {
                let original = "for (l=0; l<LINKS; l=l+1)";
                assert_eq!(layout.matches(original).count(), 1);
                layout = layout.replace(original, "for (l=1; l<LINKS; l=l+1)");
            }
            std::fs::write(cm2, layout).unwrap();
            let project = author.path().join("examples/designs/showcase-cm-2");
            copy_dir(design("showcase-cm-2").parent().unwrap(), &project);
            let manifest = project.join("design.json");
            let mut document: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
            document["parameters"]["DIMENSIONS"] = serde_json::json!(dimensions);
            std::fs::write(manifest, serde_json::to_vec(&document).unwrap()).unwrap();
            let source = project.join("design.v");
            let (_saved_owner, saved) = term_project(&source);
            author.close().unwrap();
            assert!(!source.exists());
            let (stored, seal) = load_verified_with_seal(&saved).unwrap();
            assert!(seal.graph.is_none());
            let (_graph_dir, graph) =
                crate::term_query_graph::open(std::sync::Arc::new(stored.clone())).unwrap();
            let oracle = FailureSimulator::new(&graph).unwrap();
            let pair_counts = oracle.required_pair_counts(&FailureSet::new()).unwrap();
            let report = oracle
                .compute_tier_reachability(&FailureSet::new())
                .unwrap();
            let longest = crate::cmd::longest_required_path(&graph, RoutingPolicy::Any).unwrap();
            assert_eq!(longest.0, format!("{} graph-edge hops", 4 + 3 * dimensions));
            let rows = local_graph_rows(&stored).unwrap().unwrap();
            if wide {
                assert_eq!(report.compute_count, 512);
                assert!(rows.iter().any(|row| row.cells.len() == 256));
            }
            let input = answer(&stored.model, &rows);
            assert_eq!(
                input.is_none(),
                missing,
                "dimensions={dimensions} reversed={reversed}"
            );
            let folded = reachability_from_model(&stored, false, RoutingPolicy::Any)
                .unwrap()
                .unwrap();
            assert_eq!((folded.reachable_pairs, folded.required_pairs), pair_counts);
            assert_eq!(folded.report, report);
            assert_eq!(folded.longest, longest);
            if !missing {
                // Same physical inputs under the directed up/down policy must
                // keep the named role refusal. A bit-flip path has no such proof.
                assert!(matches!(
                    reachability_from_model(&stored, false, RoutingPolicy::ValleyFree)
                        .err().unwrap().downcast_ref::<RoutingError>(),
                    Some(RoutingError::UnrankedTier { tier }) if tier == "processor"
                ));
                // Ordered logical incidence is outside the undirected wire
                // relation checked by this fold.
                let mut directed = stored.clone();
                directed.model.rows.insert(
                    fabric_model::normalized::RowKey {
                        term: directed.model.root,
                        table: Table::TopoLogicalLinks,
                        key: "extra-logical-incidence".into(),
                    },
                    serde_json::json!({"from_port": "source", "to_port": "sink"}),
                );
                assert!(super::super::answer(&directed, RoutingPolicy::Any)
                    .unwrap()
                    .is_none());
                let mut bad = rows.clone();
                let hall = bad
                    .iter_mut()
                    .max_by_key(|row| row.chain_runs.len())
                    .unwrap();
                hall.chain_runs.push(hall.chain_runs[0].clone());
                assert!(answer(&stored.model, &bad).is_none());
                let mut skipped = rows.clone();
                let hall = skipped
                    .iter_mut()
                    .max_by_key(|row| row.chain_runs.len())
                    .unwrap();
                hall.chain_runs.remove(0);
                assert!(answer(&stored.model, &skipped).is_none());
                let mut renamed = rows.clone();
                let nic = renamed
                    .iter_mut()
                    .flat_map(|row| &mut row.vertices)
                    .find(|vertex| vertex.class == VClass::Endpoint)
                    .unwrap();
                nic.pin_name = Some("unbound-alias".into());
                assert!(answer(&stored.model, &renamed).is_none());
            }
        }
    }
}
