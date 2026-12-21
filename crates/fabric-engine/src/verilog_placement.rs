//! Native typed hierarchy, order resolution, authored coordinates and rack membership.
use crate::placement_frame::{is_quarter_turn, quarter_turns, Axes, Frame, Pose};
use anyhow::{ensure, Context, Result};
use fabric_model::{schema::NodeKind, FabricDef, GraphHierarchyNodeDef, PositionDef};
use fabric_verilog::{
    constraints::{ConstraintProperty, ConstraintSet, ConstraintValue, ObjectKind},
    elaborate::ElaboratedDesign,
    identity::HierarchyPath,
    specification::ComponentKind,
};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet};

/// Versioned native hierarchy identity, placement and order-resolution context.
/// Captured producer claims; independent checked refinement remains separate.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HierarchyContext {
    pub format: HierarchyContextFormat,
    /// Every modeled node, including roots, records an authored pin or selected choice.
    pub sibling_order: BTreeMap<String, fabric_verilog::hierarchy::HierarchyOrderDecision>,
    /// Exact typed instance identities. Storage order has no semantic authority.
    pub modeled_scopes: Vec<ModeledScope>,
    /// Exact authored position/row targets and any supplementary placement identities.
    /// Rack-unit targets already in modeled_scopes reuse their typed identity.
    pub hierarchy: BTreeMap<String, HierarchyPath>,
    #[serde(default)]
    pub row_scopes: BTreeMap<String, HierarchyPath>,
}
/// Native hierarchy context format. Reload accepts only this token.
pub const HIERARCHY_CONTEXT_FORMAT: &str = "computwin.native-hierarchy-context.v1";

/// Required context marker; a payload without it is rejected, never migrated.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum HierarchyContextFormat {
    #[default]
    V1,
}

impl Serialize for HierarchyContextFormat {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(HIERARCHY_CONTEXT_FORMAT)
    }
}

impl<'de> Deserialize<'de> for HierarchyContextFormat {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        fabric_model::format_id::admit_format("hierarchy context", &value, HIERARCHY_CONTEXT_FORMAT)
            .map(|()| Self::V1)
            .map_err(D::Error::custom)
    }
}
/// Captured declaration identity; source evidence remains diagnostic only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModeledScope {
    pub path: HierarchyPath,
    pub local_id: String,
}

impl ModeledScope {
    /// The flat elaborator visits cells by their raw local names, then their children.
    pub(crate) fn source_order(&self) -> Vec<String> {
        use fabric_verilog::identity::{elaborated_local_name, PathSegment};

        self.path
            .0
            .split_inclusive(|segment| matches!(segment, PathSegment::Instance { .. }))
            .map(|cell| {
                elaborated_local_name(cell).expect("a modeled scope is a path of complete cells")
            })
            .collect()
    }
}

/// Recompute all roles and parents from typed identities and specifications.
fn hierarchy(
    captured: &HierarchyContext,
    components: &crate::verilog::BoundComponents,
    projection: &fabric_model::nvlink_projection::NvlinkProjection,
    selected_rows: &BTreeMap<String, String>,
) -> Result<Vec<GraphHierarchyNodeDef>> {
    let mut roles = BTreeMap::new();
    for (path, bound) in components {
        if let Some(mut role) = crate::verilog::physical_kind(bound.specification.kind) {
            if bound.specification.kind == ComponentKind::Switch
                && bound.specification.switch_tier
                    == Some(fabric_verilog::specification::SwitchTier::Nvlink)
            {
                role = NodeKind::NvSwitch;
            }
            roles.insert(path.clone(), (role, None));
        }
    }
    for row in captured.row_scopes.keys() {
        if let Some((role, _)) = roles.get(row) {
            ensure!(
                *role == NodeKind::Row,
                "RT_ROW conflicts with specified facility role"
            );
        } else {
            ensure!(
                !components.contains_key(row),
                "RT_ROW requires an ordinary scope or Row"
            );
            roles.insert(row.clone(), (NodeKind::Row, None));
        }
    }
    for owner in projection.ports.values() {
        if let Some(component) = &owner.component {
            let expected_kind = match owner.kind {
                NodeKind::Gpu => ComponentKind::GpuPackage,
                NodeKind::NvSwitch => ComponentKind::NetworkAsic,
                _ => anyhow::bail!("unsupported NVLink hierarchy role"),
            };
            ensure!(
                components
                    .get(&owner.path)
                    .is_some_and(|c| c.specification.kind == expected_kind),
                "NVLink owner lacks matching specified chip"
            );
            roles.insert(
                owner.path.clone(),
                (owner.kind.clone(), Some(component.clone())),
            );
        }
    }
    let mut scopes = BTreeMap::new();
    for scope in &captured.modeled_scopes {
        ensure!(
            !scope.path.0.is_empty() && !scope.local_id.is_empty(),
            "invalid modeled scope identity"
        );
        ensure!(
            scopes.insert(scope.path.canonical(), scope).is_none(),
            "duplicate modeled scope"
        );
    }
    ensure!(
        scopes.keys().eq(roles.keys()),
        "modeled scope inventory differs from specified roles"
    );
    let mut result = FabricDef::default();
    for scope in &captured.modeled_scopes {
        let path = scope.path.canonical();
        let (kind, local) = &roles[&path];
        let parent = (1..scope.path.0.len()).rev().find_map(|depth| {
            let key = HierarchyPath(scope.path.0[..depth].to_vec()).canonical();
            if !scopes.contains_key(&key) {
                return None;
            }
            if captured.row_scopes.contains_key(&key)
                && !components
                    .get(&key)
                    .is_some_and(|c| c.specification.kind == ComponentKind::Row)
                && !selected_rows.iter().any(|(rack, row)| {
                    row == &key
                        && captured
                            .hierarchy
                            .get(rack)
                            .is_some_and(|owner| scope.path.0.starts_with(&owner.0))
                })
            {
                return None;
            }
            Some(key)
        });
        if matches!(
            kind,
            NodeKind::Datacenter
                | NodeKind::Floor
                | NodeKind::Hall
                | NodeKind::Row
                | NodeKind::Plane
                | NodeKind::Tray
                | NodeKind::TopologyScope
        ) {
            if let Some(parent) = &parent {
                let allowed = match kind {
                    NodeKind::Datacenter => false,
                    NodeKind::Tray => roles[parent].0 == NodeKind::Rack,
                    NodeKind::TopologyScope => matches!(
                        roles[parent].0,
                        NodeKind::Datacenter
                            | NodeKind::Floor
                            | NodeKind::Hall
                            | NodeKind::Row
                            | NodeKind::Plane
                            | NodeKind::TopologyScope
                    ),
                    NodeKind::Floor => roles[parent].0 == NodeKind::Datacenter,
                    NodeKind::Hall => {
                        matches!(roles[parent].0, NodeKind::Datacenter | NodeKind::Floor)
                    }
                    NodeKind::Row => matches!(
                        roles[parent].0,
                        NodeKind::Datacenter | NodeKind::Hall | NodeKind::Plane
                    ),
                    NodeKind::Plane => matches!(
                        roles[parent].0,
                        NodeKind::Datacenter | NodeKind::Hall | NodeKind::Row
                    ),
                    _ => false,
                };
                ensure!(
                    allowed,
                    "facility scope {path} has incompatible parent {parent}"
                );
            }
        }
        result.graph_hierarchy.push(GraphHierarchyNodeDef {
            path: path.clone(),
            local_id: local.as_ref().unwrap_or(&scope.local_id).clone(),
            parent_path: parent,
            kind: kind.clone(),
            logical_plane_ordinal: components
                .get(&path)
                .map(|bound| crate::verilog::logical_plane_ordinal(bound))
                .transpose()?
                .flatten(),
            sibling_order: 0,
            traversal_order: 0,
        });
    }
    Ok(result.graph_hierarchy)
}

fn add_typed_rows(
    projected: &mut Placement,
    nodes: &[GraphHierarchyNodeDef],
    components: &crate::verilog::BoundComponents,
) -> Result<()> {
    let nodes: BTreeMap<_, _> = nodes
        .iter()
        .map(|node| (node.path.as_str(), node))
        .collect();
    for rack in nodes.values().filter(|node| node.kind == NodeKind::Rack) {
        let mut parent = rack.parent_path.as_deref();
        while let Some(path) = parent {
            let ancestor = nodes.get(path).context("missing hierarchy ancestor")?;
            if ancestor.kind == NodeKind::Row {
                if let Some(explicit) = projected.rows.get(&rack.path) {
                    ensure!(
                        explicit == path,
                        "RT_ROW differs from nearest typed Row ancestor"
                    );
                    break;
                }
                // RT_ROW selects membership for its target racks only. An ordinary
                // scope selected by one rack does not assign its other descendants.
                if components
                    .get(path)
                    .is_some_and(|c| c.specification.kind == ComponentKind::Row)
                {
                    projected.rows.insert(rack.path.clone(), path.to_owned());
                    break;
                }
            }
            parent = ancestor.parent_path.as_deref();
        }
    }
    Ok(())
}

#[derive(Default)]
struct Placement {
    positions: BTreeMap<String, PositionDef>,
    rows: BTreeMap<String, String>,
    /// The absolute frame of every cell a position or rotation clause targets.
    frames: BTreeMap<String, Placed>,
}
/// The position in meters of authored `RT_POSITION_MM` coordinates, refusing any coordinate
/// outside the exact millimeter projection range. Shared by the flat and the per-term lowering.
pub fn position_of_mm(coordinates: &[i64; 3]) -> Result<PositionDef> {
    ensure!(
        coordinates
            .iter()
            .all(|v| (-4_503_599_627_370_495..=4_503_599_627_370_495).contains(v)),
        "RT_POSITION_MM coordinate outside exact millimeter projection range"
    );
    let [x, y, z] = coordinates.map(|v| v as f64 / 1000.0);
    Ok(PositionDef { x, y, z })
}

/// The positive `rack_units` fact of the bound specification at `path`.
pub(crate) fn rack_units_of(
    bound: &fabric_verilog::specification::BoundSpecification,
    path: &str,
) -> Result<u64> {
    bound
        .facts
        .get("rack_units")
        .filter(|q| q.unit == fabric_verilog::specification::Unit::RackUnits)
        .and_then(|q| q.value)
        .filter(|&value| value > 0)
        .with_context(|| format!("missing positive rack_units fact at {path}"))
}

/// Whether a bound specification can occupy rack units: a computer, switch, panel or passive
/// rack equipment, or a module tray (the modules of a tray are placed by it, never themselves).
pub(crate) fn is_rack_equipment(bound: &fabric_verilog::specification::BoundSpecification) -> bool {
    bound.specification.kind.is_device()
        || matches!(
            bound.specification.kind,
            ComponentKind::Panel | ComponentKind::RackEquipment
        )
        || crate::verilog_panels::is_module_tray(bound)
}

/// The rack placement of a device of `height` rack units starting at unit `start` in a rack of
/// `capacity` units: the start must be positive and the device must fit. Shared by the flat
/// validation and the per-term lowering.
pub(crate) fn rack_placement_of(
    rack_path: &str,
    start: u64,
    height: u64,
    capacity: u64,
) -> Result<fabric_model::RackPlacement> {
    ensure!(start > 0, "rack start must be positive");
    let end = start
        .checked_add(height - 1)
        .context("rack placement arithmetic overflow")?;
    ensure!(end <= capacity, "rack placement exceeds specified capacity");
    Ok(fabric_model::RackPlacement {
        rack_path: rack_path.to_owned(),
        start_u: start.try_into()?,
        height_u: height.try_into()?,
    })
}

/// Whether `target` is a specified `Rack`. An `RT_POSITION_MM` on any other cell is a frame only:
/// it places nothing itself and gives the origin of the positions authored below it.
fn is_rack(components: &crate::verilog::BoundComponents, target: &str) -> bool {
    components
        .get(target)
        .is_some_and(|bound| bound.specification.kind == ComponentKind::Rack)
}

/// The absolute placement of a cell: where its frame sits and how it is turned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    /// Whole millimeters, the translation of the composed frame rounded once.
    pub position_mm: [i64; 3],
    /// Micro-degrees in `[0, 360_000_000)`: the sum of the rotations along the chain. Zero when
    /// `orientation` is set.
    pub rotation_udeg: i64,
    /// The nine Q60 entries, row-major, of the orientation when a frame of the chain turns in
    /// three dimensions (`RT_ORIENTATION_AXES`) and the orientation is therefore not a yaw
    /// (RT-ARCH-820 stage a); `None` for a yaw.
    pub orientation: Option<[i128; 9]>,
    /// The nearest frame, walking up from the cell, that authors `RT_ORIENTATION_AXES`.
    pub general_frame: Option<String>,
    /// The nearest frame, walking up from the cell, whose own rotation is not a quarter turn.
    /// `None` when every rotation of the chain is a quarter turn (or there is none).
    pub off_axis_frame: Option<String>,
}

/// The absolute placement of every cell an `RT_POSITION_MM` or `RT_ROTATION_DEG` clause targets.
///
/// One rule, used by every reader (RT-ARCH-814 steps 4b.3a and 4b.3c):
///
/// ```text
/// frame(C)     = turn by rotation(C), then move by value(C), in the frame of scope(C)
/// pose(C)      = pose(origin(scope(C))) then frame(C)
/// pose(root)   = no turn, at 0
/// origin(P)    = the nearest ancestor-or-self A of P with a frame clause; the root when none
/// ```
///
/// A cell with a rotation and no position has the offset zero, and the other way round. A position
/// written in a `current_block` body is relative to that block, even when a cell between the block
/// and the target is itself positioned. A clause outside any block has no scope and its value is
/// absolute, so a root-only script without rotations gives its values unchanged. The poses
/// compose without rounding and only the final translation is rounded to whole millimeters (see
/// [`crate::placement_frame`]).
pub(crate) fn absolute_frames(constraints: &ConstraintSet) -> Result<BTreeMap<String, Placed>> {
    let merged = frame_clauses(constraints)?;
    absolute_frames_of(
        merged
            .iter()
            .map(|(target, (frame, scope))| (target.as_str(), *frame, scope.as_deref())),
    )
}

/// The frame each cell authors, from its `RT_POSITION_MM` and `RT_ROTATION_DEG` clauses (a cell
/// with one of them has the other as zero), and the block that wrote it. One block owns a cell's
/// frame: a position and a rotation of one cell written in two blocks, or two different values of
/// one property, are conflicts.
pub(crate) fn frame_clauses(
    constraints: &ConstraintSet,
) -> Result<BTreeMap<String, (Frame, Option<String>)>> {
    frame_clauses_from(constraints, &constraints.obligations)
}

/// Check the same frame rules on clauses expressed in one authoring term's coordinates.
pub(crate) fn frame_clauses_from(
    source: &ConstraintSet,
    obligations: &[fabric_verilog::constraints::ConstraintObligation],
) -> Result<BTreeMap<String, (Frame, Option<String>)>> {
    let mut positions: BTreeMap<&str, ([i64; 3], Option<&str>)> = BTreeMap::new();
    let mut rotations: BTreeMap<&str, (i64, Option<&str>)> = BTreeMap::new();
    let mut orientations: BTreeMap<&str, (Axes, Option<&str>)> = BTreeMap::new();
    let mut turn_clauses: BTreeMap<&str, Vec<&fabric_verilog::constraints::ConstraintObligation>> =
        BTreeMap::new();
    for clause in obligations {
        if matches!(
            clause.property,
            ConstraintProperty::RotationDeg | ConstraintProperty::OrientationAxes
        ) {
            turn_clauses.entry(&clause.target).or_default().push(clause);
        }
        match (&clause.property, &clause.value) {
            (ConstraintProperty::PositionMm, ConstraintValue::PositionMm { coordinates }) => {
                let authored = (*coordinates, clause.scope.as_deref());
                if let Some(previous) = positions.insert(&clause.target, authored) {
                    ensure!(
                        previous == authored,
                        "conflicting RT_POSITION_MM clauses on {}",
                        clause.target
                    );
                }
            }
            (ConstraintProperty::RotationDeg, ConstraintValue::RotationUdeg { rotation_udeg }) => {
                let authored = (*rotation_udeg, clause.scope.as_deref());
                if let Some(previous) = rotations.insert(&clause.target, authored) {
                    ensure!(
                        previous == authored,
                        "conflicting RT_ROTATION_DEG clauses on {}",
                        clause.target
                    );
                }
            }
            (
                ConstraintProperty::OrientationAxes,
                ConstraintValue::OrientationAxes { x_axis, y_axis },
            ) => {
                let axes = Axes {
                    x: *x_axis,
                    y: *y_axis,
                };
                axes.check()
                    .with_context(|| format!("RT_ORIENTATION_AXES on {}", clause.target))?;
                let authored = (axes, clause.scope.as_deref());
                if let Some(previous) = orientations.insert(&clause.target, authored) {
                    ensure!(
                        previous == authored,
                        "conflicting RT_ORIENTATION_AXES clauses on {}",
                        clause.target
                    );
                }
            }
            (ConstraintProperty::OrientationAxes, _) => {
                anyhow::bail!("RT_ORIENTATION_AXES on {} holds no axes", clause.target)
            }
            (ConstraintProperty::PositionMm, _) => {
                anyhow::bail!("invalid typed rack placement value")
            }
            (ConstraintProperty::RotationDeg, _) => {
                anyhow::bail!("RT_ROTATION_DEG on {} holds no angle", clause.target)
            }
            _ => {}
        }
    }
    for target in orientations.keys().filter(|t| rotations.contains_key(*t)) {
        // A cell turns by one of the two properties: a conflict naming both origins.
        let clauses = &turn_clauses[target];
        let rotation = clauses
            .iter()
            .find(|c| c.property == ConstraintProperty::RotationDeg)
            .context("a rotation clause")?;
        let orientation = clauses
            .iter()
            .find(|c| c.property == ConstraintProperty::OrientationAxes)
            .context("an orientation clause")?;
        return Err(
            crate::constraint_blocks::conflict(source, rotation, orientation).context(format!(
                "RT_ROTATION_DEG and RT_ORIENTATION_AXES on {target}: a cell turns by one of \
                     them"
            )),
        );
    }
    let mut merged: BTreeMap<String, (Frame, Option<String>)> = BTreeMap::new();
    for (target, (offset_mm, scope)) in &positions {
        merged.insert(
            (*target).to_owned(),
            (
                Frame {
                    offset_mm: *offset_mm,
                    ..Frame::default()
                },
                scope.map(str::to_owned),
            ),
        );
    }
    for (target, (axes, scope)) in &orientations {
        let block =
            |scope: Option<&str>| scope.map_or("no block".to_owned(), |s| format!("block {s}"));
        match merged.get_mut(*target) {
            Some((frame, owner)) => {
                ensure!(
                    owner.as_deref() == *scope,
                    "RT_ORIENTATION_AXES on {target} was written in {} but its RT_POSITION_MM in \
                     {}: a cell's frame is owned by the one block that authors it",
                    block(*scope),
                    block(owner.as_deref())
                );
                frame.axes = Some(*axes);
            }
            None => {
                merged.insert(
                    (*target).to_owned(),
                    (
                        Frame {
                            axes: Some(*axes),
                            ..Frame::default()
                        },
                        scope.map(str::to_owned),
                    ),
                );
            }
        }
    }
    for (target, (rotation_udeg, scope)) in &rotations {
        let block =
            |scope: Option<&str>| scope.map_or("no block".to_owned(), |s| format!("block {s}"));
        match merged.get_mut(*target) {
            Some((frame, owner)) => {
                ensure!(
                    owner.as_deref() == *scope,
                    "RT_ROTATION_DEG on {target} was written in {} but its RT_POSITION_MM in {}: \
                     a cell's frame is owned by the one block that authors it",
                    block(*scope),
                    block(owner.as_deref())
                );
                frame.rotation_udeg = *rotation_udeg;
            }
            None => {
                merged.insert(
                    (*target).to_owned(),
                    (
                        Frame {
                            rotation_udeg: *rotation_udeg,
                            ..Frame::default()
                        },
                        scope.map(str::to_owned),
                    ),
                );
            }
        }
    }
    Ok(merged)
}

/// [`absolute_frames`] over bare clauses: (target, frame, scope). The normalized model's frames
/// (RT-ARCH-814 step 4b.3b) expand to these clauses and use the same rule.
pub(crate) fn absolute_frames_of<'a>(
    list: impl IntoIterator<Item = (&'a str, Frame, Option<&'a str>)>,
) -> Result<BTreeMap<String, Placed>> {
    frames_in_scope(list, None)
}

/// Resolve the same frame clauses once, then express their poses relative to the named scope.
pub(crate) fn frames_in_scope<'a>(
    list: impl IntoIterator<Item = (&'a str, Frame, Option<&'a str>)>,
    local_scope: Option<&str>,
) -> Result<BTreeMap<String, Placed>> {
    let mut clauses: BTreeMap<&str, (Frame, Option<&str>)> = BTreeMap::new();
    for (target, frame, scope) in list {
        let authored = (frame, scope);
        if let Some(previous) = clauses.insert(target, authored) {
            ensure!(
                previous == authored,
                "conflicting RT_POSITION_MM clauses on {target}"
            );
        }
    }
    let mut poses = PoseMemo::new();
    for target in clauses.keys() {
        pose_of(target, &clauses, &mut poses)?;
    }
    let mut basis = Pose::ROOT;
    if let Some(mut scope) = local_scope {
        loop {
            if let Some((pose, _, _)) = poses.get(scope) {
                basis = *pose;
                break;
            }
            let Some((parent, _)) = scope.rsplit_once('/') else {
                break;
            };
            scope = parent;
        }
    }
    let mut placed = BTreeMap::new();
    for target in clauses.keys() {
        let (pose, off_axis_frame, general_frame) = &poses[*target];
        let pose = pose.relative_to(basis)?;
        placed.insert(
            (*target).to_owned(),
            Placed {
                position_mm: pose.position_mm()?,
                rotation_udeg: pose.rotation_udeg(),
                orientation: pose.matrix_entries(),
                off_axis_frame: off_axis_frame.clone(),
                general_frame: general_frame.clone(),
            },
        );
    }
    Ok(placed)
}

/// The pose of a cell, the nearest frame above it with a turn that is not a quarter turn, and the
/// nearest frame above it that authors orientation axes.
type PoseMemo = BTreeMap<String, (Pose, Option<String>, Option<String>)>;

fn pose_of(
    target: &str,
    clauses: &BTreeMap<&str, (Frame, Option<&str>)>,
    memo: &mut PoseMemo,
) -> Result<(Pose, Option<String>, Option<String>)> {
    if let Some(done) = memo.get(target) {
        return Ok(done.clone());
    }
    let (frame, scope) = clauses[target];
    let (origin, mut off_axis, mut general) = match scope {
        None => (Pose::ROOT, None, None),
        Some(scope) => {
            ensure!(
                scope.is_empty()
                    || target
                        .strip_prefix(scope)
                        .is_some_and(|rest| rest.starts_with('/')),
                "RT_POSITION_MM on {target}: scope {scope} is not an ancestor of the target"
            );
            // The nearest ancestor-or-self of the scope that has a frame clause.
            let mut at = scope;
            loop {
                if clauses.contains_key(at) {
                    break pose_of(at, clauses, memo)?;
                }
                match at.rfind('/') {
                    Some(slash) => at = &at[..slash],
                    None if at.is_empty() => break (Pose::ROOT, None, None),
                    None => at = "",
                }
            }
        }
    };
    if !is_quarter_turn(frame.rotation_udeg) {
        off_axis = Some(target.to_owned());
    }
    if frame.axes.is_some() {
        general = Some(target.to_owned());
    }
    let pose = origin
        .then(frame)
        .with_context(|| format!("the frame of {target}"))?;
    memo.insert(target.to_owned(), (pose, off_axis.clone(), general.clone()));
    Ok((pose, off_axis, general))
}

/// The properties of a placement frame: its offset and its turn.
pub(crate) fn is_frame_property(property: ConstraintProperty) -> bool {
    matches!(
        property,
        ConstraintProperty::PositionMm
            | ConstraintProperty::RotationDeg
            | ConstraintProperty::OrientationAxes
    )
}

fn is_placement(property: ConstraintProperty) -> bool {
    matches!(
        property,
        ConstraintProperty::PositionMm
            | ConstraintProperty::RotationDeg
            | ConstraintProperty::OrientationAxes
            | ConstraintProperty::Row
            | ConstraintProperty::RackU
    )
}
fn project(
    captured: &HierarchyContext,
    components: &crate::verilog::BoundComponents,
    constraints: &ConstraintSet,
) -> Result<Placement> {
    let mut projected = Placement::default();
    let modeled: BTreeMap<_, _> = captured
        .modeled_scopes
        .iter()
        .map(|scope| (scope.path.canonical(), &scope.path))
        .collect();
    let mut targets = BTreeSet::new();
    let mut scopes = BTreeSet::new();
    let absolute = absolute_frames(constraints)?;
    for clause in constraints
        .obligations
        .iter()
        .filter(|c| is_placement(c.property))
    {
        let result = (|| -> Result<()> {
            ensure!(
                clause.kind == ObjectKind::Cell,
                "rack placement requires a cell"
            );
            if is_frame_property(clause.property) && !is_rack(components, &clause.target) {
                return Ok(()); // a frame: only the positions below it read it
            }
            let component = components
                .get(&clause.target)
                .context("placement target is not a specified physical rack")?;
            let existing = (clause.property == ConstraintProperty::RackU)
                .then(|| modeled.get(&clause.target).copied())
                .flatten();
            let hierarchy = existing
                .or_else(|| captured.hierarchy.get(&clause.target))
                .context("missing typed placement hierarchy owner")?;
            ensure!(
                hierarchy.canonical() == clause.target,
                "placement hierarchy owner differs from exact target"
            );
            if existing.is_none() {
                targets.insert(clause.target.clone());
            }
            if clause.property == ConstraintProperty::RackU {
                ensure!(
                    is_rack_equipment(component),
                    "rack placement target is not rack equipment"
                );
                return Ok(());
            }
            ensure!(
                component.specification.kind == ComponentKind::Rack,
                "rack placement requires a specified Rack cell"
            );
            match (&clause.property, &clause.value) {
                (ConstraintProperty::PositionMm, ConstraintValue::PositionMm { .. })
                | (ConstraintProperty::RotationDeg, ConstraintValue::RotationUdeg { .. })
                | (ConstraintProperty::OrientationAxes, ConstraintValue::OrientationAxes { .. }) => {
                    let position = position_of_mm(&absolute[&clause.target].position_mm)?;
                    if let Some(previous) =
                        projected.positions.insert(clause.target.clone(), position)
                    {
                        ensure!(
                            previous.exact_finite_key() == position.exact_finite_key(),
                            "conflicting RT_POSITION_MM clauses"
                        );
                    }
                }
                (ConstraintProperty::Row, ConstraintValue::CellReferences { cells }) => {
                    ensure!(
                        cells.len() == 1,
                        "RT_ROW requires exactly one ordinary ancestor scope"
                    );
                    let row = &cells[0];
                    ensure!(
                        components
                            .get(row)
                            .is_none_or(|c| c.specification.kind == ComponentKind::Row),
                        "RT_ROW requires an ordinary HDL scope or specified Row"
                    );
                    let scope = captured
                        .row_scopes
                        .get(row)
                        .context("missing typed row scope")?;
                    ensure!(
                        scope.canonical() == *row,
                        "row scope identity differs from exact reference"
                    );
                    ensure!(
                        scope.0.len() < hierarchy.0.len() && hierarchy.0.starts_with(&scope.0),
                        "RT_ROW scope must be a strict typed ancestor of the rack"
                    );
                    scopes.insert(row.clone());
                    if let Some(previous) =
                        projected.rows.insert(clause.target.clone(), row.clone())
                    {
                        ensure!(previous == *row, "conflicting RT_ROW clauses");
                    }
                }
                _ => anyhow::bail!("invalid typed rack placement value"),
            }
            Ok(())
        })();
        result.with_context(|| {
            format!(
                "{}: {} on {}",
                clause.source_description(),
                clause.property.name(),
                clause.target
            )
        })?;
    }
    projected.frames = absolute;
    ensure!(
        targets.iter().eq(captured.hierarchy.keys()),
        "extraneous placement hierarchy context"
    );
    ensure!(
        scopes.iter().eq(captured.row_scopes.keys()),
        "extraneous row scope context"
    );
    Ok(projected)
}

/// Placement clauses whose typed instance path must be retained for replay.
pub(crate) fn hierarchy_targets<'a>(
    components: &crate::verilog::BoundComponents,
    constraints: &'a ConstraintSet,
) -> BTreeSet<&'a str> {
    constraints
        .obligations
        .iter()
        .filter(|c| is_placement(c.property))
        .filter(|c| !(is_frame_property(c.property) && !is_rack(components, &c.target)))
        .filter(|c| {
            !(c.property == ConstraintProperty::RackU
                && components.get(&c.target).is_some_and(|bound| {
                    crate::verilog::physical_kind(bound.specification.kind).is_some()
                }))
        })
        .map(|c| c.target.as_str())
        .collect()
}

pub(crate) fn row_targets(constraints: &ConstraintSet) -> BTreeSet<&str> {
    constraints
        .obligations
        .iter()
        .filter(|c| c.property == ConstraintProperty::Row)
        .filter_map(|c| match &c.value {
            ConstraintValue::CellReferences { cells } => Some(cells),
            _ => None,
        })
        .flatten()
        .map(String::as_str)
        .collect()
}

pub(crate) fn projected_chip_paths(
    projection: &fabric_model::nvlink_projection::NvlinkProjection,
) -> BTreeSet<String> {
    projection
        .ports
        .values()
        .filter(|owner| owner.component.is_some())
        .map(|owner| owner.path.clone())
        .collect()
}

pub(crate) fn apply(
    design: &ElaboratedDesign,
    components: &crate::verilog::BoundComponents,
    constraints: &ConstraintSet,
    // The fabric's NVLink ownership, resolved once by the internal topology lowering. Placement
    // changes the hierarchy rows and racks, never the typed ports or the topology view it
    // derives from (RT-ARCH-760).
    projection: &fabric_model::nvlink_projection::NvlinkProjection,
    fabric: &mut FabricDef,
) -> Result<HierarchyContext> {
    let targets = hierarchy_targets(components, constraints);
    let scopes = row_targets(constraints);
    let capture = |selected: &BTreeSet<&str>| {
        design
            .instances
            .iter()
            .filter_map(|instance| {
                let key = instance.path.canonical();
                selected
                    .contains(key.as_str())
                    .then(|| (key, instance.path.clone()))
            })
            .collect()
    };
    let chip_paths = projected_chip_paths(projection);
    let mut captured = HierarchyContext {
        format: HierarchyContextFormat::V1,
        sibling_order: BTreeMap::new(),
        modeled_scopes: design
            .instances
            .iter()
            .filter(|instance| {
                let path = instance.path.canonical();
                components
                    .get(&path)
                    .is_some_and(|c| crate::verilog::physical_kind(c.specification.kind).is_some())
                    || scopes.contains(path.as_str())
                    || chip_paths.contains(&path)
            })
            .map(|instance| ModeledScope {
                path: instance.path.clone(),
                local_id: instance.local_name.clone(),
            })
            .collect(),
        hierarchy: capture(&targets),
        row_scopes: capture(&scopes),
    };
    let mut projected = project(&captured, components, constraints)?;
    let nodes = hierarchy(&captured, components, projection, &projected.rows)?;
    captured.sibling_order = crate::verilog_hierarchy_order::select(
        &nodes,
        &captured.modeled_scopes,
        &constraints.obligations,
    )?;
    fabric.graph_hierarchy =
        crate::verilog_hierarchy_order::project(nodes, &captured.sibling_order, constraints)?;
    fabric.topology_scopes = topology_scopes(components)?;
    if let Some(topology) = &mut fabric.internal_topology {
        topology.hierarchy = fabric.graph_hierarchy.clone();
    }
    add_typed_rows(&mut projected, &fabric.graph_hierarchy, components)?;
    for rack in &mut fabric.racks {
        rack.position_3d = projected.positions.get(&rack.id).copied();
        rack.rotation_udeg = rack_rotation(&projected, &rack.id);
        rack.orientation = rack_orientation(&projected, &rack.id);
        rack.row = projected.rows.get(&rack.id).cloned();
        rack.envelope_mm = rack_envelope(components, &rack.id)?;
    }
    fabric.rack_face_geometry = rack_face_geometry(components, fabric, &projected)?;
    refuse_off_axis_geometry(constraints)?;
    fabric.port_faces = port_faces(components)?;
    fabric.port_faceplate_labels = port_faceplate_labels(components)?;
    validate_persisted_with(&captured, components, constraints, projection, fabric)?;
    Ok(captured)
}

fn validate_persisted_with(
    captured: &HierarchyContext,
    components: &crate::verilog::BoundComponents,
    constraints: &ConstraintSet,
    projection: &fabric_model::nvlink_projection::NvlinkProjection,
    fabric: &FabricDef,
) -> Result<()> {
    let mut projected = project(captured, components, constraints)?;
    let expected = crate::verilog_hierarchy_order::project(
        hierarchy(captured, components, projection, &projected.rows)?,
        &captured.sibling_order,
        constraints,
    )?;
    ensure!(
        same_hierarchy(&fabric.graph_hierarchy, &expected),
        "native hierarchy differs from typed facility/physical projection"
    );
    ensure!(
        fabric.topology_scopes == topology_scopes(components)?,
        "native topology scope relation differs from authored specification roles"
    );
    fabric_model::topology_scope::validate_topology_scopes(
        &fabric_model::GraphHierarchyIndex::build(&expected).map_err(anyhow::Error::msg)?,
        &fabric.topology_scopes,
    )
    .map_err(anyhow::Error::msg)?;
    if let Some(topology) = &fabric.internal_topology {
        ensure!(
            same_hierarchy(&topology.hierarchy, &expected),
            "internal hierarchy differs from typed facility/physical projection"
        );
    }
    add_typed_rows(&mut projected, &expected, components)?;
    let mut seen = BTreeSet::new();
    for rack in &fabric.racks {
        ensure!(
            seen.insert(&rack.id),
            "duplicate rack identity in placement projection"
        );
        let expected = projected.positions.get(&rack.id);
        ensure!(
            rack.position_3d.as_ref().map(PositionDef::exact_finite_key)
                == expected.map(PositionDef::exact_finite_key),
            "rack position differs from authored RT_POSITION_MM: {}",
            rack.id
        );
        ensure!(
            rack.rotation_udeg == rack_rotation(&projected, &rack.id),
            "rack rotation differs from authored RT_ROTATION_DEG: {}",
            rack.id
        );
        ensure!(
            rack.orientation == rack_orientation(&projected, &rack.id),
            "rack orientation differs from authored RT_ORIENTATION_AXES: {}",
            rack.id
        );
        ensure!(
            rack.row.as_ref() == projected.rows.get(&rack.id),
            "rack row differs from authored RT_ROW: {}",
            rack.id
        );
        ensure!(
            rack.envelope_mm == rack_envelope(components, &rack.id)?,
            "rack envelope differs from authored width, depth and height facts: {}",
            rack.id
        );
    }
    ensure!(
        fabric.rack_face_geometry == rack_face_geometry(components, fabric, &projected)?,
        "rack face geometry differs from the authored rack U frame and row facing"
    );
    ensure!(
        fabric.port_faces == port_faces(components)?,
        "port faces differ from the authored port geometry of the bound specifications"
    );
    ensure!(
        fabric.port_faceplate_labels == port_faceplate_labels(components)?,
        "port faceplate labels differ from the authored faceplate numbering of the bound specifications"
    );
    let expected_racks = expected
        .iter()
        .filter(|node| node.kind == NodeKind::Rack)
        .map(|node| &node.path)
        .collect::<BTreeSet<_>>();
    ensure!(
        seen == expected_racks,
        "rack inventory differs from specified hierarchy"
    );
    ensure!(
        projected
            .positions
            .keys()
            .chain(projected.rows.keys())
            .all(|key| seen.contains(key)),
        "placed rack missing from native inventory"
    );
    refuse_off_axis_geometry(constraints)?;
    validate_rack_units(captured, components, constraints, fabric)?;
    Ok(())
}

/// The turn of a placed rack, `None` when it is not turned.
fn rack_rotation(projected: &Placement, rack: &str) -> Option<i64> {
    projected
        .frames
        .get(rack)
        .map(|placed| placed.rotation_udeg)
        .filter(|&udeg| udeg != 0)
}

/// The nine Q60 entries, row-major as decimal strings, of the orientation of a placed rack that a
/// frame turned in three dimensions; `None` when its orientation is a yaw.
pub(crate) fn orientation_strings(entries: &[i128; 9]) -> [String; 9] {
    entries.map(|entry| entry.to_string())
}

fn rack_orientation(projected: &Placement, rack: &str) -> Option<[String; 9]> {
    projected
        .frames
        .get(rack)
        .and_then(|placed| placed.orientation.as_ref())
        .map(orientation_strings)
}

/// An authored connector position or fixed route below a frame turned by anything but quarter
/// turns: those facts are absolute building coordinates and routes, which an arbitrary angle
/// would silently leave behind (RT-ARCH-814 step 4b.3c). A rack's facing is refused where it is
/// turned, in [`rack_face_geometry`].
pub(crate) fn refuse_off_axis_geometry(constraints: &ConstraintSet) -> Result<()> {
    // The frames that turn off the quarter turns, and (RT-ARCH-820 stage a) those that turn in
    // three dimensions: each with the text of what it authors.
    let off_axis: Vec<(String, Result<i64, Axes>)> = frame_clauses(constraints)?
        .into_iter()
        .filter_map(|(target, (frame, _))| match frame.axes {
            Some(axes) => Some((target, Err(axes))),
            None if !is_quarter_turn(frame.rotation_udeg) => {
                Some((target, Ok(frame.rotation_udeg)))
            }
            None => None,
        })
        .collect();
    for clause in &constraints.obligations {
        let what = match clause.property {
            ConstraintProperty::ConnectorPositionMm => "the authored connector position of pin",
            ConstraintProperty::RoutePolicy | ConstraintProperty::RouteSegments => {
                "the fixed route of cell"
            }
            _ => continue,
        };
        for (frame, turn) in &off_axis {
            let below = clause.target == *frame
                || clause
                    .target
                    .strip_prefix(frame.as_str())
                    .is_some_and(|rest| rest.starts_with('/'));
            match turn {
                Ok(udeg) => ensure!(
                    !below,
                    "{}: frame {frame} (RT_ROTATION_DEG {}) turns {what} {}: only quarter turns \
                     are supported above authored face geometry",
                    clause.source_description(),
                    fabric_model::internal_topology::format_micro_degrees(*udeg),
                    clause.target
                ),
                Err(axes) => ensure!(
                    !below,
                    "{}: frame {frame} (RT_ORIENTATION_AXES {}) turns {what} {}: face geometry \
                     outside a building is RT-ARCH-820 stage b; only a frame turned about the \
                     vertical axis by quarter turns is supported above it",
                    clause.source_description(),
                    axes.describe(),
                    clause.target
                ),
            }
        }
    }
    Ok(())
}

/// The authored outer envelope of one Rack (RT-ARCH-754).
///
/// All three `width`, `depth` and `height` facts must be known millimeter
/// values. A missing or unknown dimension, or one covered by an authored
/// stand-in (a substituted value is not a hardware fact), gives no envelope.
fn rack_envelope(
    components: &crate::verilog::BoundComponents,
    path: &str,
) -> Result<Option<fabric_model::RackEnvelopeMm>> {
    match components.get(path) {
        Some(bound) => rack_envelope_of(path, bound),
        None => Ok(None),
    }
}

/// The envelope a rack specification declares, `None` for any other part or an incomplete or
/// stand-in dimension. A pure function of the bound specification, shared with the per-term
/// lowering.
pub(crate) fn rack_envelope_of(
    path: &str,
    bound: &fabric_verilog::specification::BoundSpecification,
) -> Result<Option<fabric_model::RackEnvelopeMm>> {
    if bound.specification.kind != ComponentKind::Rack {
        return Ok(None);
    }
    let stand_ins = bound
        .specification
        .resolved_stand_ins()
        .map_err(|error| anyhow::anyhow!(error.0))?;
    let mut values = [0u64; 3];
    for (slot, dimension) in values.iter_mut().zip(["width", "depth", "height"]) {
        let pointer = format!("/facts/{dimension}");
        let covered = stand_ins.iter().any(|stand_in| {
            let marked = stand_in.pointer.as_str();
            marked == pointer
                || pointer.starts_with(&format!("{marked}/"))
                || marked.is_empty()
                || marked.starts_with(&format!("{pointer}/"))
        });
        let Some(value) = bound
            .facts
            .get(dimension)
            .filter(|q| q.unit == fabric_verilog::specification::Unit::Millimeters)
            .and_then(|q| q.value)
        else {
            return Ok(None);
        };
        if covered {
            return Ok(None);
        }
        ensure!(
            (1..=fabric_model::numeric::MAX_EXACT_MILLIMETERS as u64).contains(&value),
            "rack {dimension} at {path} must be 1..={} millimeters",
            fabric_model::numeric::MAX_EXACT_MILLIMETERS
        );
        *slot = value;
    }
    let dimension = |value: u64| std::num::NonZeroU64::new(value).context("positive dimension");
    Ok(Some(fabric_model::RackEnvelopeMm {
        width_mm: dimension(values[0])?,
        depth_mm: dimension(values[1])?,
        height_mm: dimension(values[2])?,
    }))
}

/// The authored U frame and facing of each rack (RT-ARCH-807): the rack
/// specification's U pitch and U1 origin, and the facing authored on the row
/// the rack is assigned to. A rack missing either fact has no entry.
fn rack_face_geometry(
    components: &crate::verilog::BoundComponents,
    fabric: &FabricDef,
    projected: &Placement,
) -> Result<BTreeMap<String, fabric_model::face_geometry::RackFaceGeometry>> {
    let mut geometry = BTreeMap::new();
    for rack in &fabric.racks {
        let (Some(bound), Some(row)) = (components.get(&rack.id), rack.row.as_deref()) else {
            continue;
        };
        let Some(facing) = components
            .get(row)
            .and_then(|row| row.specification.rack_facing)
        else {
            continue;
        };
        let Some((pitch, origin)) = bound
            .specification
            .rack_u_frame_nm()
            .map_err(|error| anyhow::anyhow!("rack {}: {error}", rack.id))?
        else {
            continue;
        };
        // The facing a row authors is its own; the rack's is the world direction, after the
        // quarter turns of the frames it sits in.
        let facing = match projected.frames.get(&rack.id) {
            Some(placed) if placed.orientation.is_some() => anyhow::bail!(
                "rack {} faces {} but sits in a frame that turns in three dimensions \
                 (RT_ORIENTATION_AXES, frame {}): face geometry outside a building is RT-ARCH-820 \
                 stage b; only a frame turned about the vertical axis by quarter turns is \
                 supported above it",
                rack.id,
                facing.as_str(),
                placed.general_frame.as_deref().unwrap_or(&rack.id)
            ),
            Some(placed) if !is_quarter_turn(placed.rotation_udeg) => anyhow::bail!(
                "rack {} faces {} but sits in a frame turned by {} degrees (frame {}): only \
                 quarter turns are supported above authored face geometry",
                rack.id,
                facing.as_str(),
                fabric_model::internal_topology::format_micro_degrees(placed.rotation_udeg),
                placed.off_axis_frame.as_deref().unwrap_or(&rack.id)
            ),
            Some(placed) => facing.turned(quarter_turns(placed.rotation_udeg)),
            None => facing,
        };
        geometry.insert(
            rack.id.clone(),
            fabric_model::face_geometry::RackFaceGeometry {
                facing,
                u_pitch_nm: pitch,
                u_origin_nm: origin,
            },
        );
    }
    Ok(geometry)
}

/// The authored face offset of every port of every bound device (RT-ARCH-807),
/// by port path `<instance>/<terminal>`.
fn port_faces(
    components: &crate::verilog::BoundComponents,
) -> Result<BTreeMap<String, fabric_model::face_geometry::PortFace>> {
    let mut faces = BTreeMap::new();
    for (path, bound) in components {
        for (terminal, face) in bound
            .specification
            .port_faces_nm()
            .map_err(|error| anyhow::anyhow!("{path}: {error}"))?
        {
            faces.insert(
                format!("{path}/{}", fabric_verilog::identity::escape(&terminal)),
                face,
            );
        }
    }
    Ok(faces)
}

/// The vendor faceplate label of every numbered port of every bound device (RT-ARCH-813), by
/// port path `<instance>/<terminal>`.
fn port_faceplate_labels(
    components: &crate::verilog::BoundComponents,
) -> Result<BTreeMap<String, String>> {
    let mut labels = BTreeMap::new();
    for (path, bound) in components {
        for (terminal, label) in bound
            .specification
            .faceplate_labels()
            .map_err(|error| anyhow::anyhow!("{path}: {error}"))?
        {
            labels.insert(
                format!("{path}/{}", fabric_verilog::identity::escape(&terminal)),
                label,
            );
        }
    }
    Ok(labels)
}

/// Recompute the complete relation from bound source specifications, never the
/// producer's hierarchy or claimed role map. Also reject rehashed invalid scopes.
fn topology_scopes(
    components: &crate::verilog::BoundComponents,
) -> Result<BTreeMap<String, fabric_model::topology_scope::TopologyScopeRole>> {
    let mut scopes = BTreeMap::new();
    for (path, bound) in components {
        let specification = &bound.specification;
        ensure!(
            (specification.kind == ComponentKind::TopologyScope)
                == specification.topology_scope.is_some(),
            "topology_scope role requires exactly topology_scope kind at {path}"
        );
        if let Some(role) = specification.topology_scope {
            specification.validate()?;
            ensure!(
                bound.facts.is_empty()
                    && bound.modes.is_empty()
                    && bound.cable.is_none()
                    && bound.numa.is_none()
                    && bound.service_resources.is_empty(),
                "topology scope cannot own bound physical capabilities at {path}"
            );
            scopes.insert(path.clone(), role);
        }
    }
    Ok(scopes)
}

/// Bind the sparse placement map to authored obligations, not merely to valid
/// rack names. Target identities were checked against canonical constraint targets;
/// rack roles were independently checked in the recomputed physical hierarchy.
fn validate_rack_units(
    captured: &HierarchyContext,
    components: &crate::verilog::BoundComponents,
    constraints: &ConstraintSet,
    fabric: &FabricDef,
) -> Result<()> {
    let mut expected = BTreeMap::new();
    let modeled: BTreeMap<_, _> = captured
        .modeled_scopes
        .iter()
        .map(|scope| (scope.path.canonical(), &scope.path))
        .collect();
    let mut spans = BTreeMap::<String, Vec<(u64, u64)>>::new();
    let rack_units = |path: &str| -> Result<u64> {
        let bound = components
            .get(path)
            .with_context(|| format!("missing positive rack_units fact at {path}"))?;
        rack_units_of(bound, path)
    };
    let mut authored = Vec::new();
    for clause in constraints
        .obligations
        .iter()
        .filter(|c| c.property == ConstraintProperty::RackU)
    {
        ensure!(
            clause.kind == ObjectKind::Cell,
            "rack placement requires a cell"
        );
        let ConstraintValue::Unsigned(start) = clause.value else {
            anyhow::bail!("rack start must be an integer");
        };
        authored.push((clause.target.clone(), start));
    }
    // Unpinned permitted alternatives: realized start must be a permitted member;
    // the same capacity and overlap checks below then apply.
    authored.extend(crate::verilog_placement_choice::realized(
        constraints,
        fabric,
    )?);
    for (target_path, start) in authored {
        let component = components
            .get(&target_path)
            .context("rack placement target missing")?;
        ensure!(
            is_rack_equipment(component),
            "rack placement target is not rack equipment"
        );
        let target = modeled
            .get(&target_path)
            .copied()
            .or_else(|| captured.hierarchy.get(&target_path))
            .context("rack placement hierarchy target missing")?;
        let rack = (1..target.0.len()).rev().find_map(|depth| {
            let path = HierarchyPath(target.0[..depth].to_vec()).canonical();
            components
                .get(&path)
                .is_some_and(|c| c.specification.kind == ComponentKind::Rack)
                .then_some(path)
        });
        let rack = rack.context("rack placement requires an explicit physical rack ancestor")?;
        let height = rack_units(&target_path)?;
        let capacity = rack_units(&rack)?;
        let placement = rack_placement_of(&rack, start, height, capacity)?;
        let end = start + (height - 1);
        if let Some(old) = expected.insert(target_path.clone(), placement.clone()) {
            ensure!(old == placement, "conflicting authored rack placements");
        } else {
            spans.entry(rack.to_owned()).or_default().push((start, end));
        }
    }
    for occupied in spans.values_mut() {
        occupied.sort_unstable();
        ensure!(
            occupied.windows(2).all(|pair| pair[0].1 < pair[1].0),
            "authored rack placements overlap"
        );
    }
    ensure!(
        fabric.device_rack_placements == expected,
        "native device rack placements differ from authored RT_RACK_U and typed rack ownership"
    );
    Ok(())
}

fn same_hierarchy(actual: &[GraphHierarchyNodeDef], expected: &[GraphHierarchyNodeDef]) -> bool {
    let rows = |nodes: &[GraphHierarchyNodeDef]| {
        nodes
            .iter()
            .map(|n| (n.path.clone(), n.clone()))
            .collect::<BTreeMap<_, _>>()
    };
    let actual_rows = rows(actual);
    actual.len() == expected.len()
        && actual_rows.len() == actual.len()
        && actual_rows == rows(expected)
}

#[cfg(test)]
mod absolute_position_tests {
    use super::*;
    use fabric_verilog::constraints::ConstraintObligation;

    fn clause(target: &str, value: [i64; 3], scope: Option<&str>) -> ConstraintObligation {
        ConstraintObligation {
            target: target.into(),
            kind: ObjectKind::Cell,
            property: ConstraintProperty::PositionMm,
            value: ConstraintValue::PositionMm { coordinates: value },
            origins: vec![fabric_verilog::constraints::ConstraintOrigin {
                file: "constraints.tcl".into(),
                line: Some(1),
            }],
            is_default: false,
            scope: scope.map(str::to_owned),
        }
    }

    fn set(obligations: Vec<ConstraintObligation>) -> ConstraintSet {
        ConstraintSet {
            profile: "test".into(),
            tcl_version: "test".into(),
            source_documents: BTreeMap::new(),
            domains: BTreeMap::new(),
            planes: BTreeMap::new(),
            contracts: BTreeMap::new(),
            wiring_rules: BTreeMap::new(),
            obligations,
        }
    }

    fn absolute_positions(constraints: &ConstraintSet) -> Result<BTreeMap<String, [i64; 3]>> {
        Ok(absolute_frames(constraints)?
            .into_iter()
            .map(|(target, placed)| (target, placed.position_mm))
            .collect())
    }

    #[test]
    fn a_root_position_is_absolute_and_unchanged() {
        let positions = absolute_positions(&set(vec![
            clause("hall/a", [1200, 0, 2400], None),
            clause("hall/b", [-5, 6, 7], None),
        ]))
        .unwrap();
        assert_eq!(positions["hall/a"], [1200, 0, 2400]);
        assert_eq!(positions["hall/b"], [-5, 6, 7]);
    }

    #[test]
    fn a_frame_on_a_non_rack_cell_places_what_is_authored_below_it() {
        // The hall at (60000, 5000, 0) from the root; the row at (0, 0, 2400) in the hall; the rack
        // at (600, 0, 0) in the row.
        let positions = absolute_positions(&set(vec![
            clause("DC/hall", [60000, 5000, 0], Some("DC")),
            clause("DC/hall/rows[1]/row", [0, 0, 2400], Some("DC/hall")),
            clause(
                "DC/hall/rows[1]/row/racks[1]/unit",
                [600, 0, 0],
                Some("DC/hall/rows[1]/row"),
            ),
        ]))
        .unwrap();
        assert_eq!(positions["DC/hall"], [60000, 5000, 0]);
        assert_eq!(positions["DC/hall/rows[1]/row"], [60000, 5000, 2400]);
        assert_eq!(
            positions["DC/hall/rows[1]/row/racks[1]/unit"],
            [60600, 5000, 2400]
        );
    }

    #[test]
    fn a_position_is_relative_to_its_block_even_under_an_intermediate_positioned_cell() {
        // The block is the hall. It positions a rack two cells down; the row between them has its own
        // position authored by the hall too. The rack's value is still relative to the hall, not to
        // the row, so the row's frame does not move it.
        let positions = absolute_positions(&set(vec![
            clause("hall", [1000, 0, 0], None),
            clause("hall/row", [0, 0, 2400], Some("hall")),
            clause("hall/row/rack", [600, 0, 0], Some("hall")),
        ]))
        .unwrap();
        assert_eq!(positions["hall/row/rack"], [1600, 0, 0]);
        assert_eq!(positions["hall/row"], [1000, 0, 2400]);
    }

    #[test]
    fn a_block_scope_with_no_positioned_ancestor_starts_at_the_origin() {
        let positions =
            absolute_positions(&set(vec![clause("hall/rack", [600, 0, 0], Some("hall"))])).unwrap();
        assert_eq!(positions["hall/rack"], [600, 0, 0]);
    }

    #[test]
    fn a_scope_that_is_not_an_ancestor_and_unequal_duplicates_are_refused() {
        let error =
            absolute_positions(&set(vec![clause("hall/rack", [0; 3], Some("other"))])).unwrap_err();
        assert!(error.to_string().contains("not an ancestor"), "{error}");
        let error = absolute_positions(&set(vec![
            clause("hall/rack", [1, 0, 0], None),
            clause("hall/rack", [2, 0, 0], None),
        ]))
        .unwrap_err();
        assert!(error.to_string().contains("conflicting"), "{error}");
    }

    fn turn(target: &str, degrees: i64, scope: Option<&str>) -> ConstraintObligation {
        ConstraintObligation {
            property: ConstraintProperty::RotationDeg,
            value: ConstraintValue::RotationUdeg {
                rotation_udeg: degrees * 1_000_000,
            },
            ..clause(target, [0; 3], scope)
        }
    }

    #[test]
    fn a_turn_is_part_of_the_frame_below_it_and_composes_along_the_chain() {
        // The hall at (1000, 0, 0) turned 90 degrees; the row at (0, 0, 100) in the hall's frame;
        // the rack at (50, 0, 0) in the row's frame, the row turned another 90 degrees.
        let placed = absolute_frames(&set(vec![
            clause("hall", [1000, 0, 0], None),
            turn("hall", 90, None),
            clause("hall/row", [0, 0, 100], Some("hall")),
            turn("hall/row", 90, Some("hall")),
            clause("hall/row/rack", [50, 0, 0], Some("hall/row")),
        ]))
        .unwrap();
        // The row: (1000, 0, 0) + R(90) (0, 0, 100) = (1000 + 100, 0, 0).
        assert_eq!(placed["hall/row"].position_mm, [1100, 0, 0]);
        // Turned by the hall's 90 and its own 90.
        assert_eq!(placed["hall/row"].rotation_udeg, 180_000_000);
        // The rack, in the row's frame, has no turn of its own: R(180) (50, 0, 0) = (-50, 0, 0).
        assert_eq!(placed["hall/row/rack"].position_mm, [1050, 0, 0]);
        assert_eq!(placed["hall/row/rack"].rotation_udeg, 180_000_000);
        assert_eq!(placed["hall/row/rack"].off_axis_frame, None);
    }

    #[test]
    fn a_turn_alone_has_the_offset_zero_and_an_off_axis_frame_is_named() {
        let placed = absolute_frames(&set(vec![
            clause("hall", [10, 0, 20], None),
            turn("hall/rack", 30, Some("hall")),
        ]))
        .unwrap();
        assert_eq!(placed["hall/rack"].position_mm, [10, 0, 20]);
        assert_eq!(placed["hall/rack"].rotation_udeg, 30_000_000);
        assert_eq!(
            placed["hall/rack"].off_axis_frame.as_deref(),
            Some("hall/rack")
        );
    }

    #[test]
    fn a_turn_and_a_position_of_one_cell_come_from_one_block_and_each_once() {
        let error = absolute_frames(&set(vec![
            clause("hall/rack", [1, 0, 0], Some("hall")),
            turn("hall/rack", 90, Some("other")),
        ]))
        .unwrap_err();
        assert!(
            error.to_string().contains("owned by the one block"),
            "{error}"
        );
        let error = absolute_frames(&set(vec![
            turn("hall/rack", 90, None),
            turn("hall/rack", 180, None),
        ]))
        .unwrap_err();
        assert!(
            error.to_string().contains("conflicting RT_ROTATION_DEG"),
            "{error}"
        );
        // The same turn authored twice is one turn.
        absolute_frames(&set(vec![
            turn("hall/rack", 90, None),
            turn("hall/rack", 90, None),
        ]))
        .unwrap();
    }
}
