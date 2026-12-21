//! Exact distances to a fixed terminal pattern across an affine placement run.
use super::{Distances, Path, Terminal, INF};
use crate::term_graph::connectivity::{TermId, Wire, WireRun};
use anyhow::{ensure, Context, Result};
use fabric_analysis::valley_free_summary::STATES;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

/// Consecutive indices or cells with the same exact distance. None is unreachable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DistanceRun {
    pub indices: Range<u64>,
    pub distance: Option<u32>,
}

/// A child cell range sharing one boundary distance vector.
pub struct BoundarySeedRun {
    pub cells: Range<u64>,
    pub seeds: Vec<Option<u32>>,
}

/// Verified center distances of a parent term's local vertices, in vertex order.
/// This carries exact labels, including unreachable vertices, compressed into runs.
pub struct BoundaryDistanceField {
    runs: Vec<DistanceRun>,
    len: u64,
}

impl BoundaryDistanceField {
    pub fn from_vertex_distances(distances: impl IntoIterator<Item = Option<u32>>) -> Self {
        let mut runs = Vec::new();
        let mut len = 0;
        for distance in distances {
            push_run(
                &mut runs,
                len..len + 1,
                distance.filter(|&value| value != INF),
            );
            len += 1;
        }
        Self { runs, len }
    }

    /// A single local vertex label. An absent or unreachable vertex has no finite distance.
    pub fn vertex_distance(&self, vertex: u32) -> Option<u32> {
        let vertex = u64::from(vertex);
        self.runs
            .get(self.runs.partition_point(|run| run.indices.end <= vertex))
            .and_then(|run| run.distance)
    }

    /// Boundary labels for one child position in a wire run.
    pub fn wire_seeds(&self, wires: &WireRun, cell: u64) -> Result<Vec<Option<u32>>> {
        let offset = cell
            .checked_sub(wires.start)
            .filter(|&offset| offset < wires.len)
            .context("selected cell is outside the wire run")?;
        wires
            .wires
            .iter()
            .map(|wire| {
                let Some(wire) = wire else {
                    return Ok(None);
                };
                let vertex = i128::from(wire.base) + i128::from(wire.step) * i128::from(offset);
                let vertex = u32::try_from(vertex)
                    .ok()
                    .filter(|&v| u64::from(v) < self.len)
                    .context("wire names a missing parent vertex")?;
                Ok(self.vertex_distance(vertex))
            })
            .collect()
    }

    /// Split where any wired parent label changes. Identical child labels
    /// can reuse one seeded quotient regardless of the cell count.
    pub fn wire_seed_runs(&self, wires: &WireRun) -> Result<Vec<BoundarySeedRun>> {
        if wires.len == 0 {
            return Ok(Vec::new());
        }
        if wires.len == 1 {
            let end = wires
                .start
                .checked_add(1)
                .context("wire run exceeds cell indices")?;
            return Ok(vec![BoundarySeedRun {
                cells: wires.start..end,
                seeds: self.wire_seeds(wires, wires.start)?,
            }]);
        }
        let end = wires
            .start
            .checked_add(wires.len)
            .context("wire run exceeds cell indices")?;
        let mut cuts = BTreeSet::from([wires.start, end]);
        self.add_wire_cuts(wires, &mut cuts)?;
        let mut result = Vec::<BoundarySeedRun>::new();
        let mut cuts = cuts.into_iter();
        let mut from = cuts.next().expect("the run has a start");
        for to in cuts {
            let seeds = self.wire_seeds(wires, from)?;
            if let Some(last) = result.last_mut().filter(|last| last.seeds == seeds) {
                last.cells.end = to;
            } else {
                result.push(BoundarySeedRun {
                    cells: from..to,
                    seeds,
                });
            }
            from = to;
        }
        Ok(result)
    }

    fn add_wire_cuts(&self, wires: &WireRun, cuts: &mut BTreeSet<u64>) -> Result<()> {
        for &wire in wires.wires.iter().flatten() {
            let first = i128::from(wire.base);
            let last = first + i128::from(wire.step) * i128::from(wires.len - 1);
            let (lo, hi) = (first.min(last), first.max(last));
            ensure!(
                lo >= 0 && hi < i128::from(self.len),
                "wire names a missing parent vertex"
            );
            let start = self
                .runs
                .partition_point(|run| i128::from(run.indices.end) <= lo);
            if hi < i128::from(self.runs[start].indices.end) {
                continue;
            }
            let runs = &self.runs[start..];
            let end = runs.partition_point(|run| i128::from(run.indices.start) <= hi);
            // A long stride can cross many label changes between two pins.
            // Visit the smaller set: sampled pins or intersecting label runs.
            if end as u64 > wires.len {
                let sampled = |vertex| {
                    let index =
                        runs[..end].partition_point(|run| i128::from(run.indices.end) <= vertex);
                    runs[index].distance
                };
                let mut previous = sampled(first);
                for offset in 1..wires.len {
                    let vertex = first + i128::from(wire.step) * i128::from(offset);
                    let next = sampled(vertex);
                    if previous != next {
                        cuts.insert(wires.start + offset);
                        previous = next;
                    }
                }
                continue;
            }
            for run in &runs[..end] {
                if let Some(offsets) = inverse(wire, &run.indices, wires.len) {
                    cuts.insert(wires.start + offsets.start);
                    cuts.insert(wires.start + offsets.end);
                }
            }
        }
        Ok(())
    }
}

/// Finite labels of the up/down automaton at one vertex, indexed by
/// `phase * 4 + last_rank_slot`. Never minimize over states at a wire.
pub type ValleyLabels = [Option<u32>; STATES];

pub struct ValleySeedRun {
    pub cells: Range<u64>,
    pub seeds: Vec<ValleyLabels>,
}

/// Exact per-state labels, with one scalar affine run table per state.
pub struct ValleyDistanceField([BoundaryDistanceField; STATES]);

impl ValleyDistanceField {
    pub(super) fn from_distances(distances: &[u32]) -> Self {
        Self(std::array::from_fn(|state| {
            BoundaryDistanceField::from_vertex_distances(
                distances
                    .chunks_exact(STATES)
                    .map(|labels| (labels[state] < INF).then_some(labels[state])),
            )
        }))
    }

    #[cfg(test)]
    fn from_labels(labels: &[ValleyLabels]) -> Self {
        Self(std::array::from_fn(|state| {
            BoundaryDistanceField::from_vertex_distances(labels.iter().map(|row| row[state]))
        }))
    }

    pub fn labels(&self, vertex: u32) -> ValleyLabels {
        std::array::from_fn(|state| self.0[state].vertex_distance(vertex))
    }

    pub fn wire_seeds(&self, wires: &WireRun, cell: u64) -> Result<Vec<ValleyLabels>> {
        let offset = cell
            .checked_sub(wires.start)
            .filter(|&offset| offset < wires.len)
            .context("selected cell is outside the wire run")?;
        wires
            .wires
            .iter()
            .map(|wire| {
                let Some(wire) = wire else {
                    return Ok([None; STATES]);
                };
                let vertex = i128::from(wire.base) + i128::from(wire.step) * i128::from(offset);
                let vertex = u32::try_from(vertex)
                    .ok()
                    .filter(|&v| u64::from(v) < self.0[0].len)
                    .context("wire names a missing parent vertex")?;
                Ok(self.labels(vertex))
            })
            .collect()
    }

    /// Apply the same wire to every state and split at the union of the
    /// state-label breakpoints. Work follows boundaries, not placements.
    pub fn wire_seed_runs(&self, wires: &WireRun) -> Result<Vec<ValleySeedRun>> {
        if wires.len == 0 {
            return Ok(Vec::new());
        }
        let end = wires
            .start
            .checked_add(wires.len)
            .context("wire run exceeds cell indices")?;
        let mut cuts = BTreeSet::from([wires.start, end]);
        for state in &self.0 {
            state.add_wire_cuts(wires, &mut cuts)?;
        }
        let mut result = Vec::<ValleySeedRun>::new();
        let mut start = wires.start;
        for end in cuts.into_iter().skip(1) {
            let seeds = self.wire_seeds(wires, start)?;
            if let Some(previous) = result.last_mut().filter(|last| last.seeds == seeds) {
                previous.cells.end = end;
            } else {
                result.push(ValleySeedRun {
                    cells: start..end,
                    seeds,
                });
            }
            start = end;
        }
        Ok(result)
    }
}

/// Child-local cost from each boundary port to a fixed terminal address inside
/// that child. The same profile applies to every placement of the child term.
pub struct BoundaryTerminalProfile(Vec<u32>);

impl Distances<'_> {
    pub(super) fn validate_profile_address(&self, term: TermId, terminal: &Terminal) -> Result<()> {
        ensure!(
            self.cuts.is_none(),
            "boundary profiles require an intact graph"
        );
        let mut owner = term;
        for &(placement, cell) in &terminal.path {
            let child = self
                .graphs
                .terms
                .get(owner)
                .and_then(|local| local.children.get(placement))
                .filter(|child| cell < child.cells)
                .context("terminal profile addresses a missing child")?;
            owner = child.term;
        }
        ensure!(
            self.graphs
                .own_vertices
                .get(owner)
                .is_some_and(|&n| terminal.vertex < n),
            "terminal profile addresses a missing owned vertex"
        );
        Ok(())
    }

    /// Compose one terminal into the child's boundary graph and measure from it.
    /// The address is relative to the given term. Scoped cuts have placement
    /// semantics and cannot provide a profile that is reusable across placements.
    pub fn terminal_boundary_profile(
        &mut self,
        term: TermId,
        terminal: &Terminal,
    ) -> Result<BoundaryTerminalProfile> {
        self.validate_profile_address(term, terminal)?;
        let field = self.undirected_field(term, &[], &[(&terminal.path, terminal.vertex)])?;
        Ok(BoundaryTerminalProfile(
            self.graphs.terms[term]
                .ports
                .iter()
                .map(|&port| field.vertex_distance(port).unwrap_or(INF))
                .collect(),
        ))
    }

    /// Exact global distance labels on the local vertices of one selected
    /// placement. Start with a single source mark in the root quotient, then
    /// follow only the requested scope. A child inherits the global labels of
    /// its wired parent vertices as its boundary seeds.
    pub fn boundary_distance_field(
        &mut self,
        center: &Terminal,
        scope: &[(usize, u64)],
    ) -> Result<BoundaryDistanceField> {
        Ok(self
            .boundary_distance_fields(center, scope)?
            .pop()
            .expect("the root has a field"))
    }

    /// Retain the full selected chain of profiles, starting with the root.
    /// A repeated family uses the first differing child, while a terminal on
    /// the source's own chain uses the field that contains the source mark.
    pub fn boundary_distance_fields(
        &mut self,
        center: &Terminal,
        scope: &[(usize, u64)],
    ) -> Result<Vec<BoundaryDistanceField>> {
        self.boundary_distance_fields_from(std::slice::from_ref(center), scope)
    }

    /// Nearest marked-source labels, from the root through the selected scope.
    /// In disconnected components this is the distance to each component's
    /// own mark and no other source can affect its field.
    pub fn boundary_distance_fields_from(
        &mut self,
        centers: &[Terminal],
        scope: &[(usize, u64)],
    ) -> Result<Vec<BoundaryDistanceField>> {
        let mut fields = Vec::with_capacity(scope.len() + 1);
        let mut term = self.graphs.root;
        ensure!(!centers.is_empty(), "a distance field needs a source");
        for center in centers {
            self.validate_profile_address(term, center)?;
        }
        let mut boundary = Vec::new();
        for depth in 0..=scope.len() {
            let marks: Vec<_> = centers
                .iter()
                .filter_map(|center| {
                    center
                        .path
                        .strip_prefix(&scope[..depth])
                        .map(|tail| (tail, center.vertex))
                })
                .collect();
            fields.push(self.undirected_field(term, &boundary, &marks)?);
            let Some(&child) = scope.get(depth) else {
                return Ok(fields);
            };
            (term, boundary) = self.child_distance_seeds(term, child, &fields[depth])?;
        }
        unreachable!("the loop returns the selected scope's field")
    }

    /// Exact intact distance to the same target used to build the root field.
    /// Each placement inherits its parent's labels and any mark below it.
    pub(super) fn route_target_label(
        &self,
        target: &Terminal,
        at: &Terminal,
        fields: &mut BTreeMap<Path, BoundaryDistanceField>,
    ) -> Result<Option<u32>> {
        let mut depth = at.path.len();
        while !fields.contains_key(&at.path[..depth]) {
            depth -= 1;
        }
        let mut term = self.term_at(&at.path[..depth]);
        for depth in depth..at.path.len() {
            let (child, seeds) =
                self.child_distance_seeds(term, at.path[depth], &fields[&at.path[..depth]])?;
            let scope = &at.path[..=depth];
            let mark = target
                .path
                .strip_prefix(scope)
                .map(|suffix| (suffix, target.vertex));
            let field = self.undirected_field(child, &seeds, mark.as_slice())?;
            fields.insert(scope.to_vec(), field);
            term = child;
        }
        Ok(fields[&at.path].vertex_distance(at.vertex))
    }

    fn child_distance_seeds(
        &self,
        term: TermId,
        (placement, cell): (usize, u64),
        field: &BoundaryDistanceField,
    ) -> Result<(TermId, Vec<Option<u32>>)> {
        let child = self.graphs.terms[term]
            .children
            .get(placement)
            .filter(|child| cell < child.cells)
            .context("boundary distance field addresses a missing placement")?;
        let run = child
            .runs
            .iter()
            .find(|run| cell >= run.start && cell - run.start < run.len)
            .context("boundary distance field addresses an unstored wire run")?;
        ensure!(
            run.wires.len() == self.graphs.terms[child.term].ports.len(),
            "child boundary and wire ports differ"
        );
        Ok((child.term, field.wire_seeds(run, cell)?))
    }

    /// Exact local vertex labels for an external source, using its exact
    /// global distances at this term's boundary as the starting labels.
    pub fn seeded_distance_field(
        &mut self,
        term: TermId,
        seeds: &[Option<u32>],
    ) -> Result<BoundaryDistanceField> {
        ensure!(
            self.cuts.is_none(),
            "a seeded field requires an intact graph"
        );
        let local = self
            .graphs
            .terms
            .get(term)
            .context("seeded field addresses an unknown term")?;
        ensure!(
            local.ports.len() == seeds.len(),
            "seed count and child boundary differ"
        );
        self.undirected_field(term, seeds, &[])
    }
}

impl BoundaryTerminalProfile {
    /// Exact terminal distances when the source lies outside these child placements.
    /// A shortest path has a last entry into the child through a boundary port.
    /// Min-plus combines the global label at each entry with its child-local cost.
    /// Intersect the affine wire with constant runs of parent labels, then sweep
    /// their minimum. The work follows the intersections, without visiting cells.
    pub fn project(
        &self,
        parent: &BoundaryDistanceField,
        wires: &WireRun,
    ) -> Result<Vec<DistanceRun>> {
        ensure!(
            self.0.len() == wires.wires.len(),
            "boundary profile and wire ports differ"
        );
        if wires.len == 0 {
            return Ok(Vec::new());
        }
        let run_end = wires
            .start
            .checked_add(wires.len)
            .context("wire run exceeds cell indices")?;
        let mut events = BTreeMap::<u64, Vec<(u32, bool)>>::new();
        for (&cost, wire) in self.0.iter().zip(&wires.wires) {
            let Some(wire) = wire.filter(|_| cost != INF) else {
                continue;
            };
            let first = i128::from(wire.base);
            let last = first + i128::from(wire.step) * i128::from(wires.len - 1);
            let (lo, hi) = (first.min(last), first.max(last));
            ensure!(
                lo >= 0 && hi < i128::from(parent.len),
                "wire names a missing parent vertex"
            );
            let start = parent
                .runs
                .partition_point(|run| i128::from(run.indices.end) <= lo);
            for run in &parent.runs[start..] {
                if i128::from(run.indices.start) > hi {
                    break;
                }
                let Some(value) = run
                    .distance
                    .and_then(|label| label.checked_add(cost))
                    .filter(|&value| value != INF)
                else {
                    continue;
                };
                if let Some(offsets) = inverse(wire, &run.indices, wires.len) {
                    events
                        .entry(wires.start + offsets.start)
                        .or_default()
                        .push((value, true));
                    events
                        .entry(wires.start + offsets.end)
                        .or_default()
                        .push((value, false));
                }
            }
        }

        let mut output = Vec::new();
        let mut counts = BTreeMap::<u32, usize>::new();
        let mut from = wires.start;
        for (at, changes) in events {
            let value = counts.first_key_value().map(|(&value, _)| value);
            push_run(&mut output, from..at, value);
            for (value, entering) in changes {
                if entering {
                    *counts.entry(value).or_default() += 1;
                } else {
                    let count = counts
                        .get_mut(&value)
                        .expect("a finished interval began earlier");
                    *count -= 1;
                    if *count == 0 {
                        counts.remove(&value);
                    }
                }
            }
            from = at;
        }
        push_run(&mut output, from..run_end, None);
        Ok(output)
    }
}

fn push_run(runs: &mut Vec<DistanceRun>, indices: Range<u64>, distance: Option<u32>) {
    if indices.is_empty() {
        return;
    }
    if let Some(last) = runs
        .last_mut()
        .filter(|last| last.indices.end == indices.start && last.distance == distance)
    {
        last.indices.end = indices.end;
    } else {
        runs.push(DistanceRun { indices, distance });
    }
}

/// The offsets whose wire indices lie inside one constant parent-label run.
fn inverse(wire: Wire, labels: &Range<u64>, len: u64) -> Option<Range<u64>> {
    let base = i128::from(wire.base);
    let step = i128::from(wire.step);
    let low = i128::from(labels.start);
    let high = i128::from(labels.end) - 1;
    let (first, last) = match step.cmp(&0) {
        std::cmp::Ordering::Greater => (
            -((base - low).div_euclid(step)),
            (high - base).div_euclid(step),
        ),
        std::cmp::Ordering::Less => (
            -((high - base).div_euclid(-step)),
            (base - low).div_euclid(-step),
        ),
        std::cmp::Ordering::Equal => return (low <= base && base <= high).then_some(0..len),
    };
    let first = first.max(0);
    let end = (last + 1).min(i128::from(len));
    (first < end).then(|| first as u64..end as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valley_wire_breakpoints_retain_reachable_states_at_equal_minimum_cost() {
        let state_labels = |state: usize| {
            let mut labels = [None; STATES];
            labels[state] = Some(4);
            labels
        };
        let parent =
            ValleyDistanceField::from_labels(&[state_labels(2), state_labels(2), state_labels(6)]);
        let runs = parent
            .wire_seed_runs(&WireRun {
                start: 8,
                len: 3,
                wires: vec![Some(Wire { base: 2, step: -1 }), None],
            })
            .unwrap();
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].cells, 8..9);
        assert_eq!(runs[0].seeds, [state_labels(6), [None; STATES]]);
        assert_eq!(runs[1].cells, 9..11);
        assert_eq!(runs[1].seeds, [state_labels(2), [None; STATES]]);

        let long = parent
            .wire_seed_runs(&WireRun {
                start: 100,
                len: 1_000_000_000,
                wires: vec![Some(Wire { base: 2, step: 0 })],
            })
            .unwrap();
        assert_eq!(long.len(), 1);
        assert_eq!(long[0].cells, 100..1_000_000_100);
        assert_eq!(long[0].seeds, [state_labels(6)]);
    }

    #[test]
    fn affine_projection_keeps_negative_steps_gaps_and_competing_entries() {
        let parent = BoundaryDistanceField::from_vertex_distances([
            Some(7),
            Some(7),
            None,
            Some(1),
            Some(1),
            Some(6),
        ]);
        let profile = BoundaryTerminalProfile(vec![0, 1]);
        let run = WireRun {
            start: 100,
            len: 6,
            wires: vec![
                Some(Wire { base: 0, step: 1 }),
                Some(Wire { base: 5, step: -1 }),
            ],
        };
        let actual = profile.project(&parent, &run).unwrap();
        let distances: Vec<_> = actual
            .into_iter()
            .flat_map(|run| run.indices.map(move |_| run.distance))
            .collect();
        assert_eq!(
            distances,
            [Some(7), Some(2), Some(2), Some(1), Some(1), Some(6)]
        );
        let unwired = WireRun {
            wires: vec![run.wires[0], None],
            ..run
        };
        let actual = profile.project(&parent, &unwired).unwrap();
        assert!(actual.contains(&DistanceRun {
            indices: 102..103,
            distance: None
        }));
    }

    #[test]
    fn strided_projection_matches_direct_label_lookup() {
        let labels = [Some(2), Some(2), None, Some(5), Some(5), Some(9), Some(4)];
        let parent = BoundaryDistanceField::from_vertex_distances(labels);
        let profile = BoundaryTerminalProfile(vec![2, 0]);
        let wires = WireRun {
            start: 11,
            len: 3,
            wires: vec![
                Some(Wire { base: 0, step: 3 }),
                Some(Wire { base: 5, step: -2 }),
            ],
        };
        let projected = profile.project(&parent, &wires).unwrap();
        for index in 0..wires.len {
            let expected = wires
                .wires
                .iter()
                .zip(&profile.0)
                .filter_map(|(wire, cost)| {
                    let wire = wire.as_ref().unwrap();
                    let vertex = (wire.base + wire.step * index as i64) as usize;
                    labels[vertex].map(|label| label + cost)
                })
                .min();
            let span = projected
                .iter()
                .find(|span| span.indices.contains(&(wires.start + index)))
                .unwrap();
            assert_eq!(span.distance, expected);
        }
    }

    #[test]
    fn distant_wire_samples_preserve_only_changes_at_connected_pins() {
        let field = BoundaryDistanceField::from_vertex_distances(
            (0..80).map(|v| (v % 5 != 2).then_some(v % 3)),
        );
        let run = WireRun {
            start: 19,
            len: 4,
            wires: vec![
                Some(Wire { base: 1, step: 19 }),
                Some(Wire {
                    base: 70,
                    step: -17,
                }),
                Some(Wire { base: 4, step: 0 }),
                None,
            ],
        };
        let spans = field.wire_seed_runs(&run).unwrap();
        for cell in run.start..run.start + run.len {
            let span = spans
                .iter()
                .find(|span| span.cells.contains(&cell))
                .unwrap();
            assert_eq!(span.seeds, field.wire_seeds(&run, cell).unwrap());
        }
        assert!(spans.windows(2).all(|pair| pair[0].seeds != pair[1].seeds));
    }

    #[test]
    fn one_constant_wire_covers_a_large_run_as_one_range() {
        let parent = BoundaryDistanceField::from_vertex_distances([Some(4)]);
        let profile = BoundaryTerminalProfile(vec![1]);
        let result = profile
            .project(
                &parent,
                &WireRun {
                    start: 0,
                    len: 1_000_000_000,
                    wires: vec![Some(Wire { base: 0, step: 0 })],
                },
            )
            .unwrap();
        assert_eq!(
            result,
            [DistanceRun {
                indices: 0..1_000_000_000,
                distance: Some(5)
            }]
        );
    }
}
