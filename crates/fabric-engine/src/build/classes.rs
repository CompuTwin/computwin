//! Classes of placements to rows, overrides and variants (RT-ARCH-814 step 4b.2).
//!
//! The placements of a term fall into classes of equal placement-family facts
//! ([`super::constraints::ConstraintView`], or the contexts of [`super::scoped::ScopedView`]).
//! Each class produces the rows the moved tables derive from constraints: the
//! `device_rack_placements` rows and the board facts of the topology instances. A position is not
//! one of them since step 4b.3b: `RT_POSITION_MM` is a frame, a `PlacementFrames` row of the term
//! that authored it, and a rack row carries no `position_3d` the frame derives. Classes
//! are then shared exactly as `normalize.rs` step 3 shares placements, in placement order:
//!
//! a. classes whose consumed rows are equal share the term;
//! b. a difference only in a leaf `ChangeKind::of_field` classifies (position, start unit) is a
//!    `PlacementOverride` on the non-base placement;
//! c. any other difference (a row in one placement and not in another, a different `row` or
//!    `rack_path`) forks a variant term, with the term's rows repeated for the group;
//! d. a difference in a family no moved table consumes never forks or overrides; it is counted.
//!
//! The base placement of a term is its first placement in the producer's order.
//!
//! The board family (`RT_PLACEMENT`, `RT_NO_CONNECT`, step 4b.4) joins the placement family here:
//! its facts are owned by the term that holds the topology instance of the part's owner, and a
//! class applies them to that instance row's components, so a placement that differs forks a
//! variant (no override kind applies to a board fact).
use super::constraints::{render_chain, term_of, RelFact, RelValue};
use super::parts::{bound_of, Bound, Row};
use super::{BuildCx, Chain};
use crate::normalize::{difference_of, eq_masked, masked_diffs};
use anyhow::{bail, ensure, Context, Result};
use fabric_model::internal_topology::{ComponentPlacement, PlacementSide};
use fabric_model::normalized::{Table, TermKey, REL};
use fabric_verilog::constraints::{ConstraintProperty, ObjectKind};
use serde_json::Value;
use std::collections::BTreeMap;

/// What a rack overlap names, kept for the caller that annotates the error as the flat build does
/// (`BuildCx::take_overlap`): the rack and, per device, its absolute path, its start unit and the
/// clause that placed it.
#[derive(Debug, Clone)]
pub struct OverlapDetail {
    /// The rack the clauses sit in; none for a clause with no rack above it.
    pub rack: Option<String>,
    /// The clauses that failed: two for an overlap, one for a clause the rack refuses.
    pub sides: Vec<OverlapSide>,
}

#[derive(Debug, Clone)]
pub struct OverlapSide {
    pub target: String,
    pub start_u: u64,
    /// The source of the clause (see `scoped::SFact::source`).
    pub source: Option<u32>,
}

/// What one term shaped into: one group per distinct set of consumed rows.
pub struct Group {
    /// Every row the group's term holds (the emitted rows with the consumed ones applied).
    pub rows: Vec<Row>,
    /// Why this group is a variant (every group after the first).
    pub reason: Option<String>,
    /// The contexts (ordinals of the base term's contexts) of a variant group; empty for group 0.
    pub contexts: Vec<u32>,
}

/// An override of one context other than the first of its group.
pub struct GroupOverride {
    /// The group (0 is the term itself).
    pub group: usize,
    /// The ordinal of the context among the term's contexts.
    pub context: u32,
    pub table: Table,
    pub key: String,
    pub pointer: String,
    pub kind: fabric_model::normalized::ChangeKind,
    pub value: Value,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShapeStats {
    /// Terms owning at least one placement-family fact.
    pub owner_terms: usize,
    pub classes: usize,
    pub overrides: usize,
    pub variants: usize,
    /// Overrides on placements that own no fact, against a base placement that does.
    pub overrides_from_empty: usize,
}

impl std::ops::AddAssign for ShapeStats {
    fn add_assign(&mut self, other: Self) {
        self.owner_terms += other.owner_terms;
        self.classes += other.classes;
        self.overrides += other.overrides;
        self.variants += other.variants;
        self.overrides_from_empty += other.overrides_from_empty;
    }
}

pub struct Shape {
    /// Group 0 is the term itself, the others its variants in placement order.
    pub groups: Vec<Group>,
    pub overrides: Vec<GroupOverride>,
    pub stats: ShapeStats,
}

/// The rows the placement family produces for one class of placements: the
/// `device_rack_placements` rows and the topology instances with the board facts applied, sorted
/// by table and key.
fn consume(
    cx: &BuildCx<'_>,
    term: TermKey,
    context: usize,
    facts: &[RelFact],
    instances: &[&Row],
    // The path of the placement of `term` the flat build names first among those that own these
    // facts (the words of a fault name absolute paths), made only when a fault is worded.
    prefix: &dyn Fn() -> String,
) -> Result<Vec<Row>> {
    let ordered: Vec<&RelFact> = facts.iter().collect();
    match consume_in(cx, term, context, &ordered, instances, prefix) {
        Ok(rows) => Ok(rows),
        // The facts are held in cell order, which is not natural path order for the cells of a
        // generate loop (`computers[10]` is a cell before `computers[2]`). The flat build checks
        // the clauses in natural order of their targets, so on a fault the facts are checked again
        // in that order and the first fault of it is worded. Only a fault pays for the sort.
        Err(first) => {
            let ids = cx.ids();
            let mut natural: Vec<(String, &RelFact)> = facts
                .iter()
                .map(|fact| (render_chain(ids, &fact.target.chain), fact))
                .collect();
            natural.sort_by(|a, b| fabric_model::path_order::compare_paths(&a.0, &b.0));
            let natural: Vec<&RelFact> = natural.into_iter().map(|(_, fact)| fact).collect();
            match consume_in(cx, term, context, &natural, instances, prefix) {
                Err(error) => Err(error),
                Ok(_) => Err(first),
            }
        }
    }
}

fn consume_in(
    cx: &BuildCx<'_>,
    term: TermKey,
    context: usize,
    facts: &[&RelFact],
    instances: &[&Row],
    prefix: &dyn Fn() -> String,
) -> Result<Vec<Row>> {
    let ids = cx.ids();
    let root = term == ids.root();
    let mut placed: BTreeMap<String, fabric_model::RackPlacement> = BTreeMap::new();
    // The spans of the rack units the placed devices of this rack occupy: the flat lowering checks
    // them per rack (`verilog_constraints::validate`, which words the overlap and adds where each
    // clause was written, and `validate_rack_units`).
    let mut spans: Vec<(u64, u64, String, &RelFact)> = Vec::new();
    let mut board: BTreeMap<&Chain, BoardFact> = BTreeMap::new();
    let mut designators: Vec<Row> = Vec::new();
    for fact in facts.iter().copied() {
        let at = || render_chain(ids, &fact.target.chain);
        ensure!(
            fact.property == ConstraintProperty::NoConnect
                || fact.property == ConstraintProperty::RackU
                || (fact.kind == ObjectKind::Cell && fact.target.tail.is_empty()),
            "{} on {} requires a cell",
            fact.property.name(),
            at()
        );
        match (fact.property, &fact.value) {
            // `RT_ROW` is read where a rack is given to its Row (the rack rows' owner).
            (ConstraintProperty::Row, _) => {}
            (ConstraintProperty::RackU, value) => {
                // The words of the flat build (`verilog_constraints::validate`): where the clause
                // was written, the absolute target, then the placement's own words.
                let target = || super::least::join(&prefix(), &at());
                let origin = super::scoped::origin_of_fact(cx, term, context, fact, &target());
                let outcome = (|| -> Result<()> {
                    ensure!(
                        fact.kind == ObjectKind::Cell && fact.target.tail.is_empty(),
                        "rack placement requires a cell"
                    );
                    let RelValue::Unsigned(start) = value else {
                        bail!("rack start must be an integer")
                    };
                    ensure!(
                        !fact.target.chain.is_empty(),
                        "rack placement target is not a physical component"
                    );
                    let device_term = term_of(ids, &fact.target.chain);
                    let device = cx.get::<Bound>(device_term)?;
                    let device = bound_of(&device)
                        .context("rack placement target is not a physical component")?;
                    crate::verilog_constraints::ensure_rack_equipment(device)?;
                    let rack = cx.get::<Bound>(term)?;
                    let rack = bound_of(&rack)
                        .filter(|rack| {
                            !root
                                && rack.specification.kind
                                    == fabric_verilog::specification::ComponentKind::Rack
                        })
                        .context("rack placement requires an explicit physical rack ancestor")?;
                    let (start_u, height_u) = crate::verilog_constraints::place_in_rack(
                        &target(),
                        *start,
                        device,
                        &prefix(),
                        rack,
                        // A module of a tray has no rack height of its own: its tray is placed.
                        || {
                            let chain = &fact.target.chain;
                            (0..chain.len() - 1)
                                .find(|&i| {
                                    cx.get::<Bound>(cx.ids().child(chain[i].0, chain[i].1))
                                        .ok()
                                        .is_some_and(|tray| {
                                            bound_of(&tray).is_some_and(|b| {
                                                crate::verilog_panels::is_module_tray(b)
                                            })
                                        })
                                })
                                .map(|i| {
                                    super::least::join(&prefix(), &render_chain(ids, &chain[..=i]))
                                })
                        },
                    )?;
                    let placement = fabric_model::RackPlacement {
                        rack_path: REL.to_string(),
                        start_u,
                        height_u,
                    };
                    let key = format!("{REL}/{}", at());
                    if let Some(old) = placed.insert(key, placement.clone()) {
                        if old != placement {
                            return Err(crate::verilog_constraints::ConstraintRejection::new(
                                format!("conflicting placements on {}", target()),
                            )
                            .into());
                        }
                    } else {
                        spans.push((*start, *start + u64::from(height_u) - 1, at(), fact));
                    }
                    Ok(())
                })();
                if outcome.is_err() {
                    cx.note_overlap(OverlapDetail {
                        rack: Some(prefix()),
                        sides: vec![OverlapSide {
                            target: target(),
                            start_u: match value {
                                RelValue::Unsigned(start) => *start,
                                _ => 0,
                            },
                            source: super::scoped::source_of_fact(cx, term, context, fact),
                        }],
                    });
                }
                outcome.with_context(|| match &origin {
                    Some(source) => format!("{source}: RT_RACK_U on {}", target()),
                    None => format!("permitted rack placement on {}", target()),
                })?;
            }
            (ConstraintProperty::Placement, RelValue::Placement(x, y, rotation, side)) => {
                ensure!(
                    fact.kind == ObjectKind::Cell && fact.target.tail.is_empty(),
                    "RT_PLACEMENT requires a cell, got {}",
                    at()
                );
                let part = if fact.target.chain.is_empty() {
                    term
                } else {
                    term_of(ids, &fact.target.chain)
                };
                let bound = cx.get::<Bound>(part)?;
                let Some(bound) = bound_of(&bound) else {
                    return Err(crate::verilog_constraints::ConstraintRejection::new(format!(
                        "RT_PLACEMENT names {}, which is not a part instance bound to a specification",
                        super::least::join(&prefix(), &at()),
                    ))
                    .into());
                };
                if crate::verilog_internal::kind(bound.specification.kind, false).is_none() {
                    return Err(crate::verilog_constraints::ConstraintRejection::new(format!(
                        "RT_PLACEMENT names {}, a {:?}, which is not a part that sits on a board",
                        super::least::join(&prefix(), &at()),
                        bound.specification.kind,
                    ))
                    .into());
                }
                let side = match side.as_str() {
                    "top" => PlacementSide::Top,
                    "bottom" => PlacementSide::Bottom,
                    other => bail!("RT_PLACEMENT side of {} must be top or bottom, got {other}", at()),
                };
                let placement = ComponentPlacement {
                    x_nm: *x,
                    y_nm: *y,
                    rotation_udeg: *rotation,
                    side,
                };
                let slot = board.entry(&fact.target.chain).or_default();
                if let Some(old) = slot.placement.replace(placement) {
                    ensure!(old == placement, "conflicting RT_PLACEMENT on {}", at());
                }
            }
            (ConstraintProperty::Placement, _) => bail!("RT_PLACEMENT on {} must be a placement", at()),
            (ConstraintProperty::NoConnect, RelValue::Text(value)) if value == "true" => {
                ensure!(
                    fact.kind == ObjectKind::Pin,
                    "RT_NO_CONNECT requires a pin, got {}",
                    at()
                );
                let part = if fact.target.chain.is_empty() {
                    term
                } else {
                    term_of(ids, &fact.target.chain)
                };
                let terminal = pin_terminal(cx, part, &fact.target.tail).with_context(|| {
                    format!(
                        "RT_NO_CONNECT names pin {}/{}, which is not a terminal of a part bound to a specification",
                        super::least::join(&prefix(), &at()),
                        fact.target.tail
                    )
                })?;
                if bound_of(&cx.get::<Bound>(part)?).is_some_and(|bound| {
                    crate::verilog_internal::kind(bound.specification.kind, false).is_some()
                }) {
                    board
                        .entry(&fact.target.chain)
                        .or_default()
                        .no_connect
                        .insert(terminal);
                }
            }
            (ConstraintProperty::NoConnect, _) => bail!(
                "RT_NO_CONNECT on {} accepts only true (delete the line to say the pin is connected)",
                at()
            ),
            (ConstraintProperty::ReferenceDesignator, RelValue::Text(designator)) => {
                ensure!(
                    fact.kind == ObjectKind::Cell && fact.target.tail.is_empty(),
                    "RT_REFERENCE_DESIGNATOR requires a cell, got {}",
                    at()
                );
                designators.push(designator_row(
                    cx,
                    term,
                    &fact.target.chain,
                    designator,
                    prefix,
                )?);
            }
            (ConstraintProperty::ReferenceDesignator, _) => {
                bail!("RT_REFERENCE_DESIGNATOR on {} must be text", at())
            }
            (other, _) => bail!("{} is not a placement property", other.name()),
        }
    }
    spans.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    for pair in spans.windows(2) {
        if pair[1].0 <= pair[0].1 {
            let target = |at: &String| super::least::join(&prefix(), at);
            let origin = |span: &(u64, u64, String, &RelFact)| {
                super::scoped::origin_of_fact(cx, term, context, span.3, &target(&span.2))
                    .unwrap_or_else(|| "persisted placement".to_owned())
            };
            let side = |span: &(u64, u64, String, &RelFact)| OverlapSide {
                target: target(&span.2),
                start_u: span.0,
                source: super::scoped::source_of_fact(cx, term, context, span.3),
            };
            cx.note_overlap(OverlapDetail {
                rack: Some(prefix()),
                sides: vec![side(&pair[0]), side(&pair[1])],
            });
            return Err(crate::verilog_constraints::rack_overlap(
                &prefix(),
                (&target(&pair[0].2), pair[0].0, pair[0].1, &origin(&pair[0])),
                (&target(&pair[1].2), pair[1].0, pair[1].1, &origin(&pair[1])),
            )
            .into());
        }
    }
    let mut rows = Vec::with_capacity(placed.len());
    for (key, placement) in placed {
        rows.push(Row {
            table: Table::DeviceRackPlacements,
            key,
            value: serde_json::to_value(placement)?,
        });
    }
    let mut patched: Vec<Row> = instances.iter().map(|r| (*r).clone()).collect();
    for (chain, fact) in &board {
        apply_board(ids, root, chain, fact, &mut patched).with_context(|| {
            format!(
                "board facts on {} of {}",
                render_chain(ids, chain),
                ids.name(term)
            )
        })?;
    }
    rows.extend(patched);
    designators.sort_by(|a, b| a.key.cmp(&b.key));
    rows.extend(designators);
    Ok(rows)
}

/// The `ReferenceDesignators` row of the part at `chain` below `term`: the designator, and the
/// board (the nearest ancestor of the part whose kind scopes designators) as a path relative to
/// the term, `""` when it is the term itself, null when the board is above the term.
fn designator_row(
    cx: &BuildCx<'_>,
    term: TermKey,
    chain: &Chain,
    designator: &str,
    prefix: &dyn Fn() -> String,
) -> Result<Row> {
    let ids = cx.ids();
    let scopes = |at: TermKey| -> Result<bool> {
        let bound = cx.get::<Bound>(at)?;
        Ok(bound_of(&bound).is_some_and(|b| b.specification.kind.scopes_designators()))
    };
    // An empty chain is the block that owns the clause: the part is the term itself (a clause on
    // `SITE`, owned by the block of `SITE`).
    let part = if chain.is_empty() {
        term
    } else {
        term_of(ids, chain)
    };
    ensure!(
        bound_of(&cx.get::<Bound>(part)?).is_some(),
        "reference designator {designator} names {}, which is not a part instance bound to a \
         specification",
        // The flat words name the absolute path: the first placement of the term that owns the
        // clause, then the target below it (the block itself when the chain is empty).
        super::least::join(&prefix(), &render_chain(ids, chain))
    );
    let mut board = None;
    // The nearest ancestor of the part scopes its designators; the part itself never does.
    for length in (1..chain.len()).rev() {
        if scopes(term_of(ids, &chain[..length]))? {
            board = Some(render_chain(ids, &chain[..length]));
            break;
        }
    }
    if board.is_none() && !chain.is_empty() && scopes(term)? {
        board = Some(String::new());
    }
    Ok(Row {
        table: Table::ReferenceDesignators,
        key: render_chain(ids, chain),
        value: serde_json::json!({"designator": designator, "board": board}),
    })
}

/// What the board family says about one part.
#[derive(Default)]
struct BoardFact {
    placement: Option<ComponentPlacement>,
    no_connect: std::collections::BTreeSet<String>,
}

/// The terminal a pin names below a part: `interface[index]` by HDL index, or `interface` when it
/// binds one terminal (the rule of `verilog_hops::pin_selections`, over fixed bindings).
pub(super) fn pin_terminal(cx: &BuildCx<'_>, part: TermKey, tail: &str) -> Option<String> {
    let bound = cx.get::<Bound>(part).ok()?;
    let bound = bound_of(&bound)?;
    let module = &cx.design().modules[cx.ids().name(part)];
    for (interface, port) in &module.ports {
        let Some(spec) = bound.specification.interfaces.get(interface) else {
            continue;
        };
        let fabric_verilog::specification::TerminalBinding::Fixed { terminals } = &spec.binding
        else {
            continue;
        };
        for (position, terminal) in terminals.iter().enumerate() {
            let ordinal = if port.upto == 0 {
                position
            } else {
                terminals.len() - 1 - position
            };
            let index = port.offset.checked_add(i64::try_from(ordinal).ok()?)?;
            let base = fabric_verilog::identity::escape(interface);
            if tail == format!("{base}[{index}]") || (terminals.len() == 1 && tail == base) {
                return Some(terminal.clone());
            }
        }
    }
    None
}

/// Apply one part's board facts to the instance rows of the term: the part is a component of the
/// instance whose owner is the term itself (its relative path is the component id), or the owner
/// itself (the reserved root component of the instance named by its cell).
fn apply_board(
    ids: &super::TermIds<'_>,
    root: bool,
    chain: &Chain,
    fact: &BoardFact,
    rows: &mut [Row],
) -> Result<()> {
    let rel = render_chain(ids, chain);
    let root_id = fabric_model::internal_graph::ROOT_ID;
    let owner = if root { String::new() } else { REL.to_string() };
    let id = if chain.is_empty() {
        root_id.to_owned()
    } else {
        rel.clone()
    };
    let leaf_owner = if root { rel } else { format!("{REL}/{rel}") };
    let own_row = |rows: &[Row], owner: &str| {
        rows.iter()
            .position(|r| r.value["owner_path"].as_str() == Some(owner))
    };
    let (row, id) = match own_row(rows, &owner) {
        Some(row)
            if rows[row].value["topology"]["components"]
                .as_array()
                .is_some_and(|c| c.iter().any(|c| c["id"].as_str() == Some(&id))) =>
        {
            (row, id)
        }
        _ => match own_row(rows, &leaf_owner) {
            Some(row) => (row, root_id.to_owned()),
            None => bail!("the part belongs to no topology instance of this term"),
        },
    };
    let components = rows[row].value["topology"]["components"]
        .as_array_mut()
        .context("an instance holds no components")?;
    let component = components
        .iter_mut()
        .find(|c| c["id"].as_str() == Some(&id))
        .context("the instance holds no such component")?;
    if let Some(placement) = fact.placement {
        component["placement"] = serde_json::to_value(placement)?;
    }
    if !fact.no_connect.is_empty() {
        component["no_connect"] = serde_json::to_value(&fact.no_connect)?;
    }
    Ok(())
}

fn masked_equal(a: &[Row], b: &[Row]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.table == y.table && x.key == y.key && eq_masked(x.table, &x.value, &y.value)
        })
}

fn entries(rows: &[Row]) -> Vec<(Table, String, Value)> {
    rows.iter()
        .map(|r| (r.table, r.key.clone(), r.value.clone()))
        .collect()
}

/// Shape one term: `emitted` are the rows the term holds in its Row context. The classes of its
/// placements are the contexts of the scoped constraints ([`super::scoped::ScopedView`]); a group
/// is a set of contexts, never a list of placements.
pub fn shape(
    cx: &BuildCx<'_>,
    term: TermKey,
    emitted: &[&Row],
    topologies: &[super::internal::TermTopology],
) -> Result<Shape> {
    shape_with_natural(cx, term, emitted, &[], topologies)
}

pub fn shape_with_natural(
    cx: &BuildCx<'_>,
    term: TermKey,
    emitted: &[&Row],
    natural_when_outside_row: &[Row],
    topologies: &[super::internal::TermTopology],
) -> Result<Shape> {
    let ids = cx.ids();
    let view = cx.get::<super::scoped::ScopedView>(term)?;
    let plain = |rows: Vec<Row>| Shape {
        groups: vec![Group {
            rows,
            reason: None,
            contexts: Vec::new(),
        }],
        overrides: Vec::new(),
        stats: ShapeStats::default(),
    };
    let split_natural = !natural_when_outside_row.is_empty();
    // The distinct lists of consumed facts among the contexts, in context order.
    let mut lists: Vec<(u32, bool, Vec<RelFact>)> = Vec::new();
    let mut first_context: Vec<usize> = Vec::new();
    let mut list_of: Vec<usize> = Vec::with_capacity(view.contexts.len());
    for (context_index, context) in view.contexts.iter().enumerate() {
        let facts: Vec<RelFact> = context.owned.iter().map(|f| f.fact.clone()).collect();
        let key = (
            context.terminal_context,
            split_natural && context.under_row,
            facts,
        );
        let at = match lists.iter().position(|l| *l == key) {
            Some(at) => at,
            None => {
                lists.push(key);
                first_context.push(context_index);
                lists.len() - 1
            }
        };
        list_of.push(at);
    }
    let classes = lists
        .iter()
        .filter(|(_, _, facts)| !facts.is_empty())
        .count();
    if classes == 0 && topologies.len() == 1 && !split_natural {
        let rows = emitted
            .iter()
            .copied()
            .chain(&topologies[0].rows)
            .cloned()
            .collect();
        return Ok(plain(rows));
    }
    // The path of the placement of the term that owns a list of facts, first in natural order: the
    // one the flat build words a fault of the class with. A term with one list of facts has no
    // listing to read it from and uses the least prefix of the block tree.
    let kinds = lists.len();
    let prefix_of = |list: usize| -> String {
        if kinds > 1 {
            return render_chain(ids, &view.contexts[first_context[list]].first);
        }
        super::least::least_prefix(cx, term).unwrap_or_default()
    };
    // Every list is consumed; of the lists that fault, the fault worded is the one whose first
    // placement is first in natural path order (the placements are rendered only here, on a fault).
    let mut consumed: Vec<Vec<Row>> = Vec::with_capacity(lists.len());
    let mut fault: Option<(String, anyhow::Error)> = None;
    for (index, (terminal_context, under_row, facts)) in lists.iter().enumerate() {
        let topology = &topologies[*terminal_context as usize].rows;
        let instances: Vec<_> = topology
            .iter()
            .filter(|row| row.table == Table::TopoInstances)
            .collect();
        match consume(cx, term, first_context[index], facts, &instances, &|| {
            prefix_of(index)
        }) {
            Ok(mut rows) => {
                if split_natural && !under_row {
                    rows.extend(natural_when_outside_row.iter().cloned());
                }
                rows.extend(
                    topology
                        .iter()
                        .filter(|row| row.table != Table::TopoInstances)
                        .cloned(),
                );
                consumed.push(rows);
            }
            Err(error) => {
                let at = prefix_of(index);
                let earlier = fault.as_ref().is_none_or(|(known, _)| {
                    fabric_model::path_order::compare_paths(&at, known).is_lt()
                });
                if earlier {
                    fault = Some((at, error));
                }
                consumed.push(Vec::new());
            }
        }
    }
    if let Some((_, error)) = fault {
        return Err(error);
    }
    let with = |consumed: &[Row]| -> Vec<Row> {
        let mut rows: Vec<Row> = emitted.iter().map(|row| (*row).clone()).collect();
        rows.extend(consumed.iter().cloned());
        rows
    };
    let mut stats = ShapeStats {
        owner_terms: usize::from(classes != 0),
        classes,
        ..ShapeStats::default()
    };
    if kinds == 1 {
        let mut shaped = plain(with(&consumed[0]));
        shaped.stats = stats;
        return Ok(shaped);
    }
    // Terminal ends and inherited nets can select different child graphs
    // even when this term has no topology-instance rows of its own.
    let ends = super::terminal_ends::terminal_end_contexts(cx)?;
    let terminal_contexts = ends.as_ref().and_then(|ends| ends.contexts(term));
    let inherited_nets_equal = |a: usize, b: usize| {
        terminal_contexts.is_none_or(|contexts| {
            contexts[lists[a].0 as usize].inherited_nets
                == contexts[lists[b].0 as usize].inherited_nets
        })
    };
    let physical_contexts_equal = |a: usize, b: usize| {
        inherited_nets_equal(a, b)
            && terminal_contexts.is_none_or(|contexts| {
                contexts[lists[a].0 as usize].ends == contexts[lists[b].0 as usize].ends
            })
    };
    let empty = lists.iter().position(|(_, _, facts)| facts.is_empty());
    // Groups in context order: (list of the first context, member contexts).
    let mut groups: Vec<(usize, Vec<u32>)> = Vec::new();
    for (ordinal, &c) in list_of.iter().enumerate() {
        match groups.iter_mut().find(|(base, _)| {
            *base == c
                || (physical_contexts_equal(*base, c)
                    && masked_equal(&consumed[*base], &consumed[c]))
        }) {
            Some((_, members)) => members.push(ordinal as u32),
            None => groups.push((c, vec![ordinal as u32])),
        }
    }
    let mut out = Vec::with_capacity(groups.len());
    let mut overrides = Vec::new();
    for (g, (base, members)) in groups.iter().enumerate() {
        let (reason, listed) = if g == 0 {
            (None, Vec::new())
        } else {
            let reason = if masked_equal(&consumed[groups[0].0], &consumed[*base]) {
                if inherited_nets_equal(groups[0].0, *base) {
                    "different terminal ends".to_owned()
                } else {
                    "different inherited net partitions".to_owned()
                }
            } else {
                difference_of(&entries(&consumed[groups[0].0]), &entries(&consumed[*base])).1
            };
            stats.variants += 1;
            (Some(reason), members.clone())
        };
        for &member in &members[1..] {
            let c = list_of[member as usize];
            let before = overrides.len();
            for (a, b) in consumed[*base].iter().zip(&consumed[c]) {
                let mut found = Vec::new();
                masked_diffs(a.table, &a.value, &b.value, &mut String::new(), &mut found);
                for (pointer, kind, value) in found {
                    overrides.push(GroupOverride {
                        group: g,
                        context: member,
                        table: a.table,
                        key: a.key.clone(),
                        pointer,
                        kind,
                        value,
                    });
                }
            }
            if Some(c) == empty && Some(*base) != empty {
                stats.overrides_from_empty += overrides.len() - before;
            }
        }
        out.push(Group {
            rows: with(&consumed[*base]),
            reason,
            contexts: listed,
        });
    }
    stats.overrides = overrides.len();
    Ok(Shape {
        groups: out,
        overrides,
        stats,
    })
}
