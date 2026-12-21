//! Module-scoped constraints on the term track (RT-ARCH-814 step 4b.3b).
//!
//! A `current_block <module> { ... }` body runs once per term of the block tree and yields clauses
//! relative to the block ([`Evaluated`]). Nothing here lists instances:
//!
//! - [`evaluate`] runs the scripts against the block structure alone (no inventory of every
//!   object) and refuses an object query outside a body with an error that points to
//!   `current_block` (decision 16);
//! - [`ScopedIndex`] resolves each clause to cell chains below its authoring term. A position is a
//!   frame, a `PlacementFrames` row of that term. A placement- or board-family clause is a fact;
//! - [`ScopedView`] says which facts reach each term. A fact authored in a block is consumed by
//!   the term that owns its record (the rack that holds the device, say), which can sit below the
//!   block, so the facts a term sees depend on where it is placed. Contexts compute this from the
//!   top down by block-tree height: the contexts of a term are, for each parent term, each parent
//!   context and each cell of the parent that instantiates the term, the parent-context facts that
//!   target below that cell (made relative to it) plus the facts the term's own block authored.
//!   Equal fact lists merge and add their weights, which sum to the term's placement count;
//! - [`ScopedDomains`] counts the scoped domains, their own pins and inclusions, claims and pieces.
//!   Inclusions are not flattened here: consuming them is step 4b.6.
//!
//! The classes of placements are the contexts: `classes::shape` groups the contexts of a term by the
//! rows they consume, and a variant is a set of contexts (see `fabric_model::variants`), never a
//! list of placements.
use super::constraints::{
    common, nearest_ancestor, placement_prefix, rel_value, render_chain, resolve_from, term_of,
    value_paths, Frame, PropertyStat, RelFact, RelPath, RelValue, Resolved, Whole,
};
use super::parts::{bound_of, Bound};
use super::set_nodes::{RelSet, SetArena};
use super::{BuildCx, Chain, DenseKey, Fact, LocalCell};
use crate::verilog_constraints::{
    as_rejection, authored_scripts, block_inventory_of, constraint_limits, enabled_properties,
};
use anyhow::{bail, ensure, Context, Result};
use fabric_model::normalized::TermKey;
use fabric_model::variants::{runs_of, ContextEdge, Variant};
use fabric_verilog::{
    constraints::{
        metadata, BlockInventory, ClauseTarget, ConstraintObligation, ConstraintProperty,
        ConstraintSet, ConstraintValue, Evaluated, ObjectKind, ScopedClause,
    },
    elaborate::BlockDesign,
    project::Project,
    specification::ComponentKind,
};
use std::collections::{BTreeMap, HashMap, HashSet};

pub(crate) mod evaluation_capture;
pub(crate) mod fixed_port_aliases;
pub(crate) mod hierarchy_clauses;
pub(crate) mod net_bindings;
pub(crate) mod placement_frames;
pub(crate) mod rack_units;

// ---------------------------------------------------------------------------------------------
// Evaluation

/// The block structure of a design: its terms in `TermIds` order, their own cells, pins and nets.
/// The flat path builds it with the same function from an elaborated design.
pub fn block_inventory(design: &BlockDesign) -> Result<BlockInventory> {
    block_inventory_of(
        &design.top,
        &design.modules,
        &design.declarations,
        &design.tree,
    )
}

/// Evaluate the scripts of `project` once, against the block structure alone: the same scripts,
/// limits and enabled properties as `verilog_constraints::prepare`, and no inventory of the
/// design's objects, so the cost does not depend on the instance count. An object query outside a
/// `current_block` body is refused naming the command and its line.
pub fn evaluate(project: &Project, design: &BlockDesign) -> Result<Evaluated> {
    evaluate_with(project, design, block_inventory)
}

/// [`evaluate`] with the block inventory of the step before 4b.3d, every bit listed: the oracle of
/// the law test that a bus and its bits give the same result.
#[doc(hidden)]
pub fn evaluate_per_bit(project: &Project, design: &BlockDesign) -> Result<Evaluated> {
    evaluate_with(project, design, |design| {
        crate::verilog_constraints::per_bit_block_inventory(
            &design.top,
            &design.modules,
            &design.declarations,
            &design.tree,
        )
    })
}

fn evaluate_with(
    project: &Project,
    design: &BlockDesign,
    inventory: impl Fn(&BlockDesign) -> Result<BlockInventory>,
) -> Result<Evaluated> {
    project.verify_configuration()?;
    if project.manifest.constraints.is_empty() {
        return Ok(Evaluated {
            root: ConstraintSet {
                profile: fabric_verilog::tcl_tool::TCL_PROFILE.into(),
                tcl_version: "not_invoked".into(),
                source_documents: Default::default(),
                domains: Default::default(),
                planes: Default::default(),
                contracts: Default::default(),
                wiring_rules: Default::default(),
                obligations: Vec::new(),
            },
            scoped: Vec::new(),
            scoped_domains: Vec::new(),
            commands: 0,
            bodies: 0,
            elapsed: std::time::Duration::ZERO,
            peak_memory_bytes: 0,
        });
    }
    let scripts = authored_scripts(project, &design.evidence)?;
    let limits = constraint_limits(&project.manifest.resource_budgets, enabled_properties());
    let blocks = inventory(design)?;
    fabric_model::stage_timing::mark("block_inventory_built");
    let evaluated = fabric_verilog::constraints::evaluate_blocks_only(&blocks, &scripts, &limits)
        .map_err(|error| {
        match error.downcast_ref::<fabric_verilog::constraints::BlocksOnlyRefusal>() {
            Some(refusal) => super::uncomposed::Uncomposed::new(refusal.to_string()).into(),
            None => as_rejection(error),
        }
    })?;
    fabric_model::stage_timing::mark(&format!(
        "constraint_tcl scoped commands={} bodies={} root_obligations={} scoped_clauses={} scoped_domains={} tcl_seconds={:.3} tcl_peak_rss_mb={}",
        evaluated.commands,
        evaluated.bodies,
        evaluated.root.obligations.len(),
        evaluated.scoped.len(),
        evaluated.scoped_domains.len(),
        evaluated.elapsed.as_secs_f64(),
        evaluated.peak_memory_bytes / (1024 * 1024)
    ));
    Ok(evaluated)
}

// ---------------------------------------------------------------------------------------------
// Sets

/// The sets of one clause in the engine's form.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClauseSets {
    pub target: Option<RelSet>,
    pub values: Vec<RelSet>,
}

/// `ScopedSets` value: the nodes of every set a scoped clause names, shared by digest, and each
/// clause's sets by its index in `Evaluated::scoped`. The arena grows while facts are cut, behind
/// a lock: a cut of a set into the part a term consumes and the parts that go below it.
#[derive(Debug)]
pub struct Sets {
    pub arena: std::sync::Mutex<SetArena>,
    pub clauses: Vec<ClauseSets>,
}

impl Sets {
    pub fn arena(&self) -> std::sync::MutexGuard<'_, SetArena> {
        self.arena.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// `ScopedSets`: the sets the scoped clauses name, rebuilt from their patterns over the block
/// structure and checked against their digests.
pub struct ScopedSets;

/// The Tcl inventory orders names lexically to keep its set digest stable.
/// Resolve its edges back to the native cell slots before folding any set.
fn inventory_cell_slots(cx: &BuildCx<'_>, blocks: &BlockInventory) -> Result<Vec<Vec<LocalCell>>> {
    blocks
        .terms
        .iter()
        .enumerate()
        .map(|(index, inventory)| {
            let term = TermKey(u32::try_from(index)?);
            let paths = cx.ids().paths(term);
            let by_name: HashMap<_, _> = (0..paths.len())
                .map(|index| {
                    let cell = LocalCell(index as u32);
                    (paths.render(cell), cell)
                })
                .collect();
            inventory
                .cells
                .iter()
                .map(|(name, child)| {
                    let cell = *by_name.get(name).with_context(|| {
                        format!(
                            "constraint inventory names missing cell {name} of {}",
                            inventory.label
                        )
                    })?;
                    ensure!(
                        *child == Some(cx.ids().child(term, cell).0),
                        "constraint inventory disagrees on the child term of {name} in {}",
                        inventory.label
                    );
                    Ok(cell)
                })
                .collect()
        })
        .collect()
}

impl Fact for ScopedSets {
    type Key = Whole;
    type Value = Sets;
    const NAME: &'static str = "ScopedSets";

    fn compute(cx: &BuildCx<'_>, _: Whole) -> Result<Sets> {
        let mut arena = SetArena::new();
        let mut clauses = Vec::new();
        if let Some(evaluated) = cx.scoped() {
            let mut blocks = None;
            for clause in &evaluated.scoped {
                let mut sets = ClauseSets::default();
                if clause.has_set() {
                    if blocks.is_none() {
                        let inventory = block_inventory(cx.design())?;
                        let local_cells = inventory_cell_slots(cx, &inventory)?;
                        blocks = Some((inventory, local_cells));
                    }
                    let (blocks, local_cells) = blocks.as_ref().expect("built above");
                    if let ClauseTarget::Set(target) = &clause.obligation.target {
                        sets.target = arena.add_ref(blocks, target, u64::MAX, local_cells)?;
                    }
                    for set in &clause.value_sets {
                        sets.values
                            .extend(arena.add_ref(blocks, set, u64::MAX, local_cells)?);
                    }
                    sets.values.sort();
                    sets.values.dedup();
                }
                clauses.push(sets);
            }
        }
        Ok(Sets {
            arena: std::sync::Mutex::new(arena),
            clauses,
        })
    }
}

/// Resolve the one structural member required by a singleton property under its authoring term.
pub(crate) fn singleton_selector(
    cx: &BuildCx<'_>,
    index: usize,
    clause: &fabric_verilog::constraints::ScopedObligation,
) -> Result<String> {
    if let ClauseTarget::Name(name) = &clause.obligation.target {
        return Ok(name.clone());
    }
    let sets = cx.get::<ScopedSets>(Whole)?;
    let set = sets.clauses[index]
        .target
        .as_ref()
        .context("missing singleton selector set")?;
    let arena = sets.arena();
    ensure!(
        arena.count(&set.digest) == 1,
        "property {} requires exactly one target",
        clause.obligation.property.name()
    );
    let mut members = Vec::with_capacity(1);
    arena.members(&set.digest, &mut members);
    let (chain, tail) = members.pop().context("empty singleton selector set")?;
    let owner = render_chain(cx.ids(), &chain);
    Ok(match tail {
        Some(tail) if owner.is_empty() => tail,
        Some(tail) => format!("{owner}/{tail}"),
        None => owner,
    })
}

// ---------------------------------------------------------------------------------------------
// The index

/// A placement- or board-family clause below its authoring term, and the clause it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SFact {
    pub fact: RelFact,
    /// The index into `Evaluated::scoped`; [`ROOT_SOURCE`] plus the index into
    /// `Evaluated::root.obligations` for a clause of the root scope; or `u32::MAX` for a start unit
    /// the resolver selected.
    pub source: u32,
}

/// The high bit of a clause source that marks a clause of the root scope (outside every body).
pub const ROOT_SOURCE: u32 = 1 << 31;

/// Where the clause `source` was written, if a clause wrote it.
fn clause_description(cx: &BuildCx<'_>, source: u32) -> Option<String> {
    let evaluated = cx.scoped()?;
    if source == u32::MAX {
        None
    } else if source & ROOT_SOURCE != 0 {
        evaluated
            .root
            .obligations
            .get((source & !ROOT_SOURCE) as usize)
            .map(ConstraintObligation::source_description)
    } else {
        evaluated
            .scoped
            .get(source as usize)
            .map(|c| c.obligation.source_description())
    }
}

/// `ScopedIndex` value: every clause of the scoped constraints by authoring term.
#[derive(Debug, Default)]
pub struct Indexed {
    /// The frames each term authors.
    pub frames: Vec<Vec<Frame>>,
    /// The origin of each frame, parallel to `frames`.
    pub frame_sources: Vec<Vec<u32>>,
    /// The placement- and board-family facts each term authors.
    pub facts: Vec<Vec<SFact>>,
    /// Clauses written in bodies.
    pub obligations: usize,
    /// Clauses outside every body (planes, contracts and domain requirements of the root).
    pub root_obligations: usize,
    /// Body clauses resolved to cells, and body clauses that name none (domains, nets).
    pub resolved: usize,
    pub unresolved: usize,
    pub by_property: BTreeMap<ConstraintProperty, PropertyStat>,
}

/// `ScopedIndex`: one pass over the clauses written in bodies, resolved below their term.
pub struct ScopedIndex;

/// A path of a clause value below `term`: `""` is the block itself.
fn resolve_value(cx: &BuildCx<'_>, term: TermKey, path: &str) -> Result<Option<Resolved>> {
    if path.is_empty() {
        return Ok(Some(Resolved {
            chain: Vec::new(),
            tail: String::new(),
        }));
    }
    resolve_from(cx, term, path)
}

impl Fact for ScopedIndex {
    type Key = Whole;
    type Value = Indexed;
    const NAME: &'static str = "ScopedIndex";

    fn compute(cx: &BuildCx<'_>, _: Whole) -> Result<Indexed> {
        let ids = cx.ids();
        let n = ids.len();
        let mut index = Indexed {
            frames: vec![Vec::new(); n],
            frame_sources: vec![Vec::new(); n],
            facts: vec![Vec::new(); n],
            ..Indexed::default()
        };
        let Some(evaluated) = cx.scoped() else {
            return Ok(index);
        };
        index.root_obligations = evaluated.root.obligations.len();
        let one = |cx: &BuildCx<'_>,
                   index: &mut Indexed,
                   source: u32,
                   term: TermKey,
                   obligation: &ScopedClause,
                   sets: &ClauseSets|
         -> Result<()> {
            index.obligations += 1;
            let stat = index.by_property.entry(obligation.property).or_default();
            stat.obligations += 1;
            let family = super::constraints::family(obligation.property);
            if !matches!(
                obligation.kind,
                ObjectKind::Cell | ObjectKind::Port | ObjectKind::Pin
            ) {
                index.unresolved += 1;
                return Ok(());
            }
            let at = || {
                format!(
                    "{} on {} in block {} ({})",
                    obligation.property.name(),
                    obligation.target.text(),
                    ids.name(term),
                    obligation.source_description()
                )
            };
            let has_target_set = matches!(obligation.target, ClauseTarget::Set(_));
            if has_target_set && sets.target.is_none() {
                // A set with no member: the clause holds for nothing.
                index.resolved += 1;
                index
                    .by_property
                    .entry(obligation.property)
                    .or_default()
                    .resolved += 1;
                return Ok(());
            }
            let target = match &obligation.target {
                ClauseTarget::Set(_) => None,
                ClauseTarget::Name(name) if name.is_empty() => None,
                ClauseTarget::Name(name) => resolve_from(cx, term, name)?,
            };
            let mut values = Vec::new();
            let mut whole = target.is_some() || has_target_set;
            for path in value_paths(&obligation.value) {
                match resolve_value(cx, term, path)? {
                    Some(resolved) => values.push(resolved),
                    None => whole = false,
                }
            }
            if !whole {
                ensure!(
                    !matches!(
                        family,
                        super::constraints::Family::Placement | super::constraints::Family::Frame
                    ),
                    "{}: a placement clause names no cell",
                    at()
                );
                index.unresolved += 1;
                return Ok(());
            }
            index.resolved += 1;
            index
                .by_property
                .entry(obligation.property)
                .or_default()
                .resolved += 1;
            match family {
                super::constraints::Family::Frame => {
                    ensure!(
                        matches!(
                            obligation.value,
                            ConstraintValue::PositionMm { .. }
                                | ConstraintValue::RotationUdeg { .. }
                                | ConstraintValue::OrientationAxes { .. }
                        ),
                        "{}: {} holds no value of its kind",
                        at(),
                        obligation.property.name()
                    );
                    ensure!(
                        obligation.kind == ObjectKind::Cell,
                        "{}: {} requires a cell",
                        at(),
                        obligation.property.name()
                    );
                    // The cells a frame clause positions: one, or the members of a set (one frame
                    // each, below the term that wrote the clause).
                    let mut chains: Vec<Chain> = Vec::new();
                    match (&sets.target, target) {
                        (Some(set), _) => {
                            let all = cx.get::<ScopedSets>(Whole)?;
                            let mut members = Vec::new();
                            all.arena().members(&set.digest, &mut members);
                            for (chain, tail) in members {
                                ensure!(
                                    tail.is_none() && !chain.is_empty(),
                                    "{}: {} requires a cell",
                                    at(),
                                    obligation.property.name()
                                );
                                chains.push(chain);
                            }
                        }
                        (None, Some(target)) => {
                            ensure!(
                                target.tail.is_empty(),
                                "{}: {} requires a cell",
                                at(),
                                obligation.property.name()
                            );
                            chains.push(target.chain);
                        }
                        (None, None) => {}
                    }
                    for chain in chains {
                        let slot = Frame::record(
                            &mut index.frames[term.index()],
                            &chain,
                            &obligation.value,
                        )?;
                        if slot == index.frame_sources[term.index()].len() {
                            index.frame_sources[term.index()].push(source);
                        }
                    }
                }
                super::constraints::Family::Placement | super::constraints::Family::Board => {
                    let (path, target_set) = match (&sets.target, target) {
                        (Some(set), _) => (
                            RelPath {
                                chain: Vec::new(),
                                tail: String::new(),
                            },
                            Some(set.clone()),
                        ),
                        (None, Some(target)) => (
                            RelPath {
                                chain: target.chain,
                                tail: target.tail,
                            },
                            None,
                        ),
                        (None, None) => unreachable!("a clause that is whole has a target"),
                    };
                    if obligation.property == ConstraintProperty::Row {
                        ensure!(
                            obligation.kind == ObjectKind::Cell,
                            "{}: RT_ROW requires a cell target",
                            at()
                        );
                        ensure!(
                            values.len() == 1 && sets.values.is_empty(),
                            "{}: RT_ROW requires exactly one ordinary ancestor scope",
                            at()
                        );
                        let scope_term = if values[0].chain.is_empty() {
                            term
                        } else {
                            super::constraints::term_of(ids, &values[0].chain)
                        };
                        let scope_bound = cx.get::<Bound>(scope_term)?;
                        ensure!(
                            values[0].tail.is_empty()
                                && bound_of(&scope_bound)
                                    .is_none_or(|b| b.specification.kind == ComponentKind::Row),
                            "{}: RT_ROW requires an ordinary HDL scope or specified Row",
                            at()
                        );
                        if target_set.is_none() {
                            let target_term = if path.chain.is_empty() {
                                term
                            } else {
                                super::constraints::term_of(ids, &path.chain)
                            };
                            let target_bound = cx.get::<Bound>(target_term)?;
                            ensure!(
                                path.tail.is_empty()
                                    && bound_of(&target_bound).is_some_and(|b| {
                                        b.specification.kind == ComponentKind::Rack
                                    }),
                                "{}: RT_ROW requires a physical rack target",
                                at()
                            );
                            ensure!(
                                values[0].chain.len() < path.chain.len()
                                    && path.chain.starts_with(&values[0].chain),
                                "{}: RT_ROW scope must be a strict typed ancestor of the rack",
                                at()
                            );
                        }
                    }
                    index.facts[term.index()].push(SFact {
                        fact: RelFact {
                            target: path,
                            target_set,
                            property: obligation.property,
                            kind: obligation.kind,
                            value: rel_value(&obligation.value, 0, &values),
                            value_sets: sets.values.clone(),
                        },
                        source,
                    });
                }
                super::constraints::Family::Other(_) => {}
            }
            Ok(())
        };
        let all_sets = cx.get::<ScopedSets>(Whole)?;
        for (i, clause) in evaluated.scoped.iter().enumerate() {
            let term = TermKey(clause.term);
            ensure!(
                term.index() < n,
                "a scoped clause names the term {} of {n}",
                clause.term
            );
            let sets = &all_sets.clauses[i];
            one(cx, &mut index, i as u32, term, &clause.obligation, sets)?;
        }
        // The clauses of the root scope (outside every body) that name a cell, pin or port by exact
        // path are clauses of the top block with absolute paths.
        let root = ids.root();
        for (i, obligation) in evaluated.root.obligations.iter().enumerate() {
            if matches!(
                obligation.kind,
                ObjectKind::Cell | ObjectKind::Port | ObjectKind::Pin
            ) {
                one(
                    cx,
                    &mut index,
                    ROOT_SOURCE | i as u32,
                    root,
                    &ScopedClause::named(obligation.clone()),
                    &ClauseSets::default(),
                )?;
            }
        }
        // The start units the resolver selected are absolute clauses of the top block,
        // or folded representative choices when placement cardinality overflows.
        if !cx.folded_placements().is_empty() {
            for pick in cx.folded_placements().iter().filter(|p| !p.pinned) {
                if pick.full_term {
                    index.facts[pick.term.index()].push(SFact {
                        fact: RelFact {
                            target: RelPath {
                                chain: pick.rel_chain.clone(),
                                tail: String::new(),
                            },
                            target_set: None,
                            property: ConstraintProperty::RackU,
                            kind: ObjectKind::Cell,
                            value: RelValue::Unsigned(pick.start_u),
                            value_sets: Vec::new(),
                        },
                        source: u32::MAX,
                    });
                } else {
                    let set = build_range_set(cx, &all_sets, &pick.root_chain, &pick.root_ranges)?;
                    index.facts[root.index()].push(SFact {
                        fact: RelFact {
                            target: RelPath {
                                chain: Vec::new(),
                                tail: String::new(),
                            },
                            target_set: Some(set),
                            property: ConstraintProperty::RackU,
                            kind: ObjectKind::Cell,
                            value: RelValue::Unsigned(pick.start_u),
                            value_sets: Vec::new(),
                        },
                        source: u32::MAX,
                    });
                }
            }
        } else {
            for choice in cx.placement_choices().iter().filter(|c| !c.pinned) {
                let obligation = ConstraintObligation {
                    target: choice.target.clone(),
                    kind: ObjectKind::Cell,
                    property: ConstraintProperty::RackU,
                    value: ConstraintValue::Unsigned(choice.start_u),
                    origins: Vec::new(),
                    is_default: true,
                    scope: None,
                };
                one(
                    cx,
                    &mut index,
                    u32::MAX,
                    root,
                    &ScopedClause::named(obligation),
                    &ClauseSets::default(),
                )?;
            }
        }
        let parents = cx.get::<ScopedParents>(Whole)?;
        let enclosures = cx.get::<super::internal::Enclosures>(Whole)?;
        for level in ids.levels() {
            for &term in level {
                if ids.block(term).placements == 0 || index.facts[term.index()].is_empty() {
                    continue;
                }
                let facts = std::mem::take(&mut index.facts[term.index()]);
                let mut kept = Vec::new();
                let mut promote = Vec::new();
                for sfact in facts {
                    if needs_board_promotion(cx, term, &sfact.fact, &enclosures)? {
                        promote.push(sfact);
                    } else {
                        kept.push(sfact);
                    }
                }
                index.facts[term.index()] = kept;
                if promote.is_empty() {
                    continue;
                }
                for &(parent, ref cells) in &parents[term.index()] {
                    if ids.block(parent).placements == 0 {
                        continue;
                    }
                    for &cell in cells {
                        for sfact in &promote {
                            index.facts[parent.index()]
                                .push(prepend_sfact(parent, cell, sfact, &all_sets));
                        }
                    }
                }
            }
        }
        check_frames(cx, &index)?;
        Ok(index)
    }
}

fn build_range_set(
    cx: &BuildCx<'_>,
    sets: &Sets,
    chain: &Chain,
    ranges: &[Option<(u32, u32)>],
) -> Result<RelSet> {
    use fabric_verilog::constraints::{BlockTermObjects, ObjectKind, SetMode, SetRef};
    use fabric_verilog::constraints_paths::{Kind, PathSets};

    ensure!(
        !chain.is_empty() && chain.len() == ranges.len(),
        "invalid folded placement range chain"
    );
    let ids = cx.ids();
    let mut terms: Vec<BlockTermObjects> = (0..ids.len())
        .map(|i| {
            let t = TermKey(i as u32);
            BlockTermObjects {
                label: ids.name(t).to_owned(),
                module: ids.name(t).to_owned(),
                cells: Vec::new(),
                ports: Vec::new(),
                nets: Vec::new(),
                pins: Vec::new(),
            }
        })
        .collect();
    for (level, &(term, cell)) in chain.iter().enumerate() {
        let expected_child = ids.child(term, cell);
        let range = ranges[level];
        let count = ids.block(term).cells.len();
        let mut cells = Vec::with_capacity(count);
        for index in 0..count {
            let local = LocalCell(index as u32);
            let child = ids.child(term, local);
            let ok = child == expected_child
                && range.is_none_or(|(start, end)| start <= index as u32 && (index as u32) < end);
            let name = if ok { "x".to_owned() } else { "n".to_owned() };
            cells.push((name, Some(child.0)));
        }
        terms[term.index()].cells = cells;
    }
    let inventory = BlockInventory {
        top: ids.root().0,
        declared: Vec::new(),
        terms,
    };
    let set_ref = SetRef {
        kind: ObjectKind::Cell,
        digest: String::new(),
        mode: SetMode::Glob,
        pattern: vec!["x"; chain.len()].join("/"),
        scope: ids.root().0,
    };
    let path_sets = PathSets::of_kind(&inventory, set_ref.compile()?, Kind::Cell, u64::MAX)?;
    sets.arena()
        .add(&inventory, &path_sets, Kind::Cell)
        .context("empty folded placement range set")
}

fn needs_board_promotion(
    cx: &BuildCx<'_>,
    at: TermKey,
    fact: &RelFact,
    enclosures: &[super::internal::Enclosure],
) -> Result<bool> {
    if at == cx.ids().root()
        || !matches!(
            fact.property,
            ConstraintProperty::Placement | ConstraintProperty::NoConnect
        )
    {
        return Ok(false);
    }
    let physical = |kind: ComponentKind| crate::verilog::physical_kind(kind).is_some();
    if fact.target_set.is_none() {
        let chain = &fact.target.chain;
        for &(term, cell) in &chain[..chain.len().saturating_sub(1)] {
            let bound = cx.get::<Bound>(cx.ids().child(term, cell))?;
            if bound_of(&bound).is_some_and(|b| physical(b.specification.kind)) {
                return Ok(false);
            }
        }
    }
    let here = bound_of(&cx.get::<Bound>(at)?).map(|b| b.specification.kind);
    if here.is_some_and(physical) {
        return Ok(false);
    }
    let enclosure = enclosures[at.index()];
    let bare = !enclosure.below_a_part && enclosure.below_none;
    Ok(!bare)
}

fn prepend_sfact(parent: TermKey, cell: LocalCell, fact: &SFact, sets: &Sets) -> SFact {
    let prepend_path = |path: &RelPath| {
        let mut chain = Vec::with_capacity(path.chain.len() + 1);
        chain.push((parent, cell));
        chain.extend_from_slice(&path.chain);
        RelPath {
            chain,
            tail: path.tail.clone(),
        }
    };
    let target = if fact.fact.target_set.is_some() {
        fact.fact.target.clone()
    } else {
        prepend_path(&fact.fact.target)
    };
    let target_set = fact.fact.target_set.as_ref().map(|set| {
        let digest = sets.arena().prepend_cell(parent, cell, &set.digest);
        RelSet {
            kind: set.kind,
            digest,
        }
    });
    let value = match &fact.fact.value {
        RelValue::Cells(paths) => RelValue::Cells(paths.iter().map(prepend_path).collect()),
        RelValue::Pins(paths) => RelValue::Pins(paths.iter().map(prepend_path).collect()),
        other => other.clone(),
    };
    let value_sets = if fact.fact.value_sets.is_empty() {
        Vec::new()
    } else {
        let mut arena = sets.arena();
        fact.fact
            .value_sets
            .iter()
            .map(|set| RelSet {
                kind: set.kind,
                digest: arena.prepend_cell(parent, cell, &set.digest),
            })
            .collect()
    };
    SFact {
        fact: RelFact {
            target,
            target_set,
            property: fact.fact.property,
            kind: fact.fact.kind,
            value,
            value_sets,
        },
        source: fact.source,
    }
}

/// Reconstruct the authored frame clauses for the installed cell whose owners already
/// conflict. Only the error path resolves their scopes and formats the flat candidate rejection.
fn frame_owner_rejection(
    cx: &BuildCx<'_>,
    outer: TermKey,
    inner: TermKey,
    target: &Chain,
    split: usize,
) -> Option<anyhow::Error> {
    let evaluated = cx.scoped()?;
    let (prefix, suffix) = target.split_at(split);
    let outer_path = super::least::least_prefix(cx, outer)?;
    let inner_path = super::least::join(&outer_path, &render_chain(cx.ids(), prefix));
    let outer_name = render_chain(cx.ids(), target);
    let inner_name = render_chain(cx.ids(), suffix);
    let absolute = super::least::join(&outer_path, &outer_name);
    let mut kept: Vec<_> = evaluated
        .root
        .obligations
        .iter()
        .filter(|c| c.target == absolute && crate::verilog_placement::is_frame_property(c.property))
        .cloned()
        .collect();
    let mut placed = Vec::new();
    for (index, scoped) in evaluated.scoped.iter().enumerate() {
        let clause = &scoped.obligation;
        if !crate::verilog_placement::is_frame_property(clause.property) {
            continue;
        }
        let (relative, scope) = if TermKey(scoped.term) == outer {
            (&outer_name, &outer_path)
        } else if TermKey(scoped.term) == inner {
            (&inner_name, &inner_path)
        } else {
            continue;
        };
        if singleton_selector(cx, index, scoped).ok().as_ref() != Some(relative) {
            continue;
        }
        if clause.target.name().is_some() {
            placed.push(crate::constraint_blocks::placed_obligation(clause, scope).ok()?);
        } else {
            let mut root_clause = clause.clone();
            root_clause.target = ClauseTarget::Name(absolute.clone());
            kept.push(root_clause.as_obligation().ok()?);
        }
    }
    match crate::constraint_blocks::merge_placed_obligations(&evaluated.root, kept, placed) {
        Err(error) => Some(crate::verilog_constraints::as_rejection(error)),
        Ok(clauses) => {
            crate::verilog_placement::frame_clauses_from(&evaluated.root, &clauses).err()
        }
    }
}

/// Two blocks that position the same cell are a conflict, whatever the values: a position is
/// relative to the block that wrote it, so two blocks give two origins (the flat expansion's rule
/// for positions). The cell is a chain below the outer block that passes through the inner term.
fn check_frames(cx: &BuildCx<'_>, index: &Indexed) -> Result<()> {
    let ids = cx.ids();
    let mut authored: HashMap<(TermKey, &Chain), (usize, usize)> = HashMap::new();
    for (term, frames) in index.frames.iter().enumerate() {
        for (i, frame) in frames.iter().enumerate() {
            if let Some((other_term, other)) =
                authored.insert((TermKey(term as u32), &frame.target), (term, i))
            {
                bail!(
                    "conflicting {} clauses on {} in block {}",
                    frame.clash(&index.frames[other_term][other]),
                    render_chain(ids, &frame.target),
                    ids.name(TermKey(term as u32))
                );
            }
        }
    }
    for (term, frames) in index.frames.iter().enumerate() {
        for (i, frame) in frames.iter().enumerate() {
            for split in 1..frame.target.len() {
                let inner = ids.child(frame.target[split - 1].0, frame.target[split - 1].1);
                let rest: Chain = frame.target[split..].to_vec();
                if let Some(&(other, j)) = authored.get(&(inner, &rest)) {
                    if let Some(rejection) =
                        frame_owner_rejection(cx, TermKey(term as u32), inner, &frame.target, split)
                    {
                        return Err(rejection);
                    }
                    let describe = |t: usize, k: usize| {
                        let source = index.frame_sources[t][k];
                        let origin = clause_description(cx, source).unwrap_or_default();
                        format!(
                            "{:?} from {origin} (block {})",
                            index.frames[t][k].frame(),
                            ids.name(TermKey(t as u32))
                        )
                    };
                    bail!(
                        "conflicting {} on {} in block {}: {} versus {}; a cell is placed by the one block that owns the frame",
                        frame.clash(&index.frames[other][j]),
                        render_chain(ids, &frame.target),
                        ids.name(TermKey(term as u32)),
                        describe(term, i),
                        describe(other, j)
                    );
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Owners

/// The length of the prefix of a fact's target chain that is the placement owning the record the
/// fact lands in, below the term `at` the fact reached. Zero: `at` itself consumes it. The rules
/// are those of `constraints::ConstraintIndex` with `at` standing for the cell above the chain.
fn owner_len(cx: &BuildCx<'_>, at: TermKey, fact: &RelFact) -> Result<usize> {
    let ids = cx.ids();
    let chain = &fact.target.chain;
    let own = placement_prefix(ids, chain);
    let here = || -> Result<Option<ComponentKind>> {
        let bound = cx.get::<Bound>(at)?;
        Ok(bound_of(&bound).map(|b| b.specification.kind))
    };
    let describe = || {
        format!(
            "{} on {} (in {})",
            fact.property.name(),
            render_chain(ids, chain),
            ids.name(at)
        )
    };
    match fact.property {
        ConstraintProperty::RackU => match nearest_ancestor(cx, chain, ComponentKind::Rack)? {
            Some(rack) => Ok(own.min(rack + 1)),
            None if here()? == Some(ComponentKind::Rack) => Ok(0),
            // A clause of the top block names the target by its absolute path: the words of the
            // flat build.
            None if at == ids.root() => {
                let target_term = super::constraints::term_of(ids, chain);
                let target_bound = cx.get::<Bound>(target_term)?;
                if let Some(bound) = bound_of(&target_bound) {
                    crate::verilog_constraints::ensure_rack_equipment(bound)
                        .with_context(|| format!("RT_RACK_U on {}", render_chain(ids, chain)))?;
                }
                bail!(
                    "RT_RACK_U on {}: rack placement requires an explicit physical rack ancestor",
                    render_chain(ids, chain)
                )
            }
            None => bail!(
                "{}: the rack that holds the device is above the block that wrote the clause; \
                 write it in the rack's block or above it",
                describe()
            ),
        },
        ConstraintProperty::Row => {
            let RelValue::Cells(scopes) = &fact.value else {
                bail!("{}: RT_ROW holds no cell", describe());
            };
            ensure!(
                scopes.len() == 1 && fact.value_sets.is_empty(),
                "{}: RT_ROW requires exactly one ordinary ancestor scope",
                describe()
            );
            let scope = &scopes[0];
            let target_term = if chain.is_empty() {
                at
            } else {
                super::constraints::term_of(ids, chain)
            };
            let target_bound = cx.get::<Bound>(target_term)?;
            ensure!(
                fact.target.tail.is_empty()
                    && bound_of(&target_bound)
                        .is_some_and(|b| b.specification.kind == ComponentKind::Rack),
                "{}: RT_ROW requires a physical rack target",
                describe()
            );
            ensure!(
                scope.tail.is_empty()
                    && scope.chain.len() < chain.len()
                    && chain.starts_with(&scope.chain),
                "{}: RT_ROW scope must be a strict typed ancestor of the rack",
                describe()
            );
            let prefix = placement_prefix(ids, &scope.chain);
            Ok(common(&chain[..own], &scope.chain[..prefix]))
        }
        ConstraintProperty::Placement
        | ConstraintProperty::NoConnect
        | ConstraintProperty::ReferenceDesignator => {
            let physical = |kind: ComponentKind| crate::verilog::physical_kind(kind).is_some();
            for i in (0..chain.len().saturating_sub(1)).rev() {
                let (term, cell) = chain[i];
                let bound = cx.get::<Bound>(ids.child(term, cell))?;
                if bound_of(&bound).is_some_and(|b| physical(b.specification.kind)) {
                    return Ok(own.min(i + 1));
                }
            }
            if here()?.is_some_and(physical) {
                return Ok(0);
            }
            let enclosure = cx.get::<super::internal::Enclosures>(Whole)?[at.index()];
            let bare = !enclosure.below_a_part && enclosure.below_none;
            if here()?.is_some() && bare {
                return Ok(0);
            }
            if bare && here()?.is_none() {
                for i in 0..chain.len() {
                    let (term, cell) = chain[i];
                    if bound_of(&cx.get::<Bound>(ids.child(term, cell))?).is_some() {
                        return Ok(own.min(i + 1));
                    }
                }
                return Ok(own);
            }
            // A designator names a part of any kind and belongs to the block that holds it: with
            // no physical part to own it, that block is the owner.
            if fact.property == ConstraintProperty::ReferenceDesignator {
                return Ok(0);
            }
            bail!(
                "{}: no physical part at or below the block owns the clause; write it in the \
                 block of the part that holds the board or above",
                describe()
            )
        }
        other => bail!("{} is not a placement property", other.name()),
    }
}

/// The value of a fact passed below the cell `cell` of `at`: every cell path of it, and every
/// value set, is made relative to the cell.
fn strip_value(
    cx: &BuildCx<'_>,
    at: TermKey,
    cell: LocalCell,
    value: &RelValue,
    value_sets: &[RelSet],
) -> Result<(RelValue, Vec<RelSet>)> {
    let below = |path: &RelPath| -> Result<RelPath> {
        ensure!(
            path.chain.first() == Some(&(at, cell)),
            "a value path of a fact passed below a cell does not lie below it"
        );
        Ok(RelPath {
            chain: path.chain[1..].to_vec(),
            tail: path.tail.clone(),
        })
    };
    let value = match value {
        RelValue::Cells(paths) => RelValue::Cells(paths.iter().map(below).collect::<Result<_>>()?),
        RelValue::Pins(paths) => RelValue::Pins(paths.iter().map(below).collect::<Result<_>>()?),
        other => other.clone(),
    };
    let mut sets = Vec::with_capacity(value_sets.len());
    if !value_sets.is_empty() {
        let all = cx.get::<ScopedSets>(Whole)?;
        let arena = all.arena();
        for set in value_sets {
            let child = arena.only_below(&set.digest, cell).with_context(|| {
                "a value set of a fact passed below a cell does not lie below it"
            })?;
            sets.push(RelSet {
                kind: set.kind,
                digest: child.to_owned(),
            });
        }
        sets.sort();
        sets.dedup();
    }
    Ok((value, sets))
}

/// `fact` below the cell `cell` of `at`: the chain loses its first cell and every cell path of the
/// value is made relative to it too. A fact whose target is a set is cut by [`cut_set`] instead.
fn strip(cx: &BuildCx<'_>, at: TermKey, cell: LocalCell, fact: &SFact) -> Result<SFact> {
    let path = &fact.fact.target;
    ensure!(
        path.chain.first() == Some(&(at, cell)),
        "a value path of a fact passed below a cell does not lie below it"
    );
    let (value, value_sets) = strip_value(cx, at, cell, &fact.fact.value, &fact.fact.value_sets)?;
    Ok(SFact {
        fact: RelFact {
            target: RelPath {
                chain: path.chain[1..].to_vec(),
                tail: path.tail.clone(),
            },
            target_set: None,
            property: fact.fact.property,
            kind: fact.fact.kind,
            value,
            value_sets,
        },
        source: fact.source,
    })
}

/// A fact whose target is a set, cut at the term `at`: the members the term can own, as the facts
/// on their paths (the normal rules then give each its owner), and, below each own cell, the
/// fact on the set of the members that go below it. The rule is the property's: the deepest
/// rack (rack units), the deepest physical part (board facts) or the cell the scope of an `RT_ROW`
/// passes through. The set is cut by its structure; no member below a repeated term is listed.
#[allow(clippy::type_complexity)]
fn cut_set(
    cx: &BuildCx<'_>,
    at: TermKey,
    fact: &SFact,
) -> Result<(Vec<SFact>, Vec<(LocalCell, SFact)>)> {
    let ids = cx.ids();
    let set = fact.fact.target_set.as_ref().expect("a set fact");
    let all = cx.get::<ScopedSets>(Whole)?;
    let kind_of = |term: TermKey| -> Option<ComponentKind> {
        cx.get::<Bound>(term)
            .ok()
            .and_then(|bound| bound_of(&bound).map(|b| b.specification.kind))
    };
    let cut = {
        let mut arena = all.arena();
        match fact.fact.property {
            ConstraintProperty::RackU => {
                arena.cut_deepest(&set.digest, &|t| kind_of(t) == Some(ComponentKind::Rack))
            }
            ConstraintProperty::Placement
            | ConstraintProperty::NoConnect
            | ConstraintProperty::ReferenceDesignator => {
                let physical = |t: TermKey| {
                    kind_of(t).is_some_and(|k| crate::verilog::physical_kind(k).is_some())
                };
                let mut cut = arena.cut_deepest_of(&set.digest, set.kind, &physical);
                // Members with no physical part above them: at the top block they belong to the
                // outermost specified part of their chain (the rule of `owner_len`), over the
                // root's own rows, which the property's rule then gives to the term of their own
                // placement; elsewhere `owner_len` words the missing part.
                if at == ids.root() && !physical(at) {
                    if let Some(owned) = cut.owned.take() {
                        let more = arena.cut_into_cells(&owned, &|t| ids.block(t).cells.is_empty());
                        cut.owned = more.owned;
                        cut.below.extend(more.below);
                    }
                }
                cut
            }
            ConstraintProperty::Row => {
                ensure!(
                    fact.fact.value_sets.is_empty(),
                    "RT_ROW on a set whose scope is a set is not supported"
                );
                let RelValue::Cells(scopes) = &fact.fact.value else {
                    bail!("RT_ROW holds no cell");
                };
                let along = scopes
                    .first()
                    .and_then(|scope| scope.chain.first())
                    .filter(|(term, _)| *term == at)
                    .map(|(_, cell)| *cell);
                arena.cut_along(&set.digest, along, &|t| ids.block(t).cells.is_empty())
            }
            other => bail!(
                "{} on a set of cells is not a placement property",
                other.name()
            ),
        }
    };
    let mut owned = Vec::new();
    if let Some(digest) = &cut.owned {
        let mut members = Vec::new();
        all.arena().members(digest, &mut members);
        for (mut chain, tail) in members {
            let mut tail = tail.unwrap_or_default();
            if set.kind == ObjectKind::Pin {
                // The Tcl inventory names a child's pin in its parent as `cell/pin`.
                let parent = chain
                    .last()
                    .map_or(at, |&(term, cell)| ids.child(term, cell));
                let target = resolve_from(cx, parent, &tail)?
                    .with_context(|| format!("pin selector member {tail} names no cell"))?;
                chain.extend(target.chain);
                tail = target.tail;
            }
            owned.push(SFact {
                fact: RelFact {
                    target: RelPath { chain, tail },
                    target_set: None,
                    property: fact.fact.property,
                    kind: fact.fact.kind,
                    value: fact.fact.value.clone(),
                    value_sets: fact.fact.value_sets.clone(),
                },
                source: fact.source,
            });
        }
    }
    let mut below = Vec::new();
    for (cell, child) in cut.below {
        let (value, value_sets) =
            strip_value(cx, at, cell, &fact.fact.value, &fact.fact.value_sets)?;
        below.push((
            cell,
            SFact {
                fact: RelFact {
                    target: RelPath {
                        chain: Vec::new(),
                        tail: String::new(),
                    },
                    target_set: Some(RelSet {
                        kind: set.kind,
                        digest: child,
                    }),
                    property: fact.fact.property,
                    kind: fact.fact.kind,
                    value,
                    value_sets,
                },
                source: fact.source,
            },
        ));
    }
    Ok((owned, below))
}

fn origin_of(cx: &BuildCx<'_>, source: u32) -> String {
    clause_description(cx, source)
        .unwrap_or_else(|| "the resolver's selected start unit".to_owned())
}

/// Where the clause that gave `fact` to `term` was written, as the flat build words it: the
/// description of the scoped clause, or, for the flat constraint set, of the last clause on the
/// absolute `target`. `None` for a start unit the resolver selected (no clause wrote it).
pub fn origin_of_fact(
    cx: &BuildCx<'_>,
    term: TermKey,
    context: usize,
    fact: &RelFact,
    target: &str,
) -> Option<String> {
    if cx.scoped().is_some() {
        return clause_description(cx, source_of_fact(cx, term, context, fact)?);
    }
    cx.constraints()?
        .obligations
        .iter()
        .filter(|o| o.property == fact.property && o.target == target)
        .last()
        .map(ConstraintObligation::source_description)
}

/// The source of the clause that gave `fact` to `term` within `context` (see [`SFact::source`]).
pub fn source_of_fact(
    cx: &BuildCx<'_>,
    term: TermKey,
    context: usize,
    fact: &RelFact,
) -> Option<u32> {
    let view = cx.get::<ScopedView>(term).ok()?;
    view.contexts
        .get(context)?
        .owned
        .iter()
        .find(|owned| owned.fact == *fact)
        .map(|owned| owned.source)
}

/// The clause of the scoped constraints a source names, as an obligation; `None` for a start unit
/// the resolver selected.
pub fn obligation_of_source(cx: &BuildCx<'_>, source: u32) -> Option<ConstraintObligation> {
    let evaluated = cx.scoped()?;
    if source == u32::MAX {
        None
    } else if source & ROOT_SOURCE != 0 {
        evaluated
            .root
            .obligations
            .get((source & !ROOT_SOURCE) as usize)
            .cloned()
    } else {
        evaluated
            .scoped
            .get(source as usize)
            .and_then(|c| c.obligation.as_obligation().ok())
    }
}

fn value_text(value: &RelValue) -> String {
    match value {
        RelValue::Unsigned(n) => n.to_string(),
        other => format!("{other:?}"),
    }
}

/// Two lists of facts reaching one term, each sorted, as one sorted list without duplicates. Two
/// clauses on one target and singleton property that disagree are the hard conflict, naming the
/// origin of both.
fn merge(cx: &BuildCx<'_>, at: TermKey, a: &[SFact], b: &[SFact]) -> Result<Vec<SFact>> {
    let mut all: Vec<&SFact> = a.iter().chain(b).collect();
    all.sort_by(|x, y| x.fact.cmp(&y.fact));
    let mut out: Vec<SFact> = Vec::with_capacity(all.len());
    for fact in all {
        if let Some(last) = out.last() {
            if last.fact == fact.fact {
                continue;
            }
            if last.fact.target == fact.fact.target
                && last.fact.target_set == fact.fact.target_set
                && last.fact.property == fact.fact.property
                && last.fact.kind == fact.fact.kind
                && metadata(fact.fact.property).2
            {
                return Err(require_conflict(cx, at, last, fact));
            }
        }
        out.push(fact.clone());
    }
    Ok(out)
}

/// The hard conflict of two clauses on one target and singleton property, worded as the flat
/// build words it (`constraints.tcl` `fail`): the location of the later clause, the property, the
/// absolute target, the earlier value with where it was written, then the later value; as the
/// typed rejection the candidate search wraps (`ConstraintRejection`).
fn require_conflict(cx: &BuildCx<'_>, at: TermKey, a: &SFact, b: &SFact) -> anyhow::Error {
    let line_of = |fact: &SFact| -> Option<(String, Option<u32>)> {
        let obligation = obligation_of_source(cx, fact.source)?;
        let origin = obligation.origins.first()?;
        Some((origin.file.clone(), origin.line))
    };
    // The earlier clause in the script is the one the flat evaluation met first.
    let (old, new) = match (line_of(a), line_of(b)) {
        (Some(x), Some(y)) if y.1 < x.1 => (b, a),
        _ => (a, b),
    };
    let target = &old.fact.target;
    let relative = match (target.chain.is_empty(), target.tail.is_empty()) {
        (_, true) => render_chain(cx.ids(), &target.chain),
        (true, false) => target.tail.clone(),
        (false, false) => format!("{}/{}", render_chain(cx.ids(), &target.chain), target.tail),
    };
    let prefix = super::least::least_prefix(cx, at).unwrap_or_default();
    let absolute = super::least::join(&prefix, &relative);
    // Clauses authored in different blocks meet during scope expansion. Point both
    // diagnostics at this occurrence, including any relative paths inside their values.
    if let Some(evaluated) = cx.scoped() {
        let placed = |fact: &SFact| -> Option<ConstraintObligation> {
            if fact.source & ROOT_SOURCE != 0 {
                return obligation_of_source(cx, fact.source);
            }
            let clause = &evaluated.scoped.get(fact.source as usize)?.obligation;
            let relative = clause.path().ok()?;
            let scope = if relative.is_empty() {
                absolute.as_str()
            } else if relative == absolute {
                ""
            } else {
                absolute.strip_suffix(relative)?.strip_suffix('/')?
            };
            crate::constraint_blocks::placed_obligation(clause, scope).ok()
        };
        if let (Some(first), Some(second)) = (placed(a), placed(b)) {
            if first.scope != second.scope {
                // Root clauses precede the scoped clauses in the flat merge. Each
                // group retains its source order across files and block declarations.
                let order = |source: u32| (source & ROOT_SOURCE == 0, source);
                let (kept, other) = if order(a.source) < order(b.source) {
                    (&first, &second)
                } else {
                    (&second, &first)
                };
                return crate::verilog_constraints::as_rejection(
                    crate::constraint_blocks::conflict(&evaluated.root, kept, other),
                );
            }
        }
    }
    let text = |value: &RelValue| match value {
        RelValue::Text(text) => text.clone(),
        other => value_text(other),
    };
    let place = |fact: &SFact| match line_of(fact) {
        Some((file, Some(line))) => (format!("{file}:{line}"), format!("{file} {line}")),
        Some((file, None)) => (file.clone(), file),
        None => (String::new(), origin_of(cx, fact.source)),
    };
    let (_, from) = place(old);
    let (at_new, _) = place(new);
    let words = format!(
        "{at_new}: conflicting {} on {absolute}: {} from {from} versus {}",
        new.fact.property.name(),
        text(&old.fact.value),
        text(&new.fact.value),
    );
    let mut rejection = crate::verilog_constraints::ConstraintRejection::new(words);
    if let (Some(first), Some(second), Some(evaluated)) = (
        obligation_of_source(cx, old.source),
        obligation_of_source(cx, new.source),
        cx.scoped(),
    ) {
        rejection = rejection.with_obligations([&first, &second], &evaluated.root);
    }
    rejection.into()
}

/// The facts of a term's context split: the ones it consumes (owner zero) and, by cell, the ones
/// that go below, already relative to the cell.
#[allow(clippy::type_complexity)]
fn partition(
    cx: &BuildCx<'_>,
    at: TermKey,
    facts: &[SFact],
) -> Result<(Vec<SFact>, BTreeMap<LocalCell, Vec<SFact>>)> {
    let mut owned = Vec::new();
    let mut below: BTreeMap<LocalCell, Vec<SFact>> = BTreeMap::new();
    // A set fact is cut first: its members this term can own become facts on their paths, and the
    // rest goes below as sets.
    let mut paths: Vec<SFact> = Vec::new();
    for fact in facts {
        if fact.fact.target_set.is_some() {
            let (own, down) = cut_set(cx, at, fact)?;
            paths.extend(own);
            for (cell, set_fact) in down {
                below.entry(cell).or_default().push(set_fact);
            }
        } else {
            paths.push(fact.clone());
        }
    }
    for fact in &paths {
        let owner = owner_len(cx, at, &fact.fact).inspect_err(|_| {
            if at == cx.ids().root() && fact.fact.property == ConstraintProperty::RackU {
                cx.note_overlap(super::classes::OverlapDetail {
                    rack: None,
                    sides: vec![super::classes::OverlapSide {
                        target: render_chain(cx.ids(), &fact.fact.target.chain),
                        start_u: match fact.fact.value {
                            RelValue::Unsigned(start) => start,
                            _ => 0,
                        },
                        source: Some(fact.source),
                    }],
                });
            }
        })?;
        if owner == 0 {
            owned.push(fact.clone());
        } else {
            let (term, cell) = fact.fact.target.chain[0];
            ensure!(
                term == at,
                "a fact reached {} through the cell of another term",
                cx.ids().name(at)
            );
            below
                .entry(cell)
                .or_default()
                .push(strip(cx, at, cell, fact)?);
        }
    }
    for list in below.values_mut() {
        list.sort_by(|x, y| x.fact.cmp(&y.fact));
        list.dedup_by(|x, y| x.fact == y.fact);
    }
    Ok((owned, below))
}

// ---------------------------------------------------------------------------------------------
// Contexts

/// What reaches one group of a term's placements.
#[derive(Debug, Clone)]
pub struct ViewContext {
    /// The terminal ends shared by these placements, indexed in the term's end contexts.
    pub terminal_context: u32,
    /// Every fact that reaches the placements, sorted.
    pub facts: Vec<SFact>,
    /// The ones the term consumes itself.
    pub owned: Vec<SFact>,
    /// The ones that go below a cell of the term, relative to that cell.
    pub below: BTreeMap<LocalCell, Vec<SFact>>,
    /// How many placements of the term this context stands for.
    pub weight: u128,
    /// The first of them in placement order (depth first, cell order), as a chain from the root.
    pub first: Chain,
    /// Where its placements come from: the contexts of the parent terms and the runs of their cells
    /// that instantiate this term and share this context (empty for the root).
    pub edges: Vec<ContextEdge>,
    /// Whether this placement context lies under a `Row`.
    pub under_row: bool,
}

/// `ScopedView` value. `contexts[i]` is the context of ordinal `i`: the order is the depth-first
/// order of the first placements, which is the canonical ordinal of [`fabric_model::variants`].
#[derive(Debug, Clone, Default)]
pub struct ViewValue {
    pub contexts: Vec<ViewContext>,
}

impl ViewValue {
    /// The contexts as variants of `term`, in ordinal order.
    pub fn variants(
        &self,
        term: TermKey,
        ends: Option<&[super::terminal_ends::EndContext]>,
    ) -> Vec<Variant> {
        let has_mixed_rows =
            self.contexts.iter().any(|c| c.under_row) && self.contexts.iter().any(|c| !c.under_row);
        self.contexts
            .iter()
            .enumerate()
            .map(|(ordinal, c)| {
                let mut facts: Vec<String> =
                    c.facts.iter().map(|f| format!("{:?}", f.fact)).collect();
                if let Some(ends) = ends {
                    ends[c.terminal_context as usize].append_fact_texts(&mut facts);
                }
                if has_mixed_rows && c.under_row {
                    facts.push("under_row".to_owned());
                }
                let mut v = Variant::new(
                    term.0,
                    facts,
                    c.weight,
                    c.first.iter().map(|(_, cell)| cell.0).collect(),
                    c.edges.clone(),
                );
                v.key.ordinal = ordinal as u32;
                v
            })
            .collect()
    }
}

/// `ScopedParents`: the cells of each term that instantiate it, by parent term.
pub struct ScopedParents;

type Parents = Vec<Vec<(TermKey, Vec<LocalCell>)>>;

impl Fact for ScopedParents {
    type Key = Whole;
    type Value = Parents;
    const NAME: &'static str = "ScopedParents";

    fn compute(cx: &BuildCx<'_>, _: Whole) -> Result<Parents> {
        let ids = cx.ids();
        let mut out: Vec<BTreeMap<TermKey, Vec<LocalCell>>> = vec![BTreeMap::new(); ids.len()];
        for parent in ids.keys() {
            for index in 0..ids.block(parent).cells.len() {
                let cell = LocalCell(index as u32);
                out[ids.child(parent, cell).index()]
                    .entry(parent)
                    .or_default()
                    .push(cell);
            }
        }
        Ok(out.into_iter().map(|m| m.into_iter().collect()).collect())
    }
}

fn earlier(a: &Chain, b: &Chain) -> bool {
    a.iter().map(|(_, c)| c.0).lt(b.iter().map(|(_, c)| c.0))
}

/// Whether any term with non-empty `natural_racks` sits both under a typed `Row` and outside one.
/// Uses `Bound` only (never `Parts`) so it cannot cycle when `Parts` requests `RowSelection`.
pub(crate) fn has_mixed_row_racks(cx: &BuildCx<'_>) -> Result<bool> {
    let ids = cx.ids();
    let mut contexts = vec![(false, false); ids.len()];
    contexts[ids.root().0 as usize] = (true, false);
    let mut order: Vec<_> = ids.keys().collect();
    order.sort_by_key(|term| std::cmp::Reverse(ids.block(*term).height));
    let mut is_row = vec![false; ids.len()];
    let mut is_rack = vec![false; ids.len()];
    for &term in &order {
        let own = cx.get::<Bound>(term)?;
        if let Some(b) = bound_of(&own) {
            is_row[term.0 as usize] = b.specification.kind == ComponentKind::Row;
            is_rack[term.0 as usize] = b.specification.kind == ComponentKind::Rack;
        }
    }
    for &term in &order {
        let here = if is_row[term.0 as usize] {
            (false, true)
        } else {
            contexts[term.0 as usize]
        };
        for index in 0..ids.block(term).cells.len() {
            let child = ids.child(term, LocalCell(index as u32)).0 as usize;
            contexts[child].0 |= here.0;
            contexts[child].1 |= here.1;
        }
    }
    for term in ids.keys() {
        let idx = term.0 as usize;
        if contexts[idx] != (true, true) {
            continue;
        }
        let holds_natural_rack = (is_rack[idx] && !ids.block(term).cells.is_empty())
            || (0..ids.block(term).cells.len()).any(|i| {
                let child = ids.child(term, LocalCell(i as u32));
                is_rack[child.0 as usize] && ids.block(child).cells.is_empty()
            });
        if holds_natural_rack {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `ScopedView`: the contexts of a term, from the contexts of its parents.
pub struct ScopedView;

impl Fact for ScopedView {
    type Key = TermKey;
    type Value = ViewValue;
    const NAME: &'static str = "ScopedView";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<ViewValue> {
        let ids = cx.ids();
        let index = cx.get::<ScopedIndex>(Whole)?;
        let ends = super::terminal_ends::terminal_end_contexts(cx)?;
        let variable_ends = ends.as_ref().filter(|ends| ends.needs_variants());
        let split_rows = has_mixed_row_racks(cx)?;
        let own = &index.facts[term.index()];
        let mut own_sorted: Vec<SFact> = own.clone();
        own_sorted.sort_by(|x, y| x.fact.cmp(&y.fact));
        let mut by_list: BTreeMap<(u32, bool, Vec<RelFact>), usize> = BTreeMap::new();
        let mut contexts: Vec<ViewContext> = Vec::new();
        // Per context: the cells of each (parent term, parent context) that reach it.
        let mut cells_of: Vec<BTreeMap<(u32, u32), Vec<u32>>> = Vec::new();
        let mut add = |terminal_context: u32,
                       under_row: bool,
                       facts: Vec<SFact>,
                       weight: u128,
                       first: Chain,
                       from: Option<(u32, u32, u32)>|
         -> Result<()> {
            let row_key = split_rows && under_row;
            let key = (
                terminal_context,
                row_key,
                facts.iter().map(|f| f.fact.clone()).collect(),
            );
            match by_list.get(&key) {
                Some(&at) => {
                    contexts[at].weight += weight;
                    if earlier(&first, &contexts[at].first) {
                        contexts[at].first = first;
                    }
                    if let Some((p, pc, cell)) = from {
                        cells_of[at].entry((p, pc)).or_default().push(cell);
                    }
                }
                None => {
                    let (owned, below) = partition(cx, term, &facts)?;
                    by_list.insert(key, contexts.len());
                    contexts.push(ViewContext {
                        terminal_context,
                        facts,
                        owned,
                        below,
                        weight,
                        first,
                        edges: Vec::new(),
                        under_row: row_key,
                    });
                    let mut by_parent: BTreeMap<(u32, u32), Vec<u32>> = BTreeMap::new();
                    if let Some((p, pc, cell)) = from {
                        by_parent.entry((p, pc)).or_default().push(cell);
                    }
                    cells_of.push(by_parent);
                }
            }
            Ok(())
        };
        if term == ids.root() {
            add(
                0,
                false,
                merge(cx, term, &[], &own_sorted)?,
                1,
                Vec::new(),
                None,
            )?;
        } else {
            let parents = cx.get::<ScopedParents>(Whole)?;
            for (parent, cells) in &parents[term.index()] {
                let view = cx.get::<ScopedView>(*parent)?;
                let parent_bound = cx.get::<Bound>(*parent)?;
                let parent_is_row = bound_of(&parent_bound)
                    .is_some_and(|b| b.specification.kind == ComponentKind::Row);
                let parent_selecting = if !split_rows || parent_is_row || cx.scoped().is_none() {
                    Vec::new()
                } else {
                    row_selection(cx, *parent)?
                };
                for (pctx, context) in view.contexts.iter().enumerate() {
                    for &cell in cells {
                        let passed = context.below.get(&cell).map_or(&[][..], Vec::as_slice);
                        let mut first = context.first.clone();
                        first.push((*parent, cell));
                        let terminal_context = variable_ends.map_or(0, |ends| {
                            ends.child_context(term, *parent, context.terminal_context, cell)
                        });
                        let under_row = context.under_row
                            || parent_is_row
                            || parent_selecting.iter().any(|chain| chain[0].1 == cell);
                        add(
                            terminal_context,
                            under_row,
                            merge(cx, term, passed, &own_sorted)?,
                            context.weight,
                            first,
                            Some((parent.0, pctx as u32, cell.0)),
                        )?;
                    }
                }
            }
        }
        let total: u128 = contexts.iter().map(|c| c.weight).sum();
        ensure!(
            total == ids.block(term).placements,
            "{}: its contexts stand for {total} placements but it is placed {} times",
            ids.name(term),
            ids.block(term).placements
        );
        for (context, by_parent) in contexts.iter_mut().zip(cells_of) {
            for ((parent_term, parent_context), cells) in by_parent {
                for run in runs_of(cells) {
                    context.edges.push(ContextEdge {
                        parent_term,
                        parent_context,
                        cells: run,
                    });
                }
            }
        }
        contexts.sort_by(|a, b| {
            let key = |c: &ViewContext| c.first.iter().map(|(_, c)| c.0).collect::<Vec<_>>();
            key(a).cmp(&key(b))
        });
        Ok(ViewValue { contexts })
    }
}

/// The number of distinct lists of consumed facts among the contexts of a term (the contexts that
/// own nothing count as one list).
pub fn kinds_of(cx: &BuildCx<'_>, term: TermKey) -> Result<usize> {
    let view = cx.get::<ScopedView>(term)?;
    let lists: std::collections::BTreeSet<Vec<&RelFact>> = view
        .contexts
        .iter()
        .map(|c| c.owned.iter().map(|f| &f.fact).collect())
        .collect();
    Ok(lists.len())
}

/// The cells of an ordinary scope whose racks select it with `RT_ROW`, from its contexts: every
/// context must select the same cells, else the term needs variants.
pub fn row_selection(cx: &BuildCx<'_>, term: TermKey) -> Result<Vec<Chain>> {
    let ids = cx.ids();
    let view = cx.get::<ScopedView>(term)?;
    let mut sets: Vec<std::collections::BTreeSet<Chain>> = Vec::new();
    for context in &view.contexts {
        let mut set = std::collections::BTreeSet::new();
        for fact in &context.owned {
            if let Some(chain) = super::constraints::selecting_chain(ids, term, &fact.fact)? {
                set.insert(chain);
            }
        }
        sets.push(set);
    }
    let Some(first) = sets.first() else {
        return Ok(Vec::new());
    };
    ensure!(
        sets.iter().all(|set| set == first),
        "{}: some of its placements select racks with RT_ROW and others do not, or they select different racks; the term needs variants",
        ids.name(term)
    );
    Ok(first.iter().cloned().collect())
}

// ---------------------------------------------------------------------------------------------
// Frames

/// The frames each term authors, as `(key, offset)` rows in key order. The root keeps absolute
/// paths, any other term writes them below `REL`.
pub fn frame_rows(
    cx: &BuildCx<'_>,
    term: TermKey,
) -> Result<Vec<(String, crate::placement_frame::Frame)>> {
    let index = cx.get::<ScopedIndex>(Whole)?;
    let ids = cx.ids();
    let root = term == ids.root();
    let mut rows: Vec<(String, crate::placement_frame::Frame)> = index.frames[term.index()]
        .iter()
        .map(|f| {
            (
                super::constraints::frame_key(ids, root, &f.target),
                f.frame(),
            )
        })
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(rows)
}

// ---------------------------------------------------------------------------------------------
// Domains

/// What the scoped domains are, counted (consuming them is step 4b.6).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DomainStats {
    /// Domains declared in bodies: one per (term, name).
    pub domains: usize,
    /// Pins listed by the domains' own terminals, over the declarations.
    pub own_pins: usize,
    /// References to domains of scopes below (inclusions), over the declarations.
    pub includes: usize,
    /// Domains that some domain includes: pieces, by declaration and by placement.
    pub piece_domains: usize,
    pub piece_instances: u128,
    /// Domains nothing includes (in at least one placement): claims, by declaration and placement.
    pub claim_domains: usize,
    pub claim_instances: u128,
    /// The terminals of every claim: the pins of its own and of each domain it includes, summed
    /// over the placements of the claims.
    pub members: u128,
}

/// `ScopedDomains`: the domains of the scoped constraints, counted without flattening inclusions.
pub struct ScopedDomains;

fn split_reference(reference: &str) -> Result<(&str, &str)> {
    let at = reference
        .rfind(':')
        .with_context(|| format!("domain reference {reference} has no scope"))?;
    Ok((&reference[..at], &reference[at + 1..]))
}

impl Fact for ScopedDomains {
    type Key = Whole;
    type Value = DomainStats;
    const NAME: &'static str = "ScopedDomains";

    fn compute(cx: &BuildCx<'_>, _: Whole) -> Result<DomainStats> {
        let ids = cx.ids();
        let mut stats = DomainStats::default();
        let Some(evaluated) = cx.scoped() else {
            return Ok(stats);
        };
        let mut declared: HashMap<(u32, &str), usize> = HashMap::new();
        for (i, domain) in evaluated.scoped_domains.iter().enumerate() {
            ensure!(
                declared
                    .insert((domain.term, domain.domain.name.as_str()), i)
                    .is_none(),
                "duplicate scoped network domain {} in block {}",
                domain.domain.name,
                ids.name(TermKey(domain.term))
            );
        }
        let mut own: HashMap<(u32, &str), usize> = HashMap::new();
        for (clause_index, clause) in evaluated.scoped.iter().enumerate() {
            if clause.obligation.kind != ObjectKind::Domain
                || clause.obligation.property != ConstraintProperty::ReachabilityTerminals
            {
                continue;
            }
            let target = clause.obligation.path()?;
            let ConstraintValue::PinReferences { pins } = &clause.obligation.value else {
                bail!("RT_REACHABILITY_TERMINALS requires pins");
            };
            let distinct: HashSet<&String> = pins.iter().collect();
            if !declared.contains_key(&(clause.term, target)) {
                // A domain of the root: its terminals are root clauses of the domain build.
                ensure!(
                    evaluated.root.domains.contains_key(target),
                    "clause on undeclared network domain {target}"
                );
                continue;
            }
            // The members of the value's sets count beside its names (a pin named twice by a
            // name and a set, or by two sets, counts twice: sets are counted by structure).
            let in_sets: u128 = if clause.value_sets.is_empty() {
                0
            } else {
                let all = cx.get::<ScopedSets>(Whole)?;
                let arena = all.arena();
                all.clauses[clause_index]
                    .values
                    .iter()
                    .map(|set| arena.count(&set.digest))
                    .sum()
            };
            own.insert((clause.term, target), distinct.len() + in_sets as usize);
        }
        // The child domain each reference names: (term, local name) of the domain it includes.
        let mut refs: Vec<Vec<(TermKey, &str)>> = vec![Vec::new(); evaluated.scoped_domains.len()];
        let mut pieces: HashMap<(TermKey, &str), u128> = HashMap::new();
        for (i, domain) in evaluated.scoped_domains.iter().enumerate() {
            let term = TermKey(domain.term);
            let placements = ids.block(term).placements;
            for reference in &domain.includes {
                let (relative, local) = split_reference(reference)?;
                let resolved = resolve_from(cx, term, relative)?.with_context(|| {
                    format!(
                        "domain {} includes {reference}, whose scope {relative} is not a cell below it",
                        domain.domain.name
                    )
                })?;
                ensure!(
                    resolved.tail.is_empty(),
                    "domain {} includes {reference}, whose scope {relative} is not a cell",
                    domain.domain.name
                );
                let child = term_of(ids, &resolved.chain);
                ensure!(
                    declared.contains_key(&(child.0, local)),
                    "domain {} includes undeclared domain {reference}",
                    domain.domain.name
                );
                refs[i].push((child, local));
                *pieces.entry((child, local)).or_default() += placements;
                stats.includes += 1;
            }
            stats.domains += 1;
            stats.own_pins += own
                .get(&(domain.term, domain.domain.name.as_str()))
                .copied()
                .unwrap_or(0);
        }
        // Members of each domain: its own pins and those of every domain it includes.
        fn members<'a>(
            i: usize,
            evaluated: &'a Evaluated,
            declared: &HashMap<(u32, &'a str), usize>,
            own: &HashMap<(u32, &'a str), usize>,
            refs: &[Vec<(TermKey, &'a str)>],
            memo: &mut HashMap<usize, u128>,
            depth: usize,
        ) -> Result<u128> {
            if let Some(done) = memo.get(&i) {
                return Ok(*done);
            }
            ensure!(depth <= 256, "network domain inclusion is too deep");
            let domain = &evaluated.scoped_domains[i];
            let mut total = own
                .get(&(domain.term, domain.domain.name.as_str()))
                .copied()
                .unwrap_or(0) as u128;
            for (child, local) in &refs[i] {
                total += members(
                    declared[&(child.0, *local)],
                    evaluated,
                    declared,
                    own,
                    refs,
                    memo,
                    depth + 1,
                )?;
            }
            memo.insert(i, total);
            Ok(total)
        }
        let mut memo = HashMap::new();
        for (i, domain) in evaluated.scoped_domains.iter().enumerate() {
            let term = TermKey(domain.term);
            let placements = ids.block(term).placements;
            let piece = pieces
                .get(&(term, domain.domain.name.as_str()))
                .copied()
                .unwrap_or(0);
            ensure!(
                piece <= placements,
                "network domain {} of block {} is included {piece} times but the block is placed {placements} times; a domain is included by at most one domain",
                domain.domain.name,
                ids.name(term)
            );
            let claim = placements - piece;
            if piece > 0 {
                stats.piece_domains += 1;
                stats.piece_instances += piece;
            }
            if claim > 0 {
                stats.claim_domains += 1;
                stats.claim_instances += claim;
                stats.members +=
                    claim * members(i, evaluated, &declared, &own, &refs, &mut memo, 0)?;
            }
        }
        Ok(stats)
    }
}

// ---------------------------------------------------------------------------------------------
// The report

/// What the scoped projection did on one design.
#[derive(Debug, Clone, Default)]
pub struct ScopedReport {
    /// Clauses written in bodies, outside every body, and the body clauses resolved to cells.
    pub obligations: usize,
    pub root_obligations: usize,
    pub resolved: usize,
    pub frames: usize,
    /// Body runs and Tcl commands, wall time and peak memory of the evaluator.
    pub bodies: u64,
    pub commands: u64,
    pub tcl_seconds: f64,
    pub tcl_peak_bytes: u64,
    /// Terms by the number of contexts they have (every term placed at least once).
    pub terms_by_contexts: BTreeMap<usize, usize>,
    /// Terms by the number of distinct kinds of consumed facts (what `shape` sees).
    pub terms_by_kinds: BTreeMap<usize, usize>,
    /// Terms that hold rack rows and have more than one kind of consumed facts.
    pub rack_terms: usize,
    pub rack_terms_with_many_kinds: Vec<String>,
    pub domains: DomainStats,
    pub index_seconds: f64,
    pub view_seconds: f64,
}

/// The scoped report of a build, after the views of every term exist.
pub fn report(cx: &BuildCx<'_>, rack_holders: &[bool]) -> Result<ScopedReport> {
    let evaluated = cx.scoped().context("no scoped constraints")?;
    let ids = cx.ids();
    let started = std::time::Instant::now();
    let index = cx.get::<ScopedIndex>(Whole)?;
    let index_seconds = started.elapsed().as_secs_f64();
    let mut report = ScopedReport {
        obligations: index.obligations,
        root_obligations: index.root_obligations,
        resolved: index.resolved,
        frames: index.frames.iter().map(Vec::len).sum(),
        bodies: evaluated.bodies,
        commands: evaluated.commands,
        tcl_seconds: evaluated.elapsed.as_secs_f64(),
        tcl_peak_bytes: evaluated.peak_memory_bytes,
        index_seconds,
        ..ScopedReport::default()
    };
    let started = std::time::Instant::now();
    for term in ids.keys() {
        if ids.block(term).placements == 0 {
            continue;
        }
        let view = cx.get::<ScopedView>(term)?;
        *report
            .terms_by_contexts
            .entry(view.contexts.len())
            .or_default() += 1;
        let kinds = kinds_of(cx, term)?;
        *report.terms_by_kinds.entry(kinds).or_default() += 1;
        if rack_holders[term.index()] {
            report.rack_terms += 1;
            if kinds > 1 {
                report
                    .rack_terms_with_many_kinds
                    .push(ids.name(term).to_owned());
            }
        }
    }
    report.view_seconds = started.elapsed().as_secs_f64();
    report.domains = (*cx.get::<ScopedDomains>(Whole)?).clone();
    Ok(report)
}

impl ScopedReport {
    pub fn print(&self, label: &str) {
        let mark = fabric_model::stage_timing::mark;
        mark(&format!(
            "term_scoped {label} tcl_commands={} bodies={} tcl_seconds={:.3} tcl_peak_rss_mb={} \
             scoped_clauses={} root_clauses={} resolved={} frames={} index_seconds={:.3} view_seconds={:.3}",
            self.commands,
            self.bodies,
            self.tcl_seconds,
            self.tcl_peak_bytes / (1024 * 1024),
            self.obligations,
            self.root_obligations,
            self.resolved,
            self.frames,
            self.index_seconds,
            self.view_seconds
        ));
        mark(&format!(
            "term_scoped_contexts {label} terms_by_contexts={:?} terms_by_kinds={:?} rack_terms={} rack_terms_with_many_kinds={:?}",
            self.terms_by_contexts,
            self.terms_by_kinds,
            self.rack_terms,
            self.rack_terms_with_many_kinds
        ));
        let d = &self.domains;
        mark(&format!(
            "term_scoped_domains {label} domains={} own_pins={} includes={} piece_domains={} piece_instances={} claim_domains={} claim_instances={} members={}",
            d.domains,
            d.own_pins,
            d.includes,
            d.piece_domains,
            d.piece_instances,
            d.claim_domains,
            d.claim_instances,
            d.members
        ));
    }
}
