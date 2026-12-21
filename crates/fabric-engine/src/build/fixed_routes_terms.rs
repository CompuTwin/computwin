//! The fixed routes and connector positions on the term track (RT-ARCH-1025).
//!
//! The flat check is `verilog_fixed_routes::apply` over the expanded model: every instance's pin
//! bindings, every connector. Every clause names an exact pin or cable cell by absolute path, so
//! this track resolves each clause through the term structure ([`super::constraints::resolve`]),
//! keeps the bound specification of exactly the instances the clauses and the physical context
//! name, builds exactly the connector rows of the cables the clauses reach
//! ([`super::routes::expand_cable_routes`], the code of the flat route tables), and runs the flat
//! functions (`apply_captured`: project, route choice, selection, assessment, reach) over that
//! slice. The slice is the size of the clauses, never of the design: no placement is listed and no
//! term is expanded.
use super::constraints::{resolve, Whole};
use super::internal::{chain_segments, LocalPin};
use super::parts::{bound_of, Bound};
use super::power::PartSource;
use super::routes::{expand_cable_routes, ModelSource};
use super::scoped::singleton_selector as relative_target;
use super::wiring::{lane_path, render_chain, terms_along, Pinned, Step, Structure, WireSource};
use super::{BuildCx, LocalCell};
use crate::verilog::BoundComponents;
use crate::verilog_fixed_routes::{
    apply_captured, capture_instance, relevant, required_pins, PhysicalRouteContext,
};
use anyhow::{bail, ensure, Context, Result};
use fabric_model::normalized::{Model, TermKey};
use fabric_model::FabricDef;
use fabric_verilog::constraints::{
    ClauseTarget, ConstraintObligation, ConstraintProperty as P, ConstraintSet, ScopedClause,
};
use fabric_verilog::identity::HierarchyPath;
use fabric_verilog::specification::TerminalBinding;
use std::collections::{BTreeMap, HashMap};

pub(crate) mod assignment_classes;
pub(crate) mod pin_classes;
pub(crate) mod stock;

thread_local! {
    static CLASS_SPLITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times this thread split the runs of a term sequence because a clause's cable leaves
/// the placement ([`derive_of`]). The split cuts a run of cells at the cells other clauses name,
/// so the number of classes depends on the clauses and the structure, never on the cells of the
/// run (RT-ARCH-1025; there is no per-placement walk). A law reads it to see that a split
/// happens exactly where it must.
pub fn class_splits() -> usize {
    CLASS_SPLITS.with(std::cell::Cell::get)
}

/// The term sequences of block clauses whose cable leaves the placement, with, per sequence, the
/// offsets (one per level of the chain, in cells of the run) from the clause's placement to the
/// cell the cable reaches at the first level where they differ inside one run, and the
/// placements of the sequence whose cable reaches a different cell, relative to its own, than the
/// clause's placement does (an irregular cell of a run: it is cut out).
pub type Leaving = BTreeMap<Vec<TermKey>, LeavingInfo>;

/// What a term sequence's block clauses need cut: see [`Leaving`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LeavingInfo {
    pub offsets: std::collections::BTreeSet<Vec<i64>>,
    pub irregular: std::collections::BTreeSet<Vec<LocalCell>>,
}

/// What the derivation gave: the slice, the captured pins and the classes of placements the
/// block clauses were derived for.
pub struct Derived {
    pub fabric: FabricDef,
    pub pins: PhysicalRouteContext,
    pub classes: Vec<PlacementClass>,
    /// How many times a block clause's cable leaving its placement made the runs be cut again.
    pub splits: u64,
}

/// [`derive`] over the clauses of the build: the root clauses and, for a build with module-scoped
/// constraints, those the module bodies write, made absolute ([`scoped_clauses`]).
pub fn derive_of(cx: &BuildCx<'_>, model: &Model) -> Result<(FabricDef, PhysicalRouteContext)> {
    let derived = derive_classes(cx, model)?;
    Ok((derived.fabric, derived.pins))
}

/// [`derive_of`] with the classes of placements it derived for. A block clause holds for every
/// placement of its term, and one placement stands for its class only when the derivation reads
/// nothing outside it: a clause whose cable leaves the placement reads the far end's clauses,
/// which can differ between placements, so the runs of that term sequence are cut (`run_split`)
/// at the cells other clauses name and at the cells whose cable reaches one of them, one
/// derivation per segment ([`class_splits`]).
pub fn derive_classes(cx: &BuildCx<'_>, model: &Model) -> Result<Derived> {
    Ok(derive_route_classes(cx, model, RouteDerivation::Validate)?.0)
}

/// Record route choices without running geometric length or straight-line reach checks,
/// so an earlier passive-mode rejection can surface in exact flat priority order.
pub(crate) fn select_routes_only(cx: &BuildCx<'_>) -> Result<()> {
    let mut constraints = super::expand::constraint_set(cx, None, false)?;
    let mut route_weights = BTreeMap::<String, (u32, u128)>::new();
    if let (None, Some(scoped)) = (cx.constraints(), cx.scoped()) {
        crate::verilog_route_choice::reject_multi_target_fixed_routes(scoped)?;
        let classes = route_classes(cx, scoped, &Leaving::new(), RouteDerivation::Validate)?;
        let (obligations, _) =
            scoped_clauses_with_policies(cx, scoped, &classes, None, Some(&mut route_weights))?;
        constraints.obligations.extend(obligations);
    }
    if cx.variant_route_fold {
        let root = cx.ids().root();
        crate::verilog_route_choice::select_terms_for_classes(&constraints, |target| {
            route_weights.get(target).copied().unwrap_or((root.0, 1))
        })?;
    } else {
        crate::verilog_route_choice::select_by_kind(&constraints, |target| {
            let Some(path) = super::constraints::resolve(cx, target)?
                .filter(|resolved| resolved.tail.is_empty())
            else {
                return Ok(None);
            };
            let term = super::constraints::term_of(cx.ids(), &path.chain);
            let bound = cx.get::<Bound>(term)?;
            Ok(bound_of(&bound).map(|bound| bound.specification.kind))
        })?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum RouteDerivation {
    Validate,
    Store { capture_assignments: bool },
}

fn derive_route_classes(
    cx: &BuildCx<'_>,
    model: &Model,
    purpose: RouteDerivation,
) -> Result<(Derived, Vec<assignment_classes::StoredAssignmentClass>)> {
    let capture = matches!(
        purpose,
        RouteDerivation::Store {
            capture_assignments: true
        }
    );
    let mut leaving_so_far = Leaving::new();
    let mut cuts = 0u64;
    loop {
        let mut constraints = super::expand::constraint_set(cx, None, false)?;
        let mut classes = Vec::new();
        let mut policies = Vec::new();
        let mut route_weights = BTreeMap::<String, (u32, u128)>::new();
        if let (None, Some(scoped)) = (cx.constraints(), cx.scoped()) {
            crate::verilog_route_choice::reject_multi_target_fixed_routes(scoped)?;
            classes = route_classes(cx, scoped, &leaving_so_far, purpose)?;
            let (obligations, members) = scoped_clauses_with_policies(
                cx,
                scoped,
                &classes,
                capture.then_some(&mut policies),
                Some(&mut route_weights),
            )?;
            constraints.obligations.extend(obligations);
            classes.extend(members);
        }
        let gathered = gather(cx, model, &constraints)?;
        let mut grew = false;
        for (key, info) in &gathered.leaving {
            let known = leaving_so_far.entry(key.clone()).or_default();
            for offset in &info.offsets {
                grew |= known.offsets.insert(offset.clone());
            }
            for placement in &info.irregular {
                grew |= known.irregular.insert(placement.clone());
            }
        }
        if grew {
            CLASS_SPLITS.with(|count| count.set(count.get() + 1));
            cuts += 1;
            continue;
        }
        let folded_picks = if cx.variant_route_fold {
            let root = cx.ids().root();
            crate::verilog_route_choice::select_terms_for_classes(&constraints, |target| {
                route_weights.get(target).copied().unwrap_or((root.0, 1))
            })?
        } else {
            None
        };
        let (fabric, pins) = if let Some(picks) = folded_picks {
            crate::verilog_route_choice::with_folded_route_picks(picks, || {
                settle(cx, model, &constraints, gathered)
            })?
        } else {
            settle(cx, model, &constraints, gathered)?
        };
        let assignment_classes = if capture && !fabric.cable_route_assignments.is_empty() {
            assignment_classes::capture(cx, model, policies, &fabric.cable_route_assignments)?
        } else {
            Vec::new()
        };
        return Ok((
            Derived {
                fabric,
                pins,
                classes,
                splits: cuts,
            },
            assignment_classes,
        ));
    }
}

/// The derived slice of `constraints`: the physical context, positions and assignments of the
/// clauses, written into a fabric that holds only the connectors of the cables they name.
pub fn derive(
    cx: &BuildCx<'_>,
    model: &Model,
    constraints: &ConstraintSet,
) -> Result<(FabricDef, PhysicalRouteContext)> {
    let gathered = gather(cx, model, constraints)?;
    settle(cx, model, constraints, gathered)
}

/// What the clauses of `constraints` name, and the term sequences of the block clauses whose
/// cable leaves the placement.
fn gather(cx: &BuildCx<'_>, model: &Model, constraints: &ConstraintSet) -> Result<Gathered> {
    let root = cx.ids().root();
    let mut components = BoundComponents::new();
    let mut cables: BTreeMap<String, Vec<LocalCell>> = BTreeMap::new();
    let mut captured = PhysicalRouteContext::default();
    let mut leaving = Leaving::new();
    let mut scopes: HashMap<String, Option<Vec<LocalCell>>> = HashMap::new();
    add_context(cx, &mut components)?;
    let required = required_pins(constraints);
    let source = ModelSource::new(model, cx);
    for clause in constraints
        .obligations
        .iter()
        .filter(|o| relevant(o.property))
    {
        let Some(resolved) = resolve(cx, &clause.target)? else {
            continue;
        };
        let cells: Vec<LocalCell> = resolved.chain.iter().map(|(_, cell)| *cell).collect();
        // The placement a block clause was written for, when the cables it reaches leave it.
        let scope_cells = match clause.scope.as_deref().filter(|s| !s.is_empty()) {
            Some(scope) => scopes
                .entry(scope.to_owned())
                .or_insert_with(|| {
                    resolve(cx, scope)
                        .ok()
                        .flatten()
                        .map(|r| r.chain.iter().map(|(_, cell)| *cell).collect())
                })
                .clone(),
            None => None,
        };
        let mut owner_pins: Vec<LocalPin> = Vec::new();
        let term = terms_along(cx, root, &cells)
            .last()
            .copied()
            .expect("a root");
        let owner = render_chain(cx, root, &cells);
        let Some(bound) = (*cx.get::<Bound>(term)?).clone() else {
            continue;
        };
        if clause.property == P::ConnectorPositionMm {
            // A pin: the owner holds the binding; the connector is the owner's own end when the
            // owner is a cable, else the end of the cable on the terminal's lane.
            if resolved.tail.is_empty() {
                continue;
            }
            let path = HierarchyPath(chain_segments(cx.ids(), root, &cells));
            let module = &cx.design().modules[cx.ids().name(term)];
            // A pool binding is chosen by a constraint; a position clause on it is refused by the
            // flat `project` with its own words once the pin is captured, so the pin is captured
            // with the width of the pool and no terminal.
            let pooled: BTreeMap<&str, Vec<String>> = bound
                .specification
                .interfaces
                .iter()
                .filter(|(_, interface)| matches!(interface.binding, TerminalBinding::Pool { .. }))
                .map(|(name, interface)| {
                    (
                        name.as_str(),
                        vec![String::new(); interface.binding.width()],
                    )
                })
                .collect();
            capture_instance(
                &mut captured,
                &required,
                &owner,
                &path,
                &module.ports,
                &bound,
                |interface| match bound.specification.interfaces.get(interface) {
                    Some(interface_spec) => match &interface_spec.binding {
                        TerminalBinding::Fixed { terminals } => Some(terminals),
                        TerminalBinding::Pool { .. } => pooled.get(interface),
                        _ => None,
                    },
                    None => None,
                },
            )?;
            components.insert(owner.clone(), bound.clone());
            if bound.specification.kind == fabric_verilog::specification::ComponentKind::Cable {
                cables.insert(owner.clone(), cells.clone());
            } else {
                for selector_pin in captured
                    .pins
                    .get(&clause.target)
                    .into_iter()
                    .map(|binding| binding.terminal.as_str())
                {
                    let Some(pin) = pin_of(&source, term, selector_pin)? else {
                        continue;
                    };
                    owner_pins.push(pin);
                    let start = Pinned {
                        chain: cells.clone(),
                        pin,
                    };
                    if let Some(path) = lane_path(&source, &start)? {
                        if let Some(Step::Segment { cable, .. }) = path.steps.first() {
                            cables.insert(render_chain(cx, root, cable), cable.clone());
                        }
                    }
                }
            }
        } else {
            let is_cable =
                bound.specification.kind == fabric_verilog::specification::ComponentKind::Cable;
            components.insert(owner.clone(), bound);
            if resolved.tail.is_empty() && is_cable {
                cables.insert(owner, cells.clone());
            }
        }
        if let Some(scope) = &scope_cells {
            let is_cable = bound_is_cable(cx, term)?;
            let key = terms_along(cx, root, scope);
            let touched = touched_chains(&source, term, is_cable, &cells, &owner_pins);
            // What each chain that leaves reaches: the offset of a neighbour in a run (it widens
            // the window of a cut) and the shape of the far end relative to the placement (the
            // level where the chains part and how many cells apart they are, whatever the term).
            let outside = |touched: &[Vec<LocalCell>], scope: &[LocalCell]| {
                touched
                    .iter()
                    .filter(|chain| !chain.starts_with(scope))
                    .map(|chain| {
                        (
                            leaving_offsets(cx, &key, scope, chain),
                            far_shape(scope, chain),
                        )
                    })
                    .collect::<std::collections::BTreeSet<(Vec<i64>, Vec<i64>)>>()
            };
            let reached = outside(&touched, scope);
            if reached.is_empty() {
                continue;
            }
            // The cable leaves the placement: the cells of every run along the chain must wire it
            // the way this placement does. A cell whose cable reaches a different cell, relative
            // to its own, is a placement of its own (`run_split` cuts it out), found in the rows
            // of the term that holds the run, once per cell of the run.
            let info = leaving.entry(key.clone()).or_default();
            info.offsets
                .extend(reached.iter().map(|(offsets, _)| offsets.clone()));
            for level in 0..scope.len() {
                let parent = key[level];
                let want = cx.child(parent, scope[level]);
                for index in 0..cx.cell_count(parent) as u32 {
                    let cell = LocalCell(index);
                    if cell == scope[level] || cx.child(parent, cell) != want {
                        continue;
                    }
                    let mut scope_k = scope.clone();
                    scope_k[level] = cell;
                    let mut cells_k = cells.clone();
                    cells_k[level] = cell;
                    let touched_k = touched_chains(&source, term, is_cable, &cells_k, &owner_pins);
                    if outside(&touched_k, &scope_k) != reached {
                        info.irregular.insert(scope_k);
                    }
                }
            }
        }
    }
    let connected_faces =
        include_ranked_face_cables(&source, cx.ranked_route_faces, &mut cables, |owner| {
            let instance = resolve(cx, owner)?
                .filter(|instance| instance.tail.is_empty())
                .with_context(|| format!("ranked rack route owner {owner} is not a placed cell"))?;
            let term = super::constraints::term_of(cx.ids(), &instance.chain);
            Ok((
                term,
                instance.chain.into_iter().map(|(_, cell)| cell).collect(),
            ))
        })?;
    Ok(Gathered {
        components,
        cables,
        captured,
        leaving,
        connected_faces,
    })
}

/// Discover the directly incident physical cable of each moved face. A cable
/// may have no authored connector point or route, so clauses alone do not find
/// it. The producer and detached checker follow the same named terminal lane.
pub(crate) fn include_ranked_face_cables(
    source: &ModelSource<'_>,
    faces: &[(String, fabric_model::face_geometry::PortFace)],
    cables: &mut BTreeMap<String, Vec<LocalCell>>,
    mut resolve_owner: impl FnMut(&str) -> Result<(TermKey, Vec<LocalCell>)>,
) -> Result<Vec<(String, fabric_model::face_geometry::PortFace)>> {
    let mut connected = Vec::new();
    for (face, expected) in faces {
        let (owner, terminal) = face
            .rsplit_once('/')
            .context("moving rack face has no owner")?;
        let (term, chain) = resolve_owner(owner)?;
        let terminal = fabric_verilog::identity::unescape(terminal)?;
        let pin = pin_of(source, term, &terminal)?.with_context(|| {
            format!("ranked rack route moving port {face} is not a physical terminal")
        })?;
        let endpoint = Pinned { chain, pin };
        if let Some(path) = lane_path(source, &endpoint)? {
            if let Some(Step::Segment { cable, .. }) = path.steps.first() {
                cables
                    .entry(render_chain(source, source.root(), cable))
                    .or_insert_with(|| cable.clone());
            }
            connected.push((face.clone(), *expected));
        } else if super::wiring::terminal_has_attached_cable(source, &endpoint)? {
            connected.push((face.clone(), *expected));
        }
    }
    Ok(connected)
}

/// Where the chain `far` parts from the placement `scope`, and how many cells apart the two cells
/// are there (`[level, far cell - scope cell]`; `[length, 0]` when `far` is above the placement).
fn far_shape(scope: &[LocalCell], far: &[LocalCell]) -> Vec<i64> {
    for level in 0..scope.len().min(far.len()) {
        if far[level] != scope[level] {
            return vec![
                level as i64,
                i64::from(far[level].0) - i64::from(scope[level].0),
            ];
        }
    }
    vec![scope.len().min(far.len()) as i64, 0]
}

/// The chains a clause's owner reaches: the cable itself and the far ends of its lanes when the
/// owner is a cable, the cable on the lane of each pin and the ends of that lane when it is a
/// device. A lane that is not mated reaches nothing.
fn touched_chains(
    source: &ModelSource<'_>,
    term: TermKey,
    is_cable: bool,
    cells: &[LocalCell],
    pins: &[LocalPin],
) -> Vec<Vec<LocalCell>> {
    let mut out = Vec::new();
    let mut lanes: Vec<LocalPin> = pins.to_vec();
    if is_cable {
        out.push(cells.to_vec());
        let count = source.terminal_count(term).unwrap_or(0);
        lanes.extend((0..count).map(|pin| LocalPin(pin as u32)));
    }
    for pin in lanes {
        let start = Pinned {
            chain: cells.to_vec(),
            pin,
        };
        if let Ok(Some(path)) = lane_path(source, &start) {
            if let Some(Step::Segment { cable, .. }) = path.steps.first() {
                out.push(cable.clone());
            }
            out.push(path.start.chain.clone());
            out.push(path.end.chain.clone());
        }
    }
    out
}

/// What the clauses name, before anything is assessed.
struct Gathered {
    components: BoundComponents,
    cables: BTreeMap<String, Vec<LocalCell>>,
    captured: PhysicalRouteContext,
    /// The term sequences of block clauses whose cable leaves the placement.
    leaving: Leaving,
    /// Moving port faces that actually attach to a physical cable.
    connected_faces: Vec<(String, fabric_model::face_geometry::PortFace)>,
}

/// Where a cable that leaves the placement at `scope` (the cells from the root, with the terms
/// `key` along them) reaches `far`: per level, the number of cells from the placement's cell to
/// the cell the cable reaches, at the first level where the two chains differ inside one run (two
/// cells of the same parent holding the same child term: a neighbour at a fixed offset). Zero
/// elsewhere: a far end in another cell of the placement's own parent term is a sibling, not a
/// neighbour, and its position is named by the clauses that name it.
fn leaving_offsets(
    cx: &BuildCx<'_>,
    key: &[TermKey],
    scope: &[LocalCell],
    far: &[LocalCell],
) -> Vec<i64> {
    let mut offsets = vec![0i64; scope.len()];
    for level in 0..scope.len().min(far.len()) {
        if far[level] == scope[level] {
            continue;
        }
        // `key[level]` is the term whose body holds cell `level` of the placement.
        let parent = key[level];
        if cx.child(parent, far[level]) == cx.child(parent, scope[level]) {
            offsets[level] = i64::from(far[level].0) - i64::from(scope[level].0);
        }
        break;
    }
    offsets
}

/// The connectors of the cables the clauses name, the context, the positions and the routes
/// assessed with the flat words.
fn settle(
    cx: &BuildCx<'_>,
    model: &Model,
    constraints: &ConstraintSet,
    gathered: Gathered,
) -> Result<(FabricDef, PhysicalRouteContext)> {
    let chains: Vec<Vec<LocalCell>> = gathered.cables.into_values().collect();
    let routes = expand_cable_routes(model, cx, &chains)?;
    let (geometry, placed) = bound_geometry(cx, model, &routes)?;
    let constraints = with_geometry_clauses(constraints, placed)?;
    let mut fabric = FabricDef::new("fixed-routes");
    fabric.connectors = routes.connectors;
    fabric.cable_assemblies = routes.cable_assemblies;
    let captured = apply_captured(
        &gathered.components,
        &constraints,
        gathered.captured,
        &mut fabric,
        geometry.as_ref(),
    )?;
    if !gathered.connected_faces.is_empty() {
        if cx.prove_ranked_route_faces {
            prove_ranked_route_faces(
                &fabric,
                geometry.as_ref(),
                &gathered.connected_faces,
                &constraints,
            )?;
        } else {
            let connector_faces: Vec<_> = gathered
                .connected_faces
                .iter()
                .filter(|(face, _)| {
                    fabric
                        .connectors
                        .iter()
                        .any(|c| c.bind_port.as_deref() == Some(face.as_str()))
                })
                .cloned()
                .collect();
            verify_ranked_face_geometry(geometry.as_ref(), &connector_faces, &constraints)?;
        }
    }
    Ok((fabric, captured))
}

fn verify_ranked_rack_frames(
    racks: &BTreeMap<&str, &fabric_model::RackDef>,
    constraints: &ConstraintSet,
) -> Result<()> {
    let authored = crate::verilog_placement::absolute_frames(constraints)?;
    for (&id, &rack) in racks {
        let frame = authored.get(id).with_context(|| {
            format!("ranked rack route frame for {id} has no authored placement")
        })?;
        let position = crate::verilog_placement::position_of_mm(&frame.position_mm)?;
        let rotation = (frame.rotation_udeg != 0).then_some(frame.rotation_udeg);
        let orientation = frame
            .orientation
            .as_ref()
            .map(crate::verilog_placement::orientation_strings);
        ensure!(
            rack.position_3d
                .as_ref()
                .and_then(|stored| stored.exact_finite_key())
                == position.exact_finite_key()
                && rack.rotation_udeg == rotation
                && rack.orientation == orientation,
            "ranked rack route frame for {id} differs from its authored placement"
        );
    }
    Ok(())
}

/// Verify placed port faces and rack frames for the given connected moving faces
/// without requiring every peer end to be a located direct two-ended cable.
pub(crate) fn verify_ranked_face_geometry(
    geometry: Option<&FabricDef>,
    faces: &[(String, fabric_model::face_geometry::PortFace)],
    constraints: &ConstraintSet,
) -> Result<()> {
    if faces.is_empty() {
        return Ok(());
    }
    let geometry = geometry.context("ranked rack route needs placed face geometry")?;
    for (face, expected) in faces {
        ensure!(
            geometry.port_faces.get(face) == Some(expected),
            "ranked rack route moving port {face} geometry differs from its bound face"
        );
    }
    let index = fabric_model::cable_reach::CableReachIndex::build(geometry)?;
    let mut racks = BTreeMap::new();
    for (face, _) in faces {
        if let Some(fabric_model::cable_reach::ReachEnd::Derived { rack, .. }) =
            index.port_end(face)
        {
            racks.insert(rack.id.as_str(), rack);
        } else if let Some((owner, _)) = face.rsplit_once('/') {
            if let Some(placement) = geometry.device_rack_placements.get(owner) {
                if let Some(rack) = geometry
                    .racks
                    .iter()
                    .find(|rack| rack.id == placement.rack_path)
                {
                    if rack.position_3d.is_some()
                        || rack.rotation_udeg.is_some()
                        || rack.orientation.is_some()
                    {
                        racks.insert(rack.id.as_str(), rack);
                    }
                }
            }
        }
    }
    verify_ranked_rack_frames(&racks, constraints)
}

/// Every movable face must belong to an assessed direct cable end and be
/// located by actual rack geometry. Keep uncertainty outside ranked replay.
pub(crate) fn prove_ranked_route_faces(
    fabric: &FabricDef,
    geometry: Option<&FabricDef>,
    faces: &[(String, fabric_model::face_geometry::PortFace)],
    constraints: &ConstraintSet,
) -> Result<()> {
    use fabric_model::cable_reach::{two_ended_cables, CableReachIndex, ReachEnd};
    let mut peers = BTreeMap::new();
    for cable in two_ended_cables(fabric)? {
        for (end, peer) in [(cable.a, cable.b), (cable.b, cable.a)] {
            if let Some(port) = end.bind_port.as_deref() {
                let (count, _) = peers.entry(port).or_insert((0usize, peer));
                *count += 1;
            }
        }
    }
    for (face, _) in faces {
        ensure!(
            peers
                .get(face.as_str())
                .is_some_and(|(count, _)| *count == 1),
            "ranked rack route moving port {face} is not a located, assessed direct cable end"
        );
    }
    let geometry = geometry.context("ranked rack route needs placed face geometry")?;
    for (face, expected) in faces {
        ensure!(
            geometry.port_faces.get(face) == Some(expected),
            "ranked rack route moving port {face} geometry differs from its bound face"
        );
    }
    let index = CableReachIndex::build(geometry)?;
    let mut racks = BTreeMap::new();
    for (face, _) in faces {
        let missing = || {
            format!(
                "ranked rack route moving port {face} is not a located, assessed direct cable end"
            )
        };
        let Some(ReachEnd::Derived { rack, .. }) = index.port_end(face) else {
            bail!(missing());
        };
        racks.insert(rack.id.as_str(), rack);
        match index
            .connector_end(peers[face.as_str()].1)?
            .with_context(missing)?
        {
            ReachEnd::Derived { rack, .. } | ReachEnd::Rack { rack, .. } => {
                racks.insert(rack.id.as_str(), rack);
            }
            ReachEnd::Exact { .. } => {}
        }
    }
    verify_ranked_rack_frames(&racks, constraints)
}

/// The endpoint owners whose rack or face geometry can locate one of these cable ends.
pub(super) fn bound_geometry(
    cx: &BuildCx<'_>,
    model: &Model,
    routes: &super::routes::Routes,
) -> Result<(Option<FabricDef>, Vec<ConstraintObligation>)> {
    use crate::scoped_records::{ChainLink, ScopedRecords};
    let targets = cable_end_targets(routes);
    let mut chains = Vec::new();
    let mut has_rack = false;
    for target in targets {
        let Some(resolved) = resolve(cx, target)? else {
            continue;
        };
        let mut context = 0;
        let mut chain = Vec::with_capacity(resolved.chain.len());
        for (parent, cell) in resolved.chain {
            let child = cx.child(parent, cell);
            context = model
                .child_context(parent, context, cell.0, child)
                .unwrap_or(0);
            let term = model.variant_in_context(child, context).unwrap_or(child);
            has_rack |= cx.kind(child)? == Some(fabric_verilog::specification::ComponentKind::Rack);
            chain.push(ChainLink {
                local: cx.render_cell(parent, cell),
                index: cell.0,
                term,
                context,
            });
        }
        chains.push(chain);
    }
    if has_rack {
        let geometry = ScopedRecords::named_cable_geometry(model, &chains)?;
        return Ok((Some(geometry), geometry_clauses(cx, model, &chains)?));
    }
    Ok((None, Vec::new()))
}

/// Geometry is read only on the ancestor chains of these physical ends.
pub(crate) fn cable_end_targets(
    routes: &super::routes::Routes,
) -> std::collections::BTreeSet<&str> {
    use fabric_model::{cable_assembly::AssemblyTermination, connector_id::ConnectorId};
    let mut targets = std::collections::BTreeSet::new();
    for end in &routes.connectors {
        if let ConnectorId::PanelFace(face) = &end.id {
            targets.insert(face.panel_path.as_str());
        }
        targets.extend(end.bind_port.as_deref());
    }
    for assembly in &routes.cable_assemblies {
        for end in &assembly.terminals {
            if let AssemblyTermination::Mated {
                bind_port,
                lane_ports,
            } = &end.termination
            {
                targets.insert(bind_port);
                targets.extend(lane_ports.iter().map(String::as_str));
            }
        }
    }
    targets
}

pub(crate) fn with_geometry_clauses(
    constraints: &ConstraintSet,
    placed: Vec<ConstraintObligation>,
) -> Result<std::borrow::Cow<'_, ConstraintSet>> {
    if placed.is_empty() {
        return Ok(std::borrow::Cow::Borrowed(constraints));
    }
    let mut set = constraints.clone();
    set.obligations = crate::constraint_blocks::merge_placed_obligations(
        constraints,
        std::mem::take(&mut set.obligations),
        placed,
    )?;
    Ok(std::borrow::Cow::Owned(set))
}

/// Instantiate frame and rack-unit sources only on the physical owners read by the reach check.
fn geometry_clauses(
    cx: &BuildCx<'_>,
    model: &Model,
    ends: &[Vec<crate::scoped_records::ChainLink>],
) -> Result<Vec<ConstraintObligation>> {
    use super::scoped::ScopedSets;
    let Some(evaluated) = cx.scoped() else {
        return Ok(Vec::new());
    };
    let relevant =
        |property| property == P::RackU || crate::verilog_placement::is_frame_property(property);
    let authors = evaluated
        .scoped
        .iter()
        .enumerate()
        .filter_map(|(index, source)| {
            relevant(source.obligation.property).then_some((
                TermKey(source.term),
                index,
                &source.obligation,
            ))
        });
    placed_geometry_clauses(
        model.root,
        ends,
        |term| model.terms[&term].variant_of.unwrap_or(term),
        authors,
        |index, relative| {
            let sets = cx.get::<ScopedSets>(Whole)?;
            let Some(set) = &sets.clauses[index].target else {
                return Ok(false);
            };
            let selected = frame_cell_member(&sets.arena(), &set.digest, relative);
            Ok(selected)
        },
    )
}

/// Reproduce original frame sources on the same exact ancestor paths. The
/// evaluator records a single-member frame selector as a named clause.
pub(crate) fn saved_geometry_clauses(
    model: &Model,
    captured: &super::scoped::evaluation_capture::Capture,
    ends: &[Vec<crate::scoped_records::ChainLink>],
) -> Result<Vec<ConstraintObligation>> {
    let Some((_, scoped)) =
        captured.choice_blocks(model, crate::verilog_placement::is_frame_property, "frame")?
    else {
        return Ok(Vec::new());
    };
    let authors = scoped
        .iter()
        .enumerate()
        .map(|(index, (term, clause))| (*term, index, clause));
    placed_geometry_clauses(
        model.root,
        ends,
        |term| term,
        authors,
        |_, _| bail!("saved frame selector must name one placed cell"),
    )
}

fn frame_cell_member(
    arena: &super::set_nodes::SetArena,
    digest: &str,
    chain: &[LocalCell],
) -> bool {
    chain
        .iter()
        .try_fold(digest, |node, cell| arena.below(node, *cell))
        .is_some_and(|node| arena.node(node).own)
}

fn placed_geometry_clauses<'a>(
    root: TermKey,
    ends: &[Vec<crate::scoped_records::ChainLink>],
    author_term: impl Fn(TermKey) -> TermKey,
    authors: impl IntoIterator<Item = (TermKey, usize, &'a ScopedClause)>,
    mut member: impl FnMut(usize, &[LocalCell]) -> Result<bool>,
) -> Result<Vec<ConstraintObligation>> {
    use crate::constraint_blocks::placed_obligation;
    let mut by_author = BTreeMap::<_, Vec<_>>::new();
    for (term, index, clause) in authors {
        by_author.entry(term).or_default().push((index, clause));
    }
    if by_author.is_empty() {
        return Ok(Vec::new());
    }
    let mut owners = BTreeMap::new();
    owners.insert(String::new(), (root, Vec::new()));
    for end in ends {
        let mut path = String::new();
        let mut chain = Vec::new();
        for link in end {
            path = super::least::join(&path, &link.local);
            chain.push(LocalCell(link.index));
            owners
                .entry(path.clone())
                .or_insert_with(|| (author_term(link.term), chain.clone()));
        }
    }
    let mut out = Vec::new();
    for (prefix, (term, base)) in &owners {
        let Some(clauses) = by_author.get(term) else {
            continue;
        };
        for &(index, clause) in clauses {
            match &clause.target {
                ClauseTarget::Name(name) => {
                    if owners.contains_key(&super::least::join(prefix, name)) {
                        out.push(placed_obligation(clause, prefix)?);
                    }
                }
                ClauseTarget::Set(_) => {
                    for (path, (_, chain)) in &owners {
                        let Some(relative) = chain.strip_prefix(base.as_slice()) else {
                            continue;
                        };
                        if !member(index, relative)? {
                            continue;
                        }
                        let mut named = clause.clone();
                        named.target = ClauseTarget::Name(path.clone());
                        out.push(named.as_obligation()?);
                    }
                }
            }
        }
    }
    Ok(out)
}

/// Whether the part type of `term` is a cable.
fn bound_is_cable(cx: &BuildCx<'_>, term: TermKey) -> Result<bool> {
    Ok(bound_of(&cx.get::<Bound>(term)?).is_some_and(|b| {
        b.specification.kind == fabric_verilog::specification::ComponentKind::Cable
    }))
}

/// The clauses of the fixed routes written inside `current_block` bodies, made absolute. A block's
/// clause holds for every placement of its term, with the same relative target and the same
/// authored values, so the derivation runs once per class of placement: the first placement below
/// each distinct sequence of terms from the root (the classes are a function of the structure,
/// not of how many cells repeat a term). The result is the clauses of those representatives, in
/// the depth-first order of their placements.
///
/// A clause on a set ([`ClauseTarget::Set`]) is the clause on each member of the set, once per
/// run of cells that hold the same members below them ([`set_members`]); the classes of its
/// members come back beside the clauses, with their placement counts.
pub fn scoped_clauses(
    cx: &BuildCx<'_>,
    evaluated: &fabric_verilog::constraints::Evaluated,
    classes: &[PlacementClass],
) -> Result<(
    Vec<fabric_verilog::constraints::ConstraintObligation>,
    Vec<PlacementClass>,
)> {
    scoped_clauses_with_policies(cx, evaluated, classes, None, None)
}

fn scoped_clauses_with_policies(
    cx: &BuildCx<'_>,
    evaluated: &fabric_verilog::constraints::Evaluated,
    classes: &[PlacementClass],
    mut policies: Option<&mut Vec<assignment_classes::PolicyPlacement>>,
    mut route_weights: Option<&mut BTreeMap<String, (u32, u128)>>,
) -> Result<(
    Vec<fabric_verilog::constraints::ConstraintObligation>,
    Vec<PlacementClass>,
)> {
    use fabric_verilog::constraints::ConstraintObligation;
    crate::verilog_route_choice::reject_multi_target_fixed_routes(evaluated)?;
    let root = cx.ids().root();
    let mut found: Vec<(Vec<LocalCell>, usize, ConstraintObligation)> = Vec::new();
    let mut member_classes: Vec<PlacementClass> = Vec::new();
    let mut named: Option<Vec<RouteTarget>> = None;
    for (index, clause) in evaluated.scoped.iter().enumerate() {
        if !relevant(clause.obligation.property) {
            continue;
        }
        let term = TermKey(clause.term);
        for class in classes.iter().filter(|class| class.term == term) {
            let prefix = render_chain(cx, root, &class.chain);
            let obligation_on = |target: String| ConstraintObligation {
                target,
                kind: clause.obligation.kind,
                property: clause.obligation.property,
                value: clause.obligation.value.clone(),
                origins: clause.obligation.origins.clone(),
                is_default: clause.obligation.is_default,
                scope: Some(prefix.clone()),
            };
            let join = |relative: &str| match (prefix.is_empty(), relative.is_empty()) {
                (true, _) => relative.to_owned(),
                (false, true) => prefix.clone(),
                (false, false) => format!("{prefix}/{relative}"),
            };
            let mut record_policy = |class: &PlacementClass, representative: &str| {
                if clause.obligation.property == P::RoutePolicy {
                    if let Some(policies) = &mut policies {
                        policies.push(assignment_classes::PolicyPlacement {
                            index,
                            class: class.clone(),
                            representative: representative.to_owned(),
                        });
                    }
                }
            };
            let is_route_choice = matches!(
                clause.obligation.property,
                P::RequiredRoute | P::PreferredRoute | P::RouteSegments
            );
            match &clause.obligation.target {
                ClauseTarget::Name(relative) => {
                    let target = join(relative);
                    record_policy(class, &target);
                    if is_route_choice {
                        if let Some(weights) = &mut route_weights {
                            weights.insert(target.clone(), (class.term.0, class.placements));
                        }
                    }
                    found.push((class.chain.clone(), index, obligation_on(target)));
                }
                ClauseTarget::Set(_) => {
                    if named.is_none() {
                        named = Some(named_chains(cx, evaluated)?);
                    }
                    let members = set_members_with_targets(
                        cx,
                        index,
                        &class.chain,
                        class.placements,
                        named.as_deref().unwrap_or(&[]),
                    )?;
                    for member in members {
                        let path = render_chain(cx, root, &member.chain);
                        let target = match &member.tail {
                            Some(tail) if path.is_empty() => tail.clone(),
                            Some(tail) => format!("{path}/{tail}"),
                            None => path,
                        };
                        let mut ranges = class.ranges.clone();
                        ranges.extend(member.ranges.iter().copied());
                        let member_class = PlacementClass {
                            term: member_term(cx, &member.chain),
                            chain: member.chain.clone(),
                            placements: member.count,
                            ranges,
                        };
                        record_policy(&member_class, &target);
                        if is_route_choice {
                            if let Some(weights) = &mut route_weights {
                                weights.insert(
                                    target.clone(),
                                    (member_class.term.0, member_class.placements),
                                );
                            }
                        }
                        member_classes.push(member_class);
                        found.push((member.chain, index, obligation_on(target)));
                    }
                }
            }
        }
    }
    // The flat order: placements in depth-first order, the clauses of one placement in script order.
    found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    Ok((
        found.into_iter().map(|(_, _, o)| o).collect(),
        member_classes,
    ))
}

/// The term of the part at `chain`.
fn member_term(cx: &BuildCx<'_>, chain: &[LocalCell]) -> TermKey {
    terms_along(cx, cx.ids().root(), chain)
        .last()
        .copied()
        .expect("a root")
}

/// One member of a set, at the first cell of a run of cells that hold the same members below
/// them: its chain from the root, the pin, net or port name when it is not a cell, and how many
/// placements the run stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetMember {
    pub chain: Vec<LocalCell>,
    pub tail: Option<String>,
    pub count: u128,
    /// Per level below the start of the walk, the segment of cells the member stands for.
    pub ranges: Vec<Option<(u32, u32)>>,
}

/// The cells the clauses that name one object by path point at: every relevant clause on a name,
/// root or written in a block, made absolute under one placement of each class of its term. A set
/// run is cut where one of them names a cell inside it.
fn named_chains(
    cx: &BuildCx<'_>,
    evaluated: &fabric_verilog::constraints::Evaluated,
) -> Result<Vec<RouteTarget>> {
    let mut memo: HashMap<(TermKey, TermKey), u128> = HashMap::new();
    other_targets(cx, evaluated, u32::MAX, &mut memo)
}

/// The members of the set the clause `index` targets, below one placement (`start`, with `weight`
/// placements) of the block that wrote it: the set is a DAG over the block tree, and its cells
/// come as runs of consecutive cells that hold the same members below them. One member per run,
/// at its first cell, with the run's length times `weight`; a run is cut by `run_split` where a
/// clause of `named` names a cell inside it, so the cut cells are members of their own. The
/// members are as many as the set has distinct runs, never as many as it has placements.
pub fn set_members(
    cx: &BuildCx<'_>,
    index: usize,
    start: &[LocalCell],
    weight: u128,
    named: &[Vec<LocalCell>],
) -> Result<Vec<SetMember>> {
    let named: Vec<_> = named.iter().cloned().map(RouteTarget::absolute).collect();
    set_members_with_targets(cx, index, start, weight, &named)
}

pub(crate) fn set_members_with_targets(
    cx: &BuildCx<'_>,
    index: usize,
    start: &[LocalCell],
    weight: u128,
    named: &[RouteTarget],
) -> Result<Vec<SetMember>> {
    let sets = cx.get::<super::scoped::ScopedSets>(super::constraints::Whole)?;
    let Some(target) = sets.clauses.get(index).and_then(|c| c.target.clone()) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    let mut chain = start.to_vec();
    walk_set(
        cx,
        &sets,
        &target.digest,
        &mut chain,
        weight,
        named,
        &mut Vec::new(),
        &mut out,
    );
    Ok(out)
}

fn walk_set(
    cx: &BuildCx<'_>,
    sets: &super::scoped::Sets,
    digest: &str,
    chain: &mut Vec<LocalCell>,
    weight: u128,
    named: &[RouteTarget],
    ranges: &mut Vec<Option<(u32, u32)>>,
    out: &mut Vec<SetMember>,
) {
    use super::run_split::{split_run, Mark};
    let view = sets.arena().view(digest);
    if view.own {
        out.push(SetMember {
            chain: chain.clone(),
            tail: None,
            count: weight,
            ranges: ranges.clone(),
        });
    }
    for tail in &view.tails {
        out.push(SetMember {
            chain: chain.clone(),
            tail: Some(tail.clone()),
            count: weight,
            ranges: ranges.clone(),
        });
    }
    for (run, below) in &view.runs {
        let marks: Vec<Mark> = named
            .iter()
            .filter_map(|other| other.mark_below(cx, chain))
            .filter(|ordinal| run.start <= *ordinal && *ordinal < run.end)
            .map(|ordinal| Mark { ordinal, tag: 0 })
            .collect();
        for segment in split_run(*run, &marks, 1) {
            chain.push(LocalCell(segment.run.start));
            ranges.push(Some((segment.run.start, segment.run.end)));
            let cells = u128::from(segment.run.end - segment.run.start);
            walk_set(cx, sets, below, chain, weight * cells, named, ranges, out);
            ranges.pop();
            chain.pop();
        }
    }
}

/// One class of placements of a term: the first placement (cells from the root) below one
/// sequence of terms, and how many placements the class holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacementClass {
    pub term: TermKey,
    pub chain: Vec<LocalCell>,
    pub placements: u128,
    /// Per level of the chain, the cells the class covers: `None` for every cell that holds the
    /// same term, `Some((start, end))` for one segment of a run cut by `run_split`.
    pub ranges: Vec<Option<(u32, u32)>>,
}

/// The classes of placements of every term a clause of the fixed routes is written in, by term and
/// in the depth-first order of their first placement.
///
/// A class is cut (`run_split`, [`split_class`]) where the derivation of one placement cannot
/// stand for the others: at the cells other clauses name (a root clause on a pin or cable inside
/// a placement), and, for a term sequence in `leaving` (a block clause whose cable leaves the
/// placement), at the cells whose cable reaches a named cell, with a window of the cable's offset.
/// The segments are the classes: their number depends on the clauses and the structure, never on
/// the cells of a run.
pub fn clause_classes(
    cx: &BuildCx<'_>,
    evaluated: &fabric_verilog::constraints::Evaluated,
    leaving: &Leaving,
) -> Result<Vec<PlacementClass>> {
    route_classes(cx, evaluated, leaving, RouteDerivation::Validate)
}

fn route_classes(
    cx: &BuildCx<'_>,
    evaluated: &fabric_verilog::constraints::Evaluated,
    leaving: &Leaving,
    purpose: RouteDerivation,
) -> Result<Vec<PlacementClass>> {
    crate::verilog_route_choice::reject_multi_target_fixed_routes(evaluated)?;
    let root = cx.ids().root();
    let mut memo: HashMap<(TermKey, TermKey), u128> = HashMap::new();
    let mut by_term: BTreeMap<u32, Vec<PlacementClass>> = BTreeMap::new();
    for clause in &evaluated.scoped {
        if !relevant(clause.obligation.property) || by_term.contains_key(&clause.term) {
            continue;
        }
        let term = TermKey(clause.term);
        if cx.scoped_route_search.contains(&term) {
            let mut classes = Vec::new();
            independent_route_placements(cx, root, term, &mut memo, &mut Vec::new(), &mut classes);
            anyhow::ensure!(
                classes.len() as u128 == cx.ids().block(term).placements,
                "route search scope differs from its structural placement count"
            );
            by_term.insert(clause.term, classes);
            continue;
        }
        let mut out = Vec::new();
        representatives(cx, root, term, &mut memo, &mut Vec::new(), 1, &mut out);
        let mut named = other_targets(cx, evaluated, clause.term, &mut memo)?;
        // World-space pins stay fixed when an enclosing placement moves. A rack frame
        // authored outside this block can therefore separate otherwise identical cables.
        // A valid frame change does not alter the stored world coordinates or route policies.
        let frame_start = named.len();
        if matches!(purpose, RouteDerivation::Validate) {
            let frames = cx.get::<super::scoped::ScopedIndex>(Whole)?;
            for owner in cx.ids().keys().filter(|owner| *owner != term) {
                let rows = &frames.frames[owner.0 as usize];
                if rows.is_empty() {
                    continue;
                }
                let mut scopes = Vec::new();
                representatives(cx, root, owner, &mut memo, &mut Vec::new(), 1, &mut scopes);
                for (scope, _) in scopes {
                    for row in rows {
                        let mut chain = scope.clone();
                        chain.extend(row.target.iter().map(|(_, cell)| *cell));
                        named.push(RouteTarget {
                            chain,
                            scope_depth: scope.len(),
                        });
                    }
                }
            }
        }
        let frame_targets = frame_start..named.len();
        let mut classes = Vec::new();
        for (chain, placements) in out {
            let key = terms_along(cx, root, &chain);
            let offsets: Vec<Vec<i64>> = leaving
                .get(&key)
                .map(|info| info.offsets.iter().cloned().collect())
                .unwrap_or_default();
            // The placements whose cable does not reach what the clause's placement reaches are
            // named too: the runs are cut at them.
            let mut named = named.clone();
            if let Some(info) = leaving.get(&key) {
                named.extend(info.irregular.iter().cloned().map(RouteTarget::absolute));
            }
            // A class no clause reaches into and no cable leaves is one derivation.
            let touched = named.iter().enumerate().any(|(index, other)| {
                let target = terms_along(cx, root, &other.chain);
                target.starts_with(&key)
                    || (frame_targets.contains(&index) && key.starts_with(&target))
            });
            if offsets.is_empty() && !touched {
                let ranges = vec![None; chain.len()];
                classes.push(PlacementClass {
                    term,
                    chain,
                    placements,
                    ranges,
                });
                continue;
            }
            let mut cut = Vec::new();
            split_class(
                cx,
                root,
                &key[1..],
                &mut Vec::new(),
                1,
                &named,
                &offsets,
                0,
                &mut Vec::new(),
                &mut cut,
            );
            classes.extend(
                cut.into_iter()
                    .map(|(chain, placements, ranges)| PlacementClass {
                        term,
                        chain,
                        placements,
                        ranges,
                    }),
            );
        }
        by_term.insert(clause.term, classes);
    }
    Ok(by_term.into_values().flatten().collect())
}

fn independent_route_placements(
    cx: &BuildCx<'_>,
    here: TermKey,
    target: TermKey,
    memo: &mut HashMap<(TermKey, TermKey), u128>,
    chain: &mut Vec<LocalCell>,
    out: &mut Vec<PlacementClass>,
) {
    if here == target {
        out.push(PlacementClass {
            term: target,
            chain: chain.clone(),
            placements: 1,
            ranges: chain
                .iter()
                .map(|cell| Some((cell.0, cell.0 + 1)))
                .collect(),
        });
        return;
    }
    for index in 0..cx.cell_count(here) {
        let cell = LocalCell(index as u32);
        let child = cx.child(here, cell);
        if child == target || count_in(cx, child, target, memo) > 0 {
            chain.push(cell);
            independent_route_placements(cx, child, target, memo, chain, out);
            chain.pop();
        }
    }
}

/// The classes of the placements whose terms below `term` are `key`: per level, the runs of
/// consecutive cells of the parent that hold the next term, each cut by `run_split` at the cells a
/// named chain passes through (and, for a cable that leaves by `offsets`, at the cells whose cable
/// reaches such a cell), with a window as wide as the widest offset. One class per segment: its
/// first placement and the placements it stands for (the segment's cells times the outer counts).
#[allow(clippy::too_many_arguments)]
pub(crate) fn split_class(
    cx: &BuildCx<'_>,
    term: TermKey,
    key: &[TermKey],
    chain: &mut Vec<LocalCell>,
    weight: u128,
    named: &[RouteTarget],
    offsets: &[Vec<i64>],
    level: usize,
    ranges: &mut Vec<Option<(u32, u32)>>,
    out: &mut Vec<(Vec<LocalCell>, u128, Vec<Option<(u32, u32)>>)>,
) {
    use super::run_split::{split_run, Mark};
    use fabric_model::variants::CellRun;
    let Some((next, rest)) = key.split_first() else {
        out.push((chain.clone(), weight, ranges.clone()));
        return;
    };
    let mut runs: Vec<CellRun> = Vec::new();
    for index in 0..cx.cell_count(term) as u32 {
        if cx.child(term, LocalCell(index)) != *next {
            continue;
        }
        match runs.last_mut() {
            Some(run) if run.end == index => run.end += 1,
            _ => runs.push(CellRun {
                start: index,
                end: index + 1,
            }),
        }
    }
    let shifts: Vec<i64> = std::iter::once(0)
        .chain(offsets.iter().map(|o| o.get(level).copied().unwrap_or(0)))
        .collect();
    let margin = shifts
        .iter()
        .map(|shift| shift.unsigned_abs() as u32)
        .max()
        .unwrap_or(0)
        .max(1);
    for run in runs {
        let mut marks: Vec<Mark> = Vec::new();
        for cell in named.iter().filter_map(|other| other.mark_below(cx, chain)) {
            let cell = i64::from(cell);
            for shift in &shifts {
                let ordinal = cell - shift;
                if ordinal >= i64::from(run.start) && ordinal < i64::from(run.end) {
                    marks.push(Mark {
                        ordinal: ordinal as u32,
                        tag: 0,
                    });
                }
            }
        }
        for segment in split_run(run, &marks, margin) {
            let first = LocalCell(segment.run.start);
            chain.push(first);
            ranges.push(Some((segment.run.start, segment.run.end)));
            let cells = u128::from(segment.run.end - segment.run.start);
            split_class(
                cx,
                cx.child(term, first),
                rest,
                chain,
                weight * cells,
                named,
                offsets,
                level + 1,
                ranges,
                out,
            );
            ranges.pop();
            chain.pop();
        }
    }
}

/// A target below every placement of one enclosing term sequence. The scope prefix can take
/// any cell that holds the same child term. The authored suffix below that scope stays fixed.
#[derive(Clone)]
pub(crate) struct RouteTarget {
    pub(crate) chain: Vec<LocalCell>,
    pub(crate) scope_depth: usize,
}

impl RouteTarget {
    pub(crate) fn absolute(chain: Vec<LocalCell>) -> Self {
        Self {
            chain,
            scope_depth: 0,
        }
    }

    fn mark_below(&self, cx: &BuildCx<'_>, prefix: &[LocalCell]) -> Option<u32> {
        if prefix.len() < self.scope_depth {
            return None;
        }
        let mark = self.chain.get(prefix.len())?.0;
        let mut parent = cx.ids().root();
        for (level, (&placed, &target)) in prefix.iter().zip(&self.chain).enumerate() {
            if level >= self.scope_depth && placed != target {
                return None;
            }
            let child = cx.child(parent, placed);
            if level < self.scope_depth && child != cx.child(parent, target) {
                return None;
            }
            parent = child;
        }
        Some(mark)
    }
}

/// The targets of route clauses in scopes other than `own`, once per term sequence. Historical
/// archives used just the absolute first placement of each outer scope.
fn other_targets(
    cx: &BuildCx<'_>,
    evaluated: &fabric_verilog::constraints::Evaluated,
    own: u32,
    memo: &mut HashMap<(TermKey, TermKey), u128>,
) -> Result<Vec<RouteTarget>> {
    let root = cx.ids().root();
    let relative_scopes = cx.fixed_route_assignment_classes
        && (evaluated
            .root
            .obligations
            .iter()
            .any(|o| o.property == P::RoutePolicy)
            || evaluated
                .scoped
                .iter()
                .any(|o| o.obligation.property == P::RoutePolicy));
    let mut targets = Vec::new();
    for clause in &evaluated.root.obligations {
        if relevant(clause.property) {
            if let Some(target) = resolve(cx, &clause.target)? {
                targets.push(RouteTarget::absolute(
                    target.chain.iter().map(|(_, cell)| *cell).collect(),
                ));
            }
        }
    }
    let mut classes: HashMap<u32, Vec<(Vec<LocalCell>, u128)>> = HashMap::new();
    for (index, clause) in evaluated.scoped.iter().enumerate() {
        if !relevant(clause.obligation.property) || clause.term == own {
            continue;
        }
        let chains = classes.entry(clause.term).or_insert_with(|| {
            let mut out = Vec::new();
            representatives(
                cx,
                root,
                TermKey(clause.term),
                memo,
                &mut Vec::new(),
                1,
                &mut out,
            );
            out
        });
        // Historical set clauses took their marks only from the set's run edges; multi-target set
        // clauses under `relative_scopes` also get their marks from run edges without failing `relative_target`.
        if clause.obligation.target.name().is_none() {
            if !relative_scopes {
                continue;
            }
            let sets = cx.get::<super::scoped::ScopedSets>(super::constraints::Whole)?;
            let is_singleton = sets
                .clauses
                .get(index)
                .and_then(|c| c.target.as_ref())
                .is_some_and(|set| sets.arena().count(&set.digest) == 1);
            if !is_singleton {
                continue;
            }
        }
        let relative = relative_target(cx, index, clause)?;
        for (chain, _) in chains.iter() {
            let prefix = render_chain(cx, root, chain);
            let path = match (prefix.is_empty(), relative.is_empty()) {
                (true, _) => relative.clone(),
                (false, true) => prefix,
                (false, false) => format!("{prefix}/{relative}"),
            };
            if let Some(target) = resolve(cx, &path)? {
                targets.push(RouteTarget {
                    chain: target.chain.iter().map(|(_, cell)| *cell).collect(),
                    scope_depth: if relative_scopes { chain.len() } else { 0 },
                });
            }
        }
    }
    Ok(targets)
}

/// The first placement of `target` below each distinct sequence of terms from `term`, with the
/// number of placements of its class: the product, along the chain, of the cells of one term that
/// hold the same child term.
pub(crate) fn representatives(
    cx: &BuildCx<'_>,
    term: TermKey,
    target: TermKey,
    memo: &mut HashMap<(TermKey, TermKey), u128>,
    chain: &mut Vec<LocalCell>,
    weight: u128,
    out: &mut Vec<(Vec<LocalCell>, u128)>,
) {
    let mut holding: HashMap<TermKey, u128> = HashMap::new();
    for index in 0..cx.cell_count(term) {
        *holding
            .entry(cx.child(term, LocalCell(index as u32)))
            .or_default() += 1;
    }
    let mut seen = std::collections::HashSet::new();
    for index in 0..cx.cell_count(term) {
        let cell = LocalCell(index as u32);
        let child = cx.child(term, cell);
        if !seen.insert(child) {
            continue;
        }
        chain.push(cell);
        let weight = weight * holding[&child];
        if child == target {
            out.push((chain.clone(), weight));
        } else if count_in(cx, child, target, memo) > 0 {
            representatives(cx, child, target, memo, chain, weight, out);
        }
        chain.pop();
    }
    if term == target && chain.is_empty() {
        // The root term itself: its clauses have no prefix.
        out.push((Vec::new(), 1));
    }
}

/// One authored connector position of a class of placements: the connector of the first
/// placement of the class (a flat connector id) and its world coordinates in meters, which every
/// placement of the class carries (a block clause states constants).
#[derive(Debug, Clone, PartialEq)]
pub struct ClassPosition {
    pub class: PlacementClass,
    pub connector: String,
    pub position_m: [f64; 3],
}

/// The authored connector positions of the design by class of placements: for a clause written
/// in a block, one entry per class of that block's term with its placement count; for a clause
/// written at the root, an entry of the root term with one placement. Nothing is listed per
/// placement.
pub fn class_positions(cx: &BuildCx<'_>, model: &Model) -> Result<Vec<ClassPosition>> {
    let derived = derive_classes(cx, model)?;
    Ok(positions_of(cx, &derived.fabric, &derived.classes))
}

/// [`class_positions`] of a derivation [`derive_classes`] already gave.
fn positions_of(
    cx: &BuildCx<'_>,
    slice: &FabricDef,
    classes: &[PlacementClass],
) -> Vec<ClassPosition> {
    let root = cx.ids().root();
    let rendered: Vec<(String, &PlacementClass)> = classes
        .iter()
        .map(|class| (render_chain(cx, root, &class.chain), class))
        .collect();
    let mut found = Vec::new();
    for connector in &slice.connectors {
        let Some(position) = connector.position else {
            continue;
        };
        let id = connector.id.to_string();
        // The deepest class whose first placement holds the connector or the device pin it is
        // bound to (a cable outside the block's placement is found by its bound port).
        let bound = connector.bind_port.as_deref().unwrap_or("");
        let under = |text: &str, prefix: &str| {
            text.strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('/'))
        };
        let class = rendered
            .iter()
            .filter(|(prefix, _)| {
                !prefix.is_empty() && (under(&id, prefix) || under(bound, prefix))
            })
            .max_by_key(|(prefix, _)| prefix.len())
            .map(|(_, class)| (*class).clone())
            .unwrap_or(PlacementClass {
                term: root,
                chain: Vec::new(),
                placements: 1,
                ranges: Vec::new(),
            });
        found.push(ClassPosition {
            class,
            connector: id,
            position_m: [position.x, position.y, position.z],
        });
    }
    found
}

/// The root fact of the stored model that holds the derived fixed routes (D2, `model.sqlite` v1).
pub const STORED_FACT: &str = "fixed_routes";

/// What the build stores of the fixed routes, the size of the clauses: the route assignments, the
/// pin bindings the position clauses captured and the authored connector positions by class of
/// placements. A reader of a stored model gets the derived facts from here, never by expanding.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredRoutes {
    pub assignments: Vec<fabric_model::CableRouteAssignment>,
    pub pins: PhysicalRouteContext,
    pub positions: Vec<StoredPosition>,
    /// The inputs of the route findings, per class and never per placement: the facility, the
    /// pathways, the route policies, the connectors (with their authored positions) of the
    /// cables that have an assignment, and the assignments, as a reduced fabric.
    pub inputs: serde_json::Value,
    /// What the fold made of the inputs at build.
    pub findings: Findings,
    /// How many times a block clause's cable leaving its placement cut the runs again: zero on
    /// every corpus design and on the full 200MW and 2GW (V1 law, RT-ARCH-1025).
    pub splits: u64,
}

/// The findings of the route fold: the assessment of each assigned cable (status, violations,
/// length) and, for a `shortest_valid` policy, the route the search selects.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Findings {
    pub routes: Vec<StoredRoute>,
    pub selections: Vec<(String, Vec<String>)>,
}

/// One assessed route as stored.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredRoute {
    pub cable_id: String,
    pub policy: Option<String>,
    pub pathway_segments: Vec<String>,
    pub length_m: Option<f64>,
    pub status: String,
    pub violations: Vec<String>,
}

/// The reduced fabric the route fold reads: the context, the assignments and the connectors of the
/// assigned cables of `slice`.
pub(crate) fn reduced_inputs(slice: &FabricDef) -> FabricDef {
    let mut reduced = FabricDef::new("fixed-routes");
    reduced.facility = slice.facility.clone();
    reduced.pathways = slice.pathways.clone();
    reduced.route_policies = slice.route_policies.clone();
    reduced.cable_classes = slice.cable_classes.clone();
    reduced.trunk_overrides = slice.trunk_overrides.clone();
    reduced.cable_route_assignments = slice.cable_route_assignments.clone();
    let assigned: std::collections::BTreeSet<&str> = slice
        .cable_route_assignments
        .iter()
        .map(|a| a.cable_id.as_str())
        .collect();
    reduced.connectors = slice
        .connectors
        .iter()
        .filter(|c| {
            c.authored_cable_id
                .as_deref()
                .is_some_and(|cable| assigned.contains(cable))
        })
        .cloned()
        .collect();
    reduced
}

/// The findings of the route fold over a reduced fabric: the one function the build and
/// [`recheck`] share, so the words and the order cannot differ.
fn fold(reduced: &FabricDef) -> Result<Findings> {
    let (routes, _) = fabric_model::fixed_routes::assess(reduced)?;
    let routes = routes
        .into_iter()
        .map(|route| StoredRoute {
            cable_id: route.cable_id,
            policy: route.policy,
            pathway_segments: route.pathway_segments,
            length_m: route.length_m,
            status: format!("{:?}", route.status),
            violations: route.violations,
        })
        .collect();
    let mut selections = Vec::new();
    for assignment in &reduced.cable_route_assignments {
        let shortest = reduced
            .route_policies
            .iter()
            .find(|p| p.id == assignment.policy)
            .is_some_and(|p| p.objective == fabric_model::physical::RouteObjective::ShortestValid);
        if shortest {
            if let Some((segments, _)) = fabric_model::fixed_routes::shortest_valid_route(
                reduced,
                &assignment.cable_id,
                &assignment.policy,
            )? {
                selections.push((assignment.cable_id.clone(), segments));
            }
        }
    }
    Ok(Findings { routes, selections })
}

/// The route findings recomputed from the stored inputs alone (the reduced fabric): the same fold
/// as the build. A validator holds the stored `findings` to this result.
pub fn recheck(model: &Model) -> Result<Findings> {
    let stored =
        stored_findings(model)?.ok_or_else(|| anyhow::anyhow!("no stored fixed routes"))?;
    let reduced: FabricDef = serde_json::from_value(stored.inputs)
        .map_err(|error| anyhow::anyhow!("the stored fixed route inputs: {error}"))?;
    fold(&reduced)
}

/// One authored connector position of a class of placements, as stored.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredPosition {
    /// The term the clause is written in (the root term for a root clause).
    pub term: u32,
    /// The cells from the root to the first placement of the class.
    pub chain: Vec<u32>,
    pub placements: u64,
    /// Per level of the chain, the cells the class covers: `null` for every cell that holds the
    /// same term, `[start, end)` for one segment of a run.
    pub ranges: Vec<Option<[u32; 2]>>,
    pub connector: String,
    pub position_m: [f64; 3],
}

/// The derived fixed routes of the build as the root fact to store, `None` for a design that
/// authors no physical context and no route clause.
pub fn stored_fact(cx: &BuildCx<'_>, model: &Model) -> Result<Option<serde_json::Value>> {
    Ok(stored_facts(cx, model, false)?.map(|(routes, _)| routes))
}

pub(crate) fn stored_facts(
    cx: &BuildCx<'_>,
    model: &Model,
    capture_assignments: bool,
) -> Result<Option<(serde_json::Value, Option<serde_json::Value>)>> {
    if !super::expand::has_physical_facts(cx)? {
        return Ok(None);
    }
    let (
        Derived {
            fabric: slice,
            pins,
            classes,
            splits,
        },
        assignment_classes,
    ) = derive_route_classes(
        cx,
        model,
        RouteDerivation::Store {
            capture_assignments,
        },
    )?;
    let positions = positions_of(cx, &slice, &classes)
        .into_iter()
        .map(|p| {
            Ok(StoredPosition {
                term: p.class.term.0,
                chain: p.class.chain.iter().map(|cell| cell.0).collect(),
                placements: u64::try_from(p.class.placements)?,
                ranges: p
                    .class
                    .ranges
                    .iter()
                    .map(|range| range.map(|(start, end)| [start, end]))
                    .collect(),
                connector: p.connector,
                position_m: p.position_m,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let reduced = reduced_inputs(&slice);
    let findings = fold(&reduced)?;
    let routes = serde_json::to_value(StoredRoutes {
        assignments: slice.cable_route_assignments,
        pins,
        positions,
        inputs: serde_json::to_value(&reduced)?,
        findings,
        splits,
    })?;
    let classes = (!assignment_classes.is_empty())
        .then(|| serde_json::to_value(assignment_classes))
        .transpose()?;
    Ok(Some((routes, classes)))
}

/// The physical context, the route assignments and the connector positions the stored fact holds,
/// written into the flat view `fabric` of a model. Assignments are saved at the first placement of
/// each class. Every connector already present in the view gets its class's position.
pub fn apply_stored(
    fabric: &mut FabricDef,
    model: &Model,
    value: &serde_json::Value,
) -> Result<()> {
    let stored: StoredRoutes = serde_json::from_value(value.clone())
        .map_err(|error| anyhow::anyhow!("the stored fixed routes: {error}"))?;
    let assignments = assignment_classes::for_flat_view(model, &stored, fabric)?;
    let reduced: FabricDef = serde_json::from_value(stored.inputs)
        .map_err(|error| anyhow::anyhow!("the stored fixed route inputs: {error}"))?;
    fabric.facility = reduced.facility;
    fabric.pathways = reduced.pathways;
    fabric.route_policies = reduced.route_policies;
    fabric.cable_classes = reduced.cable_classes;
    fabric.trunk_overrides = reduced.trunk_overrides;
    fabric.cable_route_assignments = assignments.unwrap_or(stored.assignments);
    StoredPositions::from_rows(model, stored.positions).apply_to(&mut fabric.connectors);
    Ok(())
}

/// The stored derived fixed routes of a model, from the model alone: no structure, no expansion.
/// `None` when the design authors none.
pub fn stored_findings(model: &Model) -> Result<Option<StoredRoutes>> {
    model
        .root_facts
        .get(STORED_FACT)
        .map(|value| {
            serde_json::from_value(value.clone())
                .map_err(|error| anyhow::anyhow!("the stored fixed routes: {error}"))
        })
        .transpose()
}

/// A facility context without a saved or captured claim about a cable or pin.
/// This permits other checks to use their usual topology and position facts.
pub fn saved_facility_context_only(stored: &crate::model_store::StoredModel) -> bool {
    use super::scoped::evaluation_capture::Capture;

    let model = &stored.model;
    let Ok(Some(routes)) = stored_findings(model) else {
        return false;
    };
    if !routes.assignments.is_empty()
        || !routes.pins.pins.is_empty()
        || !routes.positions.is_empty()
        || !routes.findings.routes.is_empty()
        || !routes.findings.selections.is_empty()
        || routes.splits != 0
        || model.root_facts.contains_key(assignment_classes::FACT)
        || model.root_facts.contains_key(pin_classes::FACT)
    {
        return false;
    }
    let Ok(inputs) = <FabricDef as serde::Deserialize>::deserialize(&routes.inputs) else {
        return false;
    };
    if inputs.facility.is_none()
        || !inputs.cable_route_assignments.is_empty()
        || !serde_json::to_value(reduced_inputs(&inputs)).is_ok_and(|value| value == routes.inputs)
    {
        return false;
    }
    // A retained active clause still bears on the model if its derived rows
    // are absent. Use the original root and block captures when present.
    Capture::read(stored).is_ok_and(|capture| capture.is_none_or(|cap| !cap.uses_fixed_routes()))
        && (!stored.producer.contains_key("constraints")
            || stored.constraint_declarations().is_ok_and(|root| {
                root.is_none_or(|root| {
                    !root
                        .obligations
                        .iter()
                        .any(|clause| relevant(clause.property))
                })
            }))
}

/// Whether the fixed-route fact contains authored connector geometry.
pub fn has_stored_positions(model: &Model) -> bool {
    model.root_facts.get(STORED_FACT).is_some_and(|fact| {
        fact["positions"]
            .as_array()
            .is_none_or(|positions| !positions.is_empty())
    })
}

/// The index of the terminal `id` among the terminals of the part type of `term`.
pub(crate) fn pin_of<S: WireSource + PartSource + ?Sized>(
    source: &S,
    term: TermKey,
    id: &str,
) -> Result<Option<LocalPin>> {
    for pin in 0..source.terminal_count(term)? {
        let pin = LocalPin(pin as u32);
        if source.terminal_id(term, pin).is_ok_and(|own| own == id) {
            return Ok(Some(pin));
        }
    }
    Ok(None)
}

/// The datacenter that owns the physical context, with the racks its trunk overrides name, added
/// to `components`: at most one placement of one term may author a context.
fn add_context(cx: &BuildCx<'_>, components: &mut BoundComponents) -> Result<()> {
    let root = cx.ids().root();
    let mut owners: Vec<TermKey> = Vec::new();
    for term in cx.ids().keys() {
        let bound = cx.get::<Bound>(term)?;
        if bound_of(&bound).is_some_and(|b| b.specification.physical_context.is_some()) {
            owners.push(term);
        }
    }
    if owners.is_empty() {
        return Ok(());
    }
    let mut memo: HashMap<(TermKey, TermKey), u128> = HashMap::new();
    let mut placements = 0u128;
    for owner in &owners {
        placements += count_in(cx, root, *owner, &mut memo);
    }
    if placements > 1 {
        bail!("only one explicit world physical context is supported");
    }
    for owner in owners {
        let Some(cells) = chain_to(cx, root, owner, &mut memo) else {
            continue;
        };
        let path = render_chain(cx, root, &cells);
        let Some(bound) = (*cx.get::<Bound>(owner)?).clone() else {
            continue;
        };
        if let Some(context) = &bound.specification.physical_context {
            for trunk in &context.trunk_overrides {
                for rack in &trunk.racks {
                    let target = format!("{path}/{rack}");
                    if let Some(resolved) = resolve(cx, &target)? {
                        let cells: Vec<LocalCell> =
                            resolved.chain.iter().map(|(_, cell)| *cell).collect();
                        let term = terms_along(cx, root, &cells)
                            .last()
                            .copied()
                            .expect("a root");
                        if resolved.tail.is_empty() {
                            if let Some(bound) = (*cx.get::<Bound>(term)?).clone() {
                                components.insert(target, bound);
                            }
                        }
                    }
                }
            }
        }
        components.insert(path, bound);
    }
    Ok(())
}

/// The placements of the term `target` at or below `term`, counting each cell once per path (no
/// path is listed: one count per term).
pub(crate) fn count_in(
    cx: &BuildCx<'_>,
    term: TermKey,
    target: TermKey,
    memo: &mut HashMap<(TermKey, TermKey), u128>,
) -> u128 {
    if let Some(count) = memo.get(&(term, target)) {
        return *count;
    }
    let mut count = 0u128;
    for index in 0..cx.cell_count(term) {
        let child = cx.child(term, LocalCell(index as u32));
        if child == target {
            count += 1;
        }
        count += count_in(cx, child, target, memo);
    }
    memo.insert((term, target), count);
    count
}

/// The cells from `term` to the first placement of `target` in cell order, entering only the
/// terms that hold one.
fn chain_to(
    cx: &BuildCx<'_>,
    term: TermKey,
    target: TermKey,
    memo: &mut HashMap<(TermKey, TermKey), u128>,
) -> Option<Vec<LocalCell>> {
    for index in 0..cx.cell_count(term) {
        let cell = LocalCell(index as u32);
        let child = cx.child(term, cell);
        if child == target {
            return Some(vec![cell]);
        }
        if count_in(cx, child, target, memo) > 0 {
            let mut chain = vec![cell];
            chain.extend(chain_to(cx, child, target, memo)?);
            return Some(chain);
        }
    }
    None
}

/// The authored connector positions of a stored model, asked one connector at a time (RT-ARCH-1025):
/// the reader of the stored fact [`STORED_FACT`], from the model alone. A connector is
/// `<cable path>/<end name>` of a placement; its position is the one of the stored class that
/// holds the placement. Resolving a path costs one name lookup per level (the names of a term are
/// indexed on first use); the stored classes are scanned, never the placements.
pub struct StoredPositions<'m> {
    model: &'m Model,
    classes: Vec<StoredPosition>,
    names: std::cell::RefCell<HashMap<TermKey, HashMap<String, u32>>>,
}

impl<'m> StoredPositions<'m> {
    /// `None` when the model stores no fixed routes.
    pub fn new(model: &'m Model) -> Result<Option<Self>> {
        Ok(stored_findings(model)?.map(|routes| Self::from_rows(model, routes.positions)))
    }

    fn from_rows(model: &'m Model, classes: Vec<StoredPosition>) -> Self {
        Self {
            model,
            classes,
            names: Default::default(),
        }
    }

    pub(crate) fn apply_to(&self, connectors: &mut [fabric_model::ConnectorDef]) {
        let exact: HashMap<_, _> = self
            .classes
            .iter()
            .map(|row| (row.connector.as_str(), row.position_m))
            .collect();
        let repeated = self.classes.iter().any(|row| row.placements > 1);
        for connector in connectors {
            let id = connector.id.to_string();
            let position = exact.get(id.as_str()).copied().or_else(|| {
                if repeated {
                    self.class_position(&id)
                } else {
                    None
                }
            });
            if let Some([x, y, z]) = position {
                connector.position = Some(fabric_model::PositionDef { x, y, z });
            }
        }
    }

    /// The cells below the root that `path` names, with the part left after the deepest cell
    /// (`None` when the path names no cell of the model).
    fn resolve(&self, path: &str) -> Option<(Vec<u32>, String)> {
        let mut term = self.model.root;
        let mut rest = path;
        let mut cells = Vec::new();
        while let Some(own) = self.model.cells.get(&term).filter(|own| !own.is_empty()) {
            let found = {
                let mut names = self.names.borrow_mut();
                let index = names.entry(term).or_insert_with(|| {
                    own.iter()
                        .enumerate()
                        .map(|(i, cell)| (cell.name.clone(), i as u32))
                        .collect()
                });
                // The longest name that is the path or a prefix of it ending at a `/`.
                let mut ends: Vec<usize> = rest.match_indices('/').map(|(at, _)| at).collect();
                ends.push(rest.len());
                let mut best: Option<(u32, usize)> = None;
                for at in ends {
                    if let Some(&cell) = index.get(&rest[..at]) {
                        best = Some((cell, at));
                    }
                }
                best
            };
            let Some((cell, at)) = found else { break };
            cells.push(cell);
            term = own[cell as usize].child;
            rest = if at >= rest.len() {
                ""
            } else {
                &rest[at + 1..]
            };
            if rest.is_empty() {
                break;
            }
        }
        if cells.is_empty() {
            return None;
        }
        Some((cells, rest.to_owned()))
    }

    /// The terms along `cells` from the root.
    fn terms_along(&self, cells: &[u32]) -> Vec<TermKey> {
        let mut terms = vec![self.model.root];
        for cell in cells {
            let at = *terms.last().expect("a root");
            terms.push(self.model.cells[&at][*cell as usize].child);
        }
        terms
    }

    /// The position (x, y, z in meters) of the connector `<cable path>/<end name>`, `None` when no
    /// clause positioned it.
    pub fn position(&self, connector: &str) -> Option<[f64; 3]> {
        // An exact stored connector: a root clause, or the first placement of a class.
        if let Some(own) = self.classes.iter().find(|c| c.connector == connector) {
            return Some(own.position_m);
        }
        self.class_position(connector)
    }

    fn class_position(&self, connector: &str) -> Option<[f64; 3]> {
        let (cells, tail) = self.resolve(connector)?;
        let terms = self.terms_along(&cells);
        for class in self.classes.iter().filter(|class| class.placements > 1) {
            let Some((stored_cells, stored_tail)) = self.resolve(&class.connector) else {
                continue;
            };
            // The class's chain and the connector's agree up to `depth` (the connector may lie
            // beside the placement, in a cable of its parent): there the cells are those of the
            // class; below, the same cells as the first placement's connector.
            let depth = class
                .chain
                .iter()
                .zip(&stored_cells)
                .take_while(|(a, b)| a == b)
                .count();
            if cells.len() != stored_cells.len() || tail != stored_tail || depth > cells.len() {
                continue;
            }
            if cells[depth..] != stored_cells[depth..] {
                continue;
            }
            // Along the class's chain: the same terms, and the cell inside the segment.
            let stored_terms = self.terms_along(&stored_cells);
            let holds = (0..depth).all(|level| {
                terms[level + 1] == stored_terms[level + 1]
                    && match class.ranges.get(level).copied().flatten() {
                        Some([start, end]) => start <= cells[level] && cells[level] < end,
                        None => true,
                    }
            });
            if holds {
                return Some(class.position_m);
            }
        }
        None
    }
}

/// [`StoredPositions::position`] for one connector of a model. Builds the reader each call: ask
/// through a [`StoredPositions`] for many.
pub fn stored_connector_position(model: &Model, connector: &str) -> Result<Option<[f64; 3]>> {
    Ok(StoredPositions::new(model)?.and_then(|positions| positions.position(connector)))
}
