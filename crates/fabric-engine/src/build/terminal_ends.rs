//! The terminal ends of the term track (RT-ARCH-959).
//!
//! When a cable ends on a terminal that is no fabric port, or a reachability domain names
//! such a face, the terminal is a graph vertex. The flat lowering lists it in the owner's
//! `fabric_terminals`, makes a computer or switch with that terminal a topology member, and binds
//! the exported terminals of that device
//! (`verilog_internal::lower_in`, its `terminal_ends`).
//!
//! The term track lowers the universe of each owner with the same function, so it needs the set
//! of ends below the owner. Which terminals are ends is decided by wiring that may sit in an
//! enclosing term, so [`TerminalEnds`] derives it once per design from the nets: the cable checks
//! of [`super::reach`] already fold every net where it closes, once per part type, and record the
//! ranges that join a cable end or harness lane to such a terminal. Declared domains also contribute
//! members that name faces. Each end is read from the part type that holds the net or declaration
//! (RT-ARCH-985) and given to the types below it through
//! the cell path to it, relative to each. An end at a path of a closing type A lies in every
//! placement of A, so it is counted `placements(A)` times for each type on its path; a type whose
//! ends all reach its own placement count has one set. That is a product over the cell paths: it
//! decides nothing by the size of the design.
//!
//! The sets of ends that differ between placements become placement contexts. The topology
//! lowering uses the same context edges as the other placement facts to apply each set.
use super::constraints::Whole;
use super::domains::{ClassBody, Domains};
use super::internal::placed_export_wiring::{InheritedNets, VariantPartitions};
use super::reach::Runs;
use super::{BuildCx, Fact, LocalCell};
use anyhow::Result;
use fabric_model::normalized::TermKey;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// The terminal ends below each term, as (component path relative to the term, terminal id); the
/// empty component path is the term's own part.
#[derive(Debug, Default)]
pub struct Ends {
    /// The contexts of each term that has any end below it, in ordinal order (RT-ARCH-960).
    contexts: HashMap<TermKey, Vec<EndContext>>,
    /// Some placements of a structural class have different physical contexts.
    needs_variants: bool,
    /// The ends found, in all: one per end of a net that closes in a part type, however often the
    /// type is placed (the work of the derivation, which never lists a placement).
    listed: usize,
}

/// The terminal ends of the design, with the contexts of every term.
pub fn terminal_end_contexts(cx: &BuildCx<'_>) -> Result<Option<Arc<Ends>>> {
    Ok(cx.get::<TerminalEnds>(Whole)?.as_ref().clone())
}

/// Whether the stored contexts of this block term select different physical graphs.
pub(crate) fn has_end_contexts(model: &fabric_model::normalized::Model, term: TermKey) -> bool {
    model
        .contexts
        .terms
        .get(term.0 as usize)
        .is_some_and(|contexts| {
            contexts.iter().any(|context| {
                context
                    .fact_texts
                    .iter()
                    .any(|fact| fact.starts_with("end ") || fact.starts_with(INHERITED_NET))
            })
        })
}

/// A type-only device quotient cannot stand for a switch with independent
/// selected internal topology in some of its placed wiring contexts.
pub(super) fn switch_topology_varies(model: &fabric_model::normalized::Model) -> bool {
    model
        .variant_contexts
        .keys()
        .any(|&variant| changed_switch_base(model, variant).is_some())
}

/// Identify the two effective owners of differently wired switch topology rows.
pub(super) fn changed_switch_base(
    model: &fabric_model::normalized::Model,
    variant: TermKey,
) -> Option<TermKey> {
    use fabric_model::normalized::Table;

    let base = model.terms[&variant].variant_of?;
    if !model.variant_contexts.contains_key(&variant)
        || !has_end_contexts(model, base)
        || model.rows_of(base, Table::Switches).next().is_none()
    {
        return None;
    }
    let mut alternate = model.rows_of(variant, Table::TopoInstances).peekable();
    (alternate.peek().is_some() && !alternate.eq(model.rows_of(base, Table::TopoInstances)))
        .then_some(base)
}

/// The physical context of an emitted term. Its first scoped context
/// selects the rows of the term.
pub(crate) fn context_of_model_term(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
    term: TermKey,
    base: TermKey,
) -> Result<usize> {
    use anyhow::Context;
    if base == term {
        return Ok(0);
    }
    let &ordinal = model
        .variant_contexts
        .get(&term)
        .and_then(|contexts| contexts.first())
        .with_context(|| format!("variant {} has no placement context", term.0))?;
    let scoped = cx.get::<super::scoped::ScopedView>(base)?;
    let context = scoped
        .contexts
        .get(ordinal as usize)
        .with_context(|| format!("term {} has no placement context {ordinal}", base.0))?;
    Ok(context.terminal_context as usize)
}

impl Ends {
    /// How many ends the derivation found: one per end of a net that closes in a part type, so
    /// it does not grow with the placements of a type.
    pub fn listed(&self) -> usize {
        self.listed
    }

    /// The distinct terminal ends and inherited net partitions of `term`,
    /// each with its placement count.
    pub fn contexts(&self, term: TermKey) -> Option<&[EndContext]> {
        self.contexts.get(&term).map(Vec::as_slice)
    }

    /// Whether any term needs different rows in its placement contexts.
    pub(crate) fn needs_variants(&self) -> bool {
        self.needs_variants
    }

    pub(crate) fn child_context(
        &self,
        child: TermKey,
        parent: TermKey,
        ordinal: u32,
        cell: LocalCell,
    ) -> u32 {
        self.contexts[&child]
            .iter()
            .position(|context| {
                context.edges.iter().any(|(term, context, cells)| {
                    *term == parent && *context == ordinal && cells.contains(&cell.0)
                })
            })
            .expect("each parent context and cell leads to one child context") as u32
    }

    /// The contexts of every term as a `VariantTable` fragment (RT-ARCH-1009's form): one variant
    /// per context, its facts the canonical texts `end <relative path> <terminal id>`, its
    /// placements the edges (parent context times a run of the parent's cells), counted and never
    /// listed. `terms` is the number of terms of the design.
    pub fn variant_table(&self, terms: usize) -> fabric_model::variants::VariantTable {
        use fabric_model::variants::{CellRun, ContextEdge, Variant};
        let mut table = fabric_model::variants::VariantTable {
            terms: vec![Vec::new(); terms],
        };
        for (term, list) in &self.contexts {
            table.terms[term.0 as usize] = list
                .iter()
                .enumerate()
                .map(|(ordinal, context)| {
                    let mut texts = Vec::new();
                    context.append_fact_texts(&mut texts);
                    let edges = context
                        .edges
                        .iter()
                        .map(|(parent, parent_context, cells)| ContextEdge {
                            parent_term: parent.0,
                            parent_context: *parent_context,
                            cells: CellRun {
                                start: cells.start,
                                end: cells.end,
                            },
                        })
                        .collect();
                    let mut variant =
                        Variant::new(term.0, texts, context.weight, context.first.clone(), edges);
                    variant.key.ordinal = ordinal as u32;
                    variant
                })
                .collect();
        }
        table
    }

    /// The ends below the first placement of `term`.
    pub fn of(&self, term: TermKey) -> Option<&BTreeSet<(String, String)>> {
        let first = self.contexts.get(&term)?.first()?;
        (!first.ends.is_empty()).then_some(&first.ends)
    }
}

/// One physical context of a term, and where those placements come from. A variant of the term in the sense of `fabric_verilog::constraints_variants`: never a
/// list of placements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndContext {
    /// The ends below the placement: (component path relative to it, terminal id).
    pub ends: BTreeSet<(String, String)>,
    /// Boxed ends (`count > 1`) below the placement, kept factored as cell runs.
    pub(super) end_boxes: BTreeSet<RelEndBox>,
    /// The inherited net equalities that determine this or a child's topology.
    pub(super) inherited_nets: InheritedNets,
    /// How many placements of the term have this context.
    pub weight: u128,
    /// The first placement: the cell taken at each level from the root.
    pub first: Vec<u32>,
    /// (parent term, ordinal of its context, run of its cells): the placements of the parent
    /// context times the cells of the run.
    pub edges: Vec<(TermKey, u32, std::ops::Range<u32>)>,
}

const INHERITED_NET: &str = "inherited net ";

impl EndContext {
    pub(super) fn has_ends(&self) -> bool {
        !self.ends.is_empty() || !self.end_boxes.is_empty()
    }

    pub(super) fn append_fact_texts(&self, facts: &mut Vec<String>) {
        facts.extend(
            self.ends
                .iter()
                .map(|(path, id)| format!("end {path} {id}")),
        );
        facts.extend(self.end_boxes.iter().map(|(hops, id)| {
            let shape: Vec<String> = hops
                .iter()
                .map(|h| format!("{}:{}..{}", h.parent.0, h.run.start, h.run.end))
                .collect();
            format!("end [{}] {id}", shape.join("/"))
        }));
        facts.extend(
            self.inherited_nets
                .iter()
                .map(|[(class, bit), (group, first)]| {
                    format!("{INHERITED_NET}{class}:{bit}={group}:{first}")
                }),
        );
    }
}

/// An end below a placement: the cells down to the part and the terminal.
type RelEnd = (Vec<LocalCell>, String);
/// A factored box of ends below a placement: cell runs per hop and the terminal.
pub(super) type RelEndBox = (super::placement_runs::Context, String);

fn unit_box(
    cx: &BuildCx<'_>,
    term: TermKey,
    cells: &[LocalCell],
) -> super::placement_runs::Context {
    let mut at = term;
    cells
        .iter()
        .map(|&cell| {
            let hop = super::placement_runs::hop_of(at, cell);
            at = cx.ids().child(at, cell);
            hop
        })
        .collect()
}

/// The contexts of every term, top down over the type DAG. Each parent
/// context passes its terminal ends and inherited net joins through the
/// actual child boundary. Work is over distinct (term, context) pairs
/// and each term's local cells. Contexts are ordered by first placement.
fn end_contexts(
    cx: &BuildCx<'_>,
    own: HashMap<TermKey, Vec<RelEndBox>>,
    partitions: &VariantPartitions,
) -> Result<HashMap<TermKey, Vec<EndContext>>> {
    let ids = cx.ids();
    // What each term has gathered from its parents: context -> (first placement, edges).
    type Shape = (BTreeSet<RelEndBox>, InheritedNets);
    type Gathered = HashMap<Shape, (Vec<u32>, Vec<(TermKey, u32, std::ops::Range<u32>)>)>;
    let mut gathered: Vec<Gathered> = vec![HashMap::new(); ids.len()];
    gathered[ids.root().0 as usize].insert((BTreeSet::new(), Vec::new()), (Vec::new(), Vec::new()));
    let mut out: HashMap<TermKey, Vec<EndContext>> = HashMap::new();
    for level in ids.levels().iter().rev() {
        for &term in level {
            let mut here: Vec<(Shape, (Vec<u32>, Vec<_>))> =
                std::mem::take(&mut gathered[term.0 as usize])
                    .into_iter()
                    .collect();
            if here.is_empty() {
                continue;
            }
            here.sort_by(|a, b| a.1 .0.cmp(&b.1 .0));
            let own_ends = own.get(&term).map(Vec::as_slice).unwrap_or(&[]);
            let cells = ids.block(term).cells.len();
            let mut list = Vec::with_capacity(here.len());
            for (ordinal, ((inherited, inherited_nets), (first, edges))) in
                here.into_iter().enumerate()
            {
                let weight = if edges.is_empty() {
                    1
                } else {
                    edges
                        .iter()
                        .map(|(parent, k, run)| {
                            out_weight(&out, *parent, *k) * u128::from(run.end - run.start)
                        })
                        .sum()
                };
                // The ends below a placement of this context, rendered relative to it when singular
                // or retained as a factored box when replicated.
                let all: BTreeSet<&RelEndBox> = inherited.iter().chain(own_ends.iter()).collect();
                let mut by_cell: HashMap<LocalCell, BTreeSet<RelEndBox>> = HashMap::new();
                let mut ends = BTreeSet::new();
                let mut end_boxes = BTreeSet::new();
                for (hops, terminal) in all {
                    if super::placement_runs::count(hops) == 1 {
                        let rendered: Vec<String> = hops
                            .iter()
                            .map(|h| ids.paths(h.parent).render(LocalCell(h.run.start)))
                            .collect();
                        ends.insert((rendered.join("/"), terminal.clone()));
                    } else {
                        end_boxes.insert((hops.clone(), terminal.clone()));
                    }
                    if let Some((first_hop, rest)) = hops.split_first() {
                        for c in first_hop.run.start..first_hop.run.end {
                            by_cell
                                .entry(LocalCell(c))
                                .or_default()
                                .insert((rest.to_vec(), terminal.clone()));
                        }
                    }
                }
                // Hand the cells down, one run per (child context, consecutive cells).
                let mut runs: HashMap<(TermKey, Shape), (u32, u32)> = HashMap::new();
                let mut closed_runs: Vec<(TermKey, Shape, u32, u32)> = Vec::new();
                for index in 0..cells {
                    let cell = LocalCell(index as u32);
                    let child = ids.child(term, cell);
                    let context = by_cell.remove(&cell).unwrap_or_default();
                    let nets = partitions.child(cx, term, cell, child, &inherited_nets)?;
                    let key = (child, (context, nets));
                    match runs.get_mut(&key) {
                        Some((_, end)) if *end == index as u32 => *end += 1,
                        Some((start, end)) => {
                            closed_runs.push((key.0.clone(), key.1.clone(), *start, *end));
                            *start = index as u32;
                            *end = index as u32 + 1;
                        }
                        None => {
                            runs.insert(key, (index as u32, index as u32 + 1));
                        }
                    }
                }
                for ((child, context), (start, end)) in runs {
                    closed_runs.push((child, context, start, end));
                }
                for (child, context, start, end) in closed_runs {
                    let mut chain = first.clone();
                    chain.push(start);
                    let slot = gathered[child.0 as usize]
                        .entry(context)
                        .or_insert_with(|| (chain.clone(), Vec::new()));
                    if chain < slot.0 {
                        slot.0 = chain;
                    }
                    slot.1.push((term, ordinal as u32, start..end));
                }
                list.push(EndContext {
                    ends,
                    end_boxes,
                    inherited_nets,
                    weight,
                    first,
                    edges,
                });
            }
            out.insert(term, list);
        }
    }
    Ok(out)
}

fn out_weight(out: &HashMap<TermKey, Vec<EndContext>>, term: TermKey, ordinal: u32) -> u128 {
    out.get(&term)
        .and_then(|list| list.get(ordinal as usize))
        .map_or(0, |context| context.weight)
}

fn raw_boxes_of(
    cx: &BuildCx<'_>,
    levels: &super::domains::MemberContext,
) -> Vec<super::placement_runs::Context> {
    let ids = cx.ids();
    let mut boxes = vec![Vec::new()];
    for hop in levels {
        let mut slots = Vec::new();
        for i in 0..ids.block(hop.parent.parent).cells.len() {
            let cell = LocalCell(i as u32);
            if ids.child(hop.parent.parent, cell) == hop.parent.child {
                slots.push(cell.0);
            }
        }
        let selected = slots[hop.run.start as usize..hop.run.end as usize].to_vec();
        let runs = super::placement_runs::runs_of(selected);
        boxes = boxes
            .into_iter()
            .flat_map(|prefix| {
                runs.iter().map(move |&run| {
                    let mut raw = prefix.clone();
                    raw.push(super::placement_runs::Hop {
                        parent: hop.parent.parent,
                        run,
                    });
                    raw
                })
            })
            .collect();
    }
    boxes
}

/// Add the faces named by reachability domains at the terms where their paths are declared.
fn add_domain_ends(cx: &BuildCx<'_>, closed: &mut HashMap<TermKey, Vec<RelEndBox>>) -> Result<()> {
    // The required-domain check reports a fault in the declarations at its normal step.
    let Ok(domains) = cx.get::<Domains>(Whole) else {
        return Ok(());
    };
    let root = cx.ids().root();
    let listed = domains
        .classes
        .iter()
        .filter_map(|class| match &class.body {
            ClassBody::Listed(paths) => Some((root, paths)),
            ClassBody::Decl(_) => None,
        });

    let mut cable_ends: HashMap<(TermKey, String), Vec<super::placement_runs::Context>> =
        HashMap::new();
    for (&term, ends) in closed.iter() {
        for (hops, id) in ends {
            cable_ends
                .entry((term, id.clone()))
                .or_default()
                .push(hops.clone());
        }
    }
    let mut additional = Vec::new();
    let mut note_box =
        |term: TermKey, box_ctx: super::placement_runs::Context, terminal: String| {
            // A cable closing along this path already carries the end in every instance
            // selected by the declaration. Subtract matching cabled suffix boxes without
            // expanding placements.
            let mut owners = Vec::with_capacity(box_ctx.len() + 1);
            owners.push(term);
            for hop in &box_ctx {
                owners.push(cx.ids().child(hop.parent, LocalCell(hop.run.start)));
            }
            let mut remaining = vec![box_ctx];
            for (depth, owner) in owners.into_iter().enumerate() {
                let Some(cables) = cable_ends.get(&(owner, terminal.clone())) else {
                    continue;
                };
                for suffix in cables {
                    let mut next = Vec::with_capacity(remaining.len());
                    for piece in remaining {
                        if piece.len() - depth != suffix.len() {
                            next.push(piece);
                        } else {
                            for tail in super::placement_runs::subtract(&piece[depth..], suffix) {
                                let mut full = piece[..depth].to_vec();
                                full.extend(tail);
                                next.push(full);
                            }
                        }
                    }
                    remaining = next;
                    if remaining.is_empty() {
                        return;
                    }
                }
            }
            for piece in remaining {
                additional.push((term, (piece, terminal.clone())));
            }
        };
    for (term, paths) in listed {
        for path in paths {
            if let Some((cells, terminal)) = domain_terminal_end(cx, term, path)? {
                note_box(term, unit_box(cx, term, &cells), terminal);
            }
        }
    }
    for decl in &domains.decls {
        for (tail, levels) in decl.own.boxes() {
            let chain = decl.own.raw_chain_at(levels, 0);
            let Some((_, terminal)) = domain_terminal_end_in(cx, decl.term, &chain, tail)? else {
                continue;
            };
            // Carry the external faces into the explicit end projection as factored
            // cell-run boxes, never expanding `0..count(levels)`.
            for raw_box in raw_boxes_of(cx, levels) {
                note_box(decl.term, raw_box, terminal.clone());
            }
        }
    }
    for (term, end) in additional {
        closed.entry(term).or_default().push(end);
    }
    Ok(())
}

/// The terminal `path` below `start`, when the flat `domain_terminal_ends` would list it:
/// a face (`external_ports_in`) that is no fabric port (`is_fabric_port`). A face is any terminal of
/// a computer or switch, or an unexported terminal of a part a cable can end on that no device
/// encloses; a fabric port is a terminal of a panel or a computer or switch terminal that has a
/// logical index, and the flat build lists none of those.
fn domain_terminal_end(cx: &BuildCx<'_>, start: TermKey, path: &str) -> Result<Option<RelEnd>> {
    let Some(resolved) = super::constraints::resolve_from(cx, start, path)? else {
        return Ok(None);
    };
    domain_terminal_end_in(cx, start, &resolved.chain, &resolved.tail)
}

fn domain_terminal_end_in(
    cx: &BuildCx<'_>,
    start: TermKey,
    chain: &[(TermKey, LocalCell)],
    tail: &str,
) -> Result<Option<RelEnd>> {
    use super::wiring::{ends_a_cable, WireSource};
    use fabric_verilog::specification::ComponentKind;
    let ids = cx.ids();
    let mut kinds = Vec::new();
    let mut last = start;
    for (term, cell) in chain {
        last = ids.child(*term, *cell);
        kinds.push(cx.kind(last)?);
    }
    let Some(Some(kind)) = kinds.last().copied() else {
        return Ok(None);
    };
    if kind == ComponentKind::Panel {
        return Ok(None);
    }
    let device = kind.is_device();
    if !device
        && (!ends_a_cable(kind)
            || kinds[..kinds.len() - 1]
                .iter()
                .any(|k| k.is_some_and(|device_kind| device_kind.is_device()))
            || cx.kind(start)?.is_some_and(ComponentKind::is_device))
    {
        return Ok(None);
    }
    let bound = cx.get::<super::parts::Bound>(last)?;
    let Some(bound) = super::parts::bound_of(&bound) else {
        return Ok(None);
    };
    let id = unescaped(tail);
    let Some(terminal) = crate::verilog_internal::find_terminal(&bound.specification, &id) else {
        return Ok(None);
    };
    let external = if device {
        terminal.logical_index.is_none()
    } else {
        terminal.export.is_none()
    };
    Ok(external.then(|| {
        let cells = chain.iter().map(|&(_, cell)| cell).collect();
        (cells, terminal.id.clone())
    }))
}

/// `TerminalEnds`: `None` when the design has no terminal ends.
pub struct TerminalEnds;

impl Fact for TerminalEnds {
    type Key = Whole;
    type Value = Option<Arc<Ends>>;
    const NAME: &'static str = "TerminalEnds";

    fn compute(cx: &BuildCx<'_>, _: Whole) -> Result<Self::Value> {
        let ids = cx.ids();
        // Route failures retain their original check point. They invalidate
        // route-derived ends, but the wiring partition can still be checked
        // from the source boundaries independently.
        let routes_ok = ids
            .keys()
            .all(|term| cx.get::<super::reach::Reach>(term).is_ok());
        let mut closed: HashMap<TermKey, Vec<RelEndBox>> = HashMap::new();
        let listed = if routes_ok {
            let runs = cx.get::<Runs>(Whole)?;
            if runs.has_terminal_end() {
                for (term, ends) in super::reach::closed_terminal_ends(cx, &runs)? {
                    let boxed = closed.entry(term).or_default();
                    for (cells, id) in ends {
                        boxed.push((unit_box(cx, term, &cells), id));
                    }
                }
                for (term, ends) in carrier_ends(cx, &runs)? {
                    let boxed = closed.entry(term).or_default();
                    for (cells, id) in ends {
                        boxed.push((unit_box(cx, term, &cells), id));
                    }
                }
            }
            let listed = closed.values().map(Vec::len).sum();
            add_domain_ends(cx, &mut closed)?;
            listed
        } else {
            0
        };
        // If the additional partition proof is inapplicable, ordinary
        // universe checks still own the same validation and refusal.
        let partitions = VariantPartitions::discover(cx).unwrap_or_default();
        if closed.values().all(Vec::is_empty) && partitions.is_empty() {
            return Ok(None);
        }
        let contexts = end_contexts(cx, closed, &partitions)?;
        let mut needs_variants = contexts.values().any(|list| list.len() > 1);
        // A shared structural class with different end sets needs term-specific lowering.
        let first_ends = |term: &TermKey| {
            contexts
                .get(term)
                .and_then(|list| list.first())
                .filter(|first| first.has_ends())
                .map(|first| (&first.ends, &first.end_boxes))
        };
        for class in 0..cx.class_count() {
            let class = super::internal::InternalClass(class as u32);
            let mut terms = cx.class_terms(class).iter();
            if let Some(first) = terms.next() {
                needs_variants |= terms.any(|term| first_ends(term) != first_ends(first));
            }
        }
        Ok(Some(Arc::new(Ends {
            contexts,
            needs_variants,
            listed,
        })))
    }
}

/// The faces of carriers that cable harnesses mate (RT-ARCH-741, 956): a lane of a harness whose
/// device face is narrower than the harness lane group mates the face of the carrier that
/// exports it (`verilog_harness::carrier_face`), and that face is a terminal of the carrier, an
/// end like the ones of the nets. Found once per closing type from the lanes of the harnesses
/// that close in it, as (cells from the closing term to the carrier, the face id).
fn carrier_ends(
    cx: &BuildCx<'_>,
    runs: &super::reach::Interner,
) -> Result<Vec<(TermKey, Vec<(Vec<LocalCell>, String)>)>> {
    use super::routes::{CableTypes, Faces};
    use super::wiring::{canonical, terms_along, Pinned, Structure};
    use fabric_verilog::specification::ComponentKind;
    let mut out = Vec::new();
    for (closing, lanes) in super::reach::closed_harness_lanes(cx, runs)? {
        let mut ends: BTreeSet<(Vec<LocalCell>, String)> = BTreeSet::new();
        for lane in &lanes {
            let cable = cx.term_at(closing, &lane.cable);
            let row = cx.get::<CableTypes>(cable)?;
            let Some(row) = row.as_ref() else {
                continue;
            };
            // Only a lane group (a face of several lanes) mates a carrier's face.
            let Some(width) = row
                .ends
                .iter()
                .find(|end| end.pins.contains(&lane.pin))
                .map(|end| end.pins.len())
                .filter(|width| *width > 1)
            else {
                continue;
            };
            let faces = cx.get::<Faces>(lane.outer.1)?;
            let fits = faces
                .get(lane.outer.2 as usize)
                .is_some_and(|(_, face)| face.face.is_some() && face.lanes == Some(width as u32));
            if fits {
                continue;
            }
            let chip = Pinned {
                chain: lane.leaf.0.clone(),
                pin: super::internal::LocalPin(lane.leaf.2),
            };
            let terms = terms_along(cx, closing, &chip.chain);
            for depth in (1..chip.chain.len()).rev() {
                let kind = super::wiring::WireSource::kind(cx, terms[depth])?;
                let Some(kind) = kind else { continue };
                if kind.is_device() || kind == ComponentKind::Panel {
                    break;
                }
                let above = &chip.chain[..depth];
                let mut found = None;
                for (_, face) in cx.get::<Faces>(terms[depth])?.iter() {
                    let Some(id) = &face.face else { continue };
                    let at = Pinned {
                        chain: above.to_vec(),
                        pin: super::internal::LocalPin(face.pin),
                    };
                    if canonical(cx, closing, &at)? == chip {
                        found = Some(id.clone());
                        break;
                    }
                }
                if let Some(id) = found {
                    ends.insert((above.to_vec(), id));
                    break;
                }
            }
        }
        if !ends.is_empty() {
            out.push((closing, ends.into_iter().collect()));
        }
    }
    Ok(out)
}

/// The terminal id a path spells (`identifier_escape::escape` is the inverse).
pub(super) fn unescaped(tail: &str) -> String {
    let bytes = tail.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let decoded = (bytes[at] == b'%')
            .then(|| tail.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match decoded {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| tail.to_owned())
}

#[cfg(test)]
mod tests {
    use super::unescaped;

    /// `unescaped` is the inverse of `identifier_escape::escape`, and leaves a tail that no
    /// `escape` produced as it is.
    #[test]
    fn unescaped_inverts_escape_and_never_panics() {
        for id in [
            "usb0",
            "p[3]",
            "a b",
            "x/y",
            "caf\u{e9}",
            "\u{3b1}\u{3b2}/ ok",
        ] {
            let spelled = fabric_model::identifier_escape::escape(id);
            assert_eq!(unescaped(&spelled), id, "{spelled}");
        }
        // A `%` before a multi-byte character, or before too few bytes, stays as it is.
        for tail in ["%a\u{e9}", "%", "%4", "a%zz", "%\u{e9}"] {
            assert_eq!(unescaped(tail), tail);
        }
    }
}
