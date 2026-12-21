//! The route ranges of a cable row (RT-ARCH-1036): the placements of a term in natural path order,
//! cut into the maximal ranges whose cable of that row runs the same hops.
//!
//! The closed links of a design are families at the term they close in (`chains::closed_families`):
//! a family is stated once per placement of its closing term `P`, with the hops it crosses, and
//! each hop's cell path is a column of cell indexes, affine in the box position of the family.
//! The cable `row` of a placement of the term `T` belongs to a family when the cell chain from the
//! placement of `P` above it to the row is a point of the image of one of its hops. A placement's
//! class is the set of (family signature, hop) pairs it belongs to.
//!
//! The placements are never listed. The walk goes down the cells of the terms (the cost is the
//! cells of a term, once per term and state of the constraints still alive, memoised), cuts the
//! cells of a level into runs of equal state, and repeats the result of a child as often as its
//! run is long, merging equal neighbours: a uniform subtree is one range whatever its size.
//!
//! An exact cable ordinal can fix one axis shared with its parent path. After that restriction,
//! membership still needs independent component axes. For route shape, uniformity over each
//! component's projection suffices. Unsupported families fall back to the placement walk.
//! The reader counts those placements in `route_walks`.
use super::chains::{ClosedFamily, ClosedHop, ClosedRoute};
use anyhow::Result;
use fabric_model::affine::Aff;
use fabric_model::normalized::{Model, TermKey};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

mod saved;

pub use saved::SavedRouteRanges;

/// A maximal range of placements of one term (ordinals among its placements in natural path
/// order) whose cable of one row has one class of routes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Range {
    pub start: u128,
    pub len: u128,
    pub signature: u64,
}

/// One cell component of a hop, as the set of cell indexes it allows: `base + sum coef * t` over
/// the axes it moves along (none, one or two), `t` in `0..dim` of each axis.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Prog {
    base: i64,
    /// `(coefficient, axis size)` of each live axis.
    axes: Vec<(i64, u64)>,
}

impl Prog {
    fn allows(&self, index: i64) -> bool {
        let d = i128::from(index) - i128::from(self.base);
        match self.axes.as_slice() {
            [] => d == 0,
            [(c, n)] => {
                let c = i128::from(*c);
                d % c == 0 && (0..i128::from(*n)).contains(&(d / c))
            }
            [(c1, n1), (c2, n2)] => {
                // The lattice solver first reduces one index modulo a signed
                // i64 step. A surviving index lies in its u64 extent, so the
                // checked intermediate products and differences fit i128.
                Aff {
                    base: self.base,
                    step: *c1,
                    outer: *c2,
                }
                .contains_key(*n1, *n2, index)
                .expect("two-axis route membership fits i128")
            }
            _ => false,
        }
    }

    fn ordinals(&self, count: usize) -> impl Iterator<Item = usize> + '_ {
        let limit = if self.axes.is_empty() {
            usize::try_from(self.base)
                .ok()
                .filter(|&index| index < count)
                .map_or(0..0, |index| index..index + 1)
        } else {
            0..count
        };
        limit.filter(|&index| self.allows(index as i64))
    }
}

/// Paths with identical remaining geometry and the same hit are interchangeable.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Constraint {
    cell: Prog,
    next: Next,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Next {
    Child(usize),
    Hit(u64, usize),
}

struct CableRow {
    owner: TermKey,
    index: i64,
    part: TermKey,
}

fn base_term(model: &Model, term: TermKey) -> TermKey {
    model
        .terms
        .get(&term)
        .and_then(|term| term.variant_of)
        .unwrap_or(term)
}

impl CableRow {
    fn find(model: &Model, owner: TermKey, name: &str) -> Option<Self> {
        let (index, cell) = model
            .cells_of(owner)
            .iter()
            .enumerate()
            .find(|(_, cell)| cell.name == name)?;
        Some(Self {
            owner: base_term(model, owner),
            index: i64::try_from(index).ok()?,
            part: base_term(model, cell.child),
        })
    }

    /// A conservative membership test before requiring independent affine axes. The last
    /// ordinal is local to a parent, so only the hop's stored part type and possible parent
    /// terms can identify the requested cable. Prefix bounds overapproximate correlated axes.
    fn may_reach(&self, model: &Model, closing: TermKey, dim: &[u64], hop: ClosedHop<'_>) -> bool {
        let Some(last) = hop.depth().checked_sub(1) else {
            return false;
        };
        let (part, cable) = hop.kind();
        if !cable || base_term(model, part) != self.part {
            return false;
        }
        match hop.column_bounds(last, dim) {
            Ok(Some((lo, hi))) if !(lo..=hi).contains(&self.index) => return false,
            Ok(None) => return false,
            _ => {}
        }
        let closing = base_term(model, closing);
        if last == 0 {
            return closing == self.owner;
        }
        let mut parents = BTreeSet::from([closing]);
        for component in 0..last {
            let (lo, hi) = match hop.column_bounds(component, dim) {
                Ok(Some(bounds)) => bounds,
                Ok(None) => return false,
                Err(_) => return true,
            };
            let Ok(first) = usize::try_from(lo.max(0)) else {
                return true;
            };
            let Ok(last) = usize::try_from(hi) else {
                return hi >= 0;
            };
            let mut next = BTreeSet::new();
            for parent in parents {
                let cells = model.cells_of(parent);
                if let Some(slice) = cells.get(first..=last.min(cells.len().saturating_sub(1))) {
                    next.extend(slice.iter().map(|cell| base_term(model, cell.child)));
                }
            }
            if next.is_empty() {
                return false;
            }
            parents = next;
        }
        parents.contains(&self.owner)
    }
}

/// The interned continuation constraints that are still alive at this node.
type Alive = Vec<usize>;

struct Walk<'a> {
    model: &'a Model,
    term: TermKey,
    row: &'a str,
    constraints: Vec<Constraint>,
    by_closing: BTreeMap<TermKey, Alive>,
    classes: HashMap<(u64, Vec<(u64, usize)>), u64>,
    /// The cells of each term in natural order of their names.
    order: HashMap<TermKey, Vec<usize>>,
    below: HashMap<TermKey, u128>,
    memo: HashMap<(TermKey, u32, Alive, u64, String), Vec<(u128, u64)>>,
    /// The placements with an override of their own, and every path above one.
    exact: std::collections::HashSet<String>,
    touched: std::collections::HashSet<String>,
    /// The names (indexes taken out) along a path, interned.
    prefixes: HashMap<(u64, String, u32), u64>,
    /// The variant term the ranges are of (its own placements only), or `None` for the placements
    /// of the base term that are no variant's.
    variant: Option<TermKey>,
}

/// The route ranges of the cable `row` of the placements of `term`, from the closed families of
/// the design; `None` where the reader must walk.
pub fn route_ranges(
    model: &Model,
    families: &BTreeMap<TermKey, Vec<ClosedFamily>>,
    term: TermKey,
    row: &str,
) -> Result<Option<Vec<Range>>> {
    Ok(route_ranges_or_why(model, families, term, row)?.ok())
}

/// Why a row has no ranges.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Refusal {
    /// The model has variant terms (to be given per variant context).
    Variants,
    /// The term has no cell of that name.
    NoCell,
    /// A hop that can reach the row is not a box of independent axes: the shape of its cell
    /// columns, one entry per component as `axes:coefficients`.
    NotBox(String),
    /// A hop of a family that reaches the row crosses cells of different parts or of names that
    /// differ beyond their indexes along its box, so its placements are not one class.
    Mixed,
    /// The model overrides rows by context (to be given per context).
    ContextOverrides,
}

/// [`route_ranges`] with the reason where there are none.
pub fn route_ranges_or_why(
    model: &Model,
    families: &BTreeMap<TermKey, Vec<ClosedFamily>>,
    term: TermKey,
    row: &str,
) -> Result<std::result::Result<Vec<Range>, Refusal>> {
    Ok(flat_route_routes(model, families, term, row, false).map(|(ranges, _)| ranges))
}

fn check_row(model: &Model, term: TermKey, row: &str) -> std::result::Result<CableRow, Refusal> {
    if !model.context_overrides.is_empty() {
        return Err(Refusal::ContextOverrides);
    }
    CableRow::find(model, term, row).ok_or(Refusal::NoCell)
}

type RouteRows = BTreeSet<(TermKey, String)>;
type ClassifiedRoutes = std::result::Result<(Vec<Range>, RouteRows), Refusal>;

fn flat_route_routes(
    model: &Model,
    families: &BTreeMap<TermKey, Vec<ClosedFamily>>,
    term: TermKey,
    row: &str,
    owners: bool,
) -> ClassifiedRoutes {
    let cable_row = check_row(model, term, row)?;
    let mut routes = Routes::default();
    for (&closing, list) in families {
        for family in list {
            let route = ClosedRoute::Affine(family);
            let hops = route
                .hops()
                .enumerate()
                .filter(|&(_, hop)| cable_row.may_reach(model, closing, route.dim(), hop));
            routes.add(model, closing, route, hops, cable_row.index, owners)?;
        }
    }
    Ok(routes.finish(model, term, row, cable_row))
}

/// Accumulate matching placements and optional owner rows in canonical family/hop order.
#[derive(Default)]
struct Routes {
    signatures: HashMap<Vec<HopShape>, u64>,
    patterns: NamePatterns,
    constraints: Vec<Constraint>,
    constraint_ids: HashMap<Constraint, usize>,
    by_closing: BTreeMap<TermKey, Alive>,
    rows: BTreeSet<(TermKey, usize)>,
}

impl Routes {
    fn add<'a>(
        &mut self,
        model: &Model,
        closing: TermKey,
        family: ClosedRoute<'a>,
        hops: impl Iterator<Item = (usize, ClosedHop<'a>)>,
        ordinal: i64,
        owners: bool,
    ) -> std::result::Result<(), Refusal> {
        let mut signature = None;
        for (index, hop) in hops {
            let Some(path) = row_progressions(family.dim(), hop, ordinal)? else {
                continue;
            };
            let id = match signature {
                Some(id) => id,
                None => {
                    let shape = uniform_shape(
                        model,
                        family,
                        closing,
                        &mut self.patterns,
                        owners.then_some(&mut self.rows),
                    )?;
                    let next = self.signatures.len() as u64;
                    let id = *self.signatures.entry(shape).or_insert(next);
                    signature = Some(id);
                    id
                }
            };
            let mut next = Next::Hit(id, index);
            for cell in path.into_iter().rev() {
                let rule = Constraint { cell, next };
                let id = *self.constraint_ids.entry(rule.clone()).or_insert_with(|| {
                    let id = self.constraints.len();
                    self.constraints.push(rule);
                    id
                });
                next = Next::Child(id);
            }
            if let Next::Child(id) = next {
                self.by_closing.entry(closing).or_default().push(id);
            }
        }
        Ok(())
    }

    fn finish(
        self,
        model: &Model,
        term: TermKey,
        row: &str,
        cable_row: CableRow,
    ) -> (Vec<Range>, RouteRows) {
        let Self {
            constraints,
            mut by_closing,
            rows,
            ..
        } = self;
        for alive in by_closing.values_mut() {
            alive.sort_unstable();
            alive.dedup();
        }
        let rows = rows
            .into_iter()
            .map(|(term, index)| (term, model.cells_of(term)[index].name.clone()))
            .collect();
        (
            route_walk(model, term, row, cable_row, constraints, by_closing),
            rows,
        )
    }
}

fn route_walk(
    model: &Model,
    term: TermKey,
    row: &str,
    cable_row: CableRow,
    constraints: Vec<Constraint>,
    by_closing: BTreeMap<TermKey, Alive>,
) -> Vec<Range> {
    let base = cable_row.owner;
    let mut walk = Walk {
        model,
        term: base,
        row,
        constraints,
        by_closing,
        classes: HashMap::new(),
        order: HashMap::new(),
        below: HashMap::new(),
        memo: HashMap::new(),
        exact: model
            .placement_overrides
            .iter()
            .map(|o| o.placement.clone())
            .collect(),
        touched: HashSet::new(),
        prefixes: HashMap::new(),
        variant: model
            .terms
            .get(&term)
            .and_then(|t| t.variant_of)
            .map(|_| term),
    };
    for o in &model.placement_overrides {
        let mut at = 0;
        while let Some(i) = o.placement[at..].find('/') {
            walk.touched.insert(o.placement[..at + i].to_owned());
            at += i + 1;
        }
        walk.touched.insert(o.placement.clone());
    }
    let parts = walk.node(model.root, 0, Vec::new(), 0, "");
    let mut out: Vec<Range> = Vec::new();
    let mut start = 0u128;
    for (len, class) in parts {
        match out.last_mut() {
            Some(last) if last.signature == class => last.len += len,
            _ => out.push(Range {
                start,
                len,
                signature: class,
            }),
        }
        start += len;
    }
    out
}

/// The cell columns of a hop as text: per component the live axes (dim>1) with their coefficients,
/// and whether an axis is shared with another component.
fn shape_of_columns(dim: &[u64], hop: ClosedHop<'_>) -> String {
    let mut users = vec![0usize; dim.len()];
    for index in 0..hop.depth() {
        for (axis, _) in live_axes(dim, hop.column(index).1) {
            users[axis] += 1;
        }
    }
    (0..hop.depth())
        .map(|index| {
            let live: Vec<String> = live_axes(dim, hop.column(index).1)
                .map(|(axis, step)| {
                    format!("{step}{}", if users[axis] > 1 { "*shared" } else { "" })
                })
                .collect();
            format!("{}:{}", live.len(), live.join("+"))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Exact membership of the requested cable row. When its local ordinal fixes one family axis,
/// substitute it throughout the hop before checking that the remaining components are independent.
fn row_progressions(
    dim: &[u64],
    hop: ClosedHop<'_>,
    row: i64,
) -> std::result::Result<Option<Vec<Prog>>, Refusal> {
    let (base, coef) = hop.column(hop.depth() - 1);
    let mut axes = live_axes(dim, coef);
    let fixed = match (axes.next(), axes.next()) {
        (Some((axis, step)), None) => {
            let step = i128::from(step);
            let delta = i128::from(row) - i128::from(base);
            let value = u64::try_from(delta / step).ok();
            let Some(value) = value.filter(|value| delta % step == 0 && *value < dim[axis]) else {
                return Ok(None);
            };
            Some((axis, value))
        }
        _ => None,
    };
    // Fixed routes and affine families that carry only pin variation need no axis set.
    if hop.fixed_cells().is_none() && dim.iter().any(|&extent| extent > 1) {
        let mut used = vec![false; dim.len()];
        for index in 0..hop.depth() {
            for (axis, _) in live_axes(dim, hop.column(index).1) {
                if fixed.is_some_and(|(fixed, _)| fixed == axis) {
                    continue;
                }
                if std::mem::replace(&mut used[axis], true) {
                    return Err(Refusal::NotBox(shape_of_columns(dim, hop)));
                }
            }
        }
    }
    let path =
        progressions(dim, hop, fixed).ok_or_else(|| Refusal::NotBox(shape_of_columns(dim, hop)))?;
    Ok(Some(path))
}

fn live_axes<'a>(dim: &'a [u64], coef: &'a [i64]) -> impl Iterator<Item = (usize, i64)> + 'a {
    coef.iter()
        .copied()
        .enumerate()
        .filter(|&(axis, step)| step != 0 && dim[axis] > 1)
}

/// Each component's projection is exact in isolation. Their product can include extra paths
/// when axes are shared, which is safe for proving names uniform and collecting candidate rows.
fn progressions(dim: &[u64], hop: ClosedHop<'_>, fixed: Option<(usize, u64)>) -> Option<Vec<Prog>> {
    (0..hop.depth())
        .map(|index| {
            let (base, coef) = hop.column(index);
            let axes: Vec<_> = live_axes(dim, coef)
                .filter(|&(axis, _)| fixed.is_none_or(|(fixed, _)| fixed != axis))
                .map(|(axis, step)| (step, dim[axis]))
                .collect();
            if axes.len() > 2 {
                return None;
            }
            let base = if let Some((axis, position)) = fixed {
                i64::try_from(i128::from(base) + i128::from(coef[axis]) * i128::from(position))
                    .ok()?
            } else {
                base
            };
            Some(Prog { base, axes })
        })
        .collect()
}

impl Walk<'_> {
    /// The placements of `self.term` at or below one placement of a node of `term`.
    fn below(&mut self, term: TermKey) -> u128 {
        if term == self.term {
            return 1;
        }
        if let Some(n) = self.below.get(&term) {
            return *n;
        }
        let children: Vec<TermKey> = self.model.cells_of(term).iter().map(|c| c.child).collect();
        let mut total = 0u128;
        for child in children {
            total += self.below(child);
        }
        self.below.insert(term, total);
        total
    }

    /// Whether a placement of the block term in `context` is one the ranges are of: a placement
    /// of the variant term, or one that is no variant's.
    fn is_wanted(&self, context: u32) -> bool {
        match self.variant {
            Some(variant) => self
                .model
                .variant_contexts
                .get(&variant)
                .is_some_and(|c| c.contains(&context)),
            None => !self.model.variant_contexts.iter().any(|(v, c)| {
                c.contains(&context)
                    && self.model.terms.get(v).and_then(|t| t.variant_of) == Some(self.term)
            }),
        }
    }

    fn child_context(&self, term: TermKey, context: u32, cell: usize, child: TermKey) -> u32 {
        self.model
            .child_context(term, context, cell as u32, child)
            .unwrap_or(0)
    }

    fn class(&mut self, prefix: u64, hits: Vec<(u64, usize)>) -> u64 {
        let next = self.classes.len() as u64;
        *self.classes.entry((prefix, hits)).or_insert(next)
    }

    /// The ranges, as `(length, class)` in natural order, of the placements of `self.term` below
    /// one placement of `term`, with the constraints `alive` coming in.
    fn node(
        &mut self,
        term: TermKey,
        context: u32,
        alive: Alive,
        prefix: u64,
        path: &str,
    ) -> Vec<(u128, u64)> {
        if self.below(term) == 0 {
            return Vec::new();
        }
        let mut alive = alive;
        for id in self.by_closing.get(&term).into_iter().flatten() {
            alive.push(*id);
        }
        alive.sort_unstable();
        alive.dedup();
        let touch = if self.touched.contains(path) {
            path.to_owned()
        } else {
            String::new()
        };
        if let Some(done) = self
            .memo
            .get(&(term, context, alive.clone(), prefix, touch.clone()))
        {
            return done.clone();
        }
        let out = if term == self.term {
            if !self.is_wanted(context) {
                return Vec::new();
            }
            let cells = self.model.cells_of(term);
            let at = cells.iter().position(|c| c.name == self.row);
            let mut hits: Vec<(u64, usize)> = Vec::new();
            if let Some(at) = at {
                for &id in &alive {
                    let constraint = &self.constraints[id];
                    if let Next::Hit(family, hop) = constraint.next {
                        if constraint.cell.allows(at as i64) {
                            hits.push((family, hop));
                        }
                    }
                }
            }
            hits.sort_unstable();
            hits.dedup();
            vec![(1, self.class(prefix, hits))]
        } else {
            self.cells_of_node(term, context, &alive, prefix, path)
        };
        self.memo
            .insert((term, context, alive, prefix, touch), out.clone());
        out
    }

    fn cells_of_node(
        &mut self,
        term: TermKey,
        context: u32,
        alive: &Alive,
        prefix: u64,
        path: &str,
    ) -> Vec<(u128, u64)> {
        if !self.order.contains_key(&term) {
            let cells = self.model.cells_of(term);
            let mut sorted: Vec<usize> = (0..cells.len()).collect();
            sorted.sort_by(|a, b| {
                fabric_model::path_order::compare_paths(&cells[*a].name, &cells[*b].name)
            });
            self.order.insert(term, sorted);
        }
        let sorted = self.order[&term].clone();
        let carry = ChildConstraints::new(&self.constraints, alive);
        let mut out: Vec<(u128, u64)> = Vec::new();
        let mut index = 0;
        while index < sorted.len() {
            let child = self.model.cells_of(term)[sorted[index]].child;
            let state = carry.at(sorted[index]);
            let child_context = self.child_context(term, context, sorted[index], child);
            let cell_name = self.model.cells_of(term)[sorted[index]].name.clone();
            let cell_path = if path.is_empty() {
                cell_name.clone()
            } else {
                format!("{path}/{cell_name}")
            };
            let touched = self.touched.contains(&cell_path);
            let mut name = strip_indexes(&cell_name);
            if self.exact.contains(&cell_path) {
                name = format!("{name}!{cell_path}");
            }
            let mut run = 1u128;
            while !touched && index + (run as usize) < sorted.len() {
                let next = sorted[index + run as usize];
                let next_name = &self.model.cells_of(term)[next].name;
                let next_path = if path.is_empty() {
                    next_name.clone()
                } else {
                    format!("{path}/{next_name}")
                };
                if self.touched.contains(&next_path)
                    || self.model.cells_of(term)[next].child != child
                    || strip_indexes(next_name) != name
                    || carry.at(next) != state
                    || self.child_context(term, context, next, child) != child_context
                {
                    break;
                }
                run += 1;
            }
            index += run as usize;
            let next_prefix = {
                let next = self.prefixes.len() as u64 + 1;
                *self
                    .prefixes
                    .entry((prefix, name, child_context))
                    .or_insert(next)
            };
            let part = self.node(child, child_context, state, next_prefix, &cell_path);
            for _ in 0..run {
                for (len, class) in &part {
                    match out.last_mut() {
                        Some((total, last)) if last == class => *total += len,
                        _ => out.push((*len, *class)),
                    }
                }
            }
        }
        out
    }
}

/// Partition point constraints once per node. An affine constraint may enter several children.
struct ChildConstraints {
    by_cell: HashMap<i64, Alive>,
    affine: Vec<(Prog, usize)>,
}

impl ChildConstraints {
    fn new(constraints: &[Constraint], alive: &[usize]) -> Self {
        let mut by_cell: HashMap<i64, Alive> = HashMap::new();
        let mut affine = Vec::new();
        for &id in alive {
            let Constraint { cell, next } = &constraints[id];
            if let Next::Child(next) = *next {
                if cell.axes.is_empty() {
                    by_cell.entry(cell.base).or_default().push(next);
                } else {
                    affine.push((cell.clone(), next));
                }
            }
        }
        Self { by_cell, affine }
    }

    fn at(&self, index: usize) -> Alive {
        let index = index as i64;
        let mut next = self.by_cell.get(&index).cloned().unwrap_or_default();
        next.extend(
            self.affine
                .iter()
                .filter_map(|(prog, follow)| prog.allows(index).then_some(*follow)),
        );
        next.sort_unstable();
        next.dedup();
        next
    }
}

/// A cell name with its generate indexes (`[digits]`) taken out: the pattern of its place.
fn strip_indexes(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let bytes = name.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'[' {
            let digits = bytes[at + 1..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
            if digits > 0 && bytes.get(at + 1 + digits) == Some(&b']') {
                at += digits + 2;
                continue;
            }
        }
        out.push(bytes[at] as char);
        at += 1;
    }
    out
}

/// The shape of one hop, including the verified indexed name pattern at each level.
#[derive(Debug, Eq, PartialEq, Hash)]
struct HopShape {
    part: TermKey,
    cable: bool,
    names: Vec<usize>,
}

#[derive(Default)]
struct NamePatterns {
    by_name: HashMap<String, usize>,
    by_cell: HashMap<(TermKey, usize), usize>,
}

impl NamePatterns {
    fn get(&mut self, term: TermKey, index: usize, name: &str) -> usize {
        *self.by_cell.entry((term, index)).or_insert_with(|| {
            let next = self.by_name.len();
            *self.by_name.entry(strip_indexes(name)).or_insert(next)
        })
    }
}

/// Verify that the complete route uses one type and name pattern per level, then retain the
/// patterns for class equality. A checked family of the same types and depth can still take a
/// different named branch elsewhere in the route.
fn uniform_shape(
    model: &Model,
    family: ClosedRoute<'_>,
    closing: TermKey,
    patterns: &mut NamePatterns,
    mut rows: Option<&mut BTreeSet<(TermKey, usize)>>,
) -> std::result::Result<Vec<HopShape>, Refusal> {
    let contexts = model
        .contexts
        .terms
        .get(closing.0 as usize)
        .map_or(1, |c| c.len().max(1)) as u32;
    let mut shape = Vec::new();
    for hop in family.hops() {
        let (part, cable) = hop.kind();
        let path = progressions(family.dim(), hop, None)
            .ok_or_else(|| Refusal::NotBox(shape_of_columns(family.dim(), hop)))?;
        let mut verified = None;
        for start in 0..contexts {
            let (mut term, mut context) = (closing, start);
            let mut names = Vec::with_capacity(path.len());
            for (component, prog) in path.iter().enumerate() {
                let cells = model.cells_of(term);
                let mut seen = None;
                for index in prog.ordinals(cells.len()) {
                    let cell = &cells[index];
                    let child_context = model
                        .child_context(term, context, index as u32, cell.child)
                        .unwrap_or(0);
                    let pattern = patterns.get(term, index, &cell.name);
                    let here = (cell.child, pattern, child_context);
                    if seen.is_some_and(|first| first != here) {
                        return Err(Refusal::Mixed);
                    }
                    if cable && start == 0 && component + 1 == path.len() {
                        if let Some(rows) = rows.as_deref_mut() {
                            rows.insert((term, index));
                        }
                    }
                    seen = Some(here);
                }
                let Some((child, name, child_context)) = seen else {
                    return Err(Refusal::Mixed);
                };
                names.push(name);
                term = child;
                context = child_context;
            }
            if verified.as_ref().is_some_and(|first| *first != names) {
                return Err(Refusal::Mixed);
            }
            verified = Some(names);
        }
        shape.push(HopShape {
            part,
            cable,
            names: verified.unwrap_or_default(),
        });
    }
    Ok(shape)
}

/// The cable rows (term and cell name) that the routes through the cable `row` of `term` cross:
/// every cable hop of a candidate family, over the projection of each hop’s cell columns. A
/// superset of the rows that own those routes, by the families and never by listing placements;
/// `None` where [`route_ranges`] gives none.
pub fn route_rows(
    model: &Model,
    families: &BTreeMap<TermKey, Vec<ClosedFamily>>,
    term: TermKey,
    row: &str,
) -> Result<Option<BTreeSet<(TermKey, String)>>> {
    Ok(flat_route_routes(model, families, term, row, true)
        .ok()
        .map(|(_, rows)| rows))
}

#[cfg(test)]
mod tests {
    use super::{route_ranges_or_why, route_rows, ClosedFamily, Model, Prog, Refusal, TermKey};
    use crate::term_graph::chains::{ChainEnd, Hop};
    use fabric_model::{
        affine::AffN,
        normalized::{Cell, Term},
    };
    use std::collections::{BTreeMap, BTreeSet};

    pub(super) fn route_fixture() -> Model {
        let cell = |name: &str, child| Cell {
            name: name.into(),
            child: TermKey(child),
            specification: None,
            original_module: String::new(),
            source: String::new(),
        };
        Model {
            root: TermKey(0),
            cells: BTreeMap::from([
                (
                    TermKey(0),
                    vec![cell("selected", 1), cell("other", 2), cell("mixed", 3)],
                ),
                (
                    TermKey(1),
                    (0..8).map(|n| cell(&format!("lane[{n}]"), 4)).collect(),
                ),
                (
                    TermKey(2),
                    (0..8)
                        .map(|n| cell(&format!("other_lane[{n}]"), 4))
                        .collect(),
                ),
                (TermKey(3), vec![cell("x", 5), cell("y", 5)]),
            ]),
            terms: (0..6)
                .map(|id| {
                    (
                        TermKey(id),
                        Term {
                            label: format!("type{id}"),
                            variant_of: None,
                            reason: None,
                        },
                    )
                })
                .collect(),
            placements: Default::default(),
            placement_counts: Default::default(),
            variant_contexts: Default::default(),
            contexts: Default::default(),
            context_overrides: Default::default(),
            rows: Default::default(),
            placement_overrides: Default::default(),
            root_facts: Default::default(),
            present: Default::default(),
            orders: Default::default(),
            components_indexed: false,
            ranks: Default::default(),
        }
    }

    pub(super) fn family(dim: Vec<u64>, ty: u32, components: &[(i64, &[i64])]) -> ClosedFamily {
        let constant = AffN {
            base: 0,
            coef: vec![0; dim.len()],
        };
        let end = ChainEnd {
            ty: TermKey(1),
            comps: Vec::new(),
            pin: constant.clone(),
        };
        ClosedFamily {
            dim,
            link: constant.clone(),
            lane: constant,
            a: end.clone(),
            b: end,
            hops: vec![Hop {
                cell_path: components
                    .iter()
                    .map(|&(base, coef)| AffN {
                        base,
                        coef: coef.to_vec(),
                    })
                    .collect(),
                ty: TermKey(ty),
                cable: true,
                pin_in: None,
                pin_out: None,
            }],
        }
    }

    #[test]
    fn unrelated_cable_types_and_owners_do_not_refuse_or_pollute_a_route_row() {
        let model = route_fixture();
        let owner = TermKey(1);
        let row = "lane[0]";
        let wanted = family(vec![1], 4, &[(0, &[0])]);
        let paths = BTreeMap::from([
            (
                TermKey(0),
                vec![family(
                    vec![2, 2, 2],
                    4,
                    &[(1, &[0, 0, 0]), (0, &[1, 1, 1])],
                )],
            ),
            (owner, vec![wanted]),
            (TermKey(2), vec![family(vec![1], 4, &[(0, &[0])])]),
            (TermKey(3), vec![family(vec![2], 5, &[(0, &[1])])]),
        ]);
        let ranges = route_ranges_or_why(&model, &paths, owner, row)
            .unwrap()
            .unwrap();
        assert_eq!((ranges[0].start, ranges[0].len), (0, 1));
        assert_eq!(ranges.len(), 1);
        assert_eq!(
            route_rows(&model, &paths, owner, row).unwrap(),
            Some(BTreeSet::from([(owner, row.into())]))
        );
        let without_nonbox = paths
            .into_iter()
            .filter(|(closing, _)| *closing != TermKey(0))
            .collect();
        assert_eq!(
            route_rows(&model, &without_nonbox, owner, row).unwrap(),
            Some(BTreeSet::from([(owner, row.into())]))
        );
        let related = BTreeMap::from([(owner, vec![family(vec![2, 2, 2], 4, &[(0, &[1, 1, 1])])])]);
        assert!(matches!(
            route_ranges_or_why(&model, &related, owner, row).unwrap(),
            Err(Refusal::NotBox(_))
        ));
    }

    #[test]
    fn a_fixed_cable_ordinal_resolves_the_shared_axis_in_its_parent_path() {
        let mut model = route_fixture();
        let root = TermKey(0);
        let owner = TermKey(1);
        let mut first = model.cells[&root][0].clone();
        first.name = "selected[0]".into();
        let mut second = first.clone();
        second.name = "selected[1]".into();
        let mut third = first.clone();
        third.name = "selected[2]".into();
        model.cells.insert(root, vec![first, second, third]);

        // The two actual paths are selected[0]/lane[0] and selected[2]/lane[3].
        // Their coordinate projections alone would incorrectly put lane[0] in both routes.
        let closed = BTreeMap::from([(root, vec![family(vec![2], 4, &[(0, &[2]), (0, &[3])])])]);
        let ranges = |row| {
            route_ranges_or_why(&model, &closed, owner, row)
                .unwrap()
                .unwrap()
        };
        let spans = |row| {
            ranges(row)
                .into_iter()
                .map(|r| (r.start, r.len))
                .collect::<Vec<_>>()
        };
        assert_eq!(spans("lane[0]"), [(0, 1), (1, 2)]);
        assert_eq!(spans("lane[3]"), [(0, 2), (2, 1)]);
        assert_eq!(spans("lane[1]"), [(0, 3)]);
        assert_eq!(
            route_rows(&model, &closed, owner, "lane[1]").unwrap(),
            Some(BTreeSet::new())
        );
        assert_eq!(
            route_rows(&model, &closed, owner, "lane[0]").unwrap(),
            Some(BTreeSet::from([
                (owner, "lane[0]".into()),
                (owner, "lane[3]".into())
            ]))
        );
    }

    #[test]
    fn independently_uniform_families_with_distinct_names_do_not_share_a_range() {
        let mut model = route_fixture();
        let root = TermKey(0);
        let owner = TermKey(1);
        let mut placement = model.cells[&root][0].clone();
        placement.name = "selected[0]".to_owned();
        let mut second = placement.clone();
        second.name = "selected[1]".to_owned();
        let mut east = model.cells[&owner][0].clone();
        east.name = "east".to_owned();
        let mut west = east.clone();
        west.name = "west".to_owned();
        model
            .cells
            .insert(root, vec![placement, second, east, west]);
        let families = (0..2)
            .map(|placement| {
                let mut family = family(vec![1], 4, &[(placement, &[0]), (0, &[0])]);
                family.hops.push(Hop {
                    cell_path: vec![AffN {
                        base: placement + 2,
                        coef: vec![0],
                    }],
                    ty: TermKey(4),
                    cable: true,
                    pin_in: None,
                    pin_out: None,
                });
                family
            })
            .collect();
        let closed = BTreeMap::from([(root, families)]);
        let ranges = route_ranges_or_why(&model, &closed, owner, "lane[0]")
            .unwrap()
            .unwrap();
        assert_eq!(
            ranges
                .iter()
                .map(|range| (range.start, range.len))
                .collect::<Vec<_>>(),
            [(0, 1), (1, 1)]
        );
        assert_ne!(ranges[0].signature, ranges[1].signature);
        let exits = model.cells.get_mut(&root).unwrap();
        exits[2].name = "east[0]".to_owned();
        exits[3].name = "east[1]".to_owned();
        let ranges = route_ranges_or_why(&model, &closed, owner, "lane[0]")
            .unwrap()
            .unwrap();
        assert_eq!(ranges.len(), 1);
        assert_eq!((ranges[0].start, ranges[0].len), (0, 2));
    }

    #[test]
    fn sparse_route_membership_stays_bounded_when_both_axes_grow() {
        let len = 1_000_000_000;
        let prog = Prog {
            base: 13,
            axes: vec![(6, len), (10, len)],
        };
        let last = prog.base + 16 * (len as i64 - 1);
        // The witness for this penultimate value is near the far corner.
        assert!(std::hint::black_box(&prog).allows(last - 6));
        assert!(!std::hint::black_box(&prog).allows(last - 7));
        assert!(!std::hint::black_box(&prog).allows(last + 2));

        let opposed = Prog {
            base: i64::MAX,
            axes: vec![(i64::MIN, u64::MAX), (i64::MAX, u64::MAX)],
        };
        assert!(opposed.allows(i64::MAX - 1));
        assert!(opposed.allows(-1));
    }

    /// The closed-form membership of a cell index agrees with the set it stands for.
    #[test]
    fn allows_is_the_set_of_the_axes() {
        for (c1, n1, c2, n2) in [
            (2, 2, 5, 4),
            (2, 2, 5, 8),
            (3, 4, -2, 5),
            (1, 3, 1, 3),
            (-4, 3, 6, 4),
        ] {
            for base in [0i64, 11, 35] {
                let prog = Prog {
                    base,
                    axes: vec![(c1, n1), (c2, n2)],
                };
                let mut want = std::collections::BTreeSet::new();
                for a in 0..n1 as i64 {
                    for b in 0..n2 as i64 {
                        want.insert(base + c1 * a + c2 * b);
                    }
                }
                for index in -60i64..120 {
                    assert_eq!(
                        prog.allows(index),
                        want.contains(&index),
                        "{prog:?} at {index}"
                    );
                }
            }
        }
    }
}
