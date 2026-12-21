//! The build context (RT-ARCH-814 step 4b): facts computed once per key, per block type.
//!
//! A [`Fact`] is a zero-sized type with a dense key and a value. [`BuildCx::get`] computes the
//! value on first request, stores it in a once-cell, and records the dependency edge from the
//! fact that asked (a thread-local stack of the facts being computed). `compute` runs at most once
//! per key even when several threads ask at once. [`BuildCx::for_each_term`] walks the block types
//! by height, children first, in parallel within one height.
//!
//! This is the second, term-shaped track beside the flat lowering in `verilog.rs`: nothing here
//! builds or reads the flat instance list. Values hold local ids; a path is rendered by the
//! term's [`ids::PathTable`] only when a row is emitted or an error is worded.
//!
//! Constraints (step 4b.2). [`BuildCx::with_constraints`] gives the build today's flat
//! `ConstraintSet`; [`constraints`] resolves and owns each obligation per term and [`classes`]
//! turns the classes of placements into rows, overrides and variants. Without it every view is
//! empty and `term_lower` is the step 4b.1 lowering.
//!
//! Threads. `for_each_term` runs on the ambient rayon pool: the process's global pool (sized by
//! `RAYON_NUM_THREADS`, else every core) or whatever pool the caller installed. It builds a
//! private pool only when the caller asks for one with [`BuildCx::with_threads`]; one thread
//! runs the levels inline. A process that must have no thread of its own (the native worker)
//! decides that once, by building its global pool on the calling thread.
pub mod assemblies;
pub mod bandwidth;
pub mod board;
pub mod board_check;
pub mod checks;
pub mod classes;
pub mod composed_bounds;
pub(crate) mod composite_steps;
pub(crate) mod constraint_validation;
pub mod constraints;
pub mod context_index;
pub mod contexts;
pub mod coverage;
pub mod design_rows;
pub mod designators;
pub mod domain_reps;
pub mod domains;
pub mod expand;
pub mod figures;
pub mod fixed_routes_terms;
pub mod flat_order;
pub mod graph_bridges;
pub mod graph_fabric;
mod harness_bridges;
pub mod hierarchy_order;
pub mod hop_bound;
pub mod hop_runs;
pub mod ids;
pub mod internal;
pub mod isolation;
pub mod latency_fold;
pub(crate) mod least;
pub mod model_checks;
pub(crate) mod occupancy;
pub mod origins;
pub mod outcome;
pub mod parts;
pub(crate) mod passive_requirements;
pub mod path_classes;
pub mod paths;
pub mod paths_ref;
pub mod placement_runs;
pub(crate) mod port_pools;
pub mod power;
pub mod power_budget;
pub(crate) mod power_budgets;
pub mod power_membership;
pub mod rack_hierarchy;
pub mod rack_reach;
pub mod reach;
pub(crate) mod reported_paths;
pub mod root_checks;
pub mod routes;
pub mod run_split;
pub mod scoped;
pub mod services;
pub(crate) mod set_nodes;
pub mod skeleton;
pub mod specialize;
pub mod term_build;
pub mod terminal_ends;
pub mod type_checks;
pub mod uncomposed;
pub mod unit;
pub mod unit_graph;
pub(crate) mod unstated;
pub mod whole_model_checks;
pub mod wiring;

use crate::verilog_placement_choice::PlacementChoice;
use anyhow::{anyhow, ensure, Context, Result};
use fabric_model::normalized::{self, Table, Term, TermKey};
use fabric_verilog::{
    constraints::{ConstraintSet, Evaluated},
    elaborate::BlockDesign,
    specification::SpecificationRegistry,
};
use rayon::prelude::*;
use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

pub use ids::{Chain, LocalCell, PathTable, TermIds};

/// A key that indexes a dense table. `size` is the number of keys of the type in a design.
pub trait DenseKey: Copy + Send + Sync + 'static {
    fn index(self) -> usize;
    fn size(ids: &TermIds<'_>) -> usize;
}

impl DenseKey for TermKey {
    fn index(self) -> usize {
        self.0 as usize
    }
    fn size(ids: &TermIds<'_>) -> usize {
        ids.len()
    }
}

fn preserve_typed_error<E>(error: &anyhow::Error) -> Option<anyhow::Error>
where
    E: std::error::Error + Clone + Send + Sync + 'static,
{
    let typed = error.downcast_ref::<E>()?;
    let contexts: Vec<_> = error.chain().take_while(|e| !e.is::<E>()).collect();
    Some(
        contexts
            .into_iter()
            .rev()
            .fold(anyhow::Error::new(typed.clone()), |cause, context| {
                cause.context(context.to_string())
            }),
    )
}

/// A candidate's hard rejection must retain its diagnostic class and source references
/// each time a dependent fact reads it. Preserve any context added by intervening folds.
fn replay_fact_error(error: &anyhow::Error) -> anyhow::Error {
    use crate::verilog_constraints::ConstraintRejection;
    use fabric_verilog::{
        constraint_diagnostics::ConstraintFailure,
        constraints::{ConflictingRequirements, MissingRequiredTarget},
    };
    if let Some(replayed) = preserve_typed_error::<ConstraintRejection>(error)
        .or_else(|| preserve_typed_error::<ConstraintFailure>(error))
        .or_else(|| preserve_typed_error::<ConflictingRequirements>(error))
        .or_else(|| preserve_typed_error::<MissingRequiredTarget>(error))
    {
        return replayed;
    }
    anyhow!("{error:#}")
}

/// A computed fact. `compute` is called at most once per key; whatever it needs it asks of `cx`.
pub trait Fact: 'static {
    type Key: DenseKey;
    type Value: Send + Sync + 'static;
    const NAME: &'static str;
    fn compute(cx: &BuildCx<'_>, key: Self::Key) -> Result<Self::Value>;
}

/// One (fact, key) pair, for the dependency edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FactRef {
    pub fact: &'static str,
    pub key: usize,
}

/// What a fact type cost: distinct keys asked for, and `compute` calls made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FactCount {
    pub keys_requested: usize,
    pub computes: usize,
}

trait ErasedTable: Send + Sync {
    fn name(&self) -> &'static str;
    fn count(&self) -> FactCount;
    fn as_any(&self) -> &dyn Any;
}

struct FactTable<F: Fact> {
    slots: Vec<OnceLock<std::result::Result<Arc<F::Value>, Arc<anyhow::Error>>>>,
    requested: Vec<AtomicBool>,
    computes: AtomicUsize,
    _fact: PhantomData<fn() -> F>,
}

impl<F: Fact> ErasedTable for FactTable<F> {
    fn name(&self) -> &'static str {
        F::NAME
    }
    fn count(&self) -> FactCount {
        FactCount {
            keys_requested: self
                .requested
                .iter()
                .filter(|r| r.load(Ordering::Relaxed))
                .count(),
            computes: self.computes.load(Ordering::Relaxed),
        }
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// How many fact types a context has a table slot for. Every `impl Fact` takes one process-wide
/// slot number; raise this when `slot_of` names it in its panic.
const FACT_SLOTS: usize = 256;

static SLOT_NUMBERS: Mutex<Option<HashMap<TypeId, usize>>> = Mutex::new(None);

thread_local! {
    /// The slot numbers this thread has asked for: bounded by the number of fact types.
    static SLOT_CACHE: RefCell<HashMap<TypeId, usize>> = RefCell::new(HashMap::new());
}

/// The process-wide slot number of fact type `F` (numbered in the order first asked).
fn slot_of<F: Fact>() -> usize {
    let id = TypeId::of::<F>();
    if let Some(slot) = SLOT_CACHE.with(|cache| cache.borrow().get(&id).copied()) {
        return slot;
    }
    let slot = {
        let mut numbers = SLOT_NUMBERS.lock().unwrap_or_else(|e| e.into_inner());
        let numbers = numbers.get_or_insert_with(HashMap::new);
        let next = numbers.len();
        *numbers.entry(id).or_insert(next)
    };
    assert!(
        slot < FACT_SLOTS,
        "more fact types than FACT_SLOTS ({FACT_SLOTS}) in build.rs"
    );
    SLOT_CACHE.with(|cache| cache.borrow_mut().insert(id, slot));
    slot
}

thread_local! {
    /// The facts being computed on this thread, innermost last.
    static STACK: RefCell<Vec<FactRef>> = const { RefCell::new(Vec::new()) };
}

/// The build context: the design, the specifications, the term ids and every computed fact.
pub struct BuildCx<'a> {
    design: &'a BlockDesign,
    registry: &'a SpecificationRegistry,
    ids: TermIds<'a>,
    /// One table per fact type, by [`slot_of`], made on first request.
    tables: Box<[OnceLock<Box<dyn ErasedTable>>]>,
    edges: Option<Mutex<BTreeSet<(FactRef, FactRef)>>>,
    claim_placement_listings: AtomicUsize,
    /// `None`: the ambient rayon pool. `Some(n)`: a private pool of `n` workers (`1`: inline).
    threads: Option<usize>,
    scoped: Option<&'a Evaluated>,
    /// A flat constraint set given to [`BuildCx::with_constraints`], held as scoped constraints
    /// with the whole set in the root scope (RT-ARCH-1009: one machine, no listing of placements).
    owned_scoped: Option<Arc<Evaluated>>,
    choices: &'a [PlacementChoice],
    folded_choices: &'a [crate::verilog_placement_choice::FoldedPlacementPick],
    ranked_route_faces: &'a [(String, fabric_model::face_geometry::PortFace)],
    prove_ranked_route_faces: bool,
    cable_modes: Option<&'a BTreeMap<String, String>>,
    selected_pools: Option<port_pools::SelectedPools>,
    fixed_route_assignment_classes: bool,
    fold_outside_domains: bool,
    fold_physical_outside_groups: bool,
    fold_sparse_routed_groups: bool,
    fold_connected_routed_groups: bool,
    fold_ranked_routed_witnesses: bool,
    fold_ranked_sparse_witnesses: bool,
    routed_outside_groups: OnceLock<Option<Arc<domain_reps::OutsideGroups>>>,
    proved_scoped_passive_modes: bool,
    ranked_rack_hierarchy: bool,
    scoped_route_search: BTreeSet<TermKey>,
    variant_route_fold: bool,
    classes: internal::Classes,
    catalog: OnceLock<std::result::Result<Arc<crate::verilog_harness::Catalog>, String>>,
    /// The rack overlap the build refused, for the caller that words it as the flat build does.
    overlap: Mutex<Option<classes::OverlapDetail>>,
}

fn dependency_report_requested() -> bool {
    std::env::var_os("COMPUTWIN_FACT_EDGES").as_deref() == Some(std::ffi::OsStr::new("1"))
}

impl<'a> BuildCx<'a> {
    /// Compile a design, recording dependency edges only when the build requests their report.
    pub fn for_compilation(
        design: &'a BlockDesign,
        registry: &'a SpecificationRegistry,
    ) -> Result<Self> {
        let mut cx = Self::new(design, registry)?;
        if !dependency_report_requested() {
            cx.edges = None;
        }
        Ok(cx)
    }

    pub fn new(design: &'a BlockDesign, registry: &'a SpecificationRegistry) -> Result<Self> {
        let ids = TermIds::new(&design.tree, &design.top)?;
        let classes = internal::Classes::of_design(design, registry, &ids);
        Ok(Self {
            design,
            registry,
            ids,
            tables: (0..FACT_SLOTS).map(|_| OnceLock::new()).collect(),
            edges: Some(Mutex::default()),
            claim_placement_listings: AtomicUsize::new(0),
            threads: None,
            scoped: None,
            owned_scoped: None,
            choices: &[],
            folded_choices: &[],
            ranked_route_faces: &[],
            prove_ranked_route_faces: false,
            cable_modes: None,
            selected_pools: None,
            fixed_route_assignment_classes: true,
            fold_outside_domains: false,
            fold_physical_outside_groups: false,
            fold_sparse_routed_groups: false,
            fold_connected_routed_groups: false,
            fold_ranked_routed_witnesses: false,
            fold_ranked_sparse_witnesses: false,
            routed_outside_groups: OnceLock::new(),
            proved_scoped_passive_modes: false,
            ranked_rack_hierarchy: true,
            scoped_route_search: BTreeSet::new(),
            variant_route_fold: false,
            classes,
            catalog: OnceLock::new(),
            overlap: Mutex::new(None),
        })
    }

    /// Record the rack overlap that is about to fail the build (the earliest rack in natural path order stays).
    pub fn note_overlap(&self, detail: classes::OverlapDetail) {
        let mut slot = self.overlap.lock().expect("the overlap slot");
        let replace = slot.as_ref().is_none_or(|known| {
            let a = detail.rack.as_deref().unwrap_or("");
            let b = known.rack.as_deref().unwrap_or("");
            fabric_model::path_order::compare_paths(a, b).is_lt()
        });
        if replace {
            *slot = Some(detail);
        }
    }

    /// The rack overlap that failed the build, if one did.
    pub fn take_overlap(&self) -> Option<classes::OverlapDetail> {
        self.overlap.lock().expect("the overlap slot").take()
    }

    fn classes(&self) -> &internal::Classes {
        &self.classes
    }

    /// The connector catalog of the design's specifications, built once.
    pub fn catalog(&self) -> Result<Arc<crate::verilog_harness::Catalog>> {
        self.catalog
            .get_or_init(|| {
                self.registry
                    .connector_catalog()
                    .map(Arc::new)
                    .map_err(|e| format!("{e:#}"))
            })
            .clone()
            .map_err(|e| anyhow!(e))
    }

    /// Project today's flat constraint set per term (RT-ARCH-814 step 4b.2). Without it every
    /// constraint view is empty and `term_lower` behaves as in step 4b.1.
    pub fn with_constraints(mut self, constraints: &'a ConstraintSet) -> Self {
        self.owned_scoped = Some(Arc::new(Evaluated {
            root: constraints.clone(),
            scoped: Vec::new(),
            scoped_domains: Vec::new(),
            commands: 0,
            bodies: 0,
            elapsed: std::time::Duration::ZERO,
            peak_memory_bytes: 0,
        }));
        self
    }

    /// The start units the resolver selected among permitted alternatives (`RT_ALLOWED_RACK_U`),
    /// recorded in the resolution evidence beside the constraint set. A pinned choice is already
    /// an `RT_RACK_U` obligation and is ignored.
    pub fn with_placement_choices(mut self, choices: &'a [PlacementChoice]) -> Self {
        self.choices = choices;
        self
    }

    pub(crate) fn with_folded_placements(
        mut self,
        choices: &'a [crate::verilog_placement_choice::FoldedPlacementPick],
    ) -> Self {
        self.folded_choices = choices;
        self
    }

    pub(crate) fn with_ranked_route_faces(
        mut self,
        faces: &'a [(String, fabric_model::face_geometry::PortFace)],
    ) -> Self {
        self.ranked_route_faces = faces;
        self
    }

    pub(crate) fn with_prove_ranked_route_faces(mut self, prove: bool) -> Self {
        self.prove_ranked_route_faces = prove;
        self
    }

    /// Module-scoped constraints (RT-ARCH-814 step 4b.3b), from `scoped::evaluate`: the clauses of
    /// the `current_block` bodies, each relative to its block, consumed per term without a flat
    /// instance list. A build has a flat constraint set, or scoped constraints, or neither; both
    /// together is an error of the lowering.
    pub fn with_scoped(mut self, scoped: &'a Evaluated) -> Self {
        self.scoped = Some(scoped);
        self
    }

    /// Always `None`: a flat constraint set is held as scoped constraints (see
    /// [`BuildCx::with_constraints`]); read [`BuildCx::scoped`].
    pub fn constraints(&self) -> Option<&'a ConstraintSet> {
        None
    }

    pub fn scoped(&self) -> Option<&Evaluated> {
        self.scoped.or(self.owned_scoped.as_deref())
    }

    pub fn with_cable_modes(mut self, selected: &'a BTreeMap<String, String>) -> Self {
        self.cable_modes = (!selected.is_empty()).then_some(selected);
        self
    }

    pub fn required_cable_mode(&self, term: TermKey) -> Option<&str> {
        self.cable_modes?
            .get(self.ids.name(term))
            .map(String::as_str)
    }

    pub fn placement_choices(&self) -> &'a [PlacementChoice] {
        self.choices
    }

    pub(crate) fn folded_placements(
        &self,
    ) -> &'a [crate::verilog_placement_choice::FoldedPlacementPick] {
        self.folded_choices
    }

    pub(crate) fn with_selected_pools(mut self, selected: port_pools::SelectedPools) -> Self {
        // The ordinary class key describes declared HDL/specifications. An authored
        // binding changes the internal net incidence of this term and its ancestors.
        self.classes = internal::Classes::identity(self.ids.len());
        self.selected_pools = Some(selected);
        self
    }

    pub(crate) fn installed_pool_terminals(
        &self,
    ) -> BTreeMap<String, BTreeMap<String, Vec<String>>> {
        self.selected_pools
            .iter()
            .flatten()
            .map(|(term, interfaces)| (self.ids.name(*term).to_owned(), interfaces.clone()))
            .collect()
    }

    pub(crate) fn has_selected_pools(&self) -> bool {
        self.selected_pools.is_some()
    }

    pub(crate) fn pool_terminals(
        &self,
        term: TermKey,
        specification: &fabric_verilog::specification::ComponentSpecification,
    ) -> Result<std::borrow::Cow<'_, port_pools::Interfaces>> {
        match self
            .selected_pools
            .as_ref()
            .and_then(|selected| selected.get(&term))
        {
            Some(interfaces) => Ok(std::borrow::Cow::Borrowed(interfaces)),
            None => Ok(std::borrow::Cow::Owned(
                crate::verilog_constraints::default_pool_selection(specification)?,
            )),
        }
    }

    pub(crate) fn with_fixed_route_assignment_classes(mut self, enabled: bool) -> Self {
        self.fixed_route_assignment_classes = enabled;
        self
    }

    pub fn with_outside_domain_groups(
        mut self,
        enabled: bool,
        physical: bool,
        sparse: bool,
        connected: bool,
        ranked_witnesses: bool,
    ) -> Self {
        self.fold_outside_domains = enabled;
        self.fold_physical_outside_groups = physical;
        self.fold_sparse_routed_groups = sparse;
        self.fold_connected_routed_groups = connected;
        self.fold_ranked_routed_witnesses = ranked_witnesses;
        self
    }

    pub fn with_ranked_sparse_witnesses(mut self, enabled: bool) -> Self {
        self.fold_ranked_sparse_witnesses = enabled;
        self
    }

    pub(crate) fn with_proved_scoped_passive_modes(mut self) -> Self {
        self.proved_scoped_passive_modes = true;
        self
    }

    pub(super) fn fold_outside_domains(&self) -> bool {
        self.fold_outside_domains
    }

    pub fn with_ranked_rack_hierarchy(mut self, enabled: bool) -> Self {
        self.ranked_rack_hierarchy = enabled;
        self
    }

    pub(crate) fn with_scoped_route_search(mut self, scopes: BTreeSet<TermKey>) -> Self {
        self.scoped_route_search = scopes;
        self
    }

    pub(crate) fn with_variant_route_fold(mut self, enabled: bool) -> Self {
        self.variant_route_fold = enabled;
        self
    }

    /// Make every term its own `internal` class, as `COMPUTWIN_BUILD_NO_CLASSES=1` does for every
    /// build (a test can ask for it without touching the environment of other tests).
    pub fn with_identity_classes(mut self) -> Self {
        self.classes = internal::Classes::identity(self.ids.len());
        self
    }

    /// Use a private pool of `threads` workers instead of the ambient pool (`1` runs the levels
    /// inline on the calling thread, with no pool).
    pub fn with_threads(mut self, threads: usize) -> Self {
        self.threads = Some(threads.max(1));
        self
    }

    pub fn design(&self) -> &'a BlockDesign {
        self.design
    }

    pub fn registry(&self) -> &'a SpecificationRegistry {
        self.registry
    }

    pub fn ids(&self) -> &TermIds<'a> {
        &self.ids
    }

    /// The assessments own their verdicts. Their per-term hop runs and both views of the
    /// connectivity skeleton can leave memory before the writer constructs physical chains.
    pub(crate) fn finish_topology_checks(&mut self) {
        self.report_dependency_edges();
        self.tables[slot_of::<skeleton::SkeletonAll>()].take();
        self.tables[slot_of::<skeleton::Skeleton>()].take();
        self.tables[slot_of::<hop_runs::HopRuns>()].take();
    }

    /// Emit the requested diagnostic after the engineering checks finish.
    pub fn report_dependency_edges(&self) {
        if dependency_report_requested() {
            let mut pairs = BTreeMap::new();
            for (caller, dependency) in self.edges() {
                *pairs
                    .entry((caller.fact, dependency.fact))
                    .or_insert(0usize) += 1;
            }
            for ((caller, dependency), count) in pairs {
                let edge = serde_json::json!({
                    "caller": caller,
                    "dependency": dependency,
                    "distinct_key_pairs": count,
                });
                eprintln!("FACT_EDGE {edge}");
            }
        }
    }

    /// The table of `F`: reading an initialised slot writes nothing shared, so the threads of a
    /// parallel fold do not contend on it.
    fn table_ref<F: Fact>(&self) -> &FactTable<F> {
        self.tables[slot_of::<F>()]
            .get_or_init(|| {
                let size = <F::Key as DenseKey>::size(&self.ids);
                Box::new(FactTable::<F> {
                    slots: (0..size).map(|_| OnceLock::new()).collect(),
                    requested: (0..size).map(|_| AtomicBool::new(false)).collect(),
                    computes: AtomicUsize::new(0),
                    _fact: PhantomData,
                })
            })
            .as_any()
            .downcast_ref::<FactTable<F>>()
            .expect("a table holds its own fact type")
    }

    /// Read a successful, already computed fact without starting another computation.
    fn computed<F: Fact>(&self, key: F::Key) -> Option<&F::Value> {
        let table = self.tables[slot_of::<F>()].get()?;
        let table = table.as_any().downcast_ref::<FactTable<F>>()?;
        table
            .slots
            .get(key.index())?
            .get()?
            .as_ref()
            .ok()
            .map(Arc::as_ref)
    }

    /// The value of fact `F` at `key`, computed on first request. The request is an edge from the
    /// fact being computed on this thread, if any.
    pub fn get<F: Fact>(&self, key: F::Key) -> Result<Arc<F::Value>> {
        let table = self.table_ref::<F>();
        let index = key.index();
        ensure!(
            index < table.slots.len(),
            "{} key {index} is out of range",
            F::NAME
        );
        let me = FactRef {
            fact: F::NAME,
            key: index,
        };
        if let Some(edges) = &self.edges {
            STACK.with(|stack| {
                if let Some(&parent) = stack.borrow().last() {
                    edges
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert((parent, me));
                }
            });
        }
        // Read first: a store to a line every thread reads would bounce it between cores.
        if !table.requested[index].load(Ordering::Relaxed) {
            table.requested[index].store(true, Ordering::Relaxed);
        }
        let slot = table.slots[index].get_or_init(|| {
            table.computes.fetch_add(1, Ordering::Relaxed);
            STACK.with(|stack| stack.borrow_mut().push(me));
            let value = F::compute(self, key);
            STACK.with(|stack| stack.borrow_mut().pop());
            value.map(Arc::new).map_err(Arc::new)
        });
        match slot {
            Ok(value) => Ok(Arc::clone(value)),
            Err(error) => Err(replay_fact_error(error)),
        }
    }

    /// Per fact type: keys requested and computes run.
    pub fn counters(&self) -> BTreeMap<&'static str, FactCount> {
        self.tables
            .iter()
            .filter_map(|slot| slot.get())
            .map(|table| (table.name(), table.count()))
            .collect()
    }

    /// How many times this build listed claim placements, including the
    /// representative view's fallback for open classes.
    pub fn claim_placement_listings(&self) -> usize {
        self.claim_placement_listings.load(Ordering::Relaxed)
    }

    fn note_claim_placement_listing(&self) {
        self.claim_placement_listings
            .fetch_add(1, Ordering::Relaxed);
        domains::note_listing();
    }

    /// Dependency edges seen so far: requester to requested.
    pub fn edges(&self) -> Vec<(FactRef, FactRef)> {
        let Some(edges) = &self.edges else {
            return Vec::new();
        };
        edges
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .copied()
            .collect()
    }

    /// Run `f` on every term, by block height ascending (children before parents), in parallel
    /// within one height. The first error in lexicographic instance-path order wins.
    pub fn for_each_term(&self, f: impl Fn(TermKey) -> Result<()> + Sync) -> Result<()> {
        let check_level_deterministic = |level: &[TermKey]| -> Result<()> {
            let mut ordered = level.to_vec();
            ordered.sort_by_key(|&term| {
                let prefix = least::least_prefix(self, term);
                (prefix.is_none(), prefix, term)
            });
            for term in ordered {
                f(term)?;
            }
            Ok(())
        };
        let run = || -> Result<()> {
            for level in self.ids.levels() {
                if let Err(err) = level.par_iter().try_for_each(|&term| f(term)) {
                    if level.len() > 1 {
                        check_level_deterministic(level)?;
                    }
                    return Err(err);
                }
            }
            Ok(())
        };
        match self.threads {
            None => run(),
            Some(1) => {
                for level in self.ids.levels() {
                    if let Err(err) = level.iter().try_for_each(|&term| f(term)) {
                        if level.len() > 1 {
                            check_level_deterministic(level)?;
                        }
                        return Err(err);
                    }
                }
                Ok(())
            }
            Some(threads) => rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .context("start the build workers")?
                .install(run),
        }
    }
}

/// What the constraint projection did on one design (RT-ARCH-814 step 4b.2).
#[derive(Debug, Clone, Default)]
pub struct ConstraintReport {
    pub obligations: usize,
    /// Obligations resolved to cells (and so owned by a placement).
    pub resolved: usize,
    /// Obligations that name no cell and stay root entries.
    pub root_entries: usize,
    /// The placement family, consumed by the moved tables.
    pub placement: classes::ShapeStats,
    /// `RT_POSITION_MM` clauses: `PlacementFrames` rows, once per authoring term.
    pub frames: usize,
    /// What the scoped projection did, when the build was given scoped constraints.
    pub scoped: Option<scoped::ScopedReport>,
}

impl ConstraintReport {
    /// One `stage_timing` mark per design.
    pub fn print(&self, label: &str) {
        let mark = fabric_model::stage_timing::mark;
        let p = &self.placement;
        mark(&format!(
            "term_constraints {label} obligations={} frames={} resolved={} root_entries={} \
             placement: owner_terms={} classes={} overrides={} variants={} overrides_from_empty={}",
            self.obligations,
            self.frames,
            self.resolved,
            self.root_entries,
            p.owner_terms,
            p.classes,
            p.overrides,
            p.variants,
            p.overrides_from_empty
        ));
        if let Some(scoped) = &self.scoped {
            scoped.print(label);
        }
    }
}

/// The moved tables as a normalized model, from facts alone (RT-ARCH-814 step 4b): no flat
/// instance list, no flat model. Placements are counted per term from the block tree, not listed.
pub fn term_lower(cx: &BuildCx<'_>) -> Result<normalized::Model> {
    Ok(term_lower_with_report(cx)?.0)
}

/// [`term_lower`], what the constraint projection did and where the composed checks stand.
pub fn term_lower_with_report(
    cx: &BuildCx<'_>,
) -> Result<(normalized::Model, ConstraintReport, checks::TermChecks)> {
    lower_with_report(cx).map_err(|error| defer_bare_net(cx, error))
}

/// The flat build validates the pin and bus attachments before it resolves nets, so a design
/// whose pin meets another part on a net with no link is worded by the attachment check there.
/// The route fold of the term track meets that net first and refuses it as a bare net; where the
/// net carries a pin or bus attachment fault the attachment words win (RT-ARCH-1019).
fn defer_bare_net(cx: &BuildCx<'_>, error: anyhow::Error) -> anyhow::Error {
    if format!("{error:#}").contains(crate::verilog::BARE_NET_MESSAGE) {
        if let Err(attachment) = crate::verilog_board::check_attachments_terms(cx) {
            return attachment;
        }
    }
    error
}

fn lower_with_report(
    cx: &BuildCx<'_>,
) -> Result<(normalized::Model, ConstraintReport, checks::TermChecks)> {
    let scoped = cx.scoped().is_some();

    // The checks of a part type and its children only run first, as the flat lowering's first
    // loop and the containment after the prelude do (4b.7-1).
    type_checks::check(cx)?;
    // The terminals that connections end on (RT-ARCH-959): a design that places one part type with
    // different ends is refused here, by its typed reason, before any fact holds it as a string.
    // The decision reads the cable checks of every term: they are computed here by the walk the
    // lowering uses (a height at a time, side by side). A fault is not reported here (the loop
    // below reports it in its own order); the decision then finds no ends yet.
    cx.for_each_term(|term| {
        let _ = cx.get::<reach::Reach>(term);
        Ok(())
    })?;
    let ends = terminal_ends::terminal_end_contexts(cx)?;
    let variable_ends = ends.as_deref().filter(|ends| ends.needs_variants());
    let mixed_row_racks = scoped::has_mixed_row_racks(cx)?;
    let constrained = scoped || variable_ends.is_some() || mixed_row_racks;
    cx.for_each_term(|term| {
        cx.get::<parts::Parts>(term)?;
        cx.get::<origins::Origins>(term)?;
        let class = cx.internal_class(term);
        internal::topology_for_rows(cx, class)?;
        cx.get::<internal::DeviceForwarding>(class)?;
        cx.get::<internal::LogicalLinks>(class)?;
        cx.get::<internal::NvlinkPorts>(class)?;
        cx.get::<checks::NvlinkCoverage>(term)?;
        cx.get::<wiring::Segments>(term)?;
        cx.get::<routes::RouteRows>(term)?;
        cx.get::<reach::Reach>(term)?;
        cx.get::<wiring::RackBoundary>(term)?;
        cx.get::<services::HasServices>(term)?;
        cx.get::<power::PowerPart>(term)?;
        if scoped || mixed_row_racks {
            cx.get::<scoped::ScopedView>(term)?;
        }
        Ok(())
    })?;
    let ids = cx.ids();
    // Resolve the internal topology first to preserve diagnostic order when both it
    // and a service declaration are invalid.
    for term in ids.keys() {
        cx.get::<services::ServiceResources>(term)?;
        cx.get::<services::PcieCheck>(term)?;
        cx.get::<services::ServiceOwners>(term)?;
    }
    // The required physical terminals that nothing meets come after every cable check and the
    // services, as in the flat build.
    if let Err(error) = reach::require_met(cx) {
        assemblies::check_common_mates(cx)?;
        return Err(error);
    }
    // The reachability domains and the bounds on them (4b.6-1), from the constraints.
    cx.get::<domains::Domains>(constraints::Whole)?;
    let mut terms = BTreeMap::new();
    let mut counts = BTreeMap::new();
    let mut rows = BTreeMap::new();
    let mut present = BTreeSet::new();
    let mut variant_contexts = BTreeMap::new();
    let mut context_overrides: Vec<normalized::ContextOverride<TermKey>> = Vec::new();
    let mut stats = classes::ShapeStats::default();
    let mut next = ids.len() as u32;
    // The terms that emit rack rows (the Row terms: a rack under a Row belongs to it).
    let mut rack_holders = vec![false; ids.len()];
    let contexts = row_contexts(cx)?;
    let enclosures = cx.get::<internal::Enclosures>(constraints::Whole)?;
    let mut topologies = Vec::with_capacity(ids.len());
    for term in ids.keys() {
        let enclosure = enclosures[term.index()];
        let mut rows = Vec::new();
        if let Some(contexts) = variable_ends.and_then(|ends| ends.contexts(term)) {
            for ordinal in 0..contexts.len() {
                rows.push(internal::term_rows(
                    cx,
                    term,
                    enclosure,
                    Some(ordinal as u32),
                )?);
            }
        } else {
            rows.push(internal::term_rows(cx, term, enclosure, None)?);
        }
        topologies.push(rows);
    }
    // Graph and topology hierarchy share their rows once any context has a topology view.
    let view = topologies.iter().flatten().any(|topology| topology.view);
    if view {
        present.insert(Table::TopoInstances);
        present.insert(Table::TopoHierarchy);
    }
    let mut faulted: Vec<(TermKey, anyhow::Error)> = Vec::new();
    let mut rack_hierarchy_owner = None;
    for term in ids.keys() {
        terms.insert(
            term,
            Term {
                label: ids.name(term).to_owned(),
                variant_of: None,
                reason: None,
            },
        );
        let parts = cx.get::<parts::Parts>(term)?;
        if parts.ranked_rack_children {
            rack_hierarchy_owner = Some(term);
            present.insert(Table::GraphHierarchy);
        }
        let (natural, split_natural) = match contexts[term.0 as usize] {
            (_, false) => (&parts.natural_racks[..], &[][..]),
            (_, true) if parts.natural_racks.is_empty() => (&[][..], &[][..]),
            (false, true) => (&[][..], &[][..]),
            (true, true) => (&[][..], &parts.natural_racks[..]),
        };
        rack_holders[term.0 as usize] =
            emitted_has_racks(&parts, natural) || emitted_has_racks(&parts, split_natural);
        // The frames this term authored: one row per cell with an `RT_POSITION_MM` or `RT_ROTATION_DEG` clause, in every group.
        let frames: Vec<parts::Row> = if scoped {
            scoped::frame_rows(cx, term)?
                .into_iter()
                .map(|(key, frame)| parts::Row {
                    table: Table::PlacementFrames,
                    key,
                    value: crate::normalize::frame_value(frame),
                })
                .collect()
        } else {
            Vec::new()
        };
        let emitted: Vec<&parts::Row> = parts.rows.iter().chain(natural).chain(&frames).collect();
        let topologies = &topologies[term.index()];
        let shaped = if constrained {
            match classes::shape_with_natural(cx, term, &emitted, split_natural, topologies) {
                Ok(shaped) => shaped,
                // A fault of this term's facts: the terms are shaped on, and the fault worded is
                // the one of the term whose first placement is first in natural path order (the
                // block types of even and odd position are two terms, and the flat build words
                // the first placement, not the first term shaped).
                Err(error) => {
                    faulted.push((term, error));
                    continue;
                }
            }
        } else {
            classes::Shape {
                groups: vec![classes::Group {
                    rows: emitted
                        .iter()
                        .copied()
                        .chain(&topologies[0].rows)
                        .cloned()
                        .collect(),
                    reason: None,
                    contexts: Vec::new(),
                }],
                overrides: Vec::new(),
                stats: classes::ShapeStats::default(),
            }
        };
        stats += shaped.stats;
        let ctxs = if constrained {
            Some(cx.get::<scoped::ScopedView>(term)?)
        } else {
            None
        };
        let mut remaining = ids.block(term).placements;
        let mut group_terms: Vec<TermKey> = Vec::with_capacity(shaped.groups.len());
        for (index, group) in shaped.groups.into_iter().enumerate() {
            let key = if index == 0 {
                term
            } else {
                let key = TermKey(next);
                next += 1;
                let ctxs = ctxs
                    .as_ref()
                    .context("a variant needs the contexts of its term")?;
                let members: u128 = group
                    .contexts
                    .iter()
                    .map(|&c| ctxs.contexts[c as usize].weight)
                    .sum();
                remaining -= members;
                terms.insert(
                    key,
                    Term {
                        label: ids.name(term).to_owned(),
                        variant_of: Some(term),
                        reason: group.reason,
                    },
                );
                counts.insert(key, members);
                variant_contexts.insert(key, group.contexts);
                key
            };
            group_terms.push(key);
            let mut group_rows = group.rows;
            if view {
                let twins: Vec<parts::Row> = group_rows
                    .iter()
                    .filter(|row| row.table == Table::GraphHierarchy)
                    .map(|row| parts::Row {
                        table: Table::TopoHierarchy,
                        key: row.key.clone(),
                        value: row.value.clone(),
                    })
                    .collect();
                group_rows.extend(twins);
            }
            for row in group_rows {
                present.insert(row.table);
                ensure!(
                    rows.insert(
                        normalized::RowKey {
                            term: key,
                            table: row.table,
                            key: row.key.clone(),
                        },
                        row.value,
                    )
                    .is_none(),
                    "{} holds two {} rows keyed {:?}",
                    ids.name(term),
                    row.table.name(),
                    row.key
                );
            }
        }
        counts.insert(term, remaining);
        for o in shaped.overrides {
            context_overrides.push(normalized::ContextOverride {
                term: group_terms[o.group],
                context: o.context,
                table: o.table,
                key: o.key,
                pointer: o.pointer,
                kind: o.kind,
                value: o.value,
            });
        }
        // The route tables as segments are keyed by block type and are the same in every
        // placement and variant of it: they belong to the base term.
        for row in cx.get::<routes::RouteRows>(term)?.iter() {
            present.insert(row.table);
            ensure!(
                rows.insert(
                    normalized::RowKey {
                        term,
                        table: row.table,
                        key: row.key.clone(),
                    },
                    row.value.clone(),
                )
                .is_none(),
                "{} holds two {} rows keyed {:?}",
                ids.name(term),
                row.table.name(),
                row.key
            );
        }
    }
    // The fault worded is the one of the term whose first placement is first in natural order.
    if !faulted.is_empty() {
        let mut least: Option<(String, anyhow::Error)> = None;
        for (term, error) in faulted {
            let at = least::natural_prefix(cx, term).unwrap_or_default();
            let earlier = least.as_ref().is_none_or(|(known, _)| {
                fabric_model::path_order::compare_paths(&at, known).is_lt()
            });
            if earlier {
                least = Some((at, error));
            }
        }
        if let Some((_, error)) = least {
            return Err(error);
        }
    }
    // The power facts of each part type (4b.5d): a term-only row, keyed by the type.
    for term in ids.keys() {
        if let Some(part) = &*cx.get::<power::PowerPart>(term)? {
            present.insert(Table::PowerParts);
            rows.insert(
                normalized::RowKey {
                    term,
                    table: Table::PowerParts,
                    key: String::new(),
                },
                serde_json::to_value(part)?,
            );
        }
    }
    // The declarations of the reachability domains (4b.6-1b): term-only rows, keyed by declaration.
    for row in domains::domain_rows(cx, &*cx.get::<domains::Domains>(constraints::Whole)?)? {
        present.insert(Table::DomainDecls);
        ensure!(
            rows.insert(
                normalized::RowKey {
                    term: row.term,
                    table: Table::DomainDecls,
                    key: row.key.clone(),
                },
                row.value,
            )
            .is_none(),
            "{} holds two domain_decls rows keyed {:?}",
            ids.name(row.term),
            row.key
        );
    }
    let report = if scoped {
        let scoped_report = scoped::report(cx, &rack_holders)?;
        let mut report = ConstraintReport {
            obligations: scoped_report.obligations,
            resolved: scoped_report.resolved,
            root_entries: scoped_report.obligations - scoped_report.resolved,
            placement: stats,
            frames: scoped_report.frames,
            ..ConstraintReport::default()
        };
        report.scoped = Some(scoped_report);
        report
    } else {
        ConstraintReport::default()
    };
    let term_checks = checks::term_checks(cx)?;
    let model = normalized::Model {
        terms,
        placements: Vec::new(),
        placement_counts: counts,
        variant_contexts,
        contexts: contexts_table(cx, constrained, variable_ends)?,
        context_overrides,
        rows,
        cells: structure_cells(cx),
        placement_overrides: Vec::new(),
        root: ids.root(),
        root_facts: expand::root_facts(cx)?,
        present,
        // The flat route tables are derived from the rows above by `routes::expand_routes`,
        // in the construction order of the flat lowering; nothing stores their rank.
        orders: BTreeMap::from([
            // The hierarchy lists a node, then the nodes below it, depth first.
            (Table::GraphHierarchy, normalized::Order::Traversal),
            (Table::TopoHierarchy, normalized::Order::Traversal),
            (Table::Connections, normalized::Order::Construction),
            (Table::Connectors, normalized::Order::Construction),
            (Table::TopoFabricLinks, normalized::Order::Construction),
            (Table::EndFaces, normalized::Order::Sorted),
            (Table::CableAssemblies, normalized::Order::Sorted),
            (Table::BinaryCablePositionMaps, normalized::Order::Sorted),
        ]),
        components_indexed: false,
        ranks: BTreeMap::new(),
    };
    // The fabric services (4b.5d) need the connections of the routes, which the rows derive, so
    // they are computed here with the flat words. Their rows belong to the deepest placement that
    // holds every path they name (decision 15, the rule of the grouping producer). A design with
    // none costs one fact per term.
    let mut model = model;
    if let Some(owner) = rack_hierarchy_owner {
        model
            .root_facts
            .insert(rack_hierarchy::FACT.to_owned(), serde_json::json!(owner.0));
    }
    if *cx.get::<services::HasServices>(ids.root())? {
        let routes = routes::expand_routes(&model, cx)?;
        let fabric = services::fabric_services(cx, &routes.connections)?;
        for (key, value) in services::fabric_term_rows(cx, &fabric.services)? {
            model.present.insert(key.table);
            model.rows.insert(key, value);
        }
    }
    // The refusals of the placement and the fixed routes, last as in the flat lowering.
    expand::require_composed(cx, &model)?;
    hierarchy_order::capture(cx, &mut model)?;
    // The derived fixed routes are stored with the model (D2), the size of the clauses.
    if let Some((fact, assignments)) =
        fixed_routes_terms::stored_facts(cx, &model, cx.fixed_route_assignment_classes)?
    {
        model
            .root_facts
            .insert(fixed_routes_terms::STORED_FACT.to_owned(), fact);
        if let Some(assignments) = assignments {
            model.root_facts.insert(
                fixed_routes_terms::assignment_classes::FACT.to_owned(),
                assignments,
            );
        }
        if let Some(classes) = fixed_routes_terms::pin_classes::capture(cx, &model)? {
            model
                .root_facts
                .insert(fixed_routes_terms::pin_classes::FACT.to_owned(), classes);
        }
    }
    Ok((model, report, term_checks))
}

/// The cells of every term that has any: name, child, specification, original module and origin.
/// The contexts of every term (RT-ARCH-1009), by term index; empty without constraints.
fn contexts_table(
    cx: &BuildCx<'_>,
    constrained: bool,
    variable_ends: Option<&terminal_ends::Ends>,
) -> Result<fabric_model::variants::VariantTable> {
    let ids = cx.ids();
    if !constrained {
        return Ok(Default::default());
    }
    let mut terms = Vec::with_capacity(ids.len());
    for term in ids.keys() {
        let contexts = variable_ends
            .and_then(|ends| ends.contexts(term))
            .filter(|contexts| contexts.len() > 1);
        terms.push(cx.get::<scoped::ScopedView>(term)?.variants(term, contexts));
    }
    let table = fabric_model::variants::VariantTable { terms };
    let placements: Vec<u128> = ids.keys().map(|t| ids.block(t).placements).collect();
    table.check(&placements)?;
    Ok(table)
}

fn structure_cells(cx: &BuildCx<'_>) -> BTreeMap<TermKey, Vec<normalized::Cell<TermKey>>> {
    let ids = cx.ids();
    ids.keys()
        .filter(|term| !ids.block(*term).cells.is_empty())
        .map(|term| {
            let paths = ids.paths(term);
            let cells = ids
                .block(term)
                .cells
                .iter()
                .enumerate()
                .map(|(i, cell)| {
                    let local = LocalCell(i as u32);
                    normalized::Cell {
                        name: paths.render(local),
                        child: ids.child(term, local),
                        specification: cell.specification.clone(),
                        original_module: cell.original_module.clone(),
                        source: cell.source.clone(),
                    }
                })
                .collect();
            (term, cells)
        })
        .collect()
}

fn emitted_has_racks(parts: &parts::PartRows, natural: &[parts::Row]) -> bool {
    parts
        .rows
        .iter()
        .chain(natural)
        .any(|row| row.table == Table::Racks)
}

/// Per term: (some placement is outside every Row, some placement is under one). Rack rows of a
/// term under a Row belong to that Row's term. A Row is a typed Row or an ordinary scope whose
/// racks select it with `RT_ROW` (through those racks only).
fn row_contexts(cx: &BuildCx<'_>) -> Result<Vec<(bool, bool)>> {
    let ids = cx.ids();
    let mut contexts = vec![(false, false); ids.len()];
    contexts[ids.root().0 as usize] = (true, false);
    let mut order: Vec<_> = ids.keys().collect();
    order.sort_by_key(|term| std::cmp::Reverse(ids.block(*term).height));
    for term in order {
        let own = cx.get::<parts::Bound>(term)?;
        let is_row = parts::bound_of(&own).is_some_and(|b| {
            b.specification.kind == fabric_verilog::specification::ComponentKind::Row
        });
        let here = if is_row {
            (false, true)
        } else {
            contexts[term.0 as usize]
        };
        // An ordinary scope that racks select with RT_ROW passes the Row context only through
        // the selecting cells; its other cells keep its own context.
        let selecting = if is_row {
            Vec::new()
        } else {
            (*cx.get::<constraints::RowSelection>(term)?).clone()
        };
        for index in 0..ids.block(term).cells.len() {
            let cell = LocalCell(index as u32);
            let child = ids.child(term, cell).0 as usize;
            let below = if selecting.iter().any(|chain| chain[0].1 == cell) {
                (false, true)
            } else {
                here
            };
            contexts[child].0 |= below.0;
            contexts[child].1 |= below.1;
        }
    }
    Ok(contexts)
}
