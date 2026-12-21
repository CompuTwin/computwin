//! The whole flat model of the term track (RT-ARCH-814 step 4b.6-2): root facts, refusals and the
//! expansion that derives every flat field the rows do not hold.
//!
//! [`root_facts`] are the facts the grouping producer keeps verbatim at the root and that are a
//! function of the specifications alone (`format`, `name`, `groups`, `authored_connectors`,
//! `switch_tiers`). [`expand_full`] is what 4b.7's accessor calls: the rows expanded
//! ([`crate::normalize::expand`]), the route tables derived from them ([`super::routes::expand_routes`]),
//! the power network ([`super::power::expand_power`]), the reachability domains
//! ([`super::domains::DomainSet::expand`]), the facility facts, connector positions and
//! route assignments of the physical context, and the source origins. The last two are the flat
//! functions themselves ([`crate::verilog_fixed_routes::apply`], [`crate::verilog_origins::lower`])
//! run on the expanded model and on the instances of the expanded tree, so no second
//! implementation exists; they and the two persisted contexts exist only within the expansion
//! budget. A design over it that authors a physical context or a physical route clause is refused
//! by [`require_composed`] with a named error, never skipped (decision 9(e)).
use super::wiring::Structure;
use super::BuildCx;
use crate::placement_frame::Pose;
use crate::verilog::{parameters, port_interfaces, BoundComponents};
use crate::verilog_fixed_routes::PhysicalRouteContext;
use crate::verilog_placement::HierarchyContext;
use anyhow::{bail, Context, Result};
use fabric_model::normalized::{Model, Placement, Table, TermKey};
use fabric_model::FabricDef;
use fabric_verilog::constraints::{ConstraintProperty as P, ConstraintSet};
use fabric_verilog::elaborate::ElaboratedDesign;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

/// A named sub-step of the expansion, timed (wall and CPU seconds) under the corpus label of the
/// thread when it has one (`fabric_model::stage_timing::phases`).
use fabric_model::stage_timing::phases::phase_here_cpu as timed;

/// The instance budget of the flat expansion: what the elaborator allows by default.
pub fn expansion_budget() -> u128 {
    fabric_verilog::elaborate::Elaborator::default()
        .limits
        .max_expansion as u128
}

pub use fabric_verilog::elaborate::with_expansion_budget;

/// Whether the design is within [`expansion_budget`].
pub fn within_budget(cx: &BuildCx<'_>) -> bool {
    cx.design().tree.flat_instances() <= expansion_budget()
}

/// The root facts of the term model: the fields of the flat model that are a function of the
/// specifications and are kept verbatim at the root, serialized as the grouping producer does.
pub fn root_facts(cx: &BuildCx<'_>) -> Result<BTreeMap<String, Value>> {
    let mut skeleton = FabricDef::new(&cx.design().top);
    skeleton.authored_connectors = cx.registry().authored_connectors();
    skeleton.switch_tiers = switch_tiers(cx)?;
    crate::normalize::flat_root_facts(&skeleton)
}

/// The tier table: the tiers of the fabric switches (the auxiliary NVLink enclosures are not),
/// which are the switch types of the design, whatever their number of placements.
fn switch_tiers(cx: &BuildCx<'_>) -> Result<Vec<fabric_model::SwitchTierDef>> {
    let mut tiers = Vec::new();
    for term in cx.ids().keys() {
        let bound = cx.get::<super::parts::Bound>(term)?;
        let Some(bound) = super::parts::bound_of(&bound) else {
            continue;
        };
        let specification = &bound.specification;
        if specification.kind != fabric_verilog::specification::ComponentKind::Switch
            || crate::verilog::auxiliary_switch_kind(specification).is_some()
        {
            continue;
        }
        tiers.push(
            specification
                .switch_tier
                .context("switch tier missing from captured specification")?,
        );
    }
    crate::verilog::switch_tier_table(tiers)
}

/// The constraints the placement and the fixed routes read: the flat set the caller gives, the
/// flat set of the build, or (a build with module-scoped constraints and none given) the root
/// clauses, which hold no clause written inside a module body.
pub(super) fn constraint_set(
    cx: &BuildCx<'_>,
    given: Option<&ConstraintSet>,
    full: bool,
) -> Result<ConstraintSet> {
    match (given.or(cx.constraints()), cx.scoped()) {
        (Some(constraints), _) => Ok(constraints.clone()),
        // The check of the fixed routes reads the root clauses: a route clause written inside a
        // module body is refused before it runs.
        (None, Some(scoped)) if scoped.scoped.is_empty() || !full => Ok(scoped.root.clone()),
        (None, Some(_)) => bail!(
            "a build with module-scoped constraints expands with the flat constraint set of the \
             design, which the caller evaluates: the term track holds the clauses relative to \
             their modules"
        ),
        (None, None) => Ok(ConstraintSet {
            profile: fabric_verilog::tcl_tool::TCL_PROFILE.into(),
            tcl_version: "not_invoked".into(),
            source_documents: Default::default(),
            domains: Default::default(),
            planes: Default::default(),
            contracts: Default::default(),
            wiring_rules: Default::default(),
            obligations: Vec::new(),
        }),
    }
}

/// Whether the design authors a physical context or a clause the fixed routes read.
pub(super) fn has_physical_facts(cx: &BuildCx<'_>) -> Result<bool> {
    if !cx.ranked_route_faces.is_empty() {
        return Ok(true);
    }
    let relevant = |property| crate::verilog_fixed_routes::relevant(property);
    let clauses = match (cx.constraints(), cx.scoped()) {
        (Some(constraints), _) => constraints.obligations.iter().any(|o| relevant(o.property)),
        (None, Some(scoped)) => {
            scoped.root.obligations.iter().any(|o| relevant(o.property))
                || scoped
                    .scoped
                    .iter()
                    .any(|o| relevant(o.obligation.property))
        }
        (None, None) => false,
    };
    if clauses {
        return Ok(true);
    }
    for term in cx.ids().keys() {
        let bound = cx.get::<super::parts::Bound>(term)?;
        if super::parts::bound_of(&bound)
            .is_some_and(|b| b.specification.physical_context.is_some())
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Check placement geometry and fixed physical routes over their authored term contexts.
pub fn require_composed(cx: &BuildCx<'_>, model: &Model) -> Result<()> {
    check_face_frames(model)?;
    match (cx.constraints(), cx.scoped()) {
        (Some(constraints), _) => {
            crate::verilog_placement::refuse_off_axis_geometry(constraints)?;
        }
        (None, Some(scoped)) => {
            crate::verilog_placement::refuse_off_axis_geometry(&scoped.root)?;
        }
        (None, None) => {}
    }
    if !has_physical_facts(cx)? {
        return Ok(());
    }
    // The check is the flat derivation over the clauses' slice of the term model (RT-ARCH-1025):
    // no count decides it and no placement is listed. The clauses a module body writes are made
    // absolute under one placement of each class of their term.
    match super::fixed_routes_terms::derive_of(cx, model) {
        Ok(_) => Ok(()),
        Err(error) => {
            crate::verilog_constraints::observe_unpinned_term_choices(cx)?;
            Err(error)
        }
    }
}

/// Exercise the same checks with an explicit expansion budget. Their result is independent of it.
pub fn require_composed_within(cx: &BuildCx<'_>, model: &Model, _budget: u128) -> Result<()> {
    require_composed(cx, model)
}

/// A frame that is no quarter turn about the vertical axis above a rack whose Row authors a
/// facing: the flat words of `rack_face_geometry`, naming the first such rack in flat order. A
/// rack counts when its own placement is authored (a frame row targets it) and it has a face
/// geometry; its turn is the sum of the turns of the frames above it.
///
/// The check walks the cells of the model in flat order (a placement before what it holds, cells
/// in cell order) carrying, for the subtree below a cell, the frame rows that target something
/// in it (their remaining keys) and the pose each was authored in; a subtree that holds no such
/// rack is decided once per (term, carried rows, pose) and skipped for every placement of the
/// term after that. No placement is listed (RT-ARCH-1007).
fn check_face_frames(model: &Model) -> Result<()> {
    if !model.present.contains(&Table::RackFaceGeometry)
        || !model.present.contains(&Table::PlacementFrames)
    {
        return Ok(());
    }
    let mut walk = FaceWalk {
        model,
        decided: HashMap::new(),
    };
    match walk.node(
        model.root,
        Some(0),
        "",
        &BTreeMap::new(),
        &Pose::ROOT,
        None,
        None,
    )? {
        Some(hit) => bail!("{hit}"),
        None => Ok(()),
    }
}

/// A frame row that reaches below a cell: the frame (its offset dropped: only the turn is read),
/// and the pose of the block it was authored in with the names of the frames that set it.
#[derive(Clone)]
struct Carried {
    frame: crate::placement_frame::Frame,
    origin: Pose,
    off_axis: Option<String>,
    general: Option<String>,
}

struct FaceWalk<'m> {
    model: &'m Model,
    /// Subtrees found to hold no refused rack, by term, carried rows and inherited pose.
    decided: HashMap<String, bool>,
}

impl FaceWalk<'_> {
    fn rows(&self, term: TermKey, table: Table) -> Vec<(&str, &Value)> {
        let start = fabric_model::normalized::RowKey {
            term,
            table,
            key: String::new(),
        };
        self.model
            .rows
            .range(start..)
            .take_while(|(k, _)| k.term == term && k.table == table)
            .map(|(k, v)| (k.key.as_str(), v))
            .collect()
    }

    /// The refusal of the first rack under the cell `term` at `path` that faces and sits in a frame
    /// that is no quarter turn, if any. `carried` holds the rows of the frames above that target
    /// something at or below the cell, by the key relative to it; `inherited` is the pose of the
    /// nearest frame at or above the cell.
    fn node(
        &mut self,
        base: TermKey,
        context: Option<u32>,
        path: &str,
        carried: &BTreeMap<String, Carried>,
        inherited: &Pose,
        off_axis: Option<&str>,
        general: Option<&str>,
    ) -> Result<Option<String>> {
        let term = context
            .and_then(|id| self.model.variant_in_context(base, id))
            .unwrap_or(base);
        let memo = format!(
            "{term:?}|{context:?}|{inherited:?}|{}",
            carried_key(carried)
        );
        if self.decided.get(&memo) == Some(&false) {
            return Ok(None);
        }
        // The pose of this cell: its own frame, else the nearest frame above.
        let mut here = (
            *inherited,
            off_axis.map(str::to_owned),
            general.map(str::to_owned),
        );
        if let Some(own) = carried.get("") {
            here = pose_below(own, path)?;
        }
        // The frame rows of this term target cells below it, in the pose of this cell (the root's
        // are absolute: no origin).
        let mut all = carried.clone();
        for (key, value) in self.rows(term, Table::PlacementFrames) {
            let Some(key) = below_term(key, path) else {
                continue;
            };
            if key.is_empty() {
                continue;
            }
            let frame = crate::normalize::frame_of_value(value)?;
            let origin = if path.is_empty() {
                (Pose::ROOT, None, None)
            } else {
                here.clone()
            };
            all.insert(
                key.to_owned(),
                Carried {
                    frame: crate::placement_frame::Frame {
                        offset_mm: [0; 3],
                        ..frame
                    },
                    origin: origin.0,
                    off_axis: origin.1,
                    general: origin.2,
                },
            );
        }
        // The racks of this term, in key order.
        let faces: HashMap<&str, &Value> = self
            .rows(term, Table::RackFaceGeometry)
            .into_iter()
            .filter_map(|(key, value)| Some((below_term(key, path)?, value)))
            .collect();
        for (_, rack) in self.rows(term, Table::Racks) {
            let Some(id) = rack
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| below_term(id, path))
            else {
                continue;
            };
            let (Some(face), Some(own)) = (faces.get(id), all.get(id)) else {
                continue;
            };
            let (pose, off_axis, general) = pose_below(own, &absolute(path, id))?;
            let turn = pose.rotation_udeg();
            let oriented = pose.matrix_entries().is_some();
            if !oriented && crate::placement_frame::is_quarter_turn(turn) {
                continue;
            }
            let rack_id = absolute(path, id);
            let facing = face
                .get("facing")
                .and_then(Value::as_str)
                .and_then(fabric_model::face_geometry::RackFacing::parse)
                .context("a rack face geometry holds no facing")?
                .as_str();
            if oriented {
                return Ok(Some(format!(
                    "rack {rack_id} faces {facing} but sits in a frame that turns in three \
                     dimensions (RT_ORIENTATION_AXES, frame {}): face geometry outside a building \
                     is RT-ARCH-820 stage b; only a frame turned about the vertical axis by \
                     quarter turns is supported above it",
                    general.as_deref().unwrap_or(&rack_id)
                )));
            }
            return Ok(Some(format!(
                "rack {rack_id} faces {facing} but sits in a frame turned by {} degrees (frame \
                 {}): only quarter turns are supported above authored face geometry",
                fabric_model::internal_topology::format_micro_degrees(turn),
                off_axis.as_deref().unwrap_or(&rack_id)
            )));
        }
        // The cells below, in cell order, each with the rows that reach into it.
        for index in 0..self.model.cell_count(base) {
            let cell = super::LocalCell(index as u32);
            let child = self.model.child(base, cell);
            if self.model.cell_count(child) == 0 {
                continue;
            }
            let local = self.model.render_cell(base, cell);
            let at = absolute(path, &local);
            let child_context =
                context.and_then(|id| self.model.child_context(base, id, cell.0, child));
            let prefix = format!("{local}/");
            let mut below: BTreeMap<String, Carried> = BTreeMap::new();
            if let Some(own) = all.get(&local) {
                below.insert(String::new(), own.clone());
            }
            for (key, row) in all.range(prefix.clone()..) {
                let Some(rest) = key.strip_prefix(&prefix) else {
                    break;
                };
                below.insert(rest.to_owned(), row.clone());
            }
            if let Some(found) = self.node(
                child,
                child_context,
                &at,
                &below,
                &here.0,
                here.1.as_deref(),
                here.2.as_deref(),
            )? {
                return Ok(Some(found));
            }
        }
        self.decided.insert(memo, false);
        Ok(None)
    }
}

/// A string a row of a term holds, as a path below the term's placement at `path`: a relative
/// string (`REL` and what follows the term's own path) or, at the root, the absolute path itself.
/// `None` for an absolute path that is not below the term.
fn below_term<'a>(text: &'a str, path: &str) -> Option<&'a str> {
    match text.strip_prefix(fabric_model::normalized::REL) {
        Some(rest) => Some(rest.strip_prefix('/').unwrap_or(rest)),
        None => path.is_empty().then_some(text),
    }
}

/// `child` below `path` (the root's path is empty).
fn absolute(path: &str, child: &str) -> String {
    match (path.is_empty(), child.is_empty()) {
        (_, true) => path.to_owned(),
        (true, false) => child.to_owned(),
        (false, false) => format!("{path}/{child}"),
    }
}

/// The pose a carried frame row gives its target at `target`, with the nearest frame above whose
/// turn is no quarter turn and the nearest that authors axes (the flat `pose_of`).
fn pose_below(row: &Carried, target: &str) -> Result<(Pose, Option<String>, Option<String>)> {
    let mut off_axis = row.off_axis.clone();
    let mut general = row.general.clone();
    if !crate::placement_frame::is_quarter_turn(row.frame.rotation_udeg) {
        off_axis = Some(target.to_owned());
    }
    if row.frame.axes.is_some() {
        general = Some(target.to_owned());
    }
    let pose = row
        .origin
        .then(row.frame)
        .with_context(|| format!("the frame of {target}"))?;
    Ok((pose, off_axis, general))
}

/// What decides a subtree, as text: the rows that reach into it and the pose they were authored
/// in (the names of frames only word a refusal).
fn carried_key(carried: &BTreeMap<String, Carried>) -> String {
    carried
        .iter()
        .map(|(key, row)| format!("{key}:{:?}:{:?}", row.frame, row.origin))
        .collect::<Vec<_>>()
        .join(";")
}

/// The flat design of the tree: its instances in the order the elaborator lists them.
pub fn flat_design(cx: &BuildCx<'_>) -> Result<ElaboratedDesign> {
    cx.design().clone().expand(usize::MAX)
}

/// The bound specification of every specified instance, as the flat lowering binds them (one
/// binding per module type).
pub fn components_of(cx: &BuildCx<'_>, design: &ElaboratedDesign) -> Result<BoundComponents> {
    let mut by_module: HashMap<&str, Arc<fabric_verilog::specification::BoundSpecification>> =
        HashMap::new();
    let mut components = BoundComponents::new();
    for instance in &design.instances {
        let Some(id) = &instance.specification else {
            continue;
        };
        let module = &design.modules[&instance.module_type];
        let bound = match by_module.get(instance.module_type.as_str()) {
            Some(bound) => Arc::clone(bound),
            None => {
                let bound = Arc::new(
                    cx.registry()
                        .bind(id, &port_interfaces(module)?, &parameters(module, None)?)
                        .with_context(|| {
                            format!(
                                "bind physical specification at {}",
                                instance.path.canonical()
                            )
                        })?,
                );
                by_module.insert(instance.module_type.as_str(), Arc::clone(&bound));
                bound
            }
        };
        components.insert(instance.path.canonical(), bound);
    }
    Ok(components)
}

/// The flat model the term model stands for, with the two persisted contexts.
pub struct Expanded {
    pub fabric: FabricDef,
    pub hierarchy_context: HierarchyContext,
    pub physical_route_context: PhysicalRouteContext,
}

/// The whole flat model of `model` (RT-ARCH-814 step 4b.6-2), for a design within the expansion
/// budget: the rows ([`crate::normalize::expand`]); the route tables, the power network and the
/// physical context, connector positions and route assignments derived from them; the source
/// origins; and the persisted contexts. `root` is the project root the origin documents are
/// relative to.
///
/// `constraints` is the flat constraint set of the design when the build holds module-scoped
/// constraints (a build with a flat set uses its own).
pub fn expand_full(
    model: &Model,
    cx: &BuildCx<'_>,
    root: &Path,
    constraints: Option<&ConstraintSet>,
) -> Result<Expanded> {
    fabric_model::stage_timing::mark("flat_fabric_expand_full");
    derive(model, cx, Some((root, constraints)))
}

/// [`expand_full`]; without a project root it derives the fixed routes only (the check of
/// `term_lower`), leaving the origins and the hierarchy context empty.
fn derive(
    model: &Model,
    cx: &BuildCx<'_>,
    root: Option<(&Path, Option<&ConstraintSet>)>,
) -> Result<Expanded> {
    let mut fabric = expand_derived(model, cx)?;
    finish(model, cx, root, &mut fabric)
}

thread_local! {
    static LISTINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times this thread listed a whole model's placements ([`with_placements`], which every
/// flat expansion calls first). A law of the term track reads it before and after its path and
/// requires the difference to be zero (V1 law 1).
pub fn placement_listings() -> usize {
    LISTINGS.with(std::cell::Cell::get)
}

/// Process-wide listing count for a viewer whose route handlers use other threads.
pub fn placement_listings_in_process() -> usize {
    LISTINGS_TOTAL.load(std::sync::atomic::Ordering::Relaxed)
}

static LISTINGS_TOTAL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The model with its placements listed: the term model counts them, the expansion needs them. A
/// placement is a cell whose type has cells of its own, in depth-first cell order; one of a
/// variant term is named by its contexts (`Model::variant_paths`).
pub fn with_placements(model: &Model, structure: &dyn Structure) -> Result<Model> {
    fabric_model::stage_timing::mark("flat_model_list_placements");
    LISTINGS.with(|count| count.set(count.get() + 1));
    LISTINGS_TOTAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let variant_of = variant_index(model)?;
    let mut listed = model.clone();
    listed.placements = list_placements(
        structure,
        &variant_of,
        structure.root(),
        structure.root(),
        "",
    );
    Ok(listed)
}

/// The variant term of each placement a model names by absolute path.
pub(super) fn variant_index(model: &Model) -> Result<HashMap<String, TermKey>> {
    Ok(model
        .variant_paths()?
        .into_iter()
        .flat_map(|(key, paths)| paths.into_iter().map(move |path| (path, key)))
        .collect())
}

/// The placements of the walk that starts at the block term `walk`, which sits at the absolute
/// path `prefix` (empty at the root) and is placement 0 with the term `start`: the listing of
/// [`with_placements`], whose whole-model caller starts at the root. The unit (`build::unit`)
/// starts below it.
pub(super) fn list_placements(
    structure: &dyn Structure,
    variant_of: &HashMap<String, TermKey>,
    start: TermKey,
    walk: TermKey,
    prefix: &str,
) -> Vec<Placement<TermKey>> {
    let mut placements = vec![Placement {
        parent: None,
        local: String::new(),
        term: start,
    }];
    fn walk_cells(
        structure: &dyn Structure,
        variant_of: &HashMap<String, TermKey>,
        placements: &mut Vec<Placement<TermKey>>,
        term: TermKey,
        parent: usize,
        path: &str,
    ) {
        for index in 0..structure.cell_count(term) {
            let cell = super::LocalCell(index as u32);
            let child = structure.child(term, cell);
            if structure.cell_count(child) == 0 {
                continue;
            }
            let local = structure.render_cell(term, cell);
            let at = if path.is_empty() {
                local.clone()
            } else {
                format!("{path}/{local}")
            };
            let here = placements.len();
            placements.push(Placement {
                parent: Some(parent),
                local,
                term: variant_of.get(at.as_str()).copied().unwrap_or(child),
            });
            walk_cells(structure, variant_of, placements, child, here, &at);
        }
    }
    walk_cells(structure, variant_of, &mut placements, walk, 0, prefix);
    placements
}

/// The rows expanded and the collections derived from them: the route tables and the power
/// network. What the physical context and the origins add comes after ([`expand_full`]).
///
/// The `Domains` fact stays the production check (it refuses what no design may declare); the
/// rows supply the domain members.
pub fn expand_derived(model: &Model, cx: &BuildCx<'_>) -> Result<FabricDef> {
    timed("expand.domains_fact", || {
        cx.get::<super::domains::Domains>(super::constraints::Whole)
    })?;
    expand_rows_in(model, "expand")
}

/// The root fact that carries the connector positions the physical routes assigned (connector id
/// to position), which `verilog_fixed_routes::apply` writes into `connectors` within the budget.
pub const CONNECTOR_POSITIONS: &str = "connector_positions";

fn connector_key(id: &fabric_model::connector_id::ConnectorId) -> Result<String> {
    match serde_json::to_value(id)? {
        Value::String(text) => Ok(text),
        other => bail!("a connector id serializes as {other}, not a string"),
    }
}

/// The whole flat model of a stored model alone (RT-ARCH-814 step 5b): no block tree and no
/// [`BuildCx`]. The placements are listed from the cells of the model, the rows expanded
/// ([`crate::normalize::expand`], which also lays down the root facts), the route tables, the
/// power network and the reachability domains derived from the rows, and the connector positions
/// overlaid. Lists every placement, so it is the oracle's and the accessor's tool for a design
/// within the budget, never a full-size one. The source origins are not here: they are a function
/// of the stored sources too ([`expand_stored`]).
pub fn expand_rows(model: &Model) -> Result<FabricDef> {
    expand_rows_in(model, "expand_rows")
}

/// Reconstruct the derived rows with timings attributed to the caller's scope.
fn expand_rows_in(model: &Model, scope: &str) -> Result<FabricDef> {
    let mut listed = timed(&format!("{scope}.placements"), || {
        with_placements(model, model)
    })?;
    // The derived fixed routes of the term build (RT-ARCH-1025) are a root fact of the stored
    // model that no flat field holds.
    let fixed_routes = listed
        .root_facts
        .remove(super::fixed_routes_terms::STORED_FACT);
    let positions = listed.root_facts.remove(CONNECTOR_POSITIONS);
    let mut fabric = timed(&format!("{scope}.rows"), || {
        crate::normalize::expand(&listed)
    })?;
    let routes = timed(&format!("{scope}.routes"), || {
        super::routes::expand_routes(&listed, model)
    })?;
    routes.apply_to(&mut fabric);
    if let Some(positions) = positions {
        let Value::Object(positions) = positions else {
            bail!("the root fact {CONNECTOR_POSITIONS} is not an object");
        };
        for connector in &mut fabric.connectors {
            if let Some(position) = positions.get(&connector_key(&connector.id)?) {
                connector.position = Some(
                    serde_json::from_value(position.clone())
                        .context("a stored connector position")?,
                );
            }
        }
    }
    // The physical context, the assignments and the positions the build derived per clause.
    if let Some(fact) = &fixed_routes {
        super::fixed_routes_terms::apply_stored(&mut fabric, model, fact)?;
    }
    fabric.power_network = timed(&format!("{scope}.power"), || {
        super::power::expand_power(&super::routes::ModelSource::new(&listed, model))
    })?;
    // The reachability domains of 4b.6-1: a fact of the whole design, listed from its rows.
    fabric.required_reachability_domains = timed(&format!("{scope}.domains"), || {
        super::domains::expand_domains(&listed, model)
    })?;
    Ok(fabric)
}

/// The whole flat `FabricDef` of a stored model alone: [`expand_rows`] plus the source origins,
/// replayed from the cells and the stored sources ([`super::origins::replay_stored`]); the model
/// stores no origins. Lists every placement: bounded, for the readers of a flat view.
pub fn expand_stored(stored: &crate::model_store::StoredModel) -> Result<FabricDef> {
    fabric_model::stage_timing::mark("flat_fabric_expand_stored");
    let mut fabric = expand_rows(&stored.model)?;
    let mut paths = None;
    let mut bindings = HashMap::new();
    crate::verilog_hops::record_domain_terminal_protocols(&mut fabric, |owner| {
        let Some(id) = paths
            .get_or_insert_with(|| stored.component_paths())
            .get(owner)
        else {
            return Ok(None);
        };
        if let Some(bound) = bindings.get(id) {
            return Ok(Some(Arc::clone(bound)));
        }
        let bound = Arc::new(crate::verilog_persistence::bound_from_tables(
            &stored.bindings.specifications,
            &stored.bindings.bindings,
            id,
        )?);
        bindings.insert(id.clone(), Arc::clone(&bound));
        Ok(Some(bound))
    })?;

    fabric.source_origins = super::origins::replay_stored(&stored.model, &stored.sources, &fabric)?;
    Ok(fabric)
}

fn finish(
    _model: &Model,
    cx: &BuildCx<'_>,
    root: Option<(&Path, Option<&ConstraintSet>)>,
    fabric: &mut FabricDef,
) -> Result<Expanded> {
    let prepared = prepare(cx, root, fabric)?;
    complete(prepared, root, fabric)
}

/// What the physical context and the origins need and that reads, of the derived model, nothing
/// they write: the flat design, its components, the constraint set, the hierarchy context and the
/// port bindings.
struct Prepared {
    design: ElaboratedDesign,
    components: BoundComponents,
    constraints: ConstraintSet,
    hierarchy_context: HierarchyContext,
    bindings: crate::verilog_constraints::PortBindings,
}

fn prepare(
    cx: &BuildCx<'_>,
    root: Option<(&Path, Option<&ConstraintSet>)>,
    fabric: &FabricDef,
) -> Result<Prepared> {
    let design = timed("finish.flat_design", || flat_design(cx))?;
    let components = timed("finish.components", || components_of(cx, &design))?;
    let constraints = timed("finish.constraint_set", || {
        constraint_set(cx, root.and_then(|(_, given)| given), root.is_some())
    })?;
    // The hierarchy context is what the flat placement captures: derived on a copy, so the rows
    // of the term model stay what they are.
    let hierarchy_context = if root.is_some() {
        let projection = timed("finish.projection", || fabric.nvlink_projection())
            .map_err(anyhow::Error::msg)?;
        // The placement reads the racks and the rack-unit placements of the model, and writes
        // the hierarchy and the rack facts into the copy it is given: a copy of those two lists.
        let mut scratch = FabricDef::new(&fabric.name);
        scratch.racks = fabric.racks.clone();
        scratch.device_rack_placements = fabric.device_rack_placements.clone();
        timed("finish.placement", || {
            crate::verilog_placement::apply(
                &design,
                &components,
                &constraints,
                &projection,
                &mut scratch,
            )
        })?
    } else {
        HierarchyContext::default()
    };
    let bindings = if constraints
        .obligations
        .iter()
        .any(|o| o.property == P::ConnectorPositionMm)
    {
        timed("finish.bindings", || {
            crate::verilog_constraints::resolve_port_bindings(&design, &components, &constraints)
        })?
    } else {
        Default::default()
    };
    Ok(Prepared {
        design,
        components,
        constraints,
        hierarchy_context,
        bindings,
    })
}

/// The physical routes and the origins, written into the derived model.
fn complete(
    prepared: Prepared,
    root: Option<(&Path, Option<&ConstraintSet>)>,
    fabric: &mut FabricDef,
) -> Result<Expanded> {
    let Prepared {
        design,
        components,
        constraints,
        hierarchy_context,
        bindings,
    } = prepared;
    crate::verilog_hops::record_domain_terminal_protocols(fabric, |owner| {
        Ok(components.get(owner).cloned())
    })?;
    let physical_route_context = timed("finish.fixed_routes", || {
        crate::verilog_fixed_routes::apply(&design, &components, &constraints, &bindings, fabric)
    })?;
    if let Some((root, _)) = root {
        timed("finish.origins", || {
            crate::verilog_origins::lower(&design, root, fabric)
        })?;
    }
    Ok(Expanded {
        fabric: std::mem::take(fabric),
        hierarchy_context,
        physical_route_context,
    })
}
