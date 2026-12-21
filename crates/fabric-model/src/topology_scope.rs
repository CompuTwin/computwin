//! Logical topology scopes versus physical rack rows (RT-ARCH-099).
//!
//! Topology families group devices into logical scopes (Hypercube nodes,
//! Torus nodes and higher-dimensional groups, Dragonfly groups). Physical
//! layout owns Hall/Row/Rack placement. Historically both were emitted as
//! `NodeKind::Row`, so "the nearest Row" could be a logical container.
//!
//! The two axes are now distinct typed facts:
//!
//! * A logical container has kind [`NodeKind::TopologyScope`] and carries one
//!   closed [`TopologyScopeRole`]. The role is persisted in
//!   `FabricDef::topology_scopes`, keyed by exact expanded hierarchy path, and
//!   is required: a `TopologyScope` node without a role, or a role on any
//!   other kind, fails [`validate_topology_scopes`].
//! * `NodeKind::Row` denotes one physical rack row and nothing else.
//!
//! The exact queries consumers use instead of "nearest Row":
//!
//! * [`physical_row_owner`] returns the single typed Row ancestor. Two Row
//!   ancestors are ambiguous and rejected; none is an honest absence.
//! * [`topology_scope_owner`] returns the ancestor carrying one exact role.
//!
//! Neither query parses display paths, `ROW_`/`NODE_`/`GROUP_` spelling,
//! numeric suffixes, or hierarchy depth.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::schema::NodeKind;
use crate::types::{GraphHierarchyIndex, GraphHierarchyNodeDef};

/// Closed set of logical topology-scope roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TopologyScopeRole {
    /// One Dragonfly router group.
    DragonflyGroup,
    /// One Hypercube vertex (`NODE_*`).
    HypercubeNode,
    /// One Torus vertex (`NODE_*`).
    TorusNode,
    /// A Torus scope above the third dimension (`GROUP_*`).
    TorusGroup,
}

impl TopologyScopeRole {
    /// Every role, in canonical order.
    pub const ALL: [Self; 4] = [
        Self::DragonflyGroup,
        Self::HypercubeNode,
        Self::TorusNode,
        Self::TorusGroup,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::DragonflyGroup => "dragonfly_group",
            Self::HypercubeNode => "hypercube_node",
            Self::TorusNode => "torus_node",
            Self::TorusGroup => "torus_group",
        }
    }

    /// Hierarchy kinds a scope with this role may annotate: only the
    /// dedicated logical container kind. A physical Row never carries a role.
    pub fn admits_kind(self, kind: &NodeKind) -> bool {
        matches!(kind, NodeKind::TopologyScope)
    }
}

/// Validate a persisted scope relation against its exact hierarchy in both
/// directions: every role names an existing `TopologyScope` node, and every
/// `TopologyScope` node carries exactly one role.
pub fn validate_topology_scopes(
    hierarchy: &GraphHierarchyIndex<'_>,
    scopes: &BTreeMap<String, TopologyScopeRole>,
) -> Result<(), String> {
    for (path, role) in scopes {
        let node = hierarchy.node(path).map_err(|_| {
            format!(
                "topology scope '{}' names hierarchy node '{path}' that is absent",
                role.as_str()
            )
        })?;
        if !role.admits_kind(&node.kind) {
            return Err(format!(
                "topology scope '{}' cannot annotate hierarchy node '{path}' of kind {:?}",
                role.as_str(),
                node.kind
            ));
        }
    }
    for node in hierarchy.nodes() {
        if node.kind == NodeKind::TopologyScope && !scopes.contains_key(&node.path) {
            return Err(format!(
                "topology-scope hierarchy node '{}' declares no topology_scope role",
                node.path
            ));
        }
    }
    Ok(())
}

/// Validate persisted authored dedicated leaf-row ordinals: each names an
/// existing physical typed Row (not a topology scope).
pub fn validate_dedicated_leaf_row_ordinals(
    hierarchy: &GraphHierarchyIndex<'_>,
    scopes: &BTreeMap<String, TopologyScopeRole>,
    ordinals: &BTreeMap<String, u32>,
) -> Result<(), String> {
    for (path, ordinal) in ordinals {
        let node = hierarchy.node(path).map_err(|_| {
            format!(
                "dedicated leaf-row ordinal {ordinal} names hierarchy node '{path}' that is absent"
            )
        })?;
        if node.kind != NodeKind::Row || scopes.contains_key(path) {
            return Err(format!(
                "dedicated leaf-row ordinal {ordinal} must annotate a physical typed Row, not '{path}'"
            ));
        }
    }
    Ok(())
}

/// Typed physical Row fact for one hierarchy node (RT-ARCH-099/108).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysicalRowFact<'a> {
    /// The exact physical Row that owns the node.
    pub row: &'a GraphHierarchyNodeDef,
    /// The row's exact authored dedicated leaf-row ordinal, if authored.
    pub dedicated_leaf_row_ordinal: Option<u32>,
}

/// [`physical_row_owner`] together with the row's authored dedicated
/// leaf-row ordinal from `FabricDef::dedicated_leaf_row_ordinals`.
pub fn physical_row_fact<'a>(
    hierarchy: &GraphHierarchyIndex<'a>,
    scopes: &BTreeMap<String, TopologyScopeRole>,
    ordinals: &BTreeMap<String, u32>,
    path: &str,
) -> Result<Option<PhysicalRowFact<'a>>, String> {
    Ok(
        physical_row_owner(hierarchy, scopes, path)?.map(|row| PhysicalRowFact {
            row,
            dedicated_leaf_row_ordinal: ordinals.get(&row.path).copied(),
        }),
    )
}

/// The exact physical Row that owns `path`, if any.
///
/// Only a typed Row ancestor counts. A Row that is (invalidly) listed in the
/// scope relation is never physical; [`validate_topology_scopes`] rejects such
/// relations before any consumer reads them. More than one Row ancestor is
/// ambiguous and rejected rather than resolved by proximity.
pub fn physical_row_owner<'a>(
    hierarchy: &GraphHierarchyIndex<'a>,
    scopes: &BTreeMap<String, TopologyScopeRole>,
    path: &str,
) -> Result<Option<&'a GraphHierarchyNodeDef>, String> {
    let mut owner: Option<&'a GraphHierarchyNodeDef> = None;
    for node in hierarchy.ancestors(path)? {
        if node.kind != NodeKind::Row || scopes.contains_key(&node.path) {
            continue;
        }
        if let Some(inner) = owner {
            return Err(format!(
                "hierarchy node '{path}' has ambiguous physical Row ownership: '{}' and '{}' are both typed Rows",
                inner.path, node.path
            ));
        }
        owner = Some(node);
    }
    Ok(owner)
}

/// The exact ancestor of `path` carrying `role`, if any. Nested scopes with
/// the same role are rejected; distinct roles are independent axes.
pub fn topology_scope_owner<'a>(
    hierarchy: &GraphHierarchyIndex<'a>,
    scopes: &BTreeMap<String, TopologyScopeRole>,
    path: &str,
    role: TopologyScopeRole,
) -> Result<Option<&'a GraphHierarchyNodeDef>, String> {
    let mut owner: Option<&'a GraphHierarchyNodeDef> = None;
    for node in hierarchy.ancestors(path)? {
        if scopes.get(&node.path) != Some(&role) {
            continue;
        }
        if let Some(inner) = owner {
            return Err(format!(
                "hierarchy node '{path}' has nested '{}' scopes '{}' and '{}'",
                role.as_str(),
                inner.path,
                node.path
            ));
        }
        owner = Some(node);
    }
    Ok(owner)
}

/// Exact typed Dragonfly group owner of one device (RT-ARCH-175).
///
/// The only constructor is [`dragonfly_group_evidence`], which resolves the
/// persisted `dragonfly_group` scope relation through exact parent rows. A
/// display path, a physical Row ancestor, or any other string cannot become a
/// group owner, so classifiers cannot be handed the wrong axis by mistake.
/// Two owners are equal exactly when they name the same hierarchy node.
#[derive(Debug, Clone, Copy)]
pub struct DragonflyGroupOwner<'a> {
    node: &'a GraphHierarchyNodeDef,
}

impl<'a> DragonflyGroupOwner<'a> {
    /// Exact hierarchy path of the owning `TopologyScope` node.
    pub fn path(&self) -> &'a str {
        self.node.path.as_str()
    }

    /// The owning typed `TopologyScope` hierarchy row.
    pub fn node(&self) -> &'a GraphHierarchyNodeDef {
        self.node
    }
}

impl PartialEq for DragonflyGroupOwner<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.node.path == other.node.path
    }
}

impl Eq for DragonflyGroupOwner<'_> {}

/// Typed Dragonfly group evidence for one device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragonflyGroupEvidence<'a> {
    /// The device has exactly one `dragonfly_group` scope ancestor.
    Owned(DragonflyGroupOwner<'a>),
    /// The device is in the typed hierarchy but has no `dragonfly_group` ancestor.
    Unowned,
    /// The device has no row in the typed hierarchy at all.
    AbsentFromHierarchy,
}

impl<'a> DragonflyGroupEvidence<'a> {
    /// The exact owner, when one exists.
    pub fn owner(&self) -> Option<DragonflyGroupOwner<'a>> {
        match self {
            Self::Owned(owner) => Some(*owner),
            Self::Unowned | Self::AbsentFromHierarchy => None,
        }
    }
}

/// Resolve one device's typed Dragonfly group evidence.
///
/// Callers validate the scope relation with [`validate_topology_scopes`]
/// first. Absence from the hierarchy is reported as such rather than as an
/// error, so families that never consult the group stay unaffected while a
/// Dragonfly classifier can still fail closed with the exact reason.
pub fn dragonfly_group_evidence<'a>(
    hierarchy: &GraphHierarchyIndex<'a>,
    scopes: &BTreeMap<String, TopologyScopeRole>,
    device_path: &str,
) -> Result<DragonflyGroupEvidence<'a>, String> {
    if hierarchy.node(device_path).is_err() {
        return Ok(DragonflyGroupEvidence::AbsentFromHierarchy);
    }
    Ok(
        match topology_scope_owner(
            hierarchy,
            scopes,
            device_path,
            TopologyScopeRole::DragonflyGroup,
        )? {
            Some(node) => DragonflyGroupEvidence::Owned(DragonflyGroupOwner { node }),
            None => DragonflyGroupEvidence::Unowned,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(path: &str, parent: Option<&str>, kind: NodeKind, order: u32) -> GraphHierarchyNodeDef {
        GraphHierarchyNodeDef {
            local_id: path.rsplit('/').next().unwrap().into(),
            path: path.into(),
            parent_path: parent.map(str::to_string),
            kind,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: order,
        }
    }

    /// Display paths deliberately use misleading spellings: the logical node
    /// is called `ROW_9` and the physical row `NODE_9`.
    fn hierarchy() -> Vec<GraphHierarchyNodeDef> {
        vec![
            node("dc", None, NodeKind::Datacenter, 0),
            node("dc/NODE_9", Some("dc"), NodeKind::Row, 1),
            node(
                "dc/NODE_9/ROW_9",
                Some("dc/NODE_9"),
                NodeKind::TopologyScope,
                2,
            ),
            node(
                "dc/NODE_9/ROW_9/r",
                Some("dc/NODE_9/ROW_9"),
                NodeKind::Rack,
                3,
            ),
        ]
    }

    fn scopes(role: TopologyScopeRole) -> BTreeMap<String, TopologyScopeRole> {
        BTreeMap::from([("dc/NODE_9/ROW_9".to_string(), role)])
    }

    #[test]
    fn physical_row_is_the_typed_row_regardless_of_spelling() {
        let nodes = hierarchy();
        let index = GraphHierarchyIndex::build(&nodes).unwrap();
        let scopes = scopes(TopologyScopeRole::HypercubeNode);
        validate_topology_scopes(&index, &scopes).unwrap();
        assert_eq!(
            physical_row_owner(&index, &scopes, "dc/NODE_9/ROW_9/r")
                .unwrap()
                .map(|row| row.path.as_str()),
            Some("dc/NODE_9")
        );
        assert_eq!(
            topology_scope_owner(
                &index,
                &scopes,
                "dc/NODE_9/ROW_9/r",
                TopologyScopeRole::HypercubeNode
            )
            .unwrap()
            .map(|scope| scope.path.as_str()),
            Some("dc/NODE_9/ROW_9")
        );
        assert_eq!(
            topology_scope_owner(
                &index,
                &scopes,
                "dc/NODE_9/ROW_9/r",
                TopologyScopeRole::TorusNode
            )
            .unwrap(),
            None
        );
    }

    #[test]
    fn nested_rows_are_ambiguous_and_absent_rows_are_honest() {
        let mut nodes = hierarchy();
        nodes[2].kind = NodeKind::Row;
        let index = GraphHierarchyIndex::build(&nodes).unwrap();
        let error = physical_row_owner(&index, &BTreeMap::new(), "dc/NODE_9/ROW_9/r").unwrap_err();
        assert!(error.contains("ambiguous physical Row"), "{error}");

        let mut nodes = hierarchy();
        nodes[1].kind = NodeKind::TopologyScope;
        let index = GraphHierarchyIndex::build(&nodes).unwrap();
        let scopes = BTreeMap::from([
            ("dc/NODE_9".to_string(), TopologyScopeRole::TorusGroup),
            ("dc/NODE_9/ROW_9".to_string(), TopologyScopeRole::TorusNode),
        ]);
        validate_topology_scopes(&index, &scopes).unwrap();
        assert_eq!(
            physical_row_owner(&index, &scopes, "dc/NODE_9/ROW_9/r").unwrap(),
            None
        );
        for (role, expected) in [
            (TopologyScopeRole::TorusGroup, "dc/NODE_9"),
            (TopologyScopeRole::TorusNode, "dc/NODE_9/ROW_9"),
        ] {
            assert_eq!(
                topology_scope_owner(&index, &scopes, "dc/NODE_9/ROW_9/r", role)
                    .unwrap()
                    .map(|scope| scope.path.as_str()),
                Some(expected)
            );
        }
    }

    #[test]
    fn scope_relation_is_validated_in_both_directions() {
        let nodes = hierarchy();
        let index = GraphHierarchyIndex::build(&nodes).unwrap();
        // A role on an absent node, on the physical Row, or on the rack.
        for (path, needle) in [
            ("dc/missing", "absent"),
            ("dc/NODE_9", "kind Row"),
            ("dc/NODE_9/ROW_9/r", "kind Rack"),
        ] {
            let mut scopes = scopes(TopologyScopeRole::TorusNode);
            scopes.insert(path.to_string(), TopologyScopeRole::TorusNode);
            let error = validate_topology_scopes(&index, &scopes).unwrap_err();
            assert!(error.contains(needle), "{path}: {error}");
        }
        // A logical container without any role fails closed.
        let error = validate_topology_scopes(&index, &BTreeMap::new()).unwrap_err();
        assert!(error.contains("declares no topology_scope role"), "{error}");
        for role in TopologyScopeRole::ALL {
            validate_topology_scopes(&index, &scopes(role)).unwrap();
        }
    }

    #[test]
    fn dedicated_leaf_row_ordinal_is_exact_and_only_on_physical_rows() {
        let nodes = hierarchy();
        let index = GraphHierarchyIndex::build(&nodes).unwrap();
        let scopes = scopes(TopologyScopeRole::HypercubeNode);
        let ordinals = BTreeMap::from([("dc/NODE_9".to_string(), 3)]);
        validate_dedicated_leaf_row_ordinals(&index, &scopes, &ordinals).unwrap();
        let fact = physical_row_fact(&index, &scopes, &ordinals, "dc/NODE_9/ROW_9/r")
            .unwrap()
            .unwrap();
        assert_eq!(fact.row.path, "dc/NODE_9");
        assert_eq!(fact.dedicated_leaf_row_ordinal, Some(3));
        let unauthored = physical_row_fact(&index, &scopes, &BTreeMap::new(), "dc/NODE_9/ROW_9/r")
            .unwrap()
            .unwrap();
        assert_eq!(unauthored.dedicated_leaf_row_ordinal, None);
        for path in ["dc/NODE_9/ROW_9", "dc/NODE_9/ROW_9/r", "dc/missing"] {
            let ordinals = BTreeMap::from([(path.to_string(), 0)]);
            assert!(
                validate_dedicated_leaf_row_ordinals(&index, &scopes, &ordinals).is_err(),
                "{path}"
            );
        }
    }

    #[test]
    fn nested_same_role_scopes_are_rejected() {
        let mut nodes = hierarchy();
        nodes[1].kind = NodeKind::TopologyScope;
        let index = GraphHierarchyIndex::build(&nodes).unwrap();
        let scopes = BTreeMap::from([
            ("dc/NODE_9".to_string(), TopologyScopeRole::TorusNode),
            ("dc/NODE_9/ROW_9".to_string(), TopologyScopeRole::TorusNode),
        ]);
        let error = topology_scope_owner(
            &index,
            &scopes,
            "dc/NODE_9/ROW_9/r",
            TopologyScopeRole::TorusNode,
        )
        .unwrap_err();
        assert!(error.contains("nested"), "{error}");
    }

    #[test]
    fn dragonfly_group_evidence_is_typed_and_absent_honest() {
        let mut nodes = hierarchy();
        nodes.push(node("dc/G1", Some("dc"), NodeKind::TopologyScope, 4));
        nodes.push(node("dc/G1/r", Some("dc/G1"), NodeKind::Rack, 5));
        nodes.push(node("dc/G1/r/s", Some("dc/G1/r"), NodeKind::Switch, 6));
        let index = GraphHierarchyIndex::build(&nodes).unwrap();
        let scopes = BTreeMap::from([
            (
                "dc/NODE_9/ROW_9".to_string(),
                TopologyScopeRole::DragonflyGroup,
            ),
            ("dc/G1".to_string(), TopologyScopeRole::DragonflyGroup),
        ]);
        let owned = dragonfly_group_evidence(&index, &scopes, "dc/NODE_9/ROW_9/r").unwrap();
        let owner = owned.owner().expect("typed group owner");
        assert_eq!(owner.path(), "dc/NODE_9/ROW_9");
        assert_eq!(owner.node().kind, NodeKind::TopologyScope);
        let other = dragonfly_group_evidence(&index, &scopes, "dc/G1/r/s")
            .unwrap()
            .owner()
            .unwrap();
        assert_ne!(owner, other);
        assert_eq!(
            other,
            dragonfly_group_evidence(&index, &scopes, "dc/G1/r")
                .unwrap()
                .owner()
                .unwrap()
        );
        // The physical Row "dc/NODE_9" is never a group owner.
        assert_eq!(
            dragonfly_group_evidence(&index, &scopes, "dc/NODE_9").unwrap(),
            DragonflyGroupEvidence::Unowned
        );
        assert_eq!(
            dragonfly_group_evidence(&index, &scopes, "absent-device").unwrap(),
            DragonflyGroupEvidence::AbsentFromHierarchy
        );
    }

    #[test]
    fn dragonfly_group_owners_compare_by_exact_identity_not_local_id() {
        // RT-ARCH-175 review: two distinct group scopes under different
        // parents share the local_id "group"; they are still different
        // owners, so a router pair across them is inter-group.
        let nodes = vec![
            node("dc", None, NodeKind::Datacenter, 0),
            node("dc/HALL_A", Some("dc"), NodeKind::Row, 1),
            node(
                "dc/HALL_A/group",
                Some("dc/HALL_A"),
                NodeKind::TopologyScope,
                2,
            ),
            node(
                "dc/HALL_A/group/s",
                Some("dc/HALL_A/group"),
                NodeKind::Switch,
                3,
            ),
            node("dc/HALL_B", Some("dc"), NodeKind::Row, 4),
            node(
                "dc/HALL_B/group",
                Some("dc/HALL_B"),
                NodeKind::TopologyScope,
                5,
            ),
            node(
                "dc/HALL_B/group/s",
                Some("dc/HALL_B/group"),
                NodeKind::Switch,
                6,
            ),
        ];
        assert_eq!(nodes[2].local_id, nodes[5].local_id);
        let index = GraphHierarchyIndex::build(&nodes).unwrap();
        let scopes = BTreeMap::from([
            (
                "dc/HALL_A/group".to_string(),
                TopologyScopeRole::DragonflyGroup,
            ),
            (
                "dc/HALL_B/group".to_string(),
                TopologyScopeRole::DragonflyGroup,
            ),
        ]);
        validate_topology_scopes(&index, &scopes).unwrap();
        let owner = |device: &str| {
            dragonfly_group_evidence(&index, &scopes, device)
                .unwrap()
                .owner()
                .unwrap()
        };
        let (a, b) = (owner("dc/HALL_A/group/s"), owner("dc/HALL_B/group/s"));
        assert_eq!((a.path(), b.path()), ("dc/HALL_A/group", "dc/HALL_B/group"));
        assert_ne!(a, b);
        assert_eq!(a, owner("dc/HALL_A/group/s"));
    }

    #[test]
    fn roles_serialize_as_their_closed_snake_case_names() {
        for role in TopologyScopeRole::ALL {
            let json = serde_json::to_string(&role).unwrap();
            assert_eq!(json, format!("\"{}\"", role.as_str()));
            let reopened: TopologyScopeRole = serde_json::from_str(&json).unwrap();
            assert_eq!(reopened, role);
        }
        assert!(serde_json::from_str::<TopologyScopeRole>("\"row\"").is_err());
    }
}
