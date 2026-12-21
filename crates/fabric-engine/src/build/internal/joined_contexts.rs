use super::{End, LocalCell, LocalNet, LocalNetEnds, LocalPin, NetEnd, PinsOf, TermIds, TermKey};
use crate::build::ids::PathTable;
use crate::build::placement_runs::CellRun;
use crate::build::unit_graph::{find, union};
use fabric_verilog::identity::PathSegment;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum ChildNet {
    Stub { net: LocalNet, offset: u64 },
    Terminal(LocalPin),
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct ChildSpan {
    member: usize,
    local: ChildNet,
    parent_offset: u64,
    len: u64,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct JoinedContext<'a> {
    // Direct children in their native order, including each child's relative
    // generate scope. A whole component is the reusable placement unit.
    children: Vec<(usize, TermKey, &'a str, usize)>,
    // Each item is a distinct parent bundle, with all its joined child
    // coordinates expressed relative to its first occupied parent offset.
    wires: Vec<Vec<ChildSpan>>,
}

struct Placement<'a> {
    cells: Vec<LocalCell>,
    scopes: usize,
    context: JoinedContext<'a>,
}

#[derive(Default)]
pub(super) struct RepeatedContexts {
    pub omitted: BTreeSet<LocalCell>,
    // Kept direct cells share a representative's ordinal and multiplicity.
    // Only the whole-census caller needs the reverse mapping.
    pub groups: BTreeMap<LocalCell, usize>,
    pub copies: Vec<u64>,
    /// Per kept group ordinal: the `LocalCell` vector of every placement copy
    /// (copy 0 is the representative kept in `groups`). Populated only when `census == true`.
    pub group_copies: Vec<Vec<Vec<LocalCell>>>,
}

fn parent_spans(
    net: &LocalNetEnds,
    direct_terminals: bool,
) -> impl Iterator<Item = Option<(NetEnd, LocalCell, ChildNet, u64)>> + '_ {
    net.ends
        .iter()
        .copied()
        .filter(|end| end.len != 0)
        .map(move |end| {
            let (cell, local) = match end.end {
                End::Stub {
                    cell,
                    class,
                    offset,
                } => (cell, ChildNet::Stub { net: class, offset }),
                End::Part { cell, pin } if direct_terminals => (cell, ChildNet::Terminal(pin)),
                End::Part { .. } => return None,
            };
            Some((end, cell, local, end.offset.checked_add(end.len)?))
        })
}

fn connect_spans(parent: &mut [u32], ranges: &mut [(u64, u64, u32)]) {
    ranges.sort_unstable();
    let mut reach = None::<(u64, u32)>;
    for &(first, last, scope) in ranges.iter() {
        // All earlier spans still active at this offset belong to the
        // component of the furthest one. Endpoints that only touch are disjoint.
        if let Some((_, group)) = reach.filter(|&(end, group)| first < end && scope != group) {
            union(parent, scope, group);
        }
        if reach.is_none_or(|(end, _)| last > end) {
            reach = Some((last, scope));
        }
    }
}

/// Select representatives of closed components of generated child scopes.
/// A crossing joins its actual peers into one reusable unit. Terms with
/// portless bare owners, distinct paths and no authored side effects are
/// checked by the caller before it consumes this projection.
pub(super) fn duplicate_children(
    ids: &TermIds<'_>,
    term: TermKey,
    pins: &PinsOf,
    coupled: &BTreeSet<LocalCell>,
    census: bool,
) -> Option<RepeatedContexts> {
    let paths = ids.paths(term);
    let placements = closed_placements(ids, term, pins, &paths, false, false)?;
    retain_components(placements, coupled, census, &paths)
}

fn closed_placements<'a>(
    ids: &TermIds<'_>,
    term: TermKey,
    pins: &PinsOf,
    paths: &'a PathTable<'_>,
    direct_terminals: bool,
    physical_components: bool,
) -> Option<Vec<Placement<'a>>> {
    let mut by_scope = BTreeMap::new();
    let mut cells = Vec::with_capacity(paths.len());
    let mut scope_count = 0;
    for ordinal in 0..u32::try_from(paths.len()).ok()? {
        let cell = LocalCell(ordinal);
        let (PathSegment::Instance { name }, scope) = paths.segments(cell).split_last()? else {
            return None;
        };
        if !physical_components
            && direct_terminals
            && !scope.is_empty()
            && !(matches!(
                scope.last(),
                Some(PathSegment::Generate { index: Some(_), .. })
            ) && scope
                .iter()
                .all(|part| matches!(part, PathSegment::Generate { .. })))
        {
            return None;
        }
        let group = if physical_components || (!direct_terminals && scope.is_empty()) {
            let index = scope_count;
            scope_count += 1;
            index
        } else {
            *by_scope.entry(scope).or_insert_with(|| {
                let index = scope_count;
                scope_count += 1;
                index
            })
        };
        cells.push((group, name.as_str()));
    }
    if physical_components {
        scope_count = u32::try_from(cells.len()).ok()?;
    }
    if scope_count < 2 {
        return None;
    }

    // A child net must have a unique parent binding. An overlapping write
    // can depend on the absolute parent wire order factored out below.
    if pins.up_runs.windows(2).any(|pair| {
        let (left, right) = (pair[0], pair[1]);
        left.cell == right.cell
            && left.class == right.class
            && left
                .lo
                .checked_add(left.len)
                .is_none_or(|end| right.lo < end)
    }) {
        return None;
    }

    let mut parent: Vec<_> = (0..scope_count).collect();
    let mut ranges = Vec::new();
    for net in &pins.nets {
        ranges.clear();
        for span in parent_spans(net, direct_terminals) {
            let (end, cell, _, last) = span?;
            ranges.push((end.offset, last, cells[cell.index()].0));
        }
        connect_spans(&mut parent, &mut ranges);
    }

    let mut placements = Vec::<Placement<'_>>::new();
    let mut root_component = vec![None; parent.len()];
    let mut scope_order = vec![None; parent.len()];
    let mut positions = Vec::with_capacity(cells.len());
    for (index, (scope, name)) in cells.into_iter().enumerate() {
        let cell = LocalCell(index as u32);
        let root = find(&mut parent, scope);
        let group = *root_component[root as usize].get_or_insert_with(|| {
            let index = placements.len();
            placements.push(Placement {
                cells: Vec::new(),
                scopes: 0,
                context: JoinedContext {
                    children: Vec::new(),
                    wires: Vec::new(),
                },
            });
            index
        });
        let placement = &mut placements[group];
        let relative_scope = *scope_order[scope as usize].get_or_insert_with(|| {
            let order = placement.scopes;
            placement.scopes += 1;
            order
        });
        positions.push((group, placement.cells.len()));
        placement.cells.push(cell);
        placement
            .context
            .children
            .push((relative_scope, ids.child(term, cell), name, 0));
    }
    if placements.len() < 2 {
        return None;
    }

    // Re-read the existing compact spans under their component's coordinate
    // system. No descendant row is copied to form a comparison key.
    for net in &pins.nets {
        let mut by_component = BTreeMap::<usize, (u64, Vec<ChildSpan>)>::new();
        for span in parent_spans(net, direct_terminals) {
            let (end, cell, local, _) = span?;
            let (group, member) = positions[cell.index()];
            let (origin, spans) = by_component
                .entry(group)
                .or_insert_with(|| (end.offset, Vec::new()));
            *origin = (*origin).min(end.offset);
            spans.push(ChildSpan {
                member,
                local,
                parent_offset: end.offset,
                len: end.len,
            });
        }
        for (group, (origin, mut spans)) in by_component {
            for span in &mut spans {
                span.parent_offset -= origin;
            }
            spans.sort_unstable();
            placements[group].context.wires.push(spans);
        }
    }
    Some(placements)
}

#[derive(Debug)]
struct RoleRun {
    ranks: CellRun,
    first: u32,
    last: u32,
    step: u32,
    roles: Vec<(u32, i64)>,
}

impl RoleRun {
    fn start(cell: u32, rank: u32, roles: Vec<u32>) -> Self {
        Self {
            ranks: CellRun {
                start: rank,
                end: rank + 1,
            },
            first: cell,
            last: cell,
            step: 1,
            roles: roles.into_iter().map(|cell| (cell, 0)).collect(),
        }
    }

    fn append(&mut self, cell: u32, roles: &[u32]) -> bool {
        let rank = self.ranks.len();
        if cell <= self.last
            || self.roles.len() != roles.len()
            || (rank > 1
                && (cell - self.last != self.step
                    || !self.at(rank).eq(roles.iter().copied().map(Some))))
        {
            return false;
        }
        if rank == 1 {
            self.step = cell - self.first;
            for ((start, stride), next) in self.roles.iter_mut().zip(roles) {
                *stride = i64::from(*next) - i64::from(*start);
            }
        }
        self.last = cell;
        self.ranks.end += 1;
        true
    }

    fn select(&self, rank: u32) -> Option<u32> {
        if !(self.ranks.start..self.ranks.end).contains(&rank) {
            return None;
        }
        self.first
            .checked_add(self.step.checked_mul(rank - self.ranks.start)?)
    }

    fn offset(&self, cell: u32) -> Option<u32> {
        let delta = cell.checked_sub(self.first)?;
        if cell > self.last || delta % self.step != 0 {
            return None;
        }
        Some(delta / self.step)
    }

    fn at(&self, rank: u32) -> impl Iterator<Item = Option<u32>> + '_ {
        self.roles.iter().map(move |&(start, stride)| {
            let cell = i128::from(start) + i128::from(stride) * i128::from(rank);
            u32::try_from(cell).ok()
        })
    }
}

/// A repeated root wiring component with a selected declaring role. The
/// equality proof's role order defines the exact peer cells of every copy.
#[derive(Debug)]
pub(crate) struct DomainGroup {
    pub(crate) run: CellRun,
    roles: Vec<RoleRun>,
    // Empty for direct root roles. Otherwise each entry gives the cumulative
    // length of a typed placement path in the affine role coordinates.
    path_ends: Vec<usize>,
    connected: bool,
    fixed_component_gaps: bool,
    contacts: Vec<(usize, Arc<[String]>)>,
}

impl DomainGroup {
    pub(in crate::build) fn new(cell: u32, roles: Vec<LocalCell>) -> Self {
        Self {
            run: CellRun {
                start: cell,
                end: cell + 1,
            },
            roles: vec![RoleRun::start(
                cell,
                0,
                roles.into_iter().map(|cell| cell.0).collect(),
            )],
            path_ends: Vec::new(),
            connected: false,
            fixed_component_gaps: false,
            contacts: Vec::new(),
        }
    }

    pub(in crate::build) fn append(&mut self, cell: u32, roles: Vec<LocalCell>) -> Option<()> {
        self.append_coordinates(cell, roles.into_iter().map(|cell| cell.0).collect())
    }

    fn append_coordinates(&mut self, cell: u32, roles: Vec<u32>) -> Option<()> {
        if cell < self.run.end {
            return None;
        }
        let last = self.roles.last_mut()?;
        if !last.append(cell, &roles) {
            let rank = last.ranks.end;
            self.roles.push(RoleRun::start(cell, rank, roles));
        }
        self.run.end = cell + 1;
        Some(())
    }

    pub(in crate::build) fn from_paths(cell: u32, paths: Vec<Vec<LocalCell>>) -> Self {
        let paths_are_root = paths.iter().all(|path| path.len() == 1);
        let ends = if paths_are_root {
            Vec::new()
        } else {
            paths
                .iter()
                .scan(0, |length, path| {
                    *length += path.len();
                    Some(*length)
                })
                .collect()
        };
        let mut group = Self::new(cell, paths.into_iter().flatten().collect());
        group.path_ends = ends;
        group
    }

    pub(in crate::build) fn extend_paths(
        &mut self,
        cell: u32,
        paths: Vec<Vec<LocalCell>>,
    ) -> Option<()> {
        self.check_paths(&paths)?;
        self.append(cell, paths.into_iter().flatten().collect())
    }

    fn check_paths(&self, paths: &[Vec<LocalCell>]) -> Option<()> {
        let lengths_match = if self.path_ends.is_empty() {
            paths.iter().all(|path| path.len() == 1)
        } else {
            paths
                .iter()
                .scan(0, |len, path| {
                    *len += path.len();
                    Some(*len)
                })
                .eq(self.path_ends.iter().copied())
        };
        lengths_match.then_some(())
    }

    pub(in crate::build) fn set_connected_contacts(
        &mut self,
        fixed_component_gaps: bool,
        contacts: Vec<(usize, LocalPin, Arc<[String]>)>,
    ) {
        self.connected = true;
        self.fixed_component_gaps = fixed_component_gaps;
        let span = self.roles.first_mut().expect("a representative");
        for (path, pin, names) in contacts {
            self.contacts.push((path, names));
            span.roles.push((pin.0, 0));
        }
    }

    pub(in crate::build) fn extend_connected(
        &mut self,
        cell: u32,
        paths: Vec<Vec<LocalCell>>,
        contacts: Vec<(usize, LocalPin, Arc<[String]>)>,
    ) -> Option<()> {
        self.check_paths(&paths)?;
        self.contacts
            .iter()
            .map(|(path, _)| *path)
            .eq(contacts.iter().map(|(path, _, _)| *path))
            .then_some(())?;
        let coordinates = paths
            .into_iter()
            .flatten()
            .map(|cell| cell.0)
            .chain(contacts.into_iter().map(|(_, pin, _)| pin.0))
            .collect();
        self.append_coordinates(cell, coordinates)
    }

    pub(crate) fn connected(&self) -> bool {
        self.connected
    }

    pub(crate) fn len(&self) -> u32 {
        self.roles.last().map_or(0, |span| span.ranks.end)
    }

    pub(crate) fn is_sparse(&self) -> bool {
        self.len() != self.run.len()
    }

    pub(crate) fn cell_at(&self, rank: u32) -> Option<u32> {
        let index = self.roles.partition_point(|span| span.ranks.end <= rank);
        self.roles.get(index)?.select(rank)
    }

    pub(crate) fn root_slot_runs(&self) -> impl Iterator<Item = (u32, u32, u32)> + '_ {
        self.roles
            .iter()
            .map(|span| (span.first - self.run.start, span.step, span.ranks.end))
    }

    fn span_at(&self, cell: u32) -> Option<(&RoleRun, u32)> {
        let index = self.roles.partition_point(|span| span.last < cell);
        let span = self.roles.get(index)?;
        Some((span, span.offset(cell)?))
    }

    pub(crate) fn contains_cell(&self, cell: u32) -> bool {
        self.span_at(cell).is_some()
    }
}

struct SelectedComponent {
    cell: u32,
    shape: usize,
    roles: Vec<LocalCell>,
}

/// A parent net class can pack disconnected bit intervals. Only relative
/// offsets of overlapping bindings affect the electrical correspondence.
fn separated_parent_contacts(wires: Vec<Vec<ChildSpan>>) -> Vec<Vec<ChildSpan>> {
    let mut contacts: Vec<Vec<ChildSpan>> = Vec::new();
    for mut wire in wires {
        wire.sort_unstable_by_key(|span| span.parent_offset);
        let (mut start, mut end) = (0, 0);
        for mut span in wire {
            if span.parent_offset >= end {
                start = span.parent_offset;
                contacts.push(Vec::new());
            }
            end = end.max(span.parent_offset + span.len);
            span.parent_offset -= start;
            contacts
                .last_mut()
                .expect("a nonempty contact span")
                .push(span);
        }
    }
    for contact in &mut contacts {
        contact.sort_unstable();
    }
    contacts
}

/// Compare effective contacts, independent of how the authoring net stores
/// contiguous bits. Sweep only span boundaries and preserve each active
/// endpoint's local coordinate and multiplicity throughout the range.
fn physical_contacts(wires: Vec<Vec<ChildSpan>>) -> Option<Vec<Vec<ChildSpan>>> {
    let mut contacts = Vec::new();
    for wire in wires {
        let mut events = BTreeMap::<_, BTreeMap<_, i64>>::new();
        for span in wire {
            let (net, local_offset) = match span.local {
                ChildNet::Stub { net, offset } => (Some(net), offset),
                ChildNet::Terminal(pin) => (None, u64::from(pin.0)),
            };
            let offset = i128::from(local_offset) - i128::from(span.parent_offset);
            let endpoint = (span.member, net, offset);
            *events
                .entry(span.parent_offset)
                .or_default()
                .entry(endpoint)
                .or_default() += 1;
            *events
                .entry(span.parent_offset.checked_add(span.len)?)
                .or_default()
                .entry(endpoint)
                .or_default() -= 1;
        }
        let mut active = BTreeMap::new();
        let mut start = 0;
        for (at, changes) in events {
            // A stored run can end exactly where the same affine endpoint
            // starts. This boundary does not change the electrical layout.
            if changes.values().all(|&delta| delta == 0) {
                continue;
            }
            if !active.is_empty() {
                let mut spans = Vec::new();
                for (&(member, net, offset), &count) in &active {
                    let local_offset = u64::try_from(i128::from(start) + offset).ok()?;
                    for _ in 0..count {
                        let local = if let Some(net) = net {
                            ChildNet::Stub {
                                net,
                                offset: local_offset,
                            }
                        } else {
                            ChildNet::Terminal(LocalPin(u32::try_from(local_offset).ok()?))
                        };
                        spans.push(ChildSpan {
                            member,
                            local,
                            parent_offset: 0,
                            len: at - start,
                        });
                    }
                }
                spans.sort_unstable();
                contacts.push(spans);
            }
            for (endpoint, delta) in changes {
                let count = active.entry(endpoint).or_insert(0i64);
                *count += delta;
                if *count == 0 {
                    active.remove(&endpoint);
                }
            }
            start = at;
        }
    }
    Some(contacts)
}

/// Every selected cell is the only one in its own closed group. Consecutive
/// selected cells in the same structural role form one representative run.
/// Role coordinates use affine ranges independently of the geometry cohorts.
pub(super) fn domain_group_runs(
    ids: &TermIds<'_>,
    term: TermKey,
    pins: &PinsOf,
    runs: &[CellRun],
    separate_contacts: bool,
    physical_components: bool,
) -> Option<Vec<Vec<DomainGroup>>> {
    let paths = ids.paths(term);
    let mut shapes = BTreeMap::new();
    let mut selected: Vec<Vec<SelectedComponent>> = (0..runs.len()).map(|_| Vec::new()).collect();
    let mut owners: Vec<_> = runs.iter().copied().enumerate().collect();
    owners.sort_by_key(|(_, run)| run.start);
    if owners
        .windows(2)
        .any(|pair| pair[0].1.end > pair[1].1.start)
    {
        return None;
    }
    for Placement {
        cells, mut context, ..
    } in closed_placements(ids, term, pins, &paths, true, physical_components)?
    {
        let mut members = cells.iter().enumerate().filter_map(|(member, cell)| {
            let i = owners.partition_point(|(_, run)| run.end <= cell.0);
            let &(owner, run) = owners.get(i)?;
            (run.start <= cell.0).then_some((owner, member, cell.0))
        });
        let Some((owner, member, cell)) = members.next() else {
            continue;
        };
        if members.next().is_some() {
            return None;
        }
        if physical_components {
            // Native device order is already the cell order above. Also
            // preserve the relative string order used by internal vertices.
            let mut text_order: Vec<_> = cells
                .iter()
                .enumerate()
                .map(|(rank, &cell)| (paths.render(cell), rank))
                .collect();
            text_order.sort_unstable();
            for (rank, (_, role)) in text_order.into_iter().enumerate() {
                context.children[role].0 = rank;
                context.children[role].2 = "";
            }
            context.wires = physical_contacts(context.wires)?;
        } else if separate_contacts {
            context.wires = separated_parent_contacts(context.wires);
        }
        context.wires.sort_unstable();
        let next_shape = shapes.len();
        let shape = *shapes.entry((member, context)).or_insert(next_shape);
        selected[owner].push(SelectedComponent {
            cell,
            shape,
            roles: cells,
        });
    }
    selected
        .into_iter()
        .zip(runs)
        .map(|(mut selected, run)| {
            if u64::try_from(selected.len()).ok()? != u64::from(run.len()) {
                return None;
            }
            selected.sort_unstable_by_key(|entry| entry.cell);
            let mut groups = Vec::<DomainGroup>::new();
            let mut previous_shape = None;
            for SelectedComponent { cell, shape, roles } in selected {
                if previous_shape == Some(shape) {
                    let group = groups.last_mut()?;
                    if group.run.end == cell {
                        group.append(cell, roles)?;
                        continue;
                    }
                }
                previous_shape = Some(shape);
                groups.push(DomainGroup::new(cell, roles));
            }
            Some(groups)
        })
        .collect()
}

fn retain_components(
    placements: Vec<Placement<'_>>,
    coupled: &BTreeSet<LocalCell>,
    census: bool,
    paths: &PathTable<'_>,
) -> Option<RepeatedContexts> {
    use std::collections::btree_map::Entry;

    let mut representatives = BTreeMap::<_, usize>::new();
    let mut result = RepeatedContexts::default();
    for Placement {
        cells, mut context, ..
    } in placements
    {
        let group = result.copies.len();
        if cells.iter().all(|cell| coupled.contains(cell)) {
            let mut text_order: Vec<_> = cells
                .iter()
                .enumerate()
                .map(|(role, &cell)| (paths.render(cell), role))
                .collect();
            text_order.sort_unstable();
            for (rank, (_, role)) in text_order.into_iter().enumerate() {
                context.children[role].2 = "";
                context.children[role].3 = rank;
            }
            context.wires.sort_unstable();
            match representatives.entry(context) {
                Entry::Occupied(entry) => {
                    if census {
                        let idx = *entry.get();
                        let copies = result.copies.get_mut(idx)?;
                        *copies = copies.checked_add(1)?;
                        result.group_copies.get_mut(idx)?.push(cells.clone());
                    }
                    result.omitted.extend(cells);
                    continue;
                }
                Entry::Vacant(entry) => {
                    entry.insert(group);
                }
            }
        }
        if census {
            result.copies.push(1);
            result.group_copies.push(vec![cells.clone()]);
            result
                .groups
                .extend(cells.into_iter().map(|cell| (cell, group)));
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_parent_spans_select_transitive_scope_components() {
        let mut parent: Vec<_> = (0..6).collect();
        connect_spans(
            &mut parent,
            &mut [(0, 2, 0), (1, 3, 1), (4, 6, 2), (6, 8, 3), (7, 9, 4)],
        );
        connect_spans(&mut parent, &mut [(8, 11, 1), (10, 12, 2)]);
        let selected = (0..6)
            .map(|scope| find(&mut parent, scope))
            .collect::<Vec<_>>();
        assert_eq!(
            selected,
            [0, 0, 0, 3, 3, 5],
            "every crossing peer must stay in one component"
        );
    }
}
