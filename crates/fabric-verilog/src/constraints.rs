//! Restricted Tcl execution; declarative types live in the tool-free design contract.
pub use fabric_design::constraints::*;
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct ConstraintLimits {
    pub command_limit: u64,
    /// Hang watchdog only; expiry is an environment failure, not a resource verdict.
    pub wall_time: Duration,
    pub max_script_bytes: usize,
    pub max_output_bytes: usize,
    pub max_memory_bytes: usize,
    /// Bits one `-glob` or `-regexp` query inside a `current_block` body may enumerate from the
    /// buses it can match (`constraint_pattern_bits`).
    pub pattern_bits: u64,
    pub enabled_properties: BTreeSet<ConstraintProperty>,
}
impl Default for ConstraintLimits {
    fn default() -> Self {
        Self {
            command_limit: 100_000,
            wall_time: crate::watchdog::DEFAULT_WATCHDOG,
            max_script_bytes: 1024 * 1024,
            max_output_bytes: 8 * 1024 * 1024,
            max_memory_bytes: 256 * 1024 * 1024,
            pattern_bits: 1_000_000,
            enabled_properties: BTreeSet::new(),
        }
    }
}
impl ConstraintLimits {
    /// Apply a project's authored Tcl budgets (RT-ARCH-143). Absent budgets keep
    /// these limits. Every evaluation of one project's constraints, including
    /// trusted replay, must use the same budgets as the original run.
    pub fn with_budgets(mut self, budgets: &fabric_design::project::ResourceBudgets) -> Self {
        if let Some(seconds) = budgets.constraint_seconds {
            self.wall_time = Duration::from_secs(seconds);
        }
        if let Some(commands) = budgets.constraint_commands {
            self.command_limit = commands;
        }
        if let Some(bytes) = budgets.constraint_memory_bytes {
            self.max_memory_bytes = usize::try_from(bytes).unwrap_or(usize::MAX);
        }
        if let Some(bytes) = budgets.constraint_output_bytes {
            self.max_output_bytes = usize::try_from(bytes).unwrap_or(usize::MAX);
        }
        if let Some(bits) = budgets.constraint_pattern_bits {
            self.pattern_bits = bits;
        }
        self
    }
}
/// Interned selector inventory (RT-ARCH-261). Every object path is stored once
/// in one shared arena; rows are ordered and given path ordinals only when the
/// evaluator streams them. Producers append formatted paths directly, so no
/// owned per-object `String`, key copy or path map is ever materialized.
#[derive(Debug, Clone, Default)]
pub struct ObjectInventory {
    arena: String,
    ends: Vec<usize>,
    kinds: Vec<ObjectKind>,
}
impl ObjectInventory {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn len(&self) -> usize {
        self.kinds.len()
    }
    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }
    /// Append one selector whose path is formatted straight into the arena.
    pub fn push_fmt(&mut self, kind: ObjectKind, path: std::fmt::Arguments<'_>) {
        use std::fmt::Write;
        self.arena
            .write_fmt(path)
            .expect("formatting into a String cannot fail");
        self.ends.push(self.arena.len());
        self.kinds.push(kind);
    }
    pub fn push(&mut self, kind: ObjectKind, path: &str) {
        self.push_fmt(kind, format_args!("{path}"));
    }
    /// The path of the object appended at `id`.
    pub fn path(&self, id: usize) -> &str {
        let start = if id == 0 { 0 } else { self.ends[id - 1] };
        &self.arena[start..self.ends[id]]
    }
    pub fn kind(&self, id: usize) -> ObjectKind {
        self.kinds[id]
    }
    fn key(&self, id: u32) -> (ObjectKind, &str) {
        (self.kinds[id as usize], self.path(id as usize))
    }
}

/// The block structure of one design (RT-ARCH-814 step 4b.3), streamed after the object rows: for
/// each term of the block tree, in term order, its own objects and the child term of each own cell.
/// It is the sum of the terms' own objects, never the number of instances. `current_block` needs it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockInventory {
    pub terms: Vec<BlockTermObjects>,
    /// Every module the sources declare, placed in this elaboration or not. A `current_block` on a
    /// declared module that has no term (a generate branch not taken) runs its body zero times.
    pub declared: Vec<String>,
    /// The term of the design's top module: the root scope of a script (a `Q` query reads from it).
    pub top: u32,
}

/// One term (a derived module type of the block tree) as the evaluator sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockTermObjects {
    /// The derived module type, for diagnostics.
    pub label: String,
    /// The authored module name `current_block` selects by.
    pub module: String,
    /// Own cells: the rendered relative path (several `/`-separated segments for a generate scope)
    /// and the term of the cell's module.
    pub cells: Vec<(String, Option<u32>)>,
    /// Pins of the own cells (one bus per port of the cell's module), relative to the term.
    pub pins: Vec<BlockBus>,
    /// The term's own nets, one bus each.
    pub nets: Vec<BlockBus>,
    /// Ports, for the top term only.
    pub ports: Vec<BlockBus>,
}

/// A pin, net or port as one inventory object (RT-ARCH-814 step 4b.3d): its path, its width and its
/// declared range. A bit is the name `path[i]` with `i` inside the range (`offset ..= offset + width
/// - 1`, descending when `upto` is false as in `[7:0]`, ascending as in `[0:7]`); it is resolved by
/// name and index by the evaluator and is never listed. A width of 0 lists the name alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockBus {
    pub path: String,
    pub width: u32,
    pub offset: i64,
    pub upto: bool,
}

/// What a scoped clause is about: a path, or a set of objects named by structure (RT-ARCH-1009).
/// The two are different types so that a reader that treats the target as a path does not compile
/// against a set: it matches, and a set it does not handle yet is an error that names the property
/// and "set target", never a silent skip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClauseTarget {
    /// A path relative to the block of the clause (the block itself is the empty path).
    Name(String),
    /// The objects a pattern selects.
    Set(SetRef),
}

impl ClauseTarget {
    /// The path, for a target that is one.
    pub fn name(&self) -> Option<&str> {
        match self {
            ClauseTarget::Name(name) => Some(name),
            ClauseTarget::Set(_) => None,
        }
    }
    /// The text that stands for the target in an id or a message: the path, or the set's marker.
    pub fn text(&self) -> String {
        match self {
            ClauseTarget::Name(name) => name.clone(),
            ClauseTarget::Set(set) => set.marker(),
        }
    }
}

/// A clause as the evaluator hands it to a reader: a [`ConstraintObligation`] whose target is a
/// [`ClauseTarget`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedClause {
    pub target: ClauseTarget,
    pub kind: ObjectKind,
    pub property: ConstraintProperty,
    pub value: ConstraintValue,
    pub origins: Vec<ConstraintOrigin>,
    pub is_default: bool,
    pub scope: Option<String>,
}

impl ScopedClause {
    /// A clause on a path.
    pub fn named(obligation: ConstraintObligation) -> Self {
        Self {
            target: ClauseTarget::Name(obligation.target),
            kind: obligation.kind,
            property: obligation.property,
            value: obligation.value,
            origins: obligation.origins,
            is_default: obligation.is_default,
            scope: obligation.scope,
        }
    }
    fn with_target(&self, target: String) -> ConstraintObligation {
        ConstraintObligation {
            target,
            kind: self.kind,
            property: self.property,
            value: self.value.clone(),
            origins: self.origins.clone(),
            is_default: self.is_default,
            scope: self.scope.clone(),
        }
    }
    /// The clause as an obligation on a path, for a reader that cannot take a set target: a set
    /// target is an error naming the property.
    pub fn as_obligation(&self) -> anyhow::Result<ConstraintObligation> {
        match &self.target {
            ClauseTarget::Name(name) => Ok(self.with_target(name.clone())),
            ClauseTarget::Set(set) => anyhow::bail!(
                "{} on a set target ({}) is not composed by this reader yet",
                self.property.name(),
                set.marker()
            ),
        }
    }
    /// The path the clause is about, for a reader that takes no set: a set target is an error
    /// naming the property.
    pub fn path(&self) -> anyhow::Result<&str> {
        match &self.target {
            ClauseTarget::Name(name) => Ok(name),
            ClauseTarget::Set(set) => anyhow::bail!(
                "{} on a set target ({}) is not composed by this reader yet",
                self.property.name(),
                set.marker()
            ),
        }
    }
    /// The identity of the clause: that of the obligation, with a set target by its marker.
    pub fn id(&self) -> String {
        self.with_target(self.target.text()).id()
    }
    pub fn source_description(&self) -> String {
        self.origins
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// One obligation written inside a `current_block` body or, for a root-scope clause that names a
/// set, the top term: for the term, with the target and the value paths relative to the block (the
/// block itself is the empty path).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedObligation {
    pub term: u32,
    pub obligation: ScopedClause,
    /// Sets whose members are part of the value, beside the names in the value's own path list
    /// (`CellReferences` / `PinReferences`). Sorted by marker and without repeats, so two scripts
    /// that name the same sets in another order give one obligation.
    pub value_sets: Vec<SetRef>,
}

impl ScopedObligation {
    /// A clause over names only (no set), as every clause was before the `Set` form.
    pub fn named(term: u32, obligation: ConstraintObligation) -> Self {
        Self {
            term,
            obligation: ScopedClause::named(obligation),
            value_sets: Vec::new(),
        }
    }
    /// True when the clause names a set as its target or in its value.
    pub fn has_set(&self) -> bool {
        matches!(self.obligation.target, ClauseTarget::Set(_)) || !self.value_sets.is_empty()
    }
    /// The identity that merges equal clauses: the clause's id plus the sets its value names.
    pub fn identity(&self) -> (u32, String, Vec<String>) {
        (
            self.term,
            self.obligation.id(),
            self.value_sets.iter().map(SetRef::marker).collect(),
        )
    }
}

/// How a set's pattern text is read (`-regexp` or `-glob`, as the Tcl selector was written).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum SetMode {
    Regexp,
    Glob,
}

/// A set of cells, pins, nets or ports named by structure (RT-ARCH-1009, the `Set` form of a
/// scoped obligation): the objects below `scope` that `pattern` selects, as a DAG over the block
/// tree and never as a list of placements.
///
/// It is named two ways at once. `kind` and `digest` are its identity: the digest is the
/// structural digest of the set's `PathSets` (canonical text of term, edges, hits and tails), so
/// two patterns that select the same objects are one set and the same script gives the same digest
/// at any placement count. `mode`, `pattern` and `scope` are how to rebuild its `PathSets`
/// (`PathSets::of_kind` over the block inventory, read from term `scope`); the rebuilt set must
/// have the digest, which a reader checks.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetRef {
    /// `Cell`, `Pin`, `Net` or `Port`.
    pub kind: ObjectKind,
    /// Structural digest of the set (lower-case hex SHA-256).
    pub digest: String,
    pub mode: SetMode,
    /// The selector text, matched against paths relative to `scope`.
    pub pattern: String,
    /// The term the pattern is read from (`0` for a set made outside any `current_block` body).
    pub scope: u32,
}

impl SetRef {
    /// The canonical text that stands for the set in a target, in ids and in fact texts:
    /// `set:<kind>:<digest>`. Never an id of the Tcl session, so two scripts give the same text.
    pub fn marker(&self) -> String {
        format!("set:{}:{}", self.kind_name(), self.digest)
    }
    fn kind_name(&self) -> &'static str {
        match self.kind {
            ObjectKind::Cell => "cell",
            ObjectKind::Pin => "pin",
            ObjectKind::Net => "net",
            ObjectKind::Port => "port",
            _ => "other",
        }
    }
    /// The `PathSets` kind of the set, or `None` for an object kind that is not a path set.
    pub fn path_kind(&self) -> Option<crate::constraints_paths::Kind> {
        use crate::constraints_paths::Kind;
        match self.kind {
            ObjectKind::Cell => Some(Kind::Cell),
            ObjectKind::Pin => Some(Kind::Pin),
            ObjectKind::Net => Some(Kind::Net),
            ObjectKind::Port => Some(Kind::Port),
            _ => None,
        }
    }
    /// The selector, compiled.
    pub fn compile(&self) -> anyhow::Result<crate::constraints_pattern::Pattern> {
        use crate::constraints_pattern::Pattern;
        match self.mode {
            SetMode::Regexp => Pattern::regexp(&self.pattern),
            SetMode::Glob => Pattern::glob(&self.pattern),
        }
    }
}

/// A network domain created inside a `current_block` body: its local name, and the domains of scopes
/// below it (`<relative cell path>:<name>`) whose members it includes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedDomain {
    pub term: u32,
    pub domain: crate::constraint_domains::NetworkDomain,
    pub includes: Vec<String>,
}

/// Everything one evaluation yields: the root constraint set (clauses outside any block) and the
/// clauses and domains written inside `current_block` bodies, kept relative to their term.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evaluated {
    pub root: ConstraintSet,
    pub scoped: Vec<ScopedObligation>,
    pub scoped_domains: Vec<ScopedDomain>,
    /// Tcl commands the author's script ran.
    pub commands: u64,
    /// `current_block` bodies run (one per term of the named module).
    pub bodies: u64,
    /// Wall time of the Tcl process, from spawn to exit.
    pub elapsed: Duration,
    /// Peak resident memory of the Tcl process (`VmHWM`; zero where the host does not report it).
    pub peak_memory_bytes: u64,
}

/// The canonical `(kind, path)` row order of one inventory, with each row's
/// shared path ordinal. Paths are numbered by first appearance in row order.
struct OrderedInventory<'a> {
    inventory: &'a ObjectInventory,
    /// Object ids in canonical row order.
    order: Vec<u32>,
    /// Path ordinal of each row (parallel to `order`).
    ordinals: Vec<u32>,
    /// Object id that first carries each path ordinal.
    unique: Vec<u32>,
    /// Contiguous row ranges, one per present kind, in kind order.
    segments: Vec<(ObjectKind, std::ops::Range<usize>)>,
}
impl<'a> OrderedInventory<'a> {
    fn new(inventory: &'a ObjectInventory) -> anyhow::Result<Self> {
        let count = u32::try_from(inventory.len())
            .map_err(|_| anyhow::anyhow!("constraint object inventory exceeds addressable rows"))?;
        let mut order: Vec<u32> = (0..count).collect();
        // The keys are compared by value and a duplicate is refused below by its (equal) path, so
        // the parallel sort gives the same order, and the same refusal, as the serial one.
        order.par_sort_unstable_by(|a, b| inventory.key(*a).cmp(&inventory.key(*b)));
        if let Some(pair) = order
            .windows(2)
            .find(|pair| inventory.key(pair[0]) == inventory.key(pair[1]))
        {
            anyhow::bail!(
                "duplicate constraint object {}",
                inventory.path(pair[0] as usize)
            );
        }
        let mut segments: Vec<(ObjectKind, std::ops::Range<usize>)> = Vec::new();
        for (row, id) in order.iter().enumerate() {
            let kind = inventory.kinds[*id as usize];
            match segments.last_mut() {
                Some((last, range)) if *last == kind => range.end = row + 1,
                _ => segments.push((kind, row..row + 1)),
            }
        }
        let mut ordinals = vec![0u32; order.len()];
        let mut unique = Vec::new();
        for (index, (_, segment)) in segments.iter().enumerate() {
            // The paths this kind shares with an earlier kind: read from the ordinals of the
            // earlier segments, which are final, so the rows are looked up side by side; the
            // ordinals of new paths are then handed out in row order.
            let shared_rows: Vec<Option<u32>> = segment
                .clone()
                .into_par_iter()
                .map(|row| {
                    let path = inventory.path(order[row] as usize);
                    segments[..index].iter().find_map(|(_, earlier)| {
                        order[earlier.clone()]
                            .binary_search_by(|id| inventory.path(*id as usize).cmp(path))
                            .ok()
                            .map(|offset| ordinals[earlier.start + offset])
                    })
                })
                .collect();
            for (row, shared) in segment.clone().zip(shared_rows) {
                ordinals[row] = match shared {
                    Some(ordinal) => ordinal,
                    None => {
                        unique.push(order[row]);
                        u32::try_from(unique.len() - 1)?
                    }
                };
            }
        }
        Ok(Self {
            inventory,
            order,
            ordinals,
            unique,
            segments,
        })
    }
    /// Canonical row index of an exact `(kind, path)` object.
    fn row(&self, kind: ObjectKind, path: &str) -> Option<usize> {
        self.order
            .binary_search_by(|id| self.inventory.key(*id).cmp(&(kind, path)))
            .ok()
    }
}

/// Program text the evaluator emits around the streamed object snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvaluatorInputs {
    /// Inventory metadata declared before `load_objects`.
    pub before_load: String,
    /// Object facts, defaults and configurability declared after `load_objects`.
    pub after_load: String,
}

/// Constraint-inventory snapshot encoding. The evaluator's loader accepts only this header.
pub const INVENTORY_ENCODING: &str = "computwin.constraint-inventory.v1";

/// Write the exact constraint-inventory object snapshot rows and
/// return the program text that accompanies them. `annotated` objects carry
/// facts, defaults or configurability and must each name an inventory object.
pub fn write_evaluator_inputs(
    inventory: &ObjectInventory,
    annotated: &[&ConstraintObject],
    limits: &ConstraintLimits,
    rows: &mut impl std::io::Write,
) -> anyhow::Result<EvaluatorInputs> {
    let ordered = OrderedInventory::new(inventory)?;
    fabric_model::stage_timing::mark("constraint_inventory_ordered");
    if fabric_model::stage_timing::enabled() {
        eprintln!(
            "stage_timing_detail constraint_inventory unique_paths={} objects={}",
            ordered.unique.len(),
            ordered.order.len()
        );
    }
    // Inert streamed rows avoid retaining a second executable copy of the full
    // selector inventory in Tcl. Paths shared across kinds are decoded once.
    writeln!(rows, "{INVENTORY_ENCODING}")?;
    writeln!(rows, "{}", ordered.unique.len())?;
    // Bound both the serialized path string and its parsed temporary list.
    for chunk in ordered.unique.chunks(4096) {
        for id in chunk {
            write_inventory_element(rows, inventory.path(*id as usize))?;
            write!(rows, " ")?;
        }
        writeln!(rows)?;
    }
    writeln!(rows, "{}", ordered.order.len())?;
    // Bound the transient Tcl row list independently of total inventory.
    // Chunking preserves the original ordinal/handle order and shared paths.
    let mut before_load = String::new();
    for (kind, segment) in &ordered.segments {
        for chunk in ordered.ordinals[segment.clone()].chunks(4096) {
            write!(rows, "{} ", kind_name(*kind))?;
            for ordinal in chunk {
                write!(rows, "{ordinal} ")?;
            }
            writeln!(rows)?;
        }
        // This host metadata follows from the exact complete input walk, not an
        // authored flag. Tcl's sorted string search has different NUL/Unicode
        // behavior across versions; unsafe kinds retain native linear equality.
        let safe = ordered.order[segment.clone()].iter().all(|id| {
            inventory
                .path(*id as usize)
                .bytes()
                .all(|b| (0x20..=0x7e).contains(&b))
        });
        before_load.push_str(&format!(
            "dict set query_binary {} {}\n",
            kind_name(*kind),
            u8::from(safe)
        ));
    }
    let mut rows_annotated = annotated
        .iter()
        .map(|object| {
            ordered
                .row(object.kind, &object.path)
                .map(|row| (row, *object))
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "annotated constraint object {} is not in the inventory",
                        object.path
                    )
                })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    rows_annotated.sort_by_key(|(row, _)| *row);
    anyhow::ensure!(
        rows_annotated.windows(2).all(|pair| pair[0].0 != pair[1].0),
        "duplicate annotated constraint object"
    );
    let mut after_load = String::new();
    for (i, object) in rows_annotated {
        for (bucket, values) in [("facts", &object.facts), ("defaults", &object.defaults)] {
            for (property, value) in values {
                let registered = ConstraintProperty::parse(property)?;
                anyhow::ensure!(
                    limits.enabled_properties.contains(&registered),
                    "unsupported property {property}"
                );
                let (kinds, ty, _) = metadata(registered);
                anyhow::ensure!(
                    kinds
                        .split_whitespace()
                        .any(|kind| kind == kind_name(object.kind)),
                    "property {property} does not apply to {}",
                    object.path
                );
                anyhow::ensure!(
                    matches!(
                        (ty, value),
                        ("unsigned" | "nonnegative", ConstraintValue::Unsigned(_))
                            | ("position", ConstraintValue::PositionMm { .. })
                            | ("position_nm", ConstraintValue::PositionNm { .. })
                            | ("placement", ConstraintValue::Placement { .. })
                            | ("angle_udeg", ConstraintValue::RotationUdeg { .. })
                            | ("orientation", ConstraintValue::OrientationAxes { .. })
                            | ("ratio", ConstraintValue::Ratio { .. })
                            | ("text", ConstraintValue::Text(_))
                            | (
                                "alternatives" | "elements" | "planes" | "pin_pairs",
                                ConstraintValue::Alternatives(_)
                            )
                            | ("domain", ConstraintValue::Text(_))
                            | ("cells", ConstraintValue::CellReferences { .. })
                            | ("pins", ConstraintValue::PinReferences { .. })
                    ),
                    "incorrect default/fact type for {property}"
                );
                anyhow::ensure!(
                    !(bucket == "defaults" && object.facts.contains_key(property)),
                    "property {property} is both a fact and default"
                );
                after_load.push_str(&format!(
                    "dict set {bucket} [list o{i} {}] [normalize {} {} {}]\n",
                    quote(property),
                    quote(property),
                    ty,
                    tcl_value(value)
                ));
            }
        }
        for property in &object.configurable {
            after_load.push_str(&format!(
                "dict set configurable [list o{i} {}] 1\n",
                quote(property)
            ));
        }
    }
    Ok(EvaluatorInputs {
        before_load,
        after_load,
    })
}

/// Write the block section that follows the object rows (see `load_blocks` in `constraints.tcl`):
/// a `blocks <terms>` line, then per term a `term` record and the lines of its own cells (path and
/// child term, -1 for none), pins, nets and ports, at most 4096 elements to a line, then a
/// `declared <modules>` line and the declared module names. A pin, net or port is four elements
/// (name, width, offset, 1 for an ascending range or 0), at most 1024 buses to a line.
pub fn write_block_section(
    blocks: &BlockInventory,
    rows: &mut impl std::io::Write,
) -> anyhow::Result<()> {
    if blocks.terms.is_empty() {
        return Ok(());
    }
    writeln!(rows, "blocks {}", blocks.terms.len())?;
    let count = blocks.terms.len();
    for term in &blocks.terms {
        write!(rows, "term ")?;
        write_inventory_element(rows, &term.label)?;
        write!(rows, " ")?;
        write_inventory_element(rows, &term.module)?;
        writeln!(
            rows,
            " {} {} {} {}",
            term.cells.len(),
            term.pins.len(),
            term.nets.len(),
            term.ports.len()
        )?;
        for chunk in term.cells.chunks(2048) {
            for (path, child) in chunk {
                write_inventory_element(rows, path)?;
                let child = match child {
                    Some(child) => {
                        anyhow::ensure!(
                            (*child as usize) < count,
                            "block cell {path} names child term {child} of {count}"
                        );
                        i64::from(*child)
                    }
                    None => -1,
                };
                write!(rows, " {child} ")?;
            }
            writeln!(rows)?;
        }
        for list in [&term.pins, &term.nets, &term.ports] {
            for chunk in list.chunks(1024) {
                for bus in chunk {
                    write_inventory_element(rows, &bus.path)?;
                    write!(
                        rows,
                        " {} {} {} ",
                        bus.width,
                        bus.offset,
                        u8::from(bus.upto)
                    )?;
                }
                writeln!(rows)?;
            }
        }
    }
    writeln!(rows, "declared {}", blocks.declared.len())?;
    for chunk in blocks.declared.chunks(4096) {
        for module in chunk {
            write_inventory_element(rows, module)?;
            write!(rows, " ")?;
        }
        writeln!(rows)?;
    }
    Ok(())
}

/// Evaluate real Tcl in a safe, resource-bounded child interpreter.
/// Every enabled property requires a corresponding authoritative native validator.
/// The empty default registry deliberately rejects all authored assignments.
pub fn evaluate_constraints(
    objects: &[ConstraintObject],
    scripts: &[ConstraintScript],
    limits: &ConstraintLimits,
) -> anyhow::Result<ConstraintSet> {
    evaluate_with_tool(
        objects,
        scripts,
        limits,
        &crate::tcl_tool::TclTool::ambient(),
    )
}

thread_local! {
    static EVALUATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static CHANNEL_REQUESTS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Requests (`Q`, `E`, `D` lines) the evaluators this thread ran sent over the query channel. An
/// exact selector never sends one; a test pins that no round trip is made per item.
pub fn channel_requests() -> u64 {
    CHANNEL_REQUESTS.with(|count| count.get())
}

thread_local! {
    static CANCELLATION: std::cell::RefCell<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>> =
        const { std::cell::RefCell::new(None) };
}

/// Run `work` on this thread with `flag` as its cancellation: once the flag is set, an evaluation
/// that has not yet started its next long step (writing the inventory, starting the Tcl process)
/// ends with an error instead. The caller sets the flag when it no longer needs the result.
pub fn with_cancellation<T>(
    flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    work: impl FnOnce() -> T,
) -> T {
    let before = CANCELLATION.with(|slot| slot.replace(Some(flag)));
    let value = work();
    CANCELLATION.with(|slot| *slot.borrow_mut() = before);
    value
}

/// The error of an evaluation whose caller no longer needs it.
fn ensure_not_cancelled() -> anyhow::Result<()> {
    let cancelled = CANCELLATION.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
    });
    anyhow::ensure!(!cancelled, "constraint evaluation cancelled");
    Ok(())
}

/// How many times the calling thread has serialized an inventory and run the Tcl evaluator.
/// One elaborated design needs one evaluation however many candidates are searched
/// (RT-ARCH-760); a guard reads this before and after the search.
pub fn evaluations_started() -> usize {
    EVALUATIONS.with(|count| count.get())
}

/// Add `count` evaluations that another thread ran on this thread's behalf, so that
/// [`evaluations_started`] still counts every evaluation of the work this thread asked for.
pub fn credit_evaluations(count: usize) {
    EVALUATIONS.with(|total| total.set(total.get() + count));
}

/// Evaluate authored Tcl against a fact-free interned selector inventory.
pub fn evaluate_inventory(
    inventory: &ObjectInventory,
    scripts: &[ConstraintScript],
    limits: &ConstraintLimits,
) -> anyhow::Result<ConstraintSet> {
    Ok(evaluate_inventory_with_tool(
        inventory,
        &[],
        None,
        scripts,
        limits,
        false,
        &crate::tcl_tool::TclTool::ambient(),
    )?
    .root)
}

/// Evaluate authored Tcl against an interned selector inventory and the design's block structure.
/// `current_block` bodies run once per term; their clauses and domains come back relative to the
/// term in [`Evaluated`], to be repeated over the term's placements by the caller.
pub fn evaluate_inventory_with_blocks(
    inventory: &ObjectInventory,
    blocks: Option<&BlockInventory>,
    scripts: &[ConstraintScript],
    limits: &ConstraintLimits,
) -> anyhow::Result<Evaluated> {
    evaluate_inventory_with_tool(
        inventory,
        &[],
        blocks,
        scripts,
        limits,
        false,
        &crate::tcl_tool::TclTool::ambient(),
    )
}

/// Evaluate authored Tcl against the block structure alone, with no inventory of the design's
/// objects (RT-ARCH-814 step 4b.3b). A `current_block` body sees only its own term, so nothing is
/// proportional to the number of instances. An object query outside a body is answered by the host
/// over the query channel (RT-ARCH-1009): the evaluator holds handles of single objects and of sets,
/// and a clause that names a set comes back as an `SS` record.
pub fn evaluate_blocks_only(
    blocks: &BlockInventory,
    scripts: &[ConstraintScript],
    limits: &ConstraintLimits,
) -> anyhow::Result<Evaluated> {
    evaluate_inventory_with_tool(
        &ObjectInventory::new(),
        &[],
        Some(blocks),
        scripts,
        limits,
        true,
        &crate::tcl_tool::TclTool::ambient(),
    )
}

pub(crate) fn evaluate_with_tool(
    objects: &[ConstraintObject],
    scripts: &[ConstraintScript],
    limits: &ConstraintLimits,
    tool: &crate::tcl_tool::TclTool,
) -> anyhow::Result<ConstraintSet> {
    let mut inventory = ObjectInventory::new();
    for object in objects {
        inventory.push(object.kind, &object.path);
    }
    let annotated = objects
        .iter()
        .filter(|object| {
            !(object.facts.is_empty()
                && object.defaults.is_empty()
                && object.configurable.is_empty())
        })
        .collect::<Vec<_>>();
    Ok(
        evaluate_inventory_with_tool(&inventory, &annotated, None, scripts, limits, false, tool)?
            .root,
    )
}

fn evaluate_inventory_with_tool(
    inventory: &ObjectInventory,
    annotated: &[&ConstraintObject],
    blocks: Option<&BlockInventory>,
    scripts: &[ConstraintScript],
    limits: &ConstraintLimits,
    host_queries: bool,
    tool: &crate::tcl_tool::TclTool,
) -> anyhow::Result<Evaluated> {
    use std::io::Write;
    anyhow::ensure!(
        limits.command_limit > 0 && !limits.wall_time.is_zero(),
        "constraint limits must be positive"
    );
    if !scripts
        .iter()
        .try_fold(0usize, |n, s| n.checked_add(s.source.len()))
        .is_some_and(|n| n <= limits.max_script_bytes)
    {
        return Err(crate::constraint_diagnostics::ConstraintFailure::message(
            crate::constraint_diagnostics::ConstraintFailureClass::ResourceLimit,
            "constraint script byte budget exceeded",
        )
        .into());
    }
    let mut source_documents = BTreeMap::new();
    for script in scripts {
        use sha2::{Digest, Sha256};
        let hash = format!("{:x}", Sha256::digest(script.source.as_bytes()));
        anyhow::ensure!(
            source_documents.insert(script.path.clone(), hash).is_none(),
            "duplicate constraint script identity"
        );
    }
    ensure_not_cancelled()?;
    EVALUATIONS.with(|count| count.set(count.get() + 1));
    // The set handles of the root scope (RT-ARCH-1009) belong to the program text.
    let mut program = include_str!("constraints.tcl").replacen(
        "#@SETS@\n",
        include_str!("constraints_sets.tcl"),
        1,
    );
    if host_queries {
        program = program.replacen("set host_queries 0\n", "set host_queries 1\n", 1);
    }
    if let Some(blocks) = blocks {
        program = program.replacen(
            "set blk_top 0\n",
            &format!("set blk_top {}\n", blocks.top),
            1,
        );
    }
    let mut object_snapshot = tempfile::NamedTempFile::new()?;
    let inputs = {
        let mut rows = std::io::BufWriter::new(object_snapshot.as_file_mut());
        let inputs = write_evaluator_inputs(inventory, annotated, limits, &mut rows)?;
        if let Some(blocks) = blocks {
            write_block_section(blocks, &mut rows)?;
        }
        rows.flush()?;
        inputs
    };
    fabric_model::stage_timing::mark("constraint_inventory_written");
    program.push_str(&inputs.before_load);
    program.push_str(&format!(
        "load_objects {}\n",
        quote(
            object_snapshot
                .path()
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("non-UTF-8 constraint object snapshot path"))?
        )
    ));
    program.push_str("set t_loaded [clock milliseconds]\n");
    program.push_str(&inputs.after_load);
    for property in &limits.enabled_properties {
        let (kinds, ty, singleton) = metadata(*property);
        program.push_str(&format!(
            "dict set registry {} [list {{{kinds}}} {ty} {}]\n",
            property.name(),
            u8::from(singleton)
        ));
    }
    program.push_str(&format!("set blk_pattern_limit {}\n", limits.pattern_bits));
    if blocks.is_some() || fabric_model::stage_timing::enabled() {
        program.push_str("set emit_stats 1\n");
    }
    program.push_str(&format!(
        "set rt_command_limit [expr {{{0} + $sets_overhead}}]\ninterp limit rt command -value $rt_command_limit\n",
        limits.command_limit
    ));
    // The host process is also timed: an individual regexp or native Tcl command
    // need not yield to the interpreter command budget.
    // Execute exact immutable snapshots through the host-only hidden source
    // command. eval inherits host-program line offsets on Tcl 9 (and some Tcl
    // 8 source contexts); source preserves true author file-relative locations.
    // The safe child never receives a source command or access to arbitrary I/O.
    let mut script_snapshots = Vec::new();
    for script in scripts {
        let mut snapshot = tempfile::NamedTempFile::new()?;
        snapshot.write_all(script.source.as_bytes())?;
        let path = snapshot
            .path()
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("non-UTF-8 constraint snapshot path"))?;
        program.push_str(&format!("set active_file {}\nset snapshot_file {}\nif {{[catch {{interp invokehidden rt source -encoding utf-8 $snapshot_file}} result options]}} {{ emit [list ERROR $active_file [author_line $snapshot_file $result $options] $result [dict get $options -errorinfo] [classified_failure [dict get $options -errorcode]]]; exit 2 }}\n",quote(&script.path),quote(path)));
        script_snapshots.push(snapshot);
    }
    program.push_str(r#"
set t_script [clock milliseconds]
check_domain_references
if {[llength $constraint_failures] > 0} { emit [list ERROR $active_file 0 [join $constraint_failures {; }] {constraint errors cannot be ignored with catch} [classified_failure {RACKTWIN STORED}]]; exit 2 }
emit [list VERSION [info patchlevel]]
dump_obligations
"#);
    ensure_not_cancelled()?;
    let ProcessRun {
        success,
        stdout,
        stderr,
        peak_virtual,
        peak_resident,
        started,
        spawned_at,
        executable,
        requests,
        mut service,
    } = run_evaluator(&program, blocks, limits, tool)?;
    let failed = !success || stdout.lines().any(|line| line.starts_with("F\t"));
    if failed && address_space_exhausted(peak_virtual, limits.max_memory_bytes) {
        return Err(crate::constraint_diagnostics::ConstraintFailure::message(
            crate::constraint_diagnostics::ConstraintFailureClass::ResourceLimit,
            format!(
                "constraint evaluation resource budget exceeded (memory: address-space peak={peak_virtual} bytes configured={} bytes)",
                limits.max_memory_bytes
            ),
        )
        .into());
    }
    CHANNEL_REQUESTS.with(|count| count.set(count.get() + requests));
    if fabric_model::stage_timing::enabled() {
        if let Some(service) = &service {
            let (sets, nodes) = service.stats();
            fabric_model::stage_timing::mark(&format!(
                "constraint_sets requests={requests} sets={sets} nodes={nodes}"
            ));
        }
    }
    fabric_model::stage_timing::mark("constraint_tcl_process_done");
    let mut result = ConstraintSet {
        profile: crate::tcl_tool::TCL_PROFILE.into(),
        tcl_version: String::new(),
        source_documents,
        domains: BTreeMap::new(),
        planes: Default::default(),
        contracts: Default::default(),
        wiring_rules: Default::default(),
        obligations: vec![],
    };
    use crate::constraint_diagnostics::*;
    let mut diagnostics = Vec::<ConstraintDiagnostic>::new();
    let mut clause_indices = BTreeMap::<String, usize>::new();
    let mut scoped = Vec::<ScopedObligation>::new();
    let mut scoped_indices = BTreeMap::<(u32, String, Vec<String>), usize>::new();
    let mut scoped_domains = Vec::<ScopedDomain>::new();
    let (mut commands, mut bodies) = (0u64, 0u64);
    let mut boot_ms = 0i64;
    for line in stdout.lines() {
        let fields = line
            .split('\t')
            .map(unhex)
            .collect::<anyhow::Result<Vec<_>>>()?;
        match fields.first().map(String::as_str) {
            Some("TCL_UNSUPPORTED") if fields.len() == 2 => {
                return Err(crate::elaborate::ToolchainError::UnsupportedTcl {
                    executable,
                    found: fields[1].clone(),
                }
                .into());
            }
            Some("F") => {
                anyhow::ensure!(
                    fields.len() == 10 && fields[1].parse::<usize>()? == diagnostics.len(),
                    "invalid typed Tcl failure record"
                );
                let origin = ConstraintOrigin {
                    file: fields[3].clone(),
                    line: fields[4].parse::<u32>().ok().filter(|line| *line > 0),
                };
                let optional = |text: &String| (!text.is_empty()).then(|| text.clone());
                diagnostics.push(ConstraintDiagnostic {
                    declarations: vec![],
                    rack_placement: None,
                    code: failure_class(&fields[2]),
                    message: fields[5].clone(),
                    source_refs: source_reference(&origin, &result.source_documents)
                        .into_iter()
                        .collect(),
                    obligations: vec![],
                    operation: optional(&fields[6]).map(|command| ConstraintOperation {
                        command,
                        property: optional(&fields[7]),
                        object_kind: optional(&fields[8]).and_then(|kind| {
                            serde_json::from_value(serde_json::Value::String(kind)).ok()
                        }),
                        selector: optional(&fields[9]),
                    }),
                });
            }
            Some("C") => {
                anyhow::ensure!(fields.len() >= 10, "invalid typed Tcl conflict clause");
                let index = fields[1].parse::<usize>()?;
                let mut clause = vec!["O".to_owned()];
                clause.extend_from_slice(&fields[2..]);
                let clause = parse_obligation(&clause)?;
                let reference = obligation_reference(&clause, &result.source_documents);
                let diagnostic = diagnostics
                    .get_mut(index)
                    .ok_or_else(|| anyhow::anyhow!("conflict clause has no failure record"))?;
                if let Some(existing) = diagnostic
                    .obligations
                    .iter_mut()
                    .find(|item| item.id == reference.id)
                {
                    for source in reference.source_refs {
                        if !existing.source_refs.contains(&source) {
                            existing.source_refs.push(source);
                        }
                    }
                } else {
                    diagnostic.obligations.push(reference);
                }
            }
            Some("ERROR") => {
                anyhow::ensure!(fields.len() == 6, "invalid Tcl error response");
                let class = failure_class(&fields[5]);
                if diagnostics.is_empty() {
                    let origin = ConstraintOrigin {
                        file: fields[1].clone(),
                        line: fields[2].parse::<u32>().ok().filter(|line| *line > 0),
                    };
                    diagnostics.push(ConstraintDiagnostic {
                        declarations: vec![],
                        rack_placement: None,
                        code: class,
                        message: fields[3].clone(),
                        source_refs: source_reference(&origin, &result.source_documents)
                            .into_iter()
                            .collect(),
                        obligations: vec![],
                        operation: None,
                    });
                }
                let mut failure = ConstraintFailure {
                    class,
                    diagnostics,
                    context: (fields[2] == "0").then(|| fields[4].clone()),
                };
                failure.attach_domain_declarations(&result);
                if fields[5] == "UNCOMPOSED" {
                    return Err(BlocksOnlyRefusal(failure).into());
                }
                return Err(match class {
                    ConstraintFailureClass::MissingRequiredTarget => {
                        MissingRequiredTarget(failure).into()
                    }
                    ConstraintFailureClass::ConflictingRequirements => {
                        ConflictingRequirements(failure).into()
                    }
                    _ => failure.into(),
                });
            }
            Some("D") => {
                anyhow::ensure!(
                    fields.len() == 4,
                    "invalid network domain declaration record"
                );
                let domain = crate::constraint_domains::NetworkDomain {
                    name: fields[1].clone(),
                    origins: vec![ConstraintOrigin {
                        file: fields[2].clone(),
                        line: fields[3].parse::<u32>().ok().filter(|n| *n > 0),
                    }],
                };
                domain.validate()?;
                anyhow::ensure!(
                    result.domains.insert(domain.name.clone(), domain).is_none(),
                    "duplicate network domain declaration"
                );
            }
            Some(record @ ("P" | "K" | "W")) => {
                anyhow::ensure!(
                    fields.len() == 4,
                    "invalid plane, contract or wiring rule declaration record"
                );
                let declaration = ConstraintDeclaration {
                    name: fields[1].clone(),
                    origins: vec![ConstraintOrigin {
                        file: fields[2].clone(),
                        line: fields[3].parse::<u32>().ok().filter(|n| *n > 0),
                    }],
                };
                let declared = match record {
                    "P" => &mut result.planes,
                    "K" => &mut result.contracts,
                    _ => &mut result.wiring_rules,
                };
                anyhow::ensure!(
                    declared
                        .insert(declaration.name.clone(), declaration)
                        .is_none(),
                    "duplicate plane, contract or wiring rule declaration"
                );
            }
            Some("VERSION") => result.tcl_version = fields[1].clone(),
            Some("TIMES") if fields.len() == 5 => {
                boot_ms = fields[1].parse().unwrap_or(0);
                // Absolute milliseconds of the Tcl clock: boot, block section loaded, scripts run,
                // records dumped. Reported only under stage timing.
                if fabric_model::stage_timing::enabled() {
                    let at: Vec<i64> = fields[1..].iter().map(|f| f.parse().unwrap_or(0)).collect();
                    let spawned = spawned_at
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis() as i64);
                    eprintln!(
                        "stage_timing_detail constraint_tcl process_start_ms={} load_ms={} script_ms={} dump_ms={}",
                        at[0] - spawned,
                        at[1] - at[0],
                        at[2] - at[1],
                        at[3] - at[2]
                    );
                }
            }
            Some("TPATHS") => {
                let paths_done = parse_tpaths_record(&fields)?;
                if fabric_model::stage_timing::enabled() {
                    eprintln!(
                        "stage_timing_detail constraint_tcl paths_done_at_ms={} objects={}",
                        paths_done.at_ms - boot_ms,
                        paths_done.objects
                    );
                }
            }
            Some("STATS") => {
                anyhow::ensure!(fields.len() == 3, "invalid Tcl statistics record");
                commands = fields[1].parse()?;
                bodies = fields[2].parse()?;
            }
            Some("SD") => {
                anyhow::ensure!(
                    fields.len() == 5,
                    "invalid scoped network domain declaration record"
                );
                let domain = crate::constraint_domains::NetworkDomain {
                    name: fields[2].clone(),
                    origins: vec![ConstraintOrigin {
                        file: fields[3].clone(),
                        line: fields[4].parse::<u32>().ok().filter(|n| *n > 0),
                    }],
                };
                domain.validate()?;
                scoped_domains.push(ScopedDomain {
                    term: fields[1].parse()?,
                    domain,
                    includes: Vec::new(),
                });
            }
            Some("SI") => {
                anyhow::ensure!(fields.len() == 4, "invalid scoped domain inclusion record");
                let term: u32 = fields[1].parse()?;
                let owner = scoped_domains
                    .iter_mut()
                    .find(|d| d.term == term && d.domain.name == fields[2])
                    .ok_or_else(|| anyhow::anyhow!("inclusion names an undeclared domain"))?;
                if !owner.includes.contains(&fields[3]) {
                    owner.includes.push(fields[3].clone());
                }
            }
            Some("SS") => {
                let (_, obligation, target, values) = parse_set_obligation(&fields)?;
                // The evaluator writes 0 for the root scope; the root is the design's top term.
                let term = blocks.map_or(0, |b| b.top);
                let service = service
                    .as_mut()
                    .ok_or_else(|| anyhow::anyhow!("a set clause without a query service"))?;
                let target_set = match target {
                    Some(id) => Some(service.set_ref(id)?),
                    None => None,
                };
                let mut value_sets = values
                    .into_iter()
                    .map(|id| service.set_ref(id))
                    .collect::<anyhow::Result<Vec<_>>>()?;
                value_sets.sort_by_key(SetRef::marker);
                value_sets.dedup_by_key(|set| set.marker());
                let mut clause = ScopedClause::named(obligation);
                if let Some(set) = target_set {
                    clause.target = ClauseTarget::Set(set);
                }
                let candidate = ScopedObligation {
                    term,
                    obligation: clause,
                    value_sets,
                };
                let key = candidate.identity();
                if let Some(index) = scoped_indices.get(&key) {
                    for origin in candidate.obligation.origins {
                        if !scoped[*index].obligation.origins.contains(&origin) {
                            scoped[*index].obligation.origins.push(origin);
                        }
                    }
                } else {
                    scoped_indices.insert(key, scoped.len());
                    scoped.push(candidate);
                }
            }
            Some("SO") => {
                let (term, obligation) = parse_scoped_obligation(&fields)?;
                let candidate = ScopedObligation::named(term, obligation);
                let key = candidate.identity();
                if let Some(index) = scoped_indices.get(&key) {
                    for origin in candidate.obligation.origins {
                        if !scoped[*index].obligation.origins.contains(&origin) {
                            scoped[*index].obligation.origins.push(origin);
                        }
                    }
                } else {
                    scoped_indices.insert(key, scoped.len());
                    scoped.push(candidate);
                }
            }
            Some("O") => {
                let obligation = parse_obligation(&fields)?;
                let id = obligation.id();
                if let Some(index) = clause_indices.get(&id) {
                    for origin in obligation.origins {
                        if !result.obligations[*index].origins.contains(&origin) {
                            result.obligations[*index].origins.push(origin);
                        }
                    }
                } else {
                    clause_indices.insert(id, result.obligations.len());
                    result.obligations.push(obligation);
                }
            }
            _ => anyhow::bail!("unexpected Tcl protocol response"),
        }
    }
    anyhow::ensure!(
        success && !result.tcl_version.is_empty(),
        "Tcl evaluator failed: {stderr}"
    );
    let terminals_elsewhere: std::collections::BTreeSet<String> = scoped
        .iter()
        .filter(|clause| {
            clause.obligation.kind == ObjectKind::Domain
                && clause.obligation.property == ConstraintProperty::ReachabilityTerminals
        })
        .filter_map(|clause| clause.obligation.path().ok().map(str::to_owned))
        .collect();
    result.validate_source_origins_with(&terminals_elsewhere)?;
    tool.verify_after(&result.tcl_version)?;
    for obligation in &mut result.obligations {
        obligation.origins.sort();
    }
    result
        .obligations
        .sort_by(|a, b| (&a.target, a.kind, a.property).cmp(&(&b.target, b.kind, b.property)));
    for clause in &mut scoped {
        clause.obligation.origins.sort();
    }
    fabric_model::stage_timing::mark("constraint_records_parsed");
    Ok(Evaluated {
        root: result,
        scoped,
        scoped_domains,
        commands,
        bodies,
        elapsed: started.elapsed(),
        peak_memory_bytes: peak_resident,
    })
}

/// What one evaluator process left behind. `stdout` holds the record lines of the final parse;
/// query request lines are answered while the process runs and are not part of it.
struct ProcessRun<'a> {
    success: bool,
    stdout: String,
    stderr: String,
    peak_virtual: u64,
    peak_resident: u64,
    started: std::time::Instant,
    spawned_at: std::time::SystemTime,
    executable: std::path::PathBuf,
    requests: u64,
    /// The sets the evaluation asked for, to name the ones an `SS` record cites.
    service: Option<crate::constraints_query::QueryService<'a>>,
}

/// Decode one request line (`Q` or `E`, then hex fields separated by tabs) into the record the
/// query service answers.
fn decode_request(line: &str) -> anyhow::Result<Vec<String>> {
    let mut fields = line.split('\t');
    let mut record = vec![fields.next().unwrap_or_default().to_string()];
    for field in fields {
        record.push(unhex(field)?);
    }
    Ok(record)
}

/// One reply line: the tag (`R`, `P` or `X`) as it is, every other field hex-encoded, like the
/// evaluator's own records.
fn encode_reply(reply: &[String]) -> String {
    let mut line = reply.first().cloned().unwrap_or_default();
    for field in reply.iter().skip(1) {
        line.push('\t');
        line.push_str(&hex(field));
    }
    line.push('\n');
    line
}

/// Run the evaluator program in the `tclsh` child. The child has a stdin pipe and a stdout pipe: a
/// reader thread collects its stdout lines and answers the query requests (`Q` and `E` lines)
/// through a `QueryService` over `blocks`, flushing each reply. Request lines count against the
/// output budget and are not returned. The memory, output and wall-time budgets are watched here
/// and kill the child whatever it is doing, including waiting for a reply.
fn run_evaluator<'a>(
    program: &str,
    blocks: Option<&'a BlockInventory>,
    limits: &ConstraintLimits,
    tool: &crate::tcl_tool::TclTool,
) -> anyhow::Result<ProcessRun<'a>> {
    if tool.uses_embedded() {
        return run_evaluator_embedded(program, blocks, limits);
    }
    run_evaluator_external(program, blocks, limits, tool)
}

fn run_evaluator_embedded<'a>(
    program: &str,
    blocks: Option<&'a BlockInventory>,
    limits: &ConstraintLimits,
) -> anyhow::Result<ProcessRun<'a>> {
    let spawned_at = std::time::SystemTime::now();
    let started = std::time::Instant::now();
    let mut service =
        blocks.map(|b| crate::constraints_query::QueryService::with_bits(b, limits.pattern_bits));
    let out = fabric_tcl_sys::eval_script(
        program,
        limits.wall_time,
        limits.max_output_bytes,
        limits.max_memory_bytes,
        |line| {
            let reply = match (decode_request(line), service.as_mut()) {
                (Ok(request), Some(service)) => service.answer(&request),
                (Ok(_), None) => vec![
                    "X".into(),
                    "this evaluation has no whole-design query service".into(),
                ],
                (Err(error), _) => {
                    vec!["X".into(), format!("malformed evaluator query: {error}")]
                }
            };
            Some(encode_reply(&reply))
        },
    );
    let resource_error = |what: String| -> anyhow::Error {
        crate::constraint_diagnostics::ConstraintFailure::message(
            crate::constraint_diagnostics::ConstraintFailureClass::ResourceLimit,
            what,
        )
        .into()
    };
    if out.memory_limit_exceeded {
        return Err(resource_error(format!(
            "constraint evaluation resource budget exceeded (memory: observed={} bytes configured={} bytes)",
            out.peak_memory_delta, limits.max_memory_bytes
        )));
    }
    if out.output_limit_exceeded || out.stdout_bytes > limits.max_output_bytes as u64 {
        return Err(resource_error(format!(
            "constraint output byte budget exceeded (output: observed={} bytes configured={} bytes)",
            out.stdout_bytes, limits.max_output_bytes
        )));
    }
    if out.timed_out {
        return Err(crate::watchdog::WatchdogExpired {
            stage: "constraint evaluation".into(),
            elapsed: started.elapsed(),
            configured: limits.wall_time,
        }
        .into());
    }
    Ok(ProcessRun {
        success: out.exit_code == 0,
        stdout: out.stdout,
        stderr: out.stderr,
        peak_virtual: 0,
        peak_resident: 0,
        started,
        spawned_at,
        executable: std::path::PathBuf::from("embedded-tcl-9.0.4"),
        requests: out.request_count,
        service,
    })
}

fn run_evaluator_external<'a>(
    program: &str,
    blocks: Option<&'a BlockInventory>,
    limits: &ConstraintLimits,
    tool: &crate::tcl_tool::TclTool,
) -> anyhow::Result<ProcessRun<'a>> {
    use std::io::{BufRead, Read, Write};
    use std::process::Stdio;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Instant;
    let mut input = tempfile::NamedTempFile::new()?;
    input.write_all(program.as_bytes())?;
    let errors = tempfile::NamedTempFile::new()?;
    let mut command = tool.command()?;
    let spawned_at = std::time::SystemTime::now();
    let executable = std::path::PathBuf::from(command.get_program());
    command
        .arg(input.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(errors.reopen()?);
    bound_process_memory(&mut command, limits.max_memory_bytes)?;
    let mut child =
        command
            .spawn()
            .map_err(|error| crate::elaborate::ToolchainError::UnavailableTcl {
                executable: executable.clone(),
                kind: error.kind(),
                message: error.to_string(),
            })?;
    let started = Instant::now();
    let mut to_child = child.stdin.take().expect("piped stdin");
    let from_child = child.stdout.take().expect("piped stdout");
    let stdout_bytes = AtomicU64::new(0);
    let request_count = AtomicU64::new(0);
    let budget = limits.max_output_bytes as u64;
    let resource_error = |what: String| -> anyhow::Error {
        crate::constraint_diagnostics::ConstraintFailure::message(
            crate::constraint_diagnostics::ConstraintFailureClass::ResourceLimit,
            what,
        )
        .into()
    };
    std::thread::scope(|scope| -> anyhow::Result<ProcessRun<'a>> {
        let reader = scope.spawn(
            || -> anyhow::Result<(String, Option<crate::constraints_query::QueryService<'a>>)> {
                let mut service = blocks.map(|b| {
                    crate::constraints_query::QueryService::with_bits(b, limits.pattern_bits)
                });
                let mut lines = std::io::BufReader::new(from_child);
                let mut kept = String::new();
                let mut raw = Vec::new();
                loop {
                    raw.clear();
                    // Never read past the budget: a flood stops here and the watcher kills the child.
                    let seen = stdout_bytes.load(Ordering::Relaxed);
                    let room = budget.saturating_add(1).saturating_sub(seen);
                    if room == 0 {
                        return Ok((kept, service));
                    }
                    let read = (&mut lines).take(room).read_until(b'\n', &mut raw)?;
                    if read == 0 {
                        return Ok((kept, service));
                    }
                    stdout_bytes.fetch_add(read as u64, Ordering::Relaxed);
                    let text = String::from_utf8_lossy(&raw);
                    let line = text.trim_end_matches('\n');
                    let is_request = matches!(line.split('\t').next(), Some("Q" | "E" | "D"));
                    if !is_request {
                        kept.push_str(&text);
                        continue;
                    }
                    request_count.fetch_add(1, Ordering::Relaxed);
                    let reply = match (decode_request(line), service.as_mut()) {
                        (Ok(request), Some(service)) => service.answer(&request),
                        (Ok(_), None) => vec![
                            "X".into(),
                            "this evaluation has no whole-design query service".into(),
                        ],
                        (Err(error), _) => {
                            vec!["X".into(), format!("malformed evaluator query: {error}")]
                        }
                    };
                    // A dead child cannot read the reply; the watcher or the exit status reports it.
                    if to_child
                        .write_all(encode_reply(&reply).as_bytes())
                        .and_then(|()| to_child.flush())
                        .is_err()
                    {
                        return Ok((kept, service));
                    }
                }
            },
        );
        // Linux bounds the child's address space (RLIMIT_AS), so exhausting the
        // memory budget makes a Tcl allocation fail instead of tripping the
        // resident watchdog. VmPeak is a kernel high-water mark the author script
        // cannot forge; read it before each exit check so it stays current.
        let mut peak_virtual = 0u64;
        let mut peak_resident = 0u64;
        let status = loop {
            if let Some(peak) = process_peak_virtual_bytes(child.id()) {
                peak_virtual = peak_virtual.max(peak);
            }
            if let Some(peak) = process_peak_resident_bytes(child.id()) {
                peak_resident = peak_resident.max(peak);
            }
            if let Some(status) = child.try_wait()? {
                break status;
            }
            let mut exceeded = Vec::new();
            if let Some(resident) = process_resident_bytes(child.id()) {
                if resident > limits.max_memory_bytes as u64 {
                    exceeded.push(format!(
                        "memory: observed={resident} bytes configured={} bytes",
                        limits.max_memory_bytes
                    ));
                }
            }
            let output_bytes = stdout_bytes
                .load(Ordering::Relaxed)
                .saturating_add(errors.as_file().metadata()?.len());
            if output_bytes > budget {
                exceeded.push(format!(
                    "output: observed={output_bytes} bytes configured={budget} bytes"
                ));
            }
            if !exceeded.is_empty() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(resource_error(format!(
                    "constraint evaluation resource budget exceeded ({})",
                    exceeded.join("; ")
                )));
            }
            let elapsed = started.elapsed();
            if elapsed > limits.wall_time {
                let _ = child.kill();
                let _ = child.wait();
                return Err(crate::watchdog::WatchdogExpired {
                    stage: "constraint evaluation".into(),
                    elapsed,
                    configured: limits.wall_time,
                }
                .into());
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        // The child has exited, so its stdout reaches end of file and the reader finishes.
        let (stdout, service) = reader
            .join()
            .map_err(|_| anyhow::anyhow!("the evaluator output reader panicked"))??;
        let output_bytes = stdout_bytes
            .load(Ordering::Relaxed)
            .saturating_add(errors.as_file().metadata()?.len());
        if output_bytes > budget {
            return Err(resource_error(format!("constraint output byte budget exceeded (output: observed={output_bytes} bytes configured={budget} bytes)")));
        }
        let mut stderr = String::new();
        errors.reopen()?.read_to_string(&mut stderr)?;
        Ok(ProcessRun {
            success: status.success(),
            stdout,
            stderr,
            peak_virtual,
            peak_resident,
            started,
            spawned_at,
            executable: executable.clone(),
            requests: request_count.load(Ordering::Relaxed),
            service,
        })
    })
}

/// Digits of an absolute Tcl-clock millisecond stamp (fixed from 2001 to 2286).
const ABSOLUTE_STAMP_DIGITS: usize = 13;
/// The loader's path-index record: when the object paths were indexed and how many input
/// objects the design has.
struct PathsDone {
    at_ms: i64,
    objects: u64,
}
/// The evaluator's counted output (the byte budget `constraint_output_bytes`) must be a function
/// of the design alone, so no record may carry a value whose width follows the clock. The time
/// field is an ABSOLUTE millisecond stamp of the Tcl clock, as `TIMES` carries (thirteen digits
/// until the year 2286); the reader subtracts. `objects` is a count of the design's input objects.
fn parse_tpaths_record(fields: &[String]) -> anyhow::Result<PathsDone> {
    anyhow::ensure!(fields.len() == 3, "invalid TPATHS record");
    anyhow::ensure!(
        fields[1].len() == ABSOLUTE_STAMP_DIGITS && fields[1].bytes().all(|b| b.is_ascii_digit()),
        "TPATHS record: the time field must be an absolute millisecond stamp of {ABSOLUTE_STAMP_DIGITS} digits, not a relative time (its width would make the counted output depend on the clock)"
    );
    Ok(PathsDone {
        at_ms: fields[1].parse()?,
        objects: fields[2].parse()?,
    })
}

fn failure_class(code: &str) -> crate::constraint_diagnostics::ConstraintFailureClass {
    use crate::constraint_diagnostics::ConstraintFailureClass::*;
    match code {
        "MISSING_REQUIRED_TARGET" => MissingRequiredTarget,
        "HARD_CONFLICT" => ConflictingRequirements,
        "RESOURCE_LIMIT" => ResourceLimit,
        _ => InvalidConstraint,
    }
}
/// A clause of a `current_block` body: `SO term target kind property type file line default value...`
/// with cell, pin and block-itself references tagged `c:`, `p:` and `s:`. The tags go; the block
/// itself is the empty path, and the target and every path stay relative to the block.
fn parse_scoped_obligation(fields: &[String]) -> anyhow::Result<(u32, ConstraintObligation)> {
    anyhow::ensure!(fields.len() >= 9, "invalid scoped Tcl obligation response");
    let term: u32 = fields[1].parse()?;
    let mut plain = vec!["O".to_owned()];
    plain.extend(fields[2..9].iter().cloned());
    let references = matches!(fields[5].as_str(), "cells" | "pins" | "pin_pairs");
    for member in &fields[9..] {
        plain.push(if references {
            member
                .strip_prefix("c:")
                .or_else(|| member.strip_prefix("p:"))
                .or_else(|| member.strip_prefix("s:"))
                .ok_or_else(|| anyhow::anyhow!("untagged reference in a scoped obligation"))?
                .to_owned()
        } else {
            member.clone()
        });
    }
    Ok((term, parse_obligation(&plain)?))
}
/// An `SS` record: a clause of the top term that names a set as its target or among its values.
/// `SS term kind property type file line is_default target value...`, the target `set:<id>` or
/// `path:<path>` and each reference value `c:<path>`, `p:<path>` or `set:<id>` (ids are the host's).
fn parse_set_obligation(
    fields: &[String],
) -> anyhow::Result<(u32, ConstraintObligation, Option<usize>, Vec<usize>)> {
    anyhow::ensure!(fields.len() >= 9, "invalid set obligation response");
    let term: u32 = fields[1].parse()?;
    let set_id = |text: &str| -> anyhow::Result<usize> { Ok(text.parse()?) };
    let (target_text, target) = match fields[8].strip_prefix("set:") {
        Some(id) => (String::new(), Some(set_id(id)?)),
        None => (
            fields[8]
                .strip_prefix("path:")
                .ok_or_else(|| anyhow::anyhow!("invalid target of a set obligation"))?
                .to_owned(),
            None,
        ),
    };
    let references = matches!(fields[4].as_str(), "cells" | "pins" | "pin_pairs");
    let mut plain = vec!["O".to_owned(), target_text];
    plain.extend(fields[2..8].iter().cloned());
    let mut sets = Vec::new();
    for member in &fields[9..] {
        if !references {
            plain.push(member.clone());
        } else if let Some(id) = member.strip_prefix("set:") {
            sets.push(set_id(id)?);
        } else {
            plain.push(
                member
                    .strip_prefix("c:")
                    .or_else(|| member.strip_prefix("p:"))
                    .ok_or_else(|| anyhow::anyhow!("untagged reference in a set obligation"))?
                    .to_owned(),
            );
        }
    }
    Ok((term, parse_obligation(&plain)?, target, sets))
}
fn parse_obligation(fields: &[String]) -> anyhow::Result<ConstraintObligation> {
    anyhow::ensure!(
        fields.len() >= 8 && (fields.len() >= 9 || matches!(fields[4].as_str(), "pins" | "cells")),
        "invalid Tcl obligation response"
    );
    let kind = match fields[2].as_str() {
        "cell" => ObjectKind::Cell,
        "port" => ObjectKind::Port,
        "pin" => ObjectKind::Pin,
        "net" => ObjectKind::Net,
        "domain" => ObjectKind::Domain,
        "plane" => ObjectKind::Plane,
        "contract" => ObjectKind::Contract,
        "wiring_rule" => ObjectKind::WiringRule,
        _ => anyhow::bail!("invalid Tcl object kind"),
    };
    let value = match fields[4].as_str() {
        "unsigned" | "nonnegative" => ConstraintValue::Unsigned(fields[8].parse()?),
        "ratio" => {
            anyhow::ensure!(fields.len() == 10, "invalid exact ratio response");
            ConstraintValue::Ratio {
                numerator: fields[8].parse()?,
                denominator: fields[9].parse()?,
            }
        }
        "position" => {
            anyhow::ensure!(fields.len() == 11, "invalid position tuple response");
            ConstraintValue::PositionMm {
                coordinates: [fields[8].parse()?, fields[9].parse()?, fields[10].parse()?],
            }
        }
        "position_nm" => {
            anyhow::ensure!(fields.len() == 11, "invalid position tuple response");
            ConstraintValue::PositionNm {
                coordinates_nm: [fields[8].parse()?, fields[9].parse()?, fields[10].parse()?],
            }
        }
        "angle_udeg" => {
            anyhow::ensure!(fields.len() == 9, "invalid angle response");
            ConstraintValue::RotationUdeg {
                rotation_udeg: fields[8].parse()?,
            }
        }
        "orientation" => {
            anyhow::ensure!(fields.len() == 20, "invalid orientation response");
            let mut numbers = [0i64; 12];
            for (slot, field) in numbers.iter_mut().zip(&fields[8..]) {
                *slot = field.parse()?;
            }
            let vector = |at: usize| {
                [0, 1, 2]
                    .map(|component| [numbers[at + 2 * component], numbers[at + 2 * component + 1]])
            };
            ConstraintValue::OrientationAxes {
                x_axis: vector(0),
                y_axis: vector(6),
            }
        }
        "placement" => {
            anyhow::ensure!(fields.len() == 12, "invalid placement tuple response");
            ConstraintValue::Placement {
                x_nm: fields[8].parse()?,
                y_nm: fields[9].parse()?,
                rotation_udeg: fields[10].parse()?,
                side: fields[11].clone(),
            }
        }
        "pins" => ConstraintValue::PinReferences {
            pins: fields[8..].to_vec(),
        },
        "cells" => ConstraintValue::CellReferences {
            cells: fields[8..].to_vec(),
        },
        "text" | "domain" => ConstraintValue::Text(fields[8].clone()),
        "alternatives" | "elements" | "planes" | "pin_pairs" => {
            ConstraintValue::Alternatives(fields[8..].to_vec())
        }
        _ => anyhow::bail!("invalid Tcl value type"),
    };
    Ok(ConstraintObligation {
        target: fields[1].clone(),
        kind,
        property: ConstraintProperty::parse(&fields[3])?,
        value,
        origins: if fields[7] == "1" {
            Vec::new()
        } else {
            vec![ConstraintOrigin {
                file: fields[5].clone(),
                line: fields[6].parse::<u32>().ok().filter(|line| *line > 0),
            }]
        },
        is_default: fields[7] == "1",
        scope: None,
    })
}

fn hex(value: &str) -> String {
    value
        .as_bytes()
        .iter()
        .map(|v| format!("{v:02x}"))
        .collect()
}
// A Tcl list element, consumed only by list parsing, never eval/source.
// Quoting keeps every value on one physical snapshot line; command-looking
// brackets and dollar signs remain inert data in Tcl's list parser.
fn write_inventory_element(writer: &mut impl std::io::Write, value: &str) -> std::io::Result<()> {
    // Every escaped character is ASCII, so a byte scan never splits a UTF-8
    // sequence; unescaped runs are written whole.
    writer.write_all(b"\"")?;
    let bytes = value.as_bytes();
    let mut run = 0;
    for (i, byte) in bytes.iter().enumerate() {
        let escaped: &[u8] = match byte {
            b'\\' => b"\\\\",
            b'"' => b"\\\"",
            b'\n' => b"\\n",
            b'\r' => b"\\r",
            b'\t' => b"\\t",
            0x0b => b"\\v",
            0x0c => b"\\f",
            0 => b"\\u0000",
            _ => continue,
        };
        writer.write_all(&bytes[run..i])?;
        writer.write_all(escaped)?;
        run = i + 1;
    }
    writer.write_all(&bytes[run..])?;
    writer.write_all(b"\"")
}

fn quote(value: &str) -> String {
    format!("[decode {{{}}}]", hex(value))
}
fn unhex(value: &str) -> anyhow::Result<String> {
    anyhow::ensure!(value.len() % 2 == 0, "invalid Tcl response encoding");
    let bytes = value
        .as_bytes()
        .chunks_exact(2)
        .map(|p| {
            let s = std::str::from_utf8(p)?;
            Ok(u8::from_str_radix(s, 16)?)
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(String::from_utf8(bytes)?)
}
fn kind_name(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Cell => "cell",
        ObjectKind::Port => "port",
        ObjectKind::Pin => "pin",
        ObjectKind::Net => "net",
        ObjectKind::Domain => "domain",
        ObjectKind::Plane => "plane",
        ObjectKind::Contract => "contract",
        ObjectKind::WiringRule => "wiring_rule",
    }
}
fn tcl_value(value: &ConstraintValue) -> String {
    match value {
        ConstraintValue::Unsigned(v) => quote(&v.to_string()),
        ConstraintValue::Ratio {
            numerator,
            denominator,
        } => quote(&format!("{numerator} {denominator}")),
        ConstraintValue::PositionMm { coordinates } => quote(
            &coordinates
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" "),
        ),
        // Re-emitted as the exact decimal millimeters the evaluator accepts.
        ConstraintValue::PositionNm {
            coordinates_nm: coordinates,
        } => quote(
            &coordinates
                .iter()
                .map(|nm| {
                    fabric_model::length::format_signed(*nm, fabric_model::LengthUnit::Millimeters)
                })
                .collect::<Vec<_>>()
                .join(" "),
        ),
        ConstraintValue::RotationUdeg { rotation_udeg } => quote(
            &fabric_model::internal_topology::format_micro_degrees(*rotation_udeg),
        ),
        // Re-emitted as the pairs `{a b}` the evaluator accepts for each component.
        ConstraintValue::OrientationAxes { x_axis, y_axis } => {
            let vector = |axis: &[[i64; 2]; 3]| {
                axis.iter()
                    .map(|[a, b]| format!("{{{a} {b}}}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            quote(&format!(
                "x {{{}}} y {{{}}}",
                vector(x_axis),
                vector(y_axis)
            ))
        }
        // Re-emitted as the exact decimals the evaluator accepts: millimeters, degrees, side.
        ConstraintValue::Placement {
            x_nm,
            y_nm,
            rotation_udeg,
            side,
        } => {
            let mm = |nm: &i64| {
                fabric_model::length::format_signed(*nm, fabric_model::LengthUnit::Millimeters)
            };
            quote(&format!(
                "{} {} {} {side}",
                mm(x_nm),
                mm(y_nm),
                fabric_model::internal_topology::format_micro_degrees(*rotation_udeg)
            ))
        }
        ConstraintValue::PinReferences { pins } => format!(
            "[concat {}]",
            pins.iter()
                .map(|path| format!("[query pin {}]", quote(path)))
                .collect::<Vec<_>>()
                .join(" ")
        ),
        ConstraintValue::CellReferences { cells } => format!(
            "[concat {}]",
            cells
                .iter()
                .map(|path| format!("[query cell {}]", quote(path)))
                .collect::<Vec<_>>()
                .join(" ")
        ),

        ConstraintValue::Text(v) => quote(v),
        ConstraintValue::Alternatives(v) => format!(
            "[list {}]",
            v.iter().map(|x| quote(x)).collect::<Vec<_>>().join(" ")
        ),
    }
}

#[cfg(target_os = "linux")]
fn bound_process_memory(command: &mut std::process::Command, bytes: usize) -> anyhow::Result<()> {
    use std::os::unix::process::CommandExt;
    anyhow::ensure!(
        bytes >= 16 * 1024 * 1024,
        "Tcl memory budget must be at least 16 MiB"
    );
    // setrlimit is async-signal-safe; this callback only makes that system call.
    unsafe {
        command.pre_exec(move || {
            let limit = libc::rlimit {
                rlim_cur: bytes as libc::rlim_t,
                rlim_max: bytes as libc::rlim_t,
            };
            if libc::setrlimit(libc::RLIMIT_AS, &limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(())
}
#[cfg(target_os = "macos")]
fn bound_process_memory(_command: &mut std::process::Command, bytes: usize) -> anyhow::Result<()> {
    anyhow::ensure!(
        bytes >= 16 * 1024 * 1024,
        "Tcl memory budget must be at least 16 MiB"
    );
    // macOS rejects RLIMIT_AS/DATA on supported hosts. Poll resident memory
    // instead; as with wall time, this is a watchdog, not an allocation barrier.
    Ok(())
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn bound_process_memory(_command: &mut std::process::Command, _bytes: usize) -> anyhow::Result<()> {
    anyhow::bail!("restricted Tcl process resource limits require Linux or macOS")
}
#[cfg(target_os = "macos")]
fn process_resident_bytes(pid: u32) -> Option<u64> {
    // The kernel writes the fixed-size task-info structure into a valid buffer.
    unsafe {
        let mut info: libc::proc_taskinfo = std::mem::zeroed();
        let size = std::mem::size_of::<libc::proc_taskinfo>();
        let read = libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTASKINFO,
            0,
            (&mut info as *mut libc::proc_taskinfo).cast(),
            size as i32,
        );
        (read == size as i32).then_some(info.pti_resident_size)
    }
}
#[cfg(not(target_os = "macos"))]
fn process_resident_bytes(_pid: u32) -> Option<u64> {
    None
}
/// A failed evaluation whose address-space high-water mark reached the
/// configured limit stopped at the memory budget. Allocation granularity and
/// the last polling interval leave headroom below the exact limit, so 90% of
/// it is required; reaching it means the budget was genuinely consumed.
fn address_space_exhausted(peak_virtual: u64, limit: usize) -> bool {
    cfg!(target_os = "linux") && peak_virtual.saturating_mul(10) >= (limit as u64).saturating_mul(9)
}
#[cfg(target_os = "linux")]
fn process_peak_virtual_bytes(pid: u32) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let line = status.lines().find(|line| line.starts_with("VmPeak:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    kib.checked_mul(1024)
}
#[cfg(not(target_os = "linux"))]
fn process_peak_virtual_bytes(_pid: u32) -> Option<u64> {
    None
}
#[cfg(target_os = "linux")]
fn process_peak_resident_bytes(pid: u32) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let line = status.lines().find(|line| line.starts_with("VmHWM:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    kib.checked_mul(1024)
}
#[cfg(not(target_os = "linux"))]
fn process_peak_resident_bytes(_pid: u32) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    fn record(fields: &[&str]) -> Vec<String> {
        fields.iter().map(|f| f.to_string()).collect()
    }
    #[test]
    fn tpaths_record_with_a_relative_time_is_refused_by_name() {
        // A relative time ("8123 ms after boot") varies in width with the speed of the run and
        // would move the evaluator's counted output.
        let error = super::parse_tpaths_record(&record(&["TPATHS", "8123", "4"]))
            .err()
            .expect("a relative time must be refused");
        let text = error.to_string();
        assert!(text.contains("TPATHS"), "{text}");
        assert!(text.contains("absolute"), "{text}");
    }
    #[test]
    fn tpaths_record_with_an_absolute_stamp_is_read() {
        let at = super::parse_tpaths_record(&record(&["TPATHS", "1763750000123", "4"])).unwrap();
        assert_eq!((at.at_ms, at.objects), (1763750000123, 4));
    }
    #[test]
    fn inventory_elements_escape_exactly_the_tcl_specials() {
        let mut out = Vec::new();
        super::write_inventory_element(&mut out, "a\\b\"c\nd\re\tf\u{b}g\u{c}h\0i é/[0]").unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "\"a\\\\b\\\"c\\nd\\re\\tf\\vg\\fh\\u0000i é/[0]\""
        );
        let mut empty = Vec::new();
        super::write_inventory_element(&mut empty, "").unwrap();
        assert_eq!(empty, b"\"\"");
    }

    // The query channel, run against the real `tclsh` with the evaluator's own procs.
    fn channel_prelude() -> String {
        let tcl = include_str!("constraints.tcl");
        let from = tcl.find("proc decode").unwrap();
        let to = tcl.find("# --- end host query channel").unwrap();
        tcl[from..to].to_string()
    }
    fn blocks() -> super::BlockInventory {
        let term = |cells: Vec<(String, Option<u32>)>| super::BlockTermObjects {
            label: String::new(),
            module: String::new(),
            cells,
            pins: Vec::new(),
            nets: Vec::new(),
            ports: Vec::new(),
        };
        super::BlockInventory {
            terms: vec![
                term(vec![("DC".into(), Some(1))]),
                term(vec![("HALL".into(), Some(3))]),
                term(vec![("gpu".into(), None), ("nic".into(), None)]),
                term(
                    (0..12)
                        .map(|r| (format!("rows[{r}]/row"), Some(2)))
                        .collect(),
                ),
            ],
            top: 0,
            declared: Vec::new(),
        }
    }
    fn run(
        script: &str,
        blocks: Option<&super::BlockInventory>,
        limits: &super::ConstraintLimits,
    ) -> anyhow::Result<Vec<Vec<String>>> {
        let program = format!("{}\n{script}\n", channel_prelude());
        let run = super::run_evaluator(
            &program,
            blocks,
            limits,
            &crate::tcl_tool::TclTool::ambient(),
        )?;
        assert!(run.success, "{}", run.stderr);
        run.stdout
            .lines()
            .map(|line| line.split('\t').map(super::unhex).collect())
            .collect()
    }
    #[test]
    fn a_script_reads_a_query_in_chunks_of_one_five_and_all() {
        let blocks = blocks();
        let mut service = crate::constraints_query::QueryService::new(&blocks);
        let (id, count) = service.query("cell", "glob", "*row*").unwrap();
        let expected = service.chunk(id, 0, count as usize).unwrap();
        assert!(expected.len() > 5);
        let script = r#"
proc walk {id n size} {
 set all {}
 for {set i 0} {$i < $n} {incr i $size} { lappend all {*}[host_chunk $id $i $size] }
 return $all
}
lassign [host_query cell glob *row*] id n
emit [list COUNT $n]
foreach size [list 1 5 $n] { emit [concat [list WALK $size] [walk $id $n $size]] }
"#;
        let lines = run(script, Some(&blocks), &super::ConstraintLimits::default()).unwrap();
        assert_eq!(lines[0], vec!["COUNT".to_string(), count.to_string()]);
        assert_eq!(lines.len(), 4);
        for (line, size) in lines[1..].iter().zip([1, 5, expected.len()]) {
            assert_eq!(line[1], size.to_string());
            assert_eq!(line[2..], expected[..], "chunks of {size}");
        }
    }
    #[test]
    fn a_bad_pattern_and_a_malformed_request_get_x_and_a_named_error() {
        let blocks = blocks();
        let script = r#"
puts "Q\tzz"; flush stdout; gets stdin raw
emit [list RAW [lindex [split $raw "\t"] 0] [decode [lindex [split $raw "\t"] 1]]]
puts "E"; flush stdout; gets stdin raw
emit [list SHORT [lindex [split $raw "\t"] 0] [decode [lindex [split $raw "\t"] 1]]]
emit [list BAD [catch {host_query cell regexp {(}} message] $message]
emit [list MODE [catch {host_query cell fuzzy x} message] $message]
emit [list KIND [catch {host_query domain glob x} message] $message]
"#;
        let lines = run(script, Some(&blocks), &super::ConstraintLimits::default()).unwrap();
        assert_eq!(lines[0][..2], ["RAW", "X"]);
        assert!(
            lines[0][2].contains("malformed evaluator query"),
            "{lines:?}"
        );
        assert_eq!(lines[1][..2], ["SHORT", "X"]);
        assert!(
            lines[1][2].contains("invalid evaluator query record"),
            "{lines:?}"
        );
        for (line, tag) in lines[2..].iter().zip(["BAD", "MODE", "KIND"]) {
            assert_eq!((line[0].as_str(), line[1].as_str()), (tag, "1"), "{line:?}");
            assert!(!line[2].is_empty());
        }
        assert!(lines[3][2].contains("unknown pattern mode"), "{lines:?}");
        assert!(lines[4][2].contains("not served"), "{lines:?}");
        // No block structure: the channel answers X as well.
        let none = run(
            "emit [list NONE [catch {host_query cell glob *} m] $m]",
            None,
            &super::ConstraintLimits::default(),
        )
        .unwrap();
        assert_eq!(none[0][1], "1");
    }
    #[test]
    fn a_flooding_script_hits_the_output_budget() {
        let mut limits = super::ConstraintLimits::default();
        limits.max_output_bytes = 20_000;
        let error = run("while 1 { puts [string repeat a 1000] }", None, &limits)
            .unwrap_err()
            .to_string();
        // Either of today's two words, by whether the watcher or the exit check sees it first.
        assert!(
            error.contains("resource budget exceeded (output: observed=")
                || error.contains("constraint output byte budget exceeded"),
            "{error}"
        );
        // Requests count too.
        let error = run(
            "while 1 { catch {host_query cell glob *} }",
            Some(&blocks()),
            &limits,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("output: observed="), "{error}");
    }
    #[test]
    fn a_sleeping_script_and_one_waiting_for_a_reply_hit_the_wall_time() {
        let mut limits = super::ConstraintLimits::default();
        limits.wall_time = std::time::Duration::from_millis(300);
        for script in ["after 20000", "gets stdin line"] {
            let started = std::time::Instant::now();
            let error = run(script, None, &limits).unwrap_err();
            assert!(
                error
                    .downcast_ref::<crate::watchdog::WatchdogExpired>()
                    .is_some(),
                "{script}: {error}"
            );
            assert!(started.elapsed() < std::time::Duration::from_secs(10));
        }
    }
}
