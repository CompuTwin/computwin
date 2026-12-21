//! Internal types for DSL evaluation.

use allocative::Allocative;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::physical::{
    CableClassSpec, CableWeightOverrideSpec, FacilitySpec, Pathway, PowerDomainSpec,
    RoutePolicySpec, TrunkWeightOverrideSpec,
};
use crate::schema::{NodeKind, WiringPattern};

/// Transceiver metadata for BOM and materialization.
///
/// Records which physical port maps to which ordered set of breakout connectors.
/// For example, a 64-port OSFP switch with 2x MPO8 breakout has 64 TransceiverDefs,
/// each mapping one physical port to two connector IDs.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransceiverDef {
    /// Transceiver identifier
    pub id: String,
    /// Optional exact authored catalog identity, retained as provenance rather
    /// than overloaded onto the installed cage `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_ref: Option<String>,
    /// Form factor (e.g., "OSFP", "QSFP-DD") when authored or otherwise known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form_factor: Option<String>,
    /// Exact aggregate transceiver capacity in bit/s (`computwin.fabric-def.v1`,
    /// RT-ARCH-766), so sub-gigabit and fractional-gigabit modules persist.
    ///
    /// Per-pair lane speed is derived from this value and the physical
    /// connector faces; it is never stored independently.
    #[serde(deserialize_with = "crate::breakout::deserialize_positive_capacity_bps")]
    pub capacity_bps: u64,
    /// Representative endpoint path this transceiver is installed in.
    ///
    /// For breakout optics with multiple graph endpoints, this is the first
    /// child endpoint for backward compatibility. `device_path` and
    /// `port_index` carry the physical parent identity.
    pub bind_port: String,
    /// Ordered representative logical endpoint references for the physical faces.
    ///
    /// These remain valid when a face is unplugged. They are not cable-side
    /// `ConnectorDef` IDs and must not require synthetic connector sentinels.
    pub connector_ids: Vec<String>,
    /// Physical connector type for each ordered face.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connector_types: Vec<String>,
    /// Logical graph port paths carried by each physical connector face.
    ///
    /// This outer vector is empty in connector mode. When lane metadata is
    /// present, every multi-fiber face contains exactly one logical endpoint
    /// for each active Tx/Rx pair in its canonical connector profile.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connector_lane_ports: Vec<Vec<String>>,
    /// Device path that physically owns this transceiver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_path: Option<String>,
    /// Physical port/cage index on the owning device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port_index: Option<u32>,
    /// Human-readable physical port/cage label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port_label: Option<String>,
    /// Optional BOM part
    pub part: Option<PartSpec>,
}

impl TransceiverDef {
    /// Derive the electrical tx/rx pair count from every connector face.
    pub fn lane_count(
        &self,
        catalog: &std::collections::BTreeMap<String, crate::breakout::ConnectorSpec>,
    ) -> anyhow::Result<u32> {
        self.validate_face_metadata(catalog)?;
        crate::breakout::lane_count_for_connector_types(&self.connector_types, catalog)
    }

    /// Derive pair count from the standard connector catalog.
    pub fn standard_lane_count(&self) -> anyhow::Result<u32> {
        self.lane_count(&crate::breakout::default_connector_catalog())
    }

    /// Validate capacity and complete connector-face traceability.
    pub fn validate_physical_model(
        &self,
        catalog: &std::collections::BTreeMap<String, crate::breakout::ConnectorSpec>,
    ) -> anyhow::Result<()> {
        self.validate_face_metadata(catalog)?;
        crate::breakout::validate_capacity_for_connector_types(
            self.capacity_bps,
            &self.connector_types,
            catalog,
        )
    }

    /// Validate against the standard connector catalog.
    pub fn validate_standard_physical_model(&self) -> anyhow::Result<()> {
        self.validate_physical_model(&crate::breakout::default_connector_catalog())
    }

    fn validate_face_metadata(
        &self,
        catalog: &std::collections::BTreeMap<String, crate::breakout::ConnectorSpec>,
    ) -> anyhow::Result<()> {
        if self
            .catalog_ref
            .as_deref()
            .is_some_and(|reference| reference.trim().is_empty())
        {
            anyhow::bail!("transceiver '{}' has an empty catalog_ref", self.id);
        }
        if self
            .form_factor
            .as_deref()
            .is_some_and(|form_factor| form_factor.trim().is_empty())
        {
            anyhow::bail!("transceiver '{}' has an empty form_factor", self.id);
        }
        if self.connector_ids.len() != self.connector_types.len() {
            anyhow::bail!(
                "transceiver '{}' has {} connector IDs but {} connector types",
                self.id,
                self.connector_ids.len(),
                self.connector_types.len()
            );
        }
        if !self.connector_lane_ports.is_empty()
            && self.connector_lane_ports.len() != self.connector_ids.len()
        {
            anyhow::bail!(
                "transceiver '{}' has {} connector IDs but {} lane-port groups",
                self.id,
                self.connector_ids.len(),
                self.connector_lane_ports.len()
            );
        }
        if self.connector_lane_ports.iter().any(Vec::is_empty) {
            anyhow::bail!("transceiver '{}' has an empty lane-port group", self.id);
        }
        // The catalog holds electrical cage profiles for cables and cages,
        // but an installed transceiver's connector faces are optical.
        for (face_index, connector_type) in self.connector_types.iter().enumerate() {
            if crate::electrical_contacts::electrical_connector(connector_type).is_ok() {
                anyhow::bail!(
                    "transceiver '{}' face {} uses electrical cage connector '{}'; installed transceiver faces are optical",
                    self.id,
                    face_index,
                    connector_type
                );
            }
        }
        for (face_index, lane_ports) in self.connector_lane_ports.iter().enumerate() {
            let connector_type = &self.connector_types[face_index];
            let expected = catalog
                .get(connector_type)
                .ok_or_else(|| anyhow::anyhow!("unknown connector type: {connector_type}"))?
                .active_pair_count()?;
            let actual = u32::try_from(lane_ports.len()).map_err(|_| {
                anyhow::anyhow!(
                    "transceiver '{}' face {} lane-port count overflows u32",
                    self.id,
                    face_index
                )
            })?;
            if actual != expected {
                anyhow::bail!(
                    "transceiver '{}' face {} type '{}' has {} lane ports but {} tx/rx pairs",
                    self.id,
                    face_index,
                    connector_type,
                    actual,
                    expected
                );
            }
        }
        Ok(())
    }
}

/// Runtime authoritative expanded hierarchy row used for GraphIR lowering.
///
/// `path` and `parent_path` are opaque stable identities. Consumers match
/// them exactly and must never parse their display spelling for relationships.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphHierarchyNodeDef {
    /// Exact authored/resolved local identity used by the mate-key ABI.
    /// This is never reconstructed from `path` display spelling.
    pub local_id: String,
    pub path: String,
    pub parent_path: Option<String>,
    pub kind: NodeKind,
    /// Exact logical fabric-plane ordinal for a typed Plane node.
    ///
    /// This is independent of physical Row ownership. Legacy expanded
    /// structures may omit it for every Plane sibling under one parent and
    /// retain typed-sibling fallback semantics; a partial mix is rejected by
    /// expansion consumers (RT-ARCH-174). Native models keep an omitted
    /// ordinal unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logical_plane_ordinal: Option<u32>,
    pub sibling_order: u32,
    pub traversal_order: u32,
}

impl GraphHierarchyNodeDef {
    /// Validate typed metadata that is intrinsic to one persisted hierarchy row.
    ///
    /// Relationship-level checks such as sibling uniqueness remain the
    /// responsibility of an index that has the complete hierarchy.
    pub fn validate_logical_plane_metadata(&self) -> std::result::Result<(), String> {
        if self.logical_plane_ordinal.is_some() && self.kind != NodeKind::Plane {
            return Err(format!(
                "expanded hierarchy node '{}' carries logical_plane_ordinal but has non-Plane kind {:?}",
                self.path, self.kind
            ));
        }
        Ok(())
    }
}

/// Compact source-derived expectation for one structural patch-panel instance.
///
/// Expansion projects this witness directly from `StructuralSpec` hierarchy and
/// template facts. Consumers compare its opaque identities exactly; they never
/// infer ownership or template provenance from an expanded display path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchPanelInstanceWitness {
    /// Exact authored/resolved local identity used by named panel selection.
    pub local_id: String,
    pub path: String,
    pub rack_path: Option<String>,
    pub template: String,
}

/// Borrowed exact-path index over persisted hierarchy rows.
///
/// Building the index is O(nodes): it resolves every parent once and rejects
/// unknown parents and parent cycles (RT-ARCH-764), so every indexed hierarchy
/// is a forest. Exact node lookup is O(1) average; an ancestor walk is one
/// lookup followed by O(depth) resolved parent indices. Neither operation
/// interprets the spelling of a path. Callers that resolve more than one
/// relationship should build one index and reuse it for the complete pass.
#[derive(Debug)]
pub struct GraphHierarchyIndex<'a> {
    nodes: &'a [GraphHierarchyNodeDef],
    by_path: FxHashMap<&'a str, usize>,
    /// Resolved parent row of each row, in `nodes` order.
    parents: Vec<Option<usize>>,
    /// Child rows in compressed rows: `children[starts[row]..starts[row + 1]]`, built by the
    /// first descendants query.
    children: std::sync::OnceLock<(Vec<usize>, Vec<usize>)>,
    #[cfg(test)]
    lookup_probes: std::cell::Cell<usize>,
}

impl<'a> GraphHierarchyIndex<'a> {
    /// Index exact persisted identities, rejecting duplicate or empty paths,
    /// unknown explicit parents and parent cycles.
    pub fn build(nodes: &'a [GraphHierarchyNodeDef]) -> std::result::Result<Self, String> {
        let mut by_path = FxHashMap::default();
        by_path.reserve(nodes.len());
        for (index, node) in nodes.iter().enumerate() {
            node.validate_logical_plane_metadata()?;
            if node.path.is_empty() {
                return Err("expanded hierarchy contains an empty exact node path".into());
            }
            if by_path.insert(node.path.as_str(), index).is_some() {
                return Err(format!(
                    "expanded hierarchy contains duplicate exact node '{}'",
                    node.path
                ));
            }
        }
        let parents = nodes
            .iter()
            .map(|node| {
                node.parent_path
                    .as_deref()
                    .map(|parent| {
                        by_path.get(parent).copied().ok_or_else(|| {
                            format!(
                                "expanded hierarchy node '{}' references unknown explicit parent '{parent}'",
                                node.path
                            )
                        })
                    })
                    .transpose()
            })
            .collect::<std::result::Result<Vec<_>, String>>()?;
        Self::reject_parent_cycles(nodes, &parents)?;
        Ok(Self {
            nodes,
            by_path,
            parents,
            children: std::sync::OnceLock::new(),
            #[cfg(test)]
            lookup_probes: std::cell::Cell::new(0),
        })
    }

    /// Iterative three-colour pass: each row is finished once, with no
    /// recursion, so a deep chain cannot overflow the stack.
    fn reject_parent_cycles(
        nodes: &[GraphHierarchyNodeDef],
        parents: &[Option<usize>],
    ) -> std::result::Result<(), String> {
        const UNSEEN: u8 = 0;
        const ON_CHAIN: u8 = 1;
        const DONE: u8 = 2;
        let mut state = vec![UNSEEN; nodes.len()];
        let mut chain = Vec::new();
        for start in 0..nodes.len() {
            let mut current = Some(start);
            while let Some(index) = current {
                match state[index] {
                    DONE => break,
                    ON_CHAIN => {
                        return Err(format!(
                            "expanded hierarchy contains a parent cycle at '{}'",
                            nodes[index].path
                        ));
                    }
                    _ => {
                        state[index] = ON_CHAIN;
                        chain.push(index);
                        current = parents[index];
                    }
                }
            }
            for index in chain.drain(..) {
                state[index] = DONE;
            }
        }
        Ok(())
    }

    /// Number of exact indexed rows.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether the index holds no rows.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Every indexed row in persisted order.
    pub fn nodes(&self) -> &'a [GraphHierarchyNodeDef] {
        self.nodes
    }

    fn position(&self, path: &str) -> std::result::Result<usize, String> {
        #[cfg(test)]
        self.lookup_probes.set(self.lookup_probes.get() + 1);
        self.by_path
            .get(path)
            .copied()
            .ok_or_else(|| format!("expanded hierarchy has no exact node '{path}'"))
    }

    /// Return one exact row without parsing or scanning display paths.
    pub fn node(&self, path: &str) -> std::result::Result<&'a GraphHierarchyNodeDef, String> {
        self.position(path).map(|index| &self.nodes[index])
    }

    /// The proper ancestors of `path`, nearest first: one exact lookup, then
    /// resolved parent indices. Build rejected cycles, so the walk is finite.
    pub fn ancestors(
        &self,
        path: &str,
    ) -> std::result::Result<impl Iterator<Item = &'a GraphHierarchyNodeDef> + '_, String> {
        let start = self.position(path)?;
        Ok(
            std::iter::successors(self.parents[start], |index| self.parents[*index])
                .map(|index| &self.nodes[index]),
        )
    }

    /// Follow exact parent rows to the first ancestor with `kind`.
    pub fn ancestor(
        &self,
        path: &str,
        kind: NodeKind,
    ) -> std::result::Result<Option<&'a GraphHierarchyNodeDef>, String> {
        Ok(self.ancestors(path)?.find(|node| node.kind == kind))
    }

    /// Return exact typed descendants in persisted traversal order.
    pub fn descendants(
        &self,
        path: &str,
        kind: Option<NodeKind>,
    ) -> std::result::Result<Vec<&'a GraphHierarchyNodeDef>, String> {
        let target = self.position(path)?;
        let (starts, children) = self.children.get_or_init(|| {
            let mut starts = vec![0usize; self.nodes.len() + 1];
            for parent in self.parents.iter().flatten() {
                starts[parent + 1] += 1;
            }
            for row in 0..self.nodes.len() {
                starts[row + 1] += starts[row];
            }
            let mut next = starts.clone();
            let mut children = vec![0usize; starts[self.nodes.len()]];
            for (row, parent) in self.parents.iter().enumerate() {
                if let Some(parent) = parent {
                    children[next[*parent]] = row;
                    next[*parent] += 1;
                }
            }
            (starts, children)
        });
        // Build rejected cycles, so the walk below reaches each row once.
        let mut rows = Vec::new();
        let mut pending = vec![target];
        while let Some(row) = pending.pop() {
            for &child in &children[starts[row]..starts[row + 1]] {
                crate::scan_visits::visit(crate::scan_visits::Scan::HierarchyRows);
                rows.push(child);
                pending.push(child);
            }
        }
        // Persisted row order first, then the stable sort by traversal order below.
        rows.sort_unstable();
        let mut descendants: Vec<&'a GraphHierarchyNodeDef> = rows
            .into_iter()
            .map(|row| &self.nodes[row])
            .filter(|node| kind.as_ref().is_none_or(|kind| node.kind == *kind))
            .collect();
        descendants.sort_by_key(|node| node.traversal_order);
        Ok(descendants)
    }

    #[cfg(test)]
    fn reset_lookup_probes(&self) {
        self.lookup_probes.set(0);
    }

    #[cfg(test)]
    fn lookup_probes(&self) -> usize {
        self.lookup_probes.get()
    }
}

/// Exact typed hierarchy evidence for one device's authored `mate_scope`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MateScopeEvidence {
    pub scope_path: String,
    pub scope_traversal_order: u32,
    pub device_traversal_order: u32,
}

/// Reusable exact hierarchy/device index for `mate_scope` resolution.
///
/// The index owns its compact evidence so expansion may safely append
/// connections to the source `FabricDef` while reusing one validated index
/// across every connection pattern.
#[derive(Debug, Clone)]
pub struct MateScopeIndex {
    nodes: std::collections::HashMap<String, GraphHierarchyNodeDef>,
    devices: std::collections::HashMap<String, bool>,
    /// Persisted typed topology-scope roles (`FabricDef.topology_scopes`).
    roles: std::collections::BTreeMap<String, crate::topology_scope::TopologyScopeRole>,
}

impl MateScopeIndex {
    /// Build and validate exact hierarchy/device identity once per fabric.
    pub fn build(fabric: &FabricDef) -> std::result::Result<Self, String> {
        use std::collections::HashMap;

        let mut nodes = HashMap::with_capacity(fabric.graph_hierarchy.len());
        let mut traversal_paths = HashMap::with_capacity(fabric.graph_hierarchy.len());
        for node in &fabric.graph_hierarchy {
            node.validate_logical_plane_metadata()?;
            if node.path.is_empty() {
                return Err("expanded hierarchy contains an empty exact node path".into());
            }
            if node.local_id.is_empty() {
                return Err(format!(
                    "expanded hierarchy node '{}' has an empty exact local identity",
                    node.path
                ));
            }
            if nodes.insert(node.path.clone(), node.clone()).is_some() {
                return Err(format!(
                    "expanded hierarchy contains duplicate exact node '{}'",
                    node.path
                ));
            }
            if let Some(previous) = traversal_paths.insert(node.traversal_order, node.path.as_str())
            {
                return Err(format!(
                    "expanded hierarchy nodes '{}' and '{}' duplicate traversal order {}",
                    previous, node.path, node.traversal_order
                ));
            }
        }
        for node in nodes.values() {
            if let Some(parent_path) = node.parent_path.as_deref() {
                let parent = nodes.get(parent_path).ok_or_else(|| {
                    format!(
                        "expanded hierarchy node '{}' references unknown explicit parent '{parent_path}'",
                        node.path
                    )
                })?;
                if parent.traversal_order >= node.traversal_order {
                    return Err(format!(
                        "expanded hierarchy parent '{}' has traversal order {} that does not precede child '{}' order {}",
                        parent.path, parent.traversal_order, node.path, node.traversal_order
                    ));
                }
            }
        }

        let mut roots = Vec::new();
        let mut children = HashMap::<String, Vec<String>>::new();
        for node in nodes.values() {
            match node.parent_path.as_ref() {
                Some(parent_path) => children
                    .entry(parent_path.clone())
                    .or_default()
                    .push(node.path.clone()),
                None => roots.push(node.path.clone()),
            }
        }
        let validate_siblings = |siblings: &mut Vec<String>| -> std::result::Result<(), String> {
            siblings.sort_by_key(|path| nodes[path].sibling_order);
            for (expected, path) in siblings.iter().enumerate() {
                let expected = u32::try_from(expected).map_err(|_| {
                    "expanded hierarchy sibling population exceeds u32 cardinality".to_string()
                })?;
                if nodes[path].sibling_order != expected {
                    return Err(format!(
                            "expanded hierarchy node '{}' has sibling order {} but exact typed order requires {}",
                            path, nodes[path].sibling_order, expected
                        ));
                }
            }
            Ok(())
        };
        validate_siblings(&mut roots)?;
        for siblings in children.values_mut() {
            validate_siblings(siblings)?;
        }
        if !nodes.is_empty() && roots.is_empty() {
            return Err("expanded hierarchy has no explicit root".into());
        }

        fn validate_preorder(
            path: &str,
            nodes: &HashMap<String, GraphHierarchyNodeDef>,
            children: &HashMap<String, Vec<String>>,
            next: &mut u32,
            visited: &mut std::collections::HashSet<String>,
        ) -> std::result::Result<(), String> {
            if !visited.insert(path.to_string()) {
                return Err(format!(
                    "expanded hierarchy contains a parent cycle at '{path}'"
                ));
            }
            let node = &nodes[path];
            if node.traversal_order != *next {
                return Err(format!(
                    "expanded hierarchy node '{}' has traversal order {} but canonical typed preorder requires {}",
                    node.path, node.traversal_order, *next
                ));
            }
            *next = next.checked_add(1).ok_or_else(|| {
                "expanded hierarchy traversal exceeds u32 cardinality".to_string()
            })?;
            if let Some(child_paths) = children.get(path) {
                for child_path in child_paths {
                    validate_preorder(child_path, nodes, children, next, visited)?;
                }
            }
            Ok(())
        }

        let mut next = 0u32;
        let mut visited = std::collections::HashSet::new();
        for root in &roots {
            validate_preorder(root, &nodes, &children, &mut next, &mut visited)?;
        }
        if visited.len() != nodes.len() {
            return Err(format!(
                "expanded hierarchy typed traversal reached {} of {} nodes",
                visited.len(),
                nodes.len()
            ));
        }

        // true = compute; false = switch-like.
        let mut devices = HashMap::new();
        let mut insert_device = |path: &str, is_compute: bool| -> std::result::Result<(), String> {
            if devices.insert(path.to_string(), is_compute).is_some() {
                return Err(format!(
                    "mate_scope device identity '{path}' is duplicated across persisted devices"
                ));
            }
            Ok(())
        };
        for compute in &fabric.computes {
            insert_device(&compute.path, true)?;
        }
        for switch in &fabric.switches {
            insert_device(&switch.path, false)?;
        }
        for group in &fabric.groups {
            for compute in &group.computes {
                insert_device(&compute.path, true)?;
            }
            for switch in &group.switches {
                insert_device(&switch.path, false)?;
            }
        }

        Ok(Self {
            nodes,
            devices,
            roles: fabric.topology_scopes.clone(),
        })
    }

    fn device_node(
        &self,
        device_path: &str,
    ) -> std::result::Result<&GraphHierarchyNodeDef, String> {
        let is_compute = self.devices.get(device_path).copied().ok_or_else(|| {
            format!("mate_scope device '{device_path}' has no exact persisted switch/compute owner")
        })?;
        let leaf = self
            .nodes
            .get(device_path)
            .ok_or_else(|| format!("expanded hierarchy has no exact node '{device_path}'"))?;
        let kind_matches = if is_compute {
            leaf.kind == NodeKind::Compute
        } else {
            matches!(
                leaf.kind,
                NodeKind::Switch | NodeKind::Gpu | NodeKind::NvSwitch
            )
        };
        if !kind_matches {
            let expected = if is_compute { "compute" } else { "switch-like" };
            return Err(format!(
                "mate_scope device '{device_path}' has contradictory hierarchy kind {:?}; expected {expected}",
                leaf.kind
            ));
        }
        Ok(leaf)
    }

    /// Persisted typed traversal order for one exact device identity.
    pub fn device_traversal_order(&self, device_path: &str) -> std::result::Result<u32, String> {
        Ok(self.device_node(device_path)?.traversal_order)
    }

    /// Resolve the exact ancestor of `device_path` that carries the typed
    /// topology-scope `role` (RT-ARCH-099 typed-role mate scope).
    ///
    /// Only the persisted role relation is read: hierarchy depth, physical Row
    /// placement and path spelling never select the scope. A device with no
    /// such ancestor, or with nested ancestors of the same role, is rejected.
    pub fn resolve_role(
        &self,
        device_path: &str,
        role: crate::topology_scope::TopologyScopeRole,
    ) -> std::result::Result<MateScopeEvidence, String> {
        use std::collections::HashSet;

        let leaf = self.device_node(device_path)?;
        let mut visited = HashSet::new();
        visited.insert(leaf.path.as_str());
        let mut node = leaf;
        let mut scope: Option<&GraphHierarchyNodeDef> = None;
        while let Some(parent_path) = node.parent_path.as_deref() {
            if !visited.insert(parent_path) {
                return Err(format!(
                    "expanded hierarchy contains a parent cycle at '{parent_path}'"
                ));
            }
            node = self.nodes.get(parent_path).ok_or_else(|| {
                format!(
                    "expanded hierarchy node '{}' references unknown explicit parent '{parent_path}'",
                    node.path
                )
            })?;
            if self.roles.get(&node.path) == Some(&role) {
                if !role.admits_kind(&node.kind) {
                    return Err(format!(
                        "topology scope '{}' cannot annotate hierarchy node '{}' of kind {:?}",
                        role.as_str(),
                        node.path,
                        node.kind
                    ));
                }
                if let Some(inner) = scope {
                    return Err(format!(
                        "mate_scope_role '{}' for device '{device_path}' is ambiguous: nested scopes '{}' and '{}'",
                        role.as_str(),
                        inner.path,
                        node.path
                    ));
                }
                scope = Some(node);
            }
        }
        let scope = scope.ok_or_else(|| {
            format!(
                "mate_scope_role '{}' for device '{device_path}' has no typed topology-scope ancestor",
                role.as_str()
            )
        })?;
        Ok(MateScopeEvidence {
            scope_path: scope.path.clone(),
            scope_traversal_order: scope.traversal_order,
            device_traversal_order: leaf.traversal_order,
        })
    }

    /// Resolve a one-based scope depth through exact parent links in
    /// O(hierarchy depth), without interpreting the device or scope path.
    pub fn resolve(
        &self,
        device_path: &str,
        depth: usize,
    ) -> std::result::Result<MateScopeEvidence, String> {
        use std::collections::HashSet;

        if depth == 0 {
            return Err("mate_scope depth must be one-based and positive".into());
        }
        let leaf = self.device_node(device_path)?;

        let mut lineage = vec![leaf];
        let mut visited = HashSet::new();
        visited.insert(leaf.path.as_str());
        let mut node = leaf;
        while let Some(parent_path) = node.parent_path.as_deref() {
            if !visited.insert(parent_path) {
                return Err(format!(
                    "expanded hierarchy contains a parent cycle at '{parent_path}'"
                ));
            }
            node = self.nodes.get(parent_path).ok_or_else(|| {
                format!(
                    "expanded hierarchy node '{}' references unknown explicit parent '{parent_path}'",
                    node.path
                )
            })?;
            lineage.push(node);
        }
        lineage.reverse();
        let scope = lineage.get(depth - 1).copied().ok_or_else(|| {
            format!(
                "mate_scope depth {depth} for device '{device_path}' exceeds exact hierarchy lineage depth {}",
                lineage.len()
            )
        })?;
        Ok(MateScopeEvidence {
            scope_path: scope.path.clone(),
            scope_traversal_order: scope.traversal_order,
            device_traversal_order: leaf.traversal_order,
        })
    }
}

/// Validated rack-relative position of a physical device. U1 is the bottom unit.
/// The inclusive occupied interval is `start_u` through `start_u + height_u - 1`.
/// Convert a top-down source slot with `rack_units + 2 - source_u - height_u`.
/// No world coordinates or rack location are implied by this exact placement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RackPlacement {
    pub rack_path: String,
    pub start_u: u32,
    pub height_u: u32,
}

/// Format identifier of the only accepted rack-elevation absence row.
pub const RACK_ELEVATION_ABSENCE_FORMAT_V1: &str = "computwin.rack-elevation-absence/v1";

/// Typed absence of a device's or panel's rack-U position (RT-ARCH-088).
///
/// The device belongs to `rack_path`, but no authored fact places it at a U
/// position, so its `position_3d` is `None`. Like an unknown hardware fact,
/// the absence stays explicit: no consumer may report it as U0 or as a
/// stacked default. Consumers that need a U position fail closed or show
/// the device as unplaced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RackElevationAbsence {
    /// Always [`RACK_ELEVATION_ABSENCE_FORMAT_V1`].
    pub format: String,
    pub rack_path: String,
    pub reason: crate::rack_identity::RackElevationAbsenceReason,
}

impl RackElevationAbsence {
    pub fn v1(
        rack_path: impl Into<String>,
        reason: crate::rack_identity::RackElevationAbsenceReason,
    ) -> Self {
        Self {
            format: RACK_ELEVATION_ABSENCE_FORMAT_V1.to_string(),
            rack_path: rack_path.into(),
            reason,
        }
    }
}

/// Check that every absence row is v1, names an existing rack, and covers a
/// device or panel that has no world position. Rows are keyed by exact path.
pub fn validate_rack_elevation_absences<'a>(
    absences: &std::collections::BTreeMap<String, RackElevationAbsence>,
    racks: impl IntoIterator<Item = &'a str>,
    positioned: impl Fn(&str) -> Option<bool>,
) -> std::result::Result<(), String> {
    let racks: std::collections::BTreeSet<&str> = racks.into_iter().collect();
    for (path, absence) in absences {
        crate::format_id::admit_format(
            "rack-elevation absence",
            &absence.format,
            RACK_ELEVATION_ABSENCE_FORMAT_V1,
        )
        .map_err(|message| format!("{message} (row '{path}')"))?;
        if !racks.contains(absence.rack_path.as_str()) {
            return Err(format!(
                "rack-elevation absence for '{path}' names unknown rack '{}'",
                absence.rack_path
            ));
        }
        match positioned(path) {
            None => {
                return Err(format!(
                    "rack-elevation absence names '{path}', which is not a device or panel"
                ))
            }
            Some(true) => {
                return Err(format!(
                    "'{path}' records {} but carries a world position",
                    absence.reason
                ))
            }
            Some(false) => {}
        }
    }
    Ok(())
}

/// One authored fact that stands in for a part CompuTwin cannot express.
/// `fact` is a concrete JSON pointer into specification `specification_id`
/// (`""` marks the whole component), `display` the same path with array
/// elements named by id, and `authored` the substituted value (null for a
/// whole component).
/// A real part of one component instance that the model leaves out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OmittedPart {
    pub specification_id: String,
    pub part: String,
    pub quantity: u64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StandInFact {
    pub specification_id: String,
    /// The authored selector `fact` was expanded from.
    pub selector: String,
    pub fact: String,
    pub display: String,
    pub authored: serde_json::Value,
    pub actual: String,
    pub reason: String,
}

/// Source evidence for immutable authored hardware facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardwareFactSource {
    pub title: String,
    pub reference: String,
    pub revision: String,
}

/// Fixed rate accounting for one physical parent. This does not assert lane
/// continuity or create an additional independently selectable link terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortCapacityPartition {
    pub id: String,
    pub form_factor: String,
    pub capacity_bps: u64,
    pub slices: Vec<PortCapacitySlice>,
    /// Missing conductor mapping stays explicitly unknown; rate capacity cannot supply it.
    pub lane_mapping_unknown: String,
    /// How the slices group into physical faces (RT-ARCH-1004): the lane count of each face in
    /// slice order, for a bare cage partition (no installed optic) whose faces are lane groups of
    /// several lanes. Lowered from the device's lane groups, never authored; empty for every
    /// other partition, so it is not stored. The lanes of a face are its slices, lane `l` being
    /// the catalog's active pair `l` of the cage's connector.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortCapacitySlice {
    /// Exact terminal identity: specification-local before binding, native path after lowering.
    pub terminal: String,
    pub capacity_bps: u64,
}

/// Shared structural invariant for source and native fixed partitions. Terminal
/// existence, mode rates and owner kind are checked at their respective boundary.
pub fn validate_port_capacity_partitions(
    partitions: &[PortCapacityPartition],
) -> Result<(), String> {
    let mut parents = std::collections::BTreeSet::new();
    let mut terminals = std::collections::BTreeSet::new();
    for partition in partitions {
        if partition.id.trim().is_empty()
            || !parents.insert(partition.id.as_str())
            || partition.form_factor.trim().is_empty()
            || partition.lane_mapping_unknown.trim().is_empty()
            || partition.capacity_bps == 0
            || partition.slices.is_empty()
        {
            return Err("port capacity partition requires unique nonempty identity, form factor, positive capacity, slices and unknown lane mapping reason".into());
        }
        let mut total = 0_u64;
        for slice in &partition.slices {
            if slice.terminal.trim().is_empty()
                || !terminals.insert(slice.terminal.as_str())
                || slice.capacity_bps == 0
            {
                return Err("port capacity partition has empty, duplicate or overlapping terminal membership, or zero slice capacity".into());
            }
            total = total
                .checked_add(slice.capacity_bps)
                .ok_or("port capacity partition allocation overflow")?;
        }
        if total != partition.capacity_bps {
            return Err(format!("port capacity partition {} slice allocations {total} do not equal parent capacity {}", partition.id, partition.capacity_bps));
        }
    }
    if parents.iter().any(|id| terminals.contains(id)) {
        return Err("port capacity parent cannot also be a slice terminal".into());
    }
    Ok(())
}

/// Device facts remain explicit: unknown is None and known zero is Some(0).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceHardwareFacts {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub port_capacity_partitions: Vec<PortCapacityPartition>,
    pub specification_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured_gpu_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity_bytes: Option<u64>,
    /// Complete owned population at modeled granularity, not every unknown physical detail.
    #[serde(default)]
    pub inventory_complete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<HardwareFactSource>,
}

/// Typed role of one resolved switch tier (RT-ARCH-056).
///
/// The producer that owns tier semantics assigns it; it is never parsed from
/// a tier's display name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchTierRole {
    Leaf,
    Spine,
    Core,
    Generic,
}

impl SwitchTierRole {
    /// Role of tier `ordinal` in a resolved fabric with `count` switch tiers.
    ///
    /// Only Clos-like fabrics with one to three tiers have exact leaf, spine
    /// and core roles. Every tier of a deeper Clos or another family is
    /// `Generic`; its identity is the ordinal, never the name.
    pub fn resolved(clos_like: bool, ordinal: usize, count: usize) -> Self {
        match (clos_like, count, ordinal) {
            (true, 1..=3, 0) => Self::Leaf,
            (true, 2..=3, 1) => Self::Spine,
            (true, 3, 2) => Self::Core,
            _ => Self::Generic,
        }
    }
}

/// One entry of the ordered resolved switch-tier table. The entry's index is
/// the tier ordinal; `name` binds `SwitchDef::tier` by exact equality.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwitchTierDef {
    pub name: String,
    pub role: SwitchTierRole,
}

/// The one serialized definition, `computwin.fabric-def.v1`. It is written for every design,
/// whatever features the design uses. Any other token is rejected naming the format found and
/// the format accepted (see [`crate::format_id`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub enum FabricDefFormat {
    #[default]
    #[serde(rename = "computwin.fabric-def.v1")]
    Current,
}

impl FabricDefFormat {
    /// The format token, the only one accepted.
    pub const CURRENT: &'static str = "computwin.fabric-def.v1";

    /// The format token.
    pub fn token(self) -> &'static str {
        Self::CURRENT
    }

    /// Admit a format token: only [`Self::CURRENT`]. Anything else is
    /// [`FabricDefFormatError`], naming the token found and the token accepted. Nothing is
    /// migrated.
    pub fn admit(token: &str) -> Result<Self, FabricDefFormatError> {
        if token == Self::CURRENT {
            Ok(Self::Current)
        } else {
            Err(FabricDefFormatError {
                found: token.to_owned(),
                accepted: Self::CURRENT,
            })
        }
    }
}

/// Why a persisted FabricDef format token was not admitted. The message is the common
/// [`crate::format_id::unsupported_format`] one.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{}", crate::format_id::unsupported_format("FabricDef", .found, .accepted))]
pub struct FabricDefFormatError {
    pub found: String,
    pub accepted: &'static str,
}

impl<'de> Deserialize<'de> for FabricDefFormat {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let token = std::borrow::Cow::<'de, str>::deserialize(deserializer)?;
        Self::admit(&token).map_err(serde::de::Error::custom)
    }
}

/// Definition of a fabric topology.
///
/// Reading admits the document only in the one format this release writes, and only if every
/// connection has exactly one of `length_nm` and `length_unknown` (RT-ARCH-794), so an unknown
/// length is never read as known.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
pub struct FabricDef {
    pub format: FabricDefFormat,
    /// Explicit required terminal-pair domains, covering every NIC exactly once.
    /// Domain separation does not assert physical isolation.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub required_reachability_domains: std::collections::BTreeMap<String, Vec<String>>,
    /// Supported protocols of authored non-NIC domain members, keyed by exact terminal path.
    /// Legacy artifacts and untyped terminals may have no entry.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub domain_terminal_protocols: std::collections::BTreeMap<String, Vec<String>>,
    /// Producer-attributed origins; never proof that source is captured or current.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_origins: Option<crate::source_origins::SourceOrigins>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub device_hardware_facts: std::collections::BTreeMap<String, DeviceHardwareFacts>,
    /// Authored facts standing in for parts CompuTwin cannot express, by
    /// component instance path; reported as stand-ins, never as known facts.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub component_stand_ins: std::collections::BTreeMap<String, Vec<StandInFact>>,
    /// Real parts each component includes that the model leaves out, by
    /// component instance path; reported so totals never undercount.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub component_omissions: std::collections::BTreeMap<String, Vec<OmittedPart>>,
    /// Exact rack-U placements, independent of unknown world-space geometry.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub device_rack_placements: std::collections::BTreeMap<String, RackPlacement>,
    /// Authored U frame and facing of each placed rack, by rack path
    /// (RT-ARCH-807). Present only when every fact is authored.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub rack_face_geometry:
        std::collections::BTreeMap<String, crate::face_geometry::RackFaceGeometry>,
    /// Authored face and offset of each port that has one, by port path
    /// (RT-ARCH-807).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub port_faces: std::collections::BTreeMap<String, crate::face_geometry::PortFace>,
    /// The vendor faceplate label of each port whose specification numbers it, by port path
    /// (RT-ARCH-813). A port without an entry has no known faceplate label.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub port_faceplate_labels: std::collections::BTreeMap<String, String>,
    /// Typed rack-U absences keyed by exact device or panel path (RT-ARCH-088).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub rack_elevation_absences: std::collections::BTreeMap<String, RackElevationAbsence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal_topology: Option<crate::internal_topology::InternalTopologyView>,
    /// The power facts of the bound specifications a check over this model reads: every part
    /// with a power terminal, its conductors, and each terminal's direction, modes and wiring
    /// (RT-ARCH-387, RT-ARCH-799).
    #[serde(
        default,
        skip_serializing_if = "crate::conductors::PowerNetwork::is_empty"
    )]
    pub power_network: crate::conductors::PowerNetwork,
    /// Conductor ends whose connector spelling differs from the face they meet, in
    /// order (RT-ARCH-799). The mating test reads the design's connector catalog.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub end_faces: Vec<crate::conductors::EndFace>,
    /// Resolved device envelopes and port grids, keyed by exact device identity.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub device_geometry: std::collections::BTreeMap<String, crate::device_geometry::DeviceGeometry>,
    /// Connector catalog entries the design authored, sorted by id (RT-ARCH-740). The design's
    /// connector catalog is the built-in catalog extended by these; empty means the built-in
    /// catalog alone, which is how every earlier design is represented.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authored_connectors: Vec<crate::authored_connectors::AuthoredConnector>,
    /// Name of the fabric
    pub name: String,
    /// Groups/pods in the fabric
    pub groups: Vec<GroupDef>,
    /// Top-level switches (not in groups)
    pub switches: Vec<SwitchDef>,
    /// Top-level compute nodes (not in groups)
    pub computes: Vec<ComputeDef>,
    /// All connections
    pub connections: Vec<ConnectionDef>,
    /// All bundles (abstract cable groupings)
    pub bundles: Vec<BundleDef>,
    /// Fiber connectors (ordered strand ends)
    pub connectors: Vec<ConnectorDef>,
    /// RT-ARCH-105 passive multi-ended assemblies. They own no connector or
    /// mate key; binary mate keys keep exactly two equal-profile ends.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cable_assemblies: Vec<crate::cable_assembly::CableAssemblyDef>,
    /// Exact immutable two-ended cable position maps keyed by authored cable identity.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub binary_cable_position_maps: crate::binary_cable_map::BinaryCablePositionMaps,
    /// Rack components
    pub racks: Vec<RackDef>,
    /// Passive cooling and power equipment; never network endpoints.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rack_equipment: Vec<crate::RackEquipmentDef>,
    /// Patch panels
    pub panels: Vec<PatchPanelDef>,
    /// Transceiver metadata (for BOM/materialization)
    #[serde(default)]
    pub transceivers: Vec<TransceiverDef>,
    /// Persisted structural provenance for switch-like devices that are not
    /// fabric tiers (currently GPU and NVSwitch nodes).
    ///
    /// This map is deliberately sparse. Consumers must fail closed when an
    /// undeclared switch has no matching authoritative entry.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub auxiliary_switch_kinds: std::collections::BTreeMap<String, NodeKind>,
    /// Logical topology-scope roles keyed by exact expanded hierarchy path
    /// (RT-ARCH-099). A typed Row listed here is a logical container, not a
    /// physical rack row; see `crate::topology_scope`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub topology_scopes:
        std::collections::BTreeMap<String, crate::topology_scope::TopologyScopeRole>,
    /// Exact authored dedicated leaf-row ordinals keyed by the expanded path
    /// of a physical typed Row (RT-ARCH-099/108). The value is the row's index
    /// in `placement.leaf_racks.rows`; see `crate::topology_scope`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub dedicated_leaf_row_ordinals: std::collections::BTreeMap<String, u32>,
    /// Exact ordered resolved switch-tier table (RT-ARCH-056). Empty means the
    /// producer supplied no typed tier identity; consumers that need tiers
    /// must then reject the fabric instead of parsing tier names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub switch_tiers: Vec<SwitchTierDef>,
    /// Facility geometry and imported physical context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facility: Option<FacilitySpec>,
    /// Cable pathway graph and tray/conduit constraints.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pathways: Vec<Pathway>,
    /// Power budget domains.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub power_domains: Vec<PowerDomainSpec>,
    /// Route policies used by route-aware materialization/validation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub route_policies: Vec<RoutePolicySpec>,
    /// Explicit fixed route obligations; computed status is never authored here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cable_route_assignments: Vec<crate::CableRouteAssignment>,
    /// Cable class catalog used to resolve cable mass and other physical properties.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub cable_classes: std::collections::BTreeMap<String, CableClassSpec>,
    /// Per-cable manufacturer or measured overrides.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cable_overrides: Vec<CableWeightOverrideSpec>,
    /// Per-trunk/bundle manufacturer or measured overrides.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trunk_overrides: Vec<TrunkWeightOverrideSpec>,
    /// Authoritative kinds for expanded hierarchy paths.
    ///
    /// This runtime-only index preserves `StructuralSpec` node types for
    /// mate-key scope shaping. It is intentionally not serialized into the
    /// materialized fabric payload.
    #[serde(skip)]
    pub hierarchy_node_kinds: std::collections::BTreeMap<String, NodeKind>,
    /// Explicit expanded hierarchy relations retained through persistence.
    ///
    /// These rows are the authoritative parent/local-identity projection for
    /// mate-key evaluation, materialized ownership, and GraphIR lowering.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub graph_hierarchy: Vec<GraphHierarchyNodeDef>,
    /// Path to component lookup (runtime index, rebuilt on load)
    #[serde(skip)]
    pub components: FxHashMap<String, ComponentRef>,
}

/// Reference to a component by path.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ComponentRef {
    Group(usize),
    Switch(usize),
    Compute(usize),
    Port(usize, usize), // (component_idx, port_idx)
}

/// Definition of a group/pod.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroupDef {
    /// Name/path of the group
    pub name: String,
    /// Switches in this group
    pub switches: Vec<SwitchDef>,
    /// Compute nodes in this group
    pub computes: Vec<ComputeDef>,
}

/// Definition of a switch.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwitchDef {
    /// Name/path of the switch
    pub name: String,
    /// Full path including parent
    pub path: String,
    /// Tier (leaf, spine, core)
    pub tier: String,
    /// Number of ports
    pub num_ports: u32,
    /// Exact populated logical-port prefix within the full `num_ports`
    /// capacity. `None` means the full capacity is populated, preserving the
    /// meaning of legacy FabricDef payloads that predate this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub populated_ports: Option<u32>,
    /// Port definitions
    pub ports: Vec<PortDef>,
    /// Physical location
    pub location: Option<LocationDef>,
    /// 3D position from hierarchy expansion (meters)
    #[serde(default)]
    pub position_3d: Option<PositionDef>,
    /// Optional BOM part spec
    pub part: Option<PartSpec>,
    /// Visual height in rack units (1U = 44.45mm). Used by viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_u: Option<u32>,
}

impl Default for SwitchDef {
    fn default() -> Self {
        Self {
            name: String::new(),
            path: String::new(),
            tier: String::new(),
            num_ports: 0,
            populated_ports: None,
            ports: Vec::new(),
            location: None,
            position_3d: None,
            part: None,
            height_u: None,
        }
    }
}

/// Definition of a compute node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComputeDef {
    /// Name/path of the compute node
    pub name: String,
    /// Full path including parent
    pub path: String,
    /// Number of NICs
    pub num_nics: u32,
    /// Port definitions (one per NIC)
    pub ports: Vec<PortDef>,
    /// Number of NVLink ports
    #[serde(default)]
    pub num_nvlink_ports: u32,
    /// NVLink port definitions
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nvlink_ports: Vec<PortDef>,
    /// Physical location
    pub location: Option<LocationDef>,
    /// 3D position from hierarchy expansion (meters)
    #[serde(default)]
    pub position_3d: Option<PositionDef>,
    /// Optional BOM part spec
    pub part: Option<PartSpec>,
    /// Visual height in rack units (1U = 44.45mm). Used by viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_u: Option<u32>,
}

impl Default for ComputeDef {
    fn default() -> Self {
        Self {
            name: String::new(),
            path: String::new(),
            num_nics: 1,
            ports: Vec::new(),
            num_nvlink_ports: 0,
            nvlink_ports: Vec::new(),
            location: None,
            position_3d: None,
            part: None,
            height_u: None,
        }
    }
}

/// Definition of a port.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortDef {
    /// Port index
    pub index: u32,
    /// Full path
    pub path: String,
    /// Direction hint (up, down, fabric)
    pub direction: PortDirection,
}

/// Rack definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RackDef {
    /// Rack identifier
    pub id: String,
    /// Optional row identifier
    pub row: Option<String>,
    /// Optional position within the row
    pub position: Option<u32>,
    /// 3D position from hierarchy expansion (meters)
    #[serde(default)]
    pub position_3d: Option<PositionDef>,
    /// Rack type / standard
    pub rack_type: String,
    /// Structural rack template that created this instance.
    ///
    /// This sparse provenance resolves the template's explicit elevation
    /// association without repeating full elevation data on every rack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// Optional BOM part spec
    pub part: Option<PartSpec>,
    /// Authored outer rack dimensions (RT-ARCH-754), present only when width,
    /// depth and height are all known hardware facts. No orientation is
    /// implied: reach treats the rack position as a point inside this box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envelope_mm: Option<RackEnvelopeMm>,
    /// The turn of the rack about the vertical axis, counter-clockwise seen from above, in
    /// whole micro-degrees in `[0, 360_000_000)` (RT-ARCH-814 step 4b.3c): the sum of the
    /// rotations of the placement frames it sits in. Absent when the rack is not turned or has no
    /// authored frame. `envelope_mm` stays the rack's own width, depth and height (width across
    /// the front, depth front to back), and `rack_face_geometry` holds the facing already turned
    /// into world directions; this is what a viewer needs to draw the rack as turned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_udeg: Option<i64>,
    /// The orientation of a rack that a placement frame turned in three dimensions
    /// (`RT_ORIENTATION_AXES`, RT-ARCH-820 stage a): the nine entries of its 3 x 3 rotation
    /// matrix, row-major, as decimal strings of Q60 fixed-point numbers (the value times 2^60).
    /// The columns are the images of the rack's own `x`, `y` and `z`. Absent when the orientation
    /// is a yaw (then `rotation_udeg` holds the turn, if any) or the rack has no authored frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientation: Option<[String; 9]>,
}

/// Authored outer dimensions of one rack in whole millimeters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RackEnvelopeMm {
    pub width_mm: std::num::NonZeroU64,
    pub depth_mm: std::num::NonZeroU64,
    pub height_mm: std::num::NonZeroU64,
}

/// Patch panel definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatchPanelDef {
    /// Authored partial row layout; does not establish full enclosure geometry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_layout: Option<crate::PanelRowLayout>,
    /// Exact authored terminal paths; both faces must be supplied together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front_ports: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back_ports: Option<Vec<String>>,
    /// Resolved envelope and connector rows, populated during expansion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<crate::PanelGeometry>,
    /// Panel identifier
    pub id: String,
    /// Parent rack identifier
    pub rack_id: String,
    /// Number of positions/ports
    pub positions: u32,
    /// Connector type (e.g., LcDuplex, Mpo8, Mpo12)
    pub connector_type: String,
    /// Panel type string (e.g., "LC 1U 96F")
    pub panel_type: String,
    /// Optional label prefix
    pub label: Option<String>,
    /// 3D position from hierarchy expansion (meters)
    #[serde(default)]
    pub position_3d: Option<PositionDef>,
    /// Physical height in rack units.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_u: Option<u32>,
    /// The tray that holds this module and its position there; a module has no height of its
    /// own, so exactly one of `height_u` and `tray` is present once the panel is materialized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tray: Option<crate::TrayPosition>,
    /// Optional BOM part spec for chassis
    pub part: Option<PartSpec>,
    /// Optional BOM parts for modules/cassettes
    pub modules: Vec<PartSpec>,
    /// Optional BOM parts for accessories
    pub accessories: Vec<PartSpec>,
    /// Panel template name for wiring identity preservation
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// Wiring pattern (straight_through, reverse, breakout, shuffle, lane_shuffle)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wiring: Option<WiringPattern>,
    /// Connector type on the front side, for breakout panels and for
    /// lane-grouped conversion panels whose sides differ (if different from
    /// connector_type)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front_connector: Option<String>,
    /// Connector type on the back side, for breakout panels and for
    /// lane-grouped conversion panels whose sides differ
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back_connector: Option<String>,
    /// For breakout panels: number of positions on the back (may differ from front positions)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back_positions: Option<u32>,
}

impl PatchPanelDef {
    /// Reject malformed authored identities instead of falling back to generated names.
    pub fn validate_authored_ports(&self) -> std::result::Result<(), String> {
        crate::schema::validate_scheduled_panel_connectors(
            &self.id,
            self.wiring.as_ref(),
            &self.connector_type,
            self.front_connector.as_deref(),
            self.back_connector.as_deref(),
        )?;
        if let Some(wiring) = self.wiring.as_ref().filter(|w| w.schedule().is_some()) {
            wiring
                .validate(self.positions, self.effective_back_positions())
                .map_err(|error| format!("panel '{}': {error}", self.id))?;
        }
        if let Some(layout) = self.row_layout {
            layout.validate(
                self.positions,
                self.effective_back_positions(),
                self.height_u,
            )?;
        }
        match (&self.front_ports, &self.back_ports) {
            (None, None) => Ok(()),
            (Some(front), Some(back))
                if self.positions > 0
                    && front.len() == self.positions as usize
                    && back.len() == self.effective_back_positions() as usize =>
            {
                let mut seen = std::collections::BTreeSet::new();
                if front
                    .iter()
                    .chain(back)
                    .any(|p| p.trim().is_empty() || !seen.insert(p))
                {
                    Err(format!(
                        "panel '{}' authored ports must be nonempty and unique",
                        self.id
                    ))
                } else {
                    Ok(())
                }
            }
            _ => Err(format!(
                "panel '{}' authored port lists must match both face capacities",
                self.id
            )),
        }
    }
    /// Effective connector type for every declared front-side position.
    ///
    /// `connector_type` is the schema's uniform fallback for panels that do
    /// not need an explicit side override.
    pub fn effective_front_connector_type(&self) -> &str {
        self.front_connector
            .as_deref()
            .unwrap_or(self.connector_type.as_str())
    }

    /// Effective connector type for every declared back-side position.
    ///
    /// `connector_type` is the schema's uniform fallback for panels that do
    /// not need an explicit side override.
    pub fn effective_back_connector_type(&self) -> &str {
        self.back_connector
            .as_deref()
            .unwrap_or(self.connector_type.as_str())
    }

    /// Exact declared back-side position count.
    ///
    /// Symmetric panels inherit the front count; breakout panels author an
    /// explicit back-side count.
    pub fn effective_back_positions(&self) -> u32 {
        self.back_positions.unwrap_or(self.positions)
    }

    /// Exact connector profile of one front position.
    ///
    /// Ordered schedules own per-position profiles; scalar panels use their
    /// uniform effective side type. Out-of-range positions have none.
    pub fn front_connector_type_at(&self, position: u32) -> Option<&str> {
        if position >= self.positions {
            return None;
        }
        match self
            .wiring
            .as_ref()
            .and_then(crate::schema::WiringPattern::schedule)
        {
            Some(segments) => segments
                .get(usize::try_from(position).ok()?)
                .map(|segment| segment.front_connector.as_str()),
            None => Some(self.effective_front_connector_type()),
        }
    }

    /// Exact connector profile of one back position.
    pub fn back_connector_type_at(&self, position: u32) -> Option<&str> {
        if position >= self.effective_back_positions() {
            return None;
        }
        match self
            .wiring
            .as_ref()
            .and_then(crate::schema::WiringPattern::schedule)
        {
            Some(segments) => crate::schema::schedule_segment_for_back(segments, position)
                .map(|segment| segment.back_connector.as_str()),
            None => Some(self.effective_back_connector_type()),
        }
    }

    /// Declared profile of every position on one side, in position order.
    fn side_connector_types(&self, front: bool) -> Vec<Option<&str>> {
        if front {
            (0..self.positions)
                .map(|p| self.front_connector_type_at(p))
                .collect()
        } else {
            (0..self.effective_back_positions())
                .map(|p| self.back_connector_type_at(p))
                .collect()
        }
    }

    /// Distinct declared profiles of each side `(front, back)`, in position order.
    pub fn declared_connector_profiles(&self) -> (Vec<&str>, Vec<&str>) {
        if self.wiring.as_ref().and_then(|w| w.schedule()).is_none() {
            return (
                vec![self.effective_front_connector_type()],
                vec![self.effective_back_connector_type()],
            );
        }
        fn distinct(types: Vec<Option<&str>>) -> Vec<&str> {
            let mut profiles: Vec<&str> = Vec::new();
            for profile in types.into_iter().flatten() {
                if !profiles.contains(&profile) {
                    profiles.push(profile);
                }
            }
            profiles
        }
        (
            distinct(self.side_connector_types(true)),
            distinct(self.side_connector_types(false)),
        )
    }

    /// Exact catalog-relative active pairs `(front, back)` summed over every
    /// declared position. `Err` names a profile missing from the catalog.
    pub fn catalog_side_active_pairs(
        &self,
        catalog: &std::collections::BTreeMap<String, crate::breakout::ConnectorSpec>,
    ) -> std::result::Result<(u64, u64), String> {
        let side = |front: bool| -> std::result::Result<u64, String> {
            let mut total = 0_u64;
            for (position, profile) in self.side_connector_types(front).into_iter().enumerate() {
                let profile = profile.ok_or_else(|| {
                    format!(
                        "panel '{}' position {position} has no declared connector",
                        self.id
                    )
                })?;
                let pairs = catalog
                    .get(profile)
                    .ok_or_else(|| profile.to_owned())?
                    .active_pairs
                    .len();
                total = total
                    .checked_add(u64::try_from(pairs).map_err(|_| profile.to_owned())?)
                    .ok_or_else(|| format!("panel '{}' active-pair capacity overflows", self.id))?;
            }
            Ok(total)
        };
        Ok((side(true)?, side(false)?))
    }
}

/// 3D position in meters.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct PositionDef {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl PositionDef {
    /// Exact finite coordinate key for a placed physical object.
    ///
    /// Signed zero has one numeric position. Other finite coordinates retain
    /// their IEEE bits, so this does not infer overlap from a tolerance or
    /// decimal rounding policy that the source did not author.
    pub fn exact_finite_key(&self) -> Option<(u64, u64, u64)> {
        fn coordinate_bits(value: f64) -> Option<u64> {
            if !value.is_finite() {
                return None;
            }
            Some(if value == 0.0 { 0 } else { value.to_bits() })
        }

        Some((
            coordinate_bits(self.x)?,
            coordinate_bits(self.y)?,
            coordinate_bits(self.z)?,
        ))
    }
}

/// Definition of a fiber connector (ordered strand endpoints).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectorDef {
    /// Stable authored physical cable identity, shared by exactly one mated pair.
    /// When absent, materialization assigns a deterministic display identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authored_cable_id: Option<String>,
    /// Connector identifier
    pub id: crate::connector_id::ConnectorId,
    /// Connector type (e.g., Mpo12, LcDuplex)
    pub connector_type: String,
    /// Optional bound port path (vertex path)
    pub bind_port: Option<String>,
    /// Optional physical parent path/id in the hierarchy.
    ///
    /// For breakout optics this is the transceiver cage id; `bind_port` remains
    /// the graph endpoint while `parent` records where the connector physically
    /// sits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Ordered connector index within `parent`, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_index: Option<u32>,
    /// Optional 3D position for length inference (meters)
    pub position: Option<PositionDef>,
    /// Optional mate key for pairing connectors into a cable
    pub mate_key: Option<String>,
    /// Optional bundle name to assign the resulting cable
    pub bundle_name: Option<String>,
    /// Optional connector label
    pub label: Option<String>,
    /// Optional per-position label template (supports {pos}, {id}, {label})
    pub label_positions: Option<String>,
    /// Optional explicit cable length override (meters)
    pub length_m: Option<f64>,
    /// Optional BOM part spec for the cable
    pub part: Option<PartSpec>,
    /// Exact cable medium for a mated cable endpoint.
    ///
    /// Unmated connectors are structural enumeration and carry no cable medium.
    /// Any consumer that turns a connector into a cable must require this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub medium: Option<CableMedium>,
}

/// BOM part specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Allocative)]
pub struct PartSpec {
    pub manufacturer: String,
    pub part_number: String,
    pub sku: Option<String>,
    pub vendor: Option<String>,
    pub model: Option<String>,
    pub description: Option<String>,
    pub uom: String,
    pub qty: u32,
    pub tags: Vec<String>,
    pub unit_price: Option<f64>,
    pub currency: Option<String>,
}

impl PartSpec {
    pub fn with_qty(&self, qty: u32) -> Self {
        let mut out = self.clone();
        out.qty = qty;
        out
    }
}

/// Cable medium (physical layer).
///
/// The medium never carries a protocol role: NVLink comes from declared
/// terminals ([`FabricDef::nvlink_port_paths`]). The legacy `CopperDac` and
/// `CopperNvlink` spellings do not exist:
///
/// ```compile_fail,E0599
/// let _ = fabric_model::CableMedium::CopperNvlink;
/// ```
///
/// ```compile_fail,E0599
/// let _ = fabric_model::CableMedium::CopperDac;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CableMedium {
    Fiber,
    Copper,
}

impl std::str::FromStr for CableMedium {
    type Err = String;
    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        match value {
            "fiber" => Ok(Self::Fiber),
            "copper" => Ok(Self::Copper),
            _ => Err(format!(
                "unknown cable medium '{value}'; expected fiber or copper"
            )),
        }
    }
}
impl std::fmt::Display for CableMedium {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Fiber => "fiber",
            Self::Copper => "copper",
        })
    }
}

/// TIA-568 cable polarity type.
///
/// Polarity defines how fiber positions at end A map to positions at end B.
/// This is a neutral authored/materialized fact; graph adapters convert it at
/// their integration boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PolarityType {
    /// TIA-568 Method A — straight-through: position 1→1, 2→2, ..., N→N.
    TypeA,
    /// TIA-568 Method B — reversed: position 1→N, 2→(N-1), ..., N→1.
    TypeB,
    /// TIA-568 Method C — pair-flip: 1→2, 2→1, 3→4, 4→3, ...
    TypeC,
}

/// Port direction hint.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PortDirection {
    /// Connects to higher tier
    Up,
    /// Connects to lower tier
    Down,
    /// Connects within same tier (fabric mesh)
    #[default]
    Fabric,
}

impl PortDirection {
    /// Parse from string.
    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "up" | "uplink" => Some(PortDirection::Up),
            "down" | "downlink" => Some(PortDirection::Down),
            "fabric" | "mesh" | "lateral" => Some(PortDirection::Fabric),
            _ => None,
        }
    }
}

/// A two-ended conductor of the internal topologies and what it ends on
/// ([`FabricDef::conductor_ends`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConductorEnds {
    /// The conductor's component path.
    pub conductor: String,
    /// The path of the component that carries it (a board), when it has one.
    pub parent: Option<String>,
    /// `(part path, terminal)` at each end.
    pub ends: [(String, String); 2],
}

/// Definition of a connection (fiber link).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectionDef {
    /// Source port path
    pub src_path: String,
    /// Destination port path
    pub dst_path: String,
    /// Ordered physical positions, numbered from zero.
    pub positions: u16,
    /// Exact cable length (RT-ARCH-797), persisted as whole nanometers.
    /// `None` only when [`Self::length_unknown`] gives the authored reason
    /// the length is not known (RT-ARCH-794); never a placeholder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_nm: Option<crate::length::Length>,
    /// Why the length is explicitly unknown, as authored. Present exactly
    /// when `length_nm` is absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_unknown: Option<String>,
    /// Cable name/ID (optional, auto-generated if not specified)
    pub cable_name: Option<String>,
    /// Exact public physical cable segments that realize this logical connection.
    ///
    /// Direct connections contain one ID; routed connections may contain patch
    /// and trunk segment IDs. GraphIR persists every relation explicitly so a
    /// cut never depends on ID prefixes, ordering, or a representative segment.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segment_cable_ids: Vec<String>,
    /// Bundle name this cable belongs to (optional)
    pub bundle_name: Option<String>,
    /// Cable medium: fiber or copper. Protocol role such as NVLink comes from
    /// declared terminals, never the medium.
    pub medium: CableMedium,
    /// Breakout group identity key (optional).
    /// Used for lane-level transceiver fan-out so each breakout group
    /// connection is uniquely identifiable.
    #[serde(default)]
    pub mate_key: Option<String>,
    /// Cable polarity type (TIA-568 Method A/B/C).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polarity: Option<PolarityType>,
}

impl ConnectionDef {
    fn length_presence_error(&self) -> Option<&'static str> {
        match (self.length_nm.is_some(), self.length_unknown.is_some()) {
            (true, false) | (false, true) => None,
            (true, true) => Some("both a length and an unknown-length reason"),
            (false, false) => Some("neither a length nor an unknown-length reason"),
        }
    }

    fn length_value_error(&self) -> Option<&'static str> {
        if self.length_nm == Some(crate::length::Length::ZERO) {
            Some("a zero length")
        } else if self
            .length_unknown
            .as_deref()
            .is_some_and(|reason| reason.trim().is_empty())
        {
            Some("an unknown length without a reason")
        } else {
            None
        }
    }

    /// Validate the exact length or authored reason of a single saved route.
    pub fn validate_length(&self) -> Result<(), String> {
        match self
            .length_presence_error()
            .or_else(|| self.length_value_error())
        {
            Some(reason) => Err(format!(
                "connection {} has {reason}",
                self.canonical_cable_identity()
            )),
            None => Ok(()),
        }
    }

    /// Exact canonical identity used by GraphIR for this physical cable.
    ///
    /// Authored cable names remain authoritative. An unnamed connection is
    /// identified from its unordered exact endpoint identities plus its exact
    /// breakout mate key. Length prefixes make the representation injective;
    /// insertion order and dense counters never participate.
    /// The path that orders the faults of a connection's length: its cable's path (the first
    /// segment of the connection), else its source end.
    pub fn fault_order_key(&self) -> &str {
        self.segment_cable_ids
            .first()
            .map_or(self.src_path.as_str(), String::as_str)
    }

    pub fn canonical_cable_identity(&self) -> String {
        if let Some(name) = &self.cable_name {
            return name.clone();
        }

        canonical_unnamed_cable_identity(&self.src_path, &self.dst_path, self.mate_key.as_deref())
    }
}

/// Unnamed-cable identity domain.
pub const AUTO_CABLE_IDENTITY: &str = "computwin.auto-cable.v1";

/// Canonical identity for an unnamed logical connection.
pub fn canonical_unnamed_cable_identity(
    src_path: &str,
    dst_path: &str,
    mate_key: Option<&str>,
) -> String {
    let (left, right) = if src_path <= dst_path {
        (src_path, dst_path)
    } else {
        (dst_path, src_path)
    };
    let mate_key = mate_key.unwrap_or("");
    format!(
        "{AUTO_CABLE_IDENTITY}|{}:{}|{}:{}|{}:{}",
        left.len(),
        left,
        right.len(),
        right,
        mate_key.len(),
        mate_key
    )
}

/// Definition of a bundle (abstract cable grouping).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleDef {
    /// Name/path of the bundle
    pub name: String,
    /// Type of bundle
    pub bundle_type: BundleTypeDef,
    /// Description
    pub description: Option<String>,
    /// Physical location
    pub location: Option<String>,
}

/// Type of bundle.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub enum BundleTypeDef {
    /// Physical conduit
    #[default]
    Conduit,
    /// Cable tray section
    CableTray,
    /// Pathway between locations
    Pathway,
    /// Logical grouping
    Logical,
    /// Redundancy group
    RedundancyGroup,
}

impl BundleTypeDef {
    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "conduit" => Some(Self::Conduit),
            "tray" | "cable_tray" | "cabletray" => Some(Self::CableTray),
            "pathway" | "path" => Some(Self::Pathway),
            "logical" | "group" => Some(Self::Logical),
            "redundancy" | "redundancy_group" => Some(Self::RedundancyGroup),
            _ => None,
        }
    }
}

/// Physical location definition.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LocationDef {
    pub building: u8,
    pub room: u8,
    pub row: u16,
    pub rack: u16,
    pub slot: u8,
}

impl Serialize for FabricDef {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        FabricDef::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for FabricDef {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let fabric = FabricDef::deserialize(deserializer)?;
        fabric
            .validate_length_presence()
            .map_err(serde::de::Error::custom)?;
        fabric
            .checked_connector_catalog()
            .map_err(serde::de::Error::custom)?;
        fabric
            .validate_conductor_facts()
            .map_err(serde::de::Error::custom)?;
        Ok(fabric)
    }
}

impl FabricDef {
    /// The port path of `device_path` whose vendor faceplate label is exactly `label`
    /// (RT-ARCH-813), for a cut-sheet import. A device with no numbering, or a label it does
    /// not carry, is an error; nothing is inferred from the label's shape.
    pub fn resolve_faceplate_label(
        &self,
        device_path: &str,
        label: &str,
    ) -> Result<String, crate::faceplate_numbering::FaceplateLabelError> {
        crate::faceplate_numbering::resolve_faceplate_label(
            &self.port_faceplate_labels,
            device_path,
            label,
        )
    }

    /// The power network and the conductor ends a check reads are consistent: every terminal a
    /// record names exists, and the ends are in order without repeats.
    pub fn validate_conductor_facts(&self) -> Result<(), String> {
        self.power_network.validate()?;
        if self.end_faces.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err("end faces must be sorted without repeats".into());
        }
        Ok(())
    }

    /// The design's checked connector catalog: the built-in catalog extended by the connectors
    /// the design authored (RT-ARCH-740). The authored entries are stored sorted by id.
    pub fn checked_connector_catalog(
        &self,
    ) -> Result<crate::connector_geometry::CheckedConnectorCatalog, String> {
        if self
            .authored_connectors
            .windows(2)
            .any(|pair| pair[0].id >= pair[1].id)
        {
            return Err("authored connectors must be sorted by id without repeats".into());
        }
        crate::authored_connectors::design_connector_catalog(&self.authored_connectors)
            .map_err(|error| format!("connector catalog: {error}"))
    }

    /// The profiles of [`Self::checked_connector_catalog`].
    pub fn connector_profiles(
        &self,
    ) -> anyhow::Result<std::collections::BTreeMap<String, crate::breakout::ConnectorSpec>> {
        Ok(self
            .checked_connector_catalog()
            .map_err(anyhow::Error::msg)?
            .into_profiles())
    }

    /// The internal links that carry a length, exact or explicitly unknown, by component path
    /// (RT-ARCH-799). The length is the same construct as a cable's: `length_nm`, or
    /// `length_unknown` with its authored reason.
    pub fn internal_link_lengths(
        &self,
    ) -> impl Iterator<Item = (String, &crate::internal_topology::TopologyComponent)> + '_ {
        self.internal_topology
            .iter()
            .flat_map(|view| &view.instances)
            .flat_map(|instance| {
                instance
                    .topology
                    .components
                    .iter()
                    .filter(|component| {
                        component.length_nm.is_some() || component.length_unknown.is_some()
                    })
                    .map(|component| {
                        (
                            crate::internal_graph::component_path(
                                &instance.owner_path,
                                &component.id,
                            ),
                            component,
                        )
                    })
            })
    }

    /// Every conductor (an internal link or a bus) of the internal topologies by component path,
    /// whether or not it states a length (RT-ARCH-799). A trace reports each as one hop.
    pub fn internal_conductors(
        &self,
    ) -> impl Iterator<Item = (String, &crate::internal_topology::TopologyComponent)> + '_ {
        self.internal_topology
            .iter()
            .flat_map(|view| &view.instances)
            .flat_map(|instance| {
                instance
                    .topology
                    .components
                    .iter()
                    .filter(|component| component.is_conductor())
                    .map(|component| {
                        (
                            crate::internal_graph::component_path(
                                &instance.owner_path,
                                &component.id,
                            ),
                            component,
                        )
                    })
            })
    }

    /// Each two-ended conductor of the internal topologies (a board trace) with the part terminal
    /// at either end. The `parent` is the conductor's parent component (the board). A conductor with another number of ends, or an end
    /// that names no terminal, is left out. The as-built comparison of a routed board reads the
    /// links the design requires from here (RT-ARCH-799).
    pub fn conductor_ends(&self) -> Vec<ConductorEnds> {
        self.internal_topology
            .iter()
            .flat_map(|view| &view.instances)
            .flat_map(crate::internal_topology::InternalTopologyInstance::conductor_ends)
            .collect()
    }

    /// The port paths (`<part path>/<terminal>`) at the ends of every two-ended conductor: a
    /// terminal a trace or a bus joins is in a connection as one a cable joins is (RT-ARCH-992).
    pub fn conductor_port_paths(&self) -> std::collections::BTreeSet<String> {
        self.conductor_ends()
            .into_iter()
            .flat_map(|conductor| conductor.ends)
            .map(|(part, terminal)| format!("{part}/{terminal}"))
            .collect()
    }

    /// RT-ARCH-794: every connection has exactly one of a positive length or
    /// a non-empty unknown reason.
    pub fn validate_cable_lengths(&self) -> Result<(), String> {
        self.validate_length_presence()?;
        // An internal link's length is the same construct (RT-ARCH-799): positive, or unknown
        // with a reason.
        for (path, link) in self.internal_link_lengths() {
            if link.length_nm == Some(crate::length::Length::ZERO) {
                return Err(format!("internal link {path} has a zero length"));
            }
            if link
                .length_unknown
                .as_deref()
                .is_some_and(|reason| reason.trim().is_empty())
            {
                return Err(format!(
                    "internal link {path} has an unknown length without a reason"
                ));
            }
        }
        // The failing connection reported is the least by natural path order of its cable,
        // whatever the list order.
        let mut first: Option<(&str, String)> = None;
        for connection in &self.connections {
            let Some(reason) = connection.length_value_error() else {
                continue;
            };
            let words = format!(
                "connection {} has {reason}",
                connection.canonical_cable_identity()
            );
            let key = connection.fault_order_key();
            if first
                .as_ref()
                .is_none_or(|(least, _)| crate::path_order::compare_paths(key, least).is_lt())
            {
                first = Some((key, words));
            }
        }
        first.map_or(Ok(()), |(_, words)| Err(words))
    }

    /// The structural part of [`Self::validate_cable_lengths`], checked on
    /// every read: each connection has exactly one of `length_nm` and
    /// `length_unknown`.
    fn validate_length_presence(&self) -> Result<(), String> {
        for (path, link) in self.internal_link_lengths() {
            if link.length_nm.is_some() && link.length_unknown.is_some() {
                return Err(format!(
                    "internal link {path} has both a length and an unknown-length reason"
                ));
            }
            if !matches!(
                link.kind,
                crate::internal_topology::ComponentKind::InternalLink
                    | crate::internal_topology::ComponentKind::SharedBus
            ) {
                return Err(format!("{path} carries a length but is no internal link"));
            }
        }
        // The failing connection reported is the least by natural path order of its cable.
        let mut first: Option<(&str, String)> = None;
        for connection in &self.connections {
            let Some(reason) = connection.length_presence_error() else {
                continue;
            };
            let words = format!(
                "connection {} has {reason}",
                connection.canonical_cable_identity()
            );
            let key = connection.fault_order_key();
            if first
                .as_ref()
                .is_none_or(|(least, _)| crate::path_order::compare_paths(key, least).is_lt())
            {
                first = Some((key, words));
            }
        }
        first.map_or(Ok(()), |(_, words)| Err(words))
    }

    /// Protocol role comes from declared endpoint banks, never the cable substance.
    ///
    /// A link has the NVLink role when both endpoints are in this set. Guards
    /// that reject physical rows on NVLink terminals test either endpoint.
    pub fn nvlink_port_paths(&self) -> std::collections::HashSet<&str> {
        self.nvlink_port_path_iter().collect()
    }

    /// Declared NVLink terminals without collecting them: every compute
    /// `nvlink_ports` entry plus every port of an NVSwitch or GPU auxiliary
    /// switch, groups included. Callers that only need the terminals among a
    /// few endpoints can filter this instead of hashing the whole design.
    pub fn nvlink_port_path_iter(&self) -> impl Iterator<Item = &str> + '_ {
        self.computes
            .iter()
            .chain(self.groups.iter().flat_map(|g| &g.computes))
            .flat_map(|c| c.nvlink_ports.iter().map(|p| p.path.as_str()))
            .chain(
                self.switches
                    .iter()
                    .chain(self.groups.iter().flat_map(|g| &g.switches))
                    .filter(|s| {
                        matches!(
                            self.auxiliary_switch_kinds.get(&s.path),
                            Some(NodeKind::NvSwitch | NodeKind::Gpu)
                        )
                    })
                    .flat_map(|s| s.ports.iter().map(|p| p.path.as_str())),
            )
    }

    /// Whether the design declares an external network: any switch, panel,
    /// cable, connector or bundle. There is no validation scope to select;
    /// the checks that need a network (every NIC cabled, cabling not empty)
    /// apply exactly when this is true, and a design without one has nothing
    /// for them to check.
    pub fn declares_external_network(&self) -> bool {
        !self.switches.is_empty()
            || self.groups.iter().any(|group| !group.switches.is_empty())
            || !self.panels.is_empty()
            || !self.connections.is_empty()
            || !self.connectors.is_empty()
            || !self.bundles.is_empty()
            || self.graph_hierarchy.iter().any(|node| {
                matches!(
                    node.kind,
                    NodeKind::Switch | NodeKind::PatchPanel | NodeKind::PanelFrame
                )
            })
    }

    /// Every compute NIC port path, in declaration order.
    pub fn nic_port_paths(&self) -> impl Iterator<Item = &str> {
        self.computes
            .iter()
            .chain(self.groups.iter().flat_map(|group| &group.computes))
            .flat_map(|compute| &compute.ports)
            .map(|port| port.path.as_str())
    }

    /// The terminals a reachability domain can name: computer NICs, cabled switch ports,
    /// and cable or link ends in an internal topology. Each is a graph vertex (RT-ARCH-799).
    pub fn reachability_terminal_paths(
        &self,
    ) -> Result<std::collections::BTreeSet<String>, String> {
        let mut paths: std::collections::BTreeSet<String> =
            self.nic_port_paths().map(str::to_string).collect();
        paths.extend(self.other_reachability_terminals()?);
        Ok(paths)
    }

    fn other_reachability_terminals(&self) -> Result<Vec<String>, String> {
        let mut paths = self.internal_terminal_paths()?;
        // Logical links join existing device ports. They do not create private
        // internal vertices or add unlinked capacity to mandatory NIC coverage.
        if let Some(topology) = &self.internal_topology {
            for link in topology.logical_links.iter() {
                paths.push(link.from_port.as_cow().into_owned());
                paths.push(link.to_port.as_cow().into_owned());
            }
        }
        let attached: std::collections::HashSet<_> = self
            .connections
            .iter()
            .filter(|link| link.positions != 0)
            .flat_map(|link| [link.src_path.as_str(), link.dst_path.as_str()])
            .collect();
        paths.extend(
            self.switches
                .iter()
                .chain(self.groups.iter().flat_map(|group| &group.switches))
                .flat_map(|switch| &switch.ports)
                .filter(|port| attached.contains(port.path.as_str()))
                .map(|port| port.path.clone()),
        );
        Ok(paths)
    }

    /// The terminal vertices an internal topology adds to the graph.
    fn internal_terminal_paths(&self) -> Result<Vec<String>, String> {
        Ok(self
            .internal_graph()?
            .vertices
            .into_iter()
            .filter(|vertex| !vertex.hub)
            .map(|vertex| vertex.path)
            .collect())
    }

    /// Validate exact domain membership independently of graph representation.
    ///
    /// A domain is a set of terminals of any part. Domains are disjoint, and every logical
    /// network port (a computer NIC) is in one; a terminal with no index is in a domain only if
    /// the design puts it there.
    pub fn validate_required_reachability_domains(&self) -> Result<(), String> {
        if self.required_reachability_domains.is_empty() {
            return Ok(());
        }
        let nics: std::collections::BTreeSet<_> = self.nic_port_paths().collect();
        // Terminals of other parts, found only when a member is no NIC.
        let mut others: Option<std::collections::BTreeSet<String>> = None;
        let mut seen = std::collections::BTreeSet::new();
        // In natural path order of the domain's place, then its key (RT-ARCH-1037): the same
        // order the term track names its first failure in.
        let mut ordered: Vec<&String> = self.required_reachability_domains.keys().collect();
        ordered.sort_by(|a, b| domain_key_order(a, b));
        for scope in ordered {
            let members = &self.required_reachability_domains[scope];
            if scope.is_empty() || members.is_empty() {
                return Err(
                    "explicit reachability domain requires a name and at least one terminal".into(),
                );
            }
            for terminal in members {
                let known = nics.contains(terminal.as_str()) || {
                    if others.is_none() {
                        others = Some(self.other_reachability_terminals()?.into_iter().collect());
                    }
                    others.as_ref().is_some_and(|set| set.contains(terminal))
                };
                if !known || !seen.insert(terminal.as_str()) {
                    return Err(format!(
                        "invalid or overlapping reachability terminal {terminal} in {scope}"
                    ));
                }
            }
        }
        // The first missing NIC in natural path order, with the count.
        let mut missing: Vec<&str> = self
            .nic_port_paths()
            .filter(|nic| !seen.contains(nic))
            .collect();
        missing.sort_by(|a, b| crate::path_order::compare_paths(a, b));
        if let Some(first) = missing.first() {
            return Err(format!(
                "explicit reachability domains omit NIC terminals: {} NIC terminals are in no domain, the first is {first}",
                missing.len()
            ));
        }
        Ok(())
    }

    /// Create a new fabric definition.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Default::default()
        }
    }

    /// Add a rack to the fabric.
    pub fn add_rack(&mut self, rack: RackDef) {
        self.racks.push(rack);
    }

    /// Add a patch panel to the fabric.
    pub fn add_panel(&mut self, panel: PatchPanelDef) {
        self.panels.push(panel);
    }

    /// Add a group to the fabric.
    pub fn add_group(&mut self, name: impl Into<String>) -> usize {
        let idx = self.groups.len();
        let name = name.into();
        let group = GroupDef {
            name: name.clone(),
            ..Default::default()
        };
        self.groups.push(group);
        self.components.insert(name, ComponentRef::Group(idx));
        idx
    }

    /// Add a switch to the fabric (top-level).
    pub fn add_switch(&mut self, def: SwitchDef) -> usize {
        let idx = self.switches.len();
        self.components
            .insert(def.path.clone(), ComponentRef::Switch(idx));
        self.switches.push(def);
        idx
    }

    /// Add a compute node to the fabric (top-level).
    pub fn add_compute(&mut self, def: ComputeDef) -> usize {
        let idx = self.computes.len();
        self.components
            .insert(def.path.clone(), ComponentRef::Compute(idx));
        self.computes.push(def);
        idx
    }

    /// Add a connection.
    pub fn add_connection(&mut self, conn: ConnectionDef) {
        self.connections.push(conn);
    }

    /// Add a connector definition.
    pub fn add_connector(&mut self, conn: ConnectorDef) {
        self.connectors.push(conn);
    }

    /// Reserve capacity for connections and connectors to reduce reallocations.
    pub fn reserve_capacity(&mut self, connections: usize, connectors: usize) {
        self.connections.reserve(connections);
        self.connectors.reserve(connectors);
    }

    /// Merge only connections and connectors from another FabricDef.
    /// Exact ordinal of the resolved tier named `name`, by exact equality.
    pub fn switch_tier_ordinal(&self, name: &str) -> Option<u32> {
        self.switch_tiers
            .iter()
            .position(|tier| tier.name == name)
            .map(|ordinal| ordinal as u32)
    }

    /// Validate the switch-tier table against every fabric switch.
    ///
    /// A nonempty table must have unique, nonempty single-line names, bind
    /// every non-auxiliary switch exactly, and have at least one switch per
    /// tier. Auxiliary switches (`auxiliary_switch_kinds`) are not fabric tiers.
    pub fn validate_switch_tiers(&self) -> std::result::Result<(), String> {
        if self.switch_tiers.is_empty() {
            return Ok(());
        }
        let mut names = std::collections::BTreeSet::new();
        for tier in &self.switch_tiers {
            if tier.name.is_empty()
                || tier.name.contains(['\n', '\r'])
                || !names.insert(tier.name.as_str())
            {
                return Err(format!(
                    "switch tier name '{}' is empty, multi-line or duplicated",
                    tier.name
                ));
            }
        }
        let mut used = vec![false; self.switch_tiers.len()];
        for switch in self
            .switches
            .iter()
            .chain(self.groups.iter().flat_map(|group| group.switches.iter()))
            .filter(|switch| !self.auxiliary_switch_kinds.contains_key(&switch.path))
        {
            let ordinal = self.switch_tier_ordinal(&switch.tier).ok_or_else(|| {
                format!(
                    "switch '{}' tier '{}' is not in the resolved switch-tier table",
                    switch.path, switch.tier
                )
            })?;
            used[ordinal as usize] = true;
        }
        if let Some(ordinal) = used.iter().position(|used| !used) {
            return Err(format!(
                "resolved switch tier '{}' has no switch",
                self.switch_tiers[ordinal].name
            ));
        }
        Ok(())
    }

    /// Faster than `merge()` — skips device/rack/panel merging and component rebuild.
    /// Used by parallel connection resolution where only connectors/connections are generated.
    pub fn merge_connections(&mut self, other: FabricDef) {
        self.connections.extend(other.connections);
        self.connectors.extend(other.connectors);
        self.binary_cable_position_maps
            .extend(other.binary_cable_position_maps);
    }

    /// Merge another FabricDef into this one (used for parallel expansion).
    /// Appends all devices, connections, connectors, racks, panels, bundles, and transceivers.
    /// NOTE: Does NOT rebuild the components index — caller should call
    /// `rebuild_components()` after all merges are complete.
    pub fn merge(&mut self, other: FabricDef) {
        self.switches.extend(other.switches);
        self.computes.extend(other.computes);
        self.connections.extend(other.connections);
        self.connectors.extend(other.connectors);
        self.binary_cable_position_maps
            .extend(other.binary_cable_position_maps);
        self.racks.extend(other.racks);
        self.panels.extend(other.panels);
        self.bundles.extend(other.bundles);
        self.groups.extend(other.groups);
        self.transceivers.extend(other.transceivers);
        self.auxiliary_switch_kinds
            .extend(other.auxiliary_switch_kinds);
        self.topology_scopes.extend(other.topology_scopes);
        self.dedicated_leaf_row_ordinals
            .extend(other.dedicated_leaf_row_ordinals);
        self.rack_elevation_absences
            .extend(other.rack_elevation_absences);
        if self.switch_tiers.is_empty() {
            self.switch_tiers = other.switch_tiers;
        }
        self.cable_classes.extend(other.cable_classes);
        self.cable_overrides.extend(other.cable_overrides);
        self.trunk_overrides.extend(other.trunk_overrides);
        self.hierarchy_node_kinds.extend(other.hierarchy_node_kinds);
        self.graph_hierarchy.extend(other.graph_hierarchy);
    }

    /// Record an authoritative expanded hierarchy kind and persist the sparse
    /// role marker needed for non-fabric switch-like devices.
    pub fn record_hierarchy_node_kind(&mut self, path: String, kind: NodeKind) {
        if matches!(kind, NodeKind::Gpu | NodeKind::NvSwitch) {
            self.auxiliary_switch_kinds
                .insert(path.clone(), kind.clone());
        }
        self.hierarchy_node_kinds.insert(path, kind);
    }

    /// Record an expanded node and its explicit parent relation.
    ///
    /// Sibling and traversal ordinals are finalized after deterministic
    /// parallel subtree merging, so temporary rows use zero for both.
    pub fn record_graph_hierarchy_node(
        &mut self,
        local_id: String,
        path: String,
        parent_path: Option<String>,
        kind: NodeKind,
    ) {
        self.record_graph_hierarchy_node_with_logical_plane_ordinal(
            local_id,
            path,
            parent_path,
            kind,
            None,
        );
    }

    /// Record an expanded node with an optional exact logical-plane identity.
    ///
    /// The logical ordinal is valid only for typed Plane nodes. Validation is
    /// centralized during hierarchy finalization and arena construction.
    pub fn record_graph_hierarchy_node_with_logical_plane_ordinal(
        &mut self,
        local_id: String,
        path: String,
        parent_path: Option<String>,
        kind: NodeKind,
        logical_plane_ordinal: Option<u32>,
    ) {
        self.record_hierarchy_node_kind(path.clone(), kind.clone());
        self.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id,
            path,
            parent_path,
            kind,
            logical_plane_ordinal,
            sibling_order: 0,
            traversal_order: 0,
        });
    }

    /// Canonicalize explicit hierarchy rows after expansion/parallel merging.
    pub fn finalize_graph_hierarchy(&mut self) -> std::result::Result<(), String> {
        self.finalize_graph_hierarchy_with_boundary(None)
    }

    /// Canonicalize an isolated hierarchy subtree with one declared external parent.
    ///
    /// The boundary identity is opaque and matched exactly. Exactly one local
    /// root must name it as `parent_path`; every other parent must be present
    /// inside the subtree. Complete fabrics must use
    /// [`Self::finalize_graph_hierarchy`], which rejects every absent parent.
    pub fn finalize_graph_hierarchy_subtree(
        &mut self,
        external_parent_path: &str,
    ) -> std::result::Result<(), String> {
        if external_parent_path.is_empty() {
            return Err("isolated hierarchy subtree boundary parent must not be empty".into());
        }
        self.finalize_graph_hierarchy_with_boundary(Some(external_parent_path))
    }

    fn finalize_graph_hierarchy_with_boundary(
        &mut self,
        external_parent_path: Option<&str>,
    ) -> std::result::Result<(), String> {
        use std::collections::{HashMap, HashSet};

        let mut unique = Vec::<GraphHierarchyNodeDef>::new();
        let mut by_path = HashMap::<String, usize>::new();
        for node in std::mem::take(&mut self.graph_hierarchy) {
            node.validate_logical_plane_metadata()?;
            if let Some(&existing) = by_path.get(&node.path) {
                let previous = &unique[existing];
                if previous.local_id != node.local_id
                    || previous.parent_path != node.parent_path
                    || previous.kind != node.kind
                    || previous.logical_plane_ordinal != node.logical_plane_ordinal
                {
                    return Err(format!(
                        "expanded hierarchy node '{}' has contradictory parent/kind/logical-plane evidence",
                        node.path
                    ));
                }
                continue;
            }
            by_path.insert(node.path.clone(), unique.len());
            unique.push(node);
        }
        if unique.is_empty() {
            self.graph_hierarchy = unique;
            return match external_parent_path {
                Some(parent) => Err(format!(
                    "isolated hierarchy subtree has no exact root attached to boundary parent '{parent}'"
                )),
                None => Ok(()),
            };
        }
        if let Some(parent) = external_parent_path {
            if by_path.contains_key(parent) {
                return Err(format!(
                    "isolated hierarchy subtree boundary parent '{parent}' is present inside the subtree"
                ));
            }
        }

        let mut children = vec![Vec::<usize>::new(); unique.len()];
        let mut roots = Vec::new();
        let mut boundary_roots = 0usize;
        for (index, node) in unique.iter().enumerate() {
            match node.parent_path.as_ref() {
                Some(parent_path) => {
                    if let Some(parent) = by_path.get(parent_path).copied() {
                        children[parent].push(index);
                    } else if external_parent_path == Some(parent_path.as_str()) {
                        roots.push(index);
                        boundary_roots += 1;
                    } else {
                        return Err(format!(
                            "expanded hierarchy node '{}' references unknown explicit parent '{}'",
                            node.path, parent_path
                        ));
                    }
                }
                None => {
                    if let Some(parent) = external_parent_path {
                        return Err(format!(
                            "isolated hierarchy subtree node '{}' has no explicit parent; expected exact boundary parent '{parent}'",
                            node.path
                        ));
                    }
                    roots.push(index);
                }
            }
        }
        if let Some(parent) = external_parent_path {
            if boundary_roots != 1 {
                return Err(format!(
                    "isolated hierarchy subtree requires exactly one root attached to boundary parent '{parent}', found {boundary_roots}"
                ));
            }
        }
        if roots.is_empty() {
            return Err("expanded hierarchy has no explicit root".into());
        }

        for siblings in &children {
            for (order, &node) in siblings.iter().enumerate() {
                unique[node].sibling_order = u32::try_from(order).map_err(|_| {
                    "expanded hierarchy sibling population exceeds u32 cardinality".to_string()
                })?;
            }
        }
        for (order, &root) in roots.iter().enumerate() {
            unique[root].sibling_order = u32::try_from(order).map_err(|_| {
                "expanded hierarchy root population exceeds u32 cardinality".to_string()
            })?;
        }

        fn visit(
            node: usize,
            children: &[Vec<usize>],
            unique: &mut [GraphHierarchyNodeDef],
            visiting: &mut HashSet<usize>,
            visited: &mut HashSet<usize>,
            next: &mut u32,
        ) -> std::result::Result<(), String> {
            if visited.contains(&node) {
                return Ok(());
            }
            if !visiting.insert(node) {
                return Err(format!(
                    "expanded hierarchy contains a parent cycle at '{}'",
                    unique[node].path
                ));
            }
            unique[node].traversal_order = *next;
            *next = next.checked_add(1).ok_or_else(|| {
                "expanded hierarchy traversal exceeds u32 cardinality".to_string()
            })?;
            for &child in &children[node] {
                visit(child, children, unique, visiting, visited, next)?;
            }
            visiting.remove(&node);
            visited.insert(node);
            Ok(())
        }

        let mut visiting = HashSet::new();
        let mut visited = HashSet::new();
        let mut next = 0u32;
        for root in roots {
            visit(
                root,
                &children,
                &mut unique,
                &mut visiting,
                &mut visited,
                &mut next,
            )?;
        }
        if visited.len() != unique.len() {
            return Err(format!(
                "expanded hierarchy traversal reached {} of {} nodes",
                visited.len(),
                unique.len()
            ));
        }
        unique.sort_by_key(|node| node.traversal_order);
        self.graph_hierarchy = unique;
        Ok(())
    }

    /// Return the exact expanded hierarchy row for an opaque path identity.
    ///
    /// Duplicate or absent identities fail closed; callers never infer a row
    /// by parsing the display spelling of `path`.
    pub fn graph_hierarchy_node(
        &self,
        path: &str,
    ) -> std::result::Result<&GraphHierarchyNodeDef, String> {
        GraphHierarchyIndex::build(&self.graph_hierarchy)?.node(path)
    }

    /// Find an exact typed ancestor without interpreting path text.
    pub fn graph_hierarchy_ancestor(
        &self,
        path: &str,
        kind: NodeKind,
    ) -> std::result::Result<Option<&GraphHierarchyNodeDef>, String> {
        GraphHierarchyIndex::build(&self.graph_hierarchy)?.ancestor(path, kind)
    }

    /// Return exact typed descendants in persisted traversal order.
    pub fn graph_hierarchy_descendants(
        &self,
        path: &str,
        kind: Option<NodeKind>,
    ) -> std::result::Result<Vec<&GraphHierarchyNodeDef>, String> {
        GraphHierarchyIndex::build(&self.graph_hierarchy)?.descendants(path, kind)
    }

    /// Every exact device port inventory: switch ports and compute ports and
    /// NVLink ports, top-level and grouped, with the owning device path.
    pub fn exact_port_inventories(&self) -> impl Iterator<Item = (&str, &[PortDef])> {
        let top_switches = self
            .switches
            .iter()
            .map(|switch| (switch.path.as_str(), switch.ports.as_slice()));
        let top_computes = self.computes.iter().flat_map(|compute| {
            [
                (compute.path.as_str(), compute.ports.as_slice()),
                (compute.path.as_str(), compute.nvlink_ports.as_slice()),
            ]
        });
        let grouped = self.groups.iter().flat_map(|group| {
            let switches = group
                .switches
                .iter()
                .map(|switch| (switch.path.as_str(), switch.ports.as_slice()));
            let computes = group.computes.iter().flat_map(|compute| {
                [
                    (compute.path.as_str(), compute.ports.as_slice()),
                    (compute.path.as_str(), compute.nvlink_ports.as_slice()),
                ]
            });
            switches.chain(computes)
        });
        top_switches.chain(top_computes).chain(grouped)
    }

    /// Resolve an exact switch/compute port identity to its owning device.
    pub fn port_owner_path(&self, port_path: &str) -> std::result::Result<Option<&str>, String> {
        let mut owner: Option<&str> = None;
        for (device_path, ports) in self.exact_port_inventories() {
            if ports.iter().any(|port| port.path == port_path) {
                if let Some(previous) = owner.replace(device_path) {
                    return Err(format!(
                        "port identity '{port_path}' is owned by both '{previous}' and '{device_path}'"
                    ));
                }
            }
        }
        Ok(owner)
    }

    /// Iterate all switches (top-level only; internal topology templates removed).
    pub fn all_switches(&self) -> impl Iterator<Item = SwitchDef> + '_ {
        self.switches.iter().cloned()
    }

    /// Iterate all connections.
    pub fn all_connections(&self) -> impl Iterator<Item = ConnectionDef> + '_ {
        self.connections.iter().cloned()
    }

    /// Rebuild the `components` index from switches, computes, groups, and panels.
    /// Call this after deserializing a `FabricDef` to restore the runtime index.
    pub fn rebuild_components(&mut self) {
        self.components.clear();

        for (gi, group) in self.groups.iter().enumerate() {
            self.components
                .insert(group.name.clone(), ComponentRef::Group(gi));
        }

        for (si, sw) in self.switches.iter().enumerate() {
            self.components
                .insert(sw.path.clone(), ComponentRef::Switch(si));
        }

        for (ci, comp) in self.computes.iter().enumerate() {
            self.components
                .insert(comp.path.clone(), ComponentRef::Compute(ci));
        }
    }

    /// Count total vertices (ports).
    pub fn count_vertices(&self) -> u64 {
        let mut count = 0u64;

        for group in &self.groups {
            for sw in &group.switches {
                count += if sw.ports.is_empty() {
                    sw.num_ports as u64
                } else {
                    sw.ports.len() as u64
                };
            }
            for comp in &group.computes {
                count += comp.ports.len() as u64;
                count += comp.nvlink_ports.len() as u64;
            }
        }

        for sw in &self.switches {
            count += if sw.ports.is_empty() {
                sw.num_ports as u64
            } else {
                sw.ports.len() as u64
            };
        }

        for comp in &self.computes {
            count += comp.ports.len() as u64;
            count += comp.nvlink_ports.len() as u64;
        }

        count
    }

    /// Count total edges (physical positions).
    ///
    /// Connector-backed counting resolves each connector through the built-in
    /// catalog and walks mate groups in key order, so an unknown connector
    /// type is reported (first in key order) instead of counting zero.
    pub fn count_edges(&self) -> std::result::Result<u64, String> {
        // Count materialized connections
        let materialized: u64 = self.connections.iter().map(|c| c.positions as u64).sum();

        if materialized > 0 {
            return Ok(materialized);
        }

        // Fall back to connector-based counting
        let catalog = self.checked_connector_catalog()?.into_profiles();
        let mut total = 0u64;
        let mut mate_groups: std::collections::BTreeMap<&str, Vec<&ConnectorDef>> =
            std::collections::BTreeMap::new();
        for conn in &self.connectors {
            if let Some(key) = conn.mate_key.as_deref() {
                mate_groups.entry(key).or_default().push(conn);
            }
        }

        for group in mate_groups.values() {
            if group.len() != 2 {
                continue;
            }
            let capacity = |connector: &ConnectorDef| {
                crate::connector_geometry::connector_position_count(
                    &catalog,
                    &connector.connector_type,
                )
                .map_err(|error| format!("connector '{}': {error}", connector.id))
            };
            let cap_a = capacity(group[0])?;
            let cap_b = capacity(group[1])?;
            if cap_a == cap_b {
                total += cap_a as u64;
            }
        }

        Ok(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RT-ARCH-763: a switch has no implied tier or port count; both come
    /// from the design.
    #[test]
    fn switch_def_default_carries_no_tier() {
        let switch = SwitchDef::default();
        assert!(switch.tier.is_empty(), "{:?}", switch.tier);
        assert_eq!(switch.num_ports, 0);
    }

    fn keyed(id: &str, connector_type: &str, key: &str) -> ConnectorDef {
        ConnectorDef {
            authored_cable_id: None,
            id: crate::connector_id::ConnectorId::Opaque(id.to_owned().into()),
            connector_type: connector_type.into(),
            bind_port: None,
            parent: None,
            parent_index: None,
            position: None,
            mate_key: Some(key.into()),
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: None,
            part: None,
            medium: None,
        }
    }

    /// RT-ARCH-766 F3a/F10a: connector-backed edge counting resolves
    /// electrical profiles and reports unknown connector types, first in
    /// mate-key order, instead of silently counting zero.
    #[test]
    fn count_edges_counts_electrical_mate_groups_and_rejects_unknown_types() {
        let mut fabric = FabricDef::new("dac");
        fabric.connectors = vec![keyed("a", "Osfp", "dac"), keyed("b", "Osfp", "dac")];
        assert_eq!(fabric.count_edges(), Ok(16));
        fabric.connectors = vec![
            keyed("z1", "Bogus", "z"),
            keyed("z2", "Bogus", "z"),
            keyed("y1", "Bogus", "y"),
            keyed("y2", "Bogus", "y"),
        ];
        for _ in 0..16 {
            let error = fabric.count_edges().unwrap_err();
            assert!(error.contains("y1") && error.contains("Bogus"), "{error}");
        }
    }

    /// Guard (RT-ARCH-766): the built-in catalog holds electrical cage
    /// profiles, but an installed transceiver's faces are optical.
    #[test]
    fn installed_transceiver_faces_reject_electrical_cage_connectors() {
        let transceiver = TransceiverDef {
            id: "x".into(),
            catalog_ref: None,
            form_factor: Some("QSFP".into()),
            capacity_bps: 400_000_000_000,
            bind_port: "d/p0".into(),
            connector_ids: vec!["d/p0".into()],
            connector_types: vec!["Qsfp".into()],
            connector_lane_ports: vec![(0..4).map(|lane| format!("d/p{lane}")).collect()],
            device_path: None,
            port_index: None,
            port_label: None,
            part: None,
        };
        let error = transceiver
            .validate_standard_physical_model()
            .unwrap_err()
            .to_string();
        assert!(error.contains("electrical cage connector"), "{error}");
    }

    #[test]
    fn unnamed_cable_identity_is_the_v1_domain_over_ordered_length_prefixed_endpoints() {
        let identity = canonical_unnamed_cable_identity("b", "a", Some("m"));
        assert_eq!(identity, "computwin.auto-cable.v1|1:a|1:b|1:m");
        assert_eq!(
            identity,
            canonical_unnamed_cable_identity("a", "b", Some("m"))
        );
        assert_eq!(
            canonical_unnamed_cable_identity("a", "b", None),
            "computwin.auto-cable.v1|1:a|1:b|0:"
        );
    }

    fn hierarchy_row(
        local_id: &str,
        path: &str,
        parent_path: Option<&str>,
        kind: NodeKind,
        traversal_order: u32,
    ) -> GraphHierarchyNodeDef {
        GraphHierarchyNodeDef {
            local_id: local_id.into(),
            path: path.into(),
            parent_path: parent_path.map(str::to_string),
            kind,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order,
        }
    }

    #[test]
    fn mate_scope_follows_exact_one_based_ancestry_for_opaque_paths() {
        let device_path = "looks.like.five.path.segments";
        let mut fabric = FabricDef {
            computes: vec![ComputeDef {
                name: "node".into(),
                path: device_path.into(),
                ..ComputeDef::default()
            }],
            ..FabricDef::default()
        };
        fabric.graph_hierarchy = vec![
            hierarchy_row(
                "root",
                "root.with.misleading.dots",
                None,
                NodeKind::Datacenter,
                0,
            ),
            hierarchy_row(
                "scope",
                "opaque-scope",
                Some("root.with.misleading.dots"),
                NodeKind::Hall,
                1,
            ),
            hierarchy_row(
                "node",
                device_path,
                Some("opaque-scope"),
                NodeKind::Compute,
                2,
            ),
        ];

        let index = MateScopeIndex::build(&fabric).expect("valid exact hierarchy index");
        let scope = index.resolve(device_path, 2).expect("exact typed scope");
        assert_eq!(
            scope,
            MateScopeEvidence {
                scope_path: "opaque-scope".into(),
                scope_traversal_order: 1,
                device_traversal_order: 2,
            }
        );
        assert!(index.resolve(device_path, 0).is_err());
        assert!(index.resolve(device_path, 4).is_err());

        let mut contradictory = fabric.clone();
        contradictory.graph_hierarchy[2].kind = NodeKind::Switch;
        let contradictory_index =
            MateScopeIndex::build(&contradictory).expect("structurally indexed contradiction");
        assert!(contradictory_index.resolve(device_path, 2).is_err());

        let mut missing_parent = fabric;
        missing_parent.graph_hierarchy[2].parent_path = Some("missing-parent".into());
        assert!(MateScopeIndex::build(&missing_parent).is_err());
    }

    #[test]
    fn every_persisted_hierarchy_index_rejects_logical_plane_metadata_on_non_plane_nodes() {
        let mut malformed = hierarchy_row("rack", "rack", None, NodeKind::Rack, 0);
        malformed.logical_plane_ordinal = Some(0);
        let rows = vec![malformed.clone()];
        let hierarchy_error = GraphHierarchyIndex::build(&rows).unwrap_err();
        assert!(
            hierarchy_error.contains("non-Plane kind"),
            "{hierarchy_error}"
        );

        let mut fabric = FabricDef::default();
        fabric.graph_hierarchy.push(malformed);
        let mate_scope_error = MateScopeIndex::build(&fabric).unwrap_err();
        assert!(
            mate_scope_error.contains("non-Plane kind"),
            "{mate_scope_error}"
        );

        let mut recorded = FabricDef::default();
        recorded.record_graph_hierarchy_node_with_logical_plane_ordinal(
            "rack".into(),
            "rack".into(),
            None,
            NodeKind::Rack,
            Some(0),
        );
        let finalize_error = recorded.finalize_graph_hierarchy().unwrap_err();
        assert!(
            finalize_error.contains("non-Plane kind"),
            "{finalize_error}"
        );
    }

    /// RT-ARCH-760: the descendants of a node cost its subtree, not every row of the hierarchy.
    #[test]
    fn descendants_visit_the_subtree_and_match_a_scan_of_every_row() {
        use crate::scan_visits::{take, Scan};
        const RACKS: usize = 40;
        const DEVICES: usize = 50;
        let mut rows = vec![hierarchy_row("root", "root", None, NodeKind::Datacenter, 0)];
        let mut order = 1;
        for rack in 0..RACKS {
            rows.push(hierarchy_row(
                &format!("rack{rack}"),
                &format!("rack{rack}"),
                Some("root"),
                NodeKind::Rack,
                order,
            ));
            order += 1;
            for device in 0..DEVICES {
                rows.push(hierarchy_row(
                    &format!("d{rack}-{device}"),
                    &format!("d{rack}-{device}"),
                    Some(&format!("rack{rack}")),
                    if device % 2 == 0 {
                        NodeKind::Compute
                    } else {
                        NodeKind::Switch
                    },
                    order,
                ));
                order += 1;
            }
        }
        let index = GraphHierarchyIndex::build(&rows).unwrap();
        take(Scan::HierarchyRows);
        for rack in 0..RACKS {
            let all = index.descendants(&format!("rack{rack}"), None).unwrap();
            assert_eq!(all.len(), DEVICES);
            let compute = index
                .descendants(&format!("rack{rack}"), Some(NodeKind::Compute))
                .unwrap();
            assert_eq!(compute.len(), DEVICES / 2);
            assert!(all
                .windows(2)
                .all(|w| w[0].traversal_order < w[1].traversal_order));
        }
        let visits = take(Scan::HierarchyRows);
        assert!(
            visits <= 2 * RACKS * DEVICES,
            "{visits} row visits for {} descendant queries over {} rows",
            2 * RACKS,
            rows.len()
        );
        // The whole tree, from the root, in persisted order.
        let everything = index.descendants("root", None).unwrap();
        assert_eq!(everything.len(), rows.len() - 1);
        assert!(index.descendants("d0-0", None).unwrap().is_empty());
        assert!(index.descendants("missing", None).is_err());
    }

    #[test]
    fn indexed_hierarchy_ancestor_queries_are_bounded_by_exact_depth() {
        const DEVICE_COUNT: usize = 8_192;

        let mut rows = vec![
            hierarchy_row(
                "root",
                "opaque-root.with.misleading.parts",
                None,
                NodeKind::Datacenter,
                0,
            ),
            hierarchy_row(
                "rack",
                "exact-rack-identity",
                Some("opaque-root.with.misleading.parts"),
                NodeKind::Rack,
                1,
            ),
        ];
        rows.extend((0..DEVICE_COUNT).map(|index| {
            hierarchy_row(
                &format!("device-{index}"),
                &format!("looks.like.a.different.rack.device-{index}"),
                Some("exact-rack-identity"),
                NodeKind::Compute,
                u32::try_from(index + 2).unwrap(),
            )
        }));

        let index = GraphHierarchyIndex::build(&rows).expect("valid exact hierarchy index");
        index.reset_lookup_probes();
        for device in 0..DEVICE_COUNT {
            let path = format!("looks.like.a.different.rack.device-{device}");
            let rack = index
                .ancestor(&path, NodeKind::Rack)
                .expect("valid exact ancestry")
                .expect("rack ancestor");
            assert_eq!(rack.path, "exact-rack-identity");
        }

        assert_eq!(
            index.lookup_probes(),
            DEVICE_COUNT,
            "each device-to-parent query must perform exactly one indexed probe and follow resolved parents, independent of total hierarchy cardinality"
        );
    }

    /// RT-ARCH-764: cycles and dangling parents are rejected once, at build,
    /// so every later walk follows resolved parent indices with no bound or
    /// visited set.
    #[test]
    fn indexed_hierarchy_rejects_parent_cycles_and_unknown_parents_at_build() {
        let cycle = vec![
            hierarchy_row("a", "a", Some("b"), NodeKind::Compute, 0),
            hierarchy_row("b", "b", Some("c"), NodeKind::Switch, 1),
            hierarchy_row("c", "c", Some("a"), NodeKind::Rack, 2),
        ];
        let error = GraphHierarchyIndex::build(&cycle).expect_err("three-row cycle");
        assert!(error.contains("parent cycle"), "{error}");
        let own = vec![hierarchy_row("a", "a", Some("a"), NodeKind::Rack, 0)];
        let error = GraphHierarchyIndex::build(&own).expect_err("self-parented row");
        assert!(error.contains("parent cycle"), "{error}");
        let dangling = vec![
            hierarchy_row("root", "root", None, NodeKind::Rack, 0),
            hierarchy_row("x", "x", Some("missing"), NodeKind::Compute, 1),
        ];
        let error = GraphHierarchyIndex::build(&dangling).expect_err("unknown parent");
        assert!(
            error.contains("unknown explicit parent 'missing'"),
            "{error}"
        );
        let forest = vec![
            hierarchy_row("r0", "r0", None, NodeKind::Rack, 0),
            hierarchy_row("r1", "r1", None, NodeKind::Rack, 1),
            hierarchy_row("c0", "c0", Some("r0"), NodeKind::Compute, 2),
        ];
        GraphHierarchyIndex::build(&forest).expect("two-root forest");

        const DEPTH: usize = 100_000;
        let chain: Vec<_> = (0..DEPTH)
            .map(|index| {
                let parent = index.checked_sub(1).map(|parent| format!("n{parent}"));
                hierarchy_row(
                    &format!("n{index}"),
                    &format!("n{index}"),
                    parent.as_deref(),
                    NodeKind::Compute,
                    u32::try_from(index).unwrap(),
                )
            })
            .collect();
        let index = GraphHierarchyIndex::build(&chain).expect("deep acyclic chain");
        index.reset_lookup_probes();
        let deepest = format!("n{}", DEPTH - 1);
        assert_eq!(index.ancestors(&deepest).unwrap().count(), DEPTH - 1);
        assert_eq!(index.lookup_probes(), 1, "one probe, then resolved parents");

        let source = include_str!("types.rs");
        let start = source
            .find("    pub fn ancestors(")
            .expect("ancestors implementation must exist");
        let rest = &source[start..];
        let implementation = &rest[..rest.find("\n    }\n").expect("end of ancestors")];
        assert!(
            !implementation.contains("HashSet") && !implementation.contains("visited"),
            "ancestor walks follow resolved parents without a visited set"
        );
    }

    #[test]
    fn subtree_finalization_accepts_only_its_declared_exact_boundary_parent() {
        let subtree_rows = vec![
            hierarchy_row(
                "rack",
                "opaque-rack",
                Some("external-row"),
                NodeKind::Rack,
                99,
            ),
            hierarchy_row(
                "node",
                "opaque-device",
                Some("opaque-rack"),
                NodeKind::Compute,
                99,
            ),
        ];

        let mut complete = FabricDef {
            graph_hierarchy: subtree_rows.clone(),
            ..FabricDef::default()
        };
        let complete_error = complete
            .finalize_graph_hierarchy()
            .expect_err("complete hierarchy finalization must reject an absent parent");
        assert!(
            complete_error.contains("unknown explicit parent 'external-row'"),
            "unexpected error: {complete_error}"
        );

        let mut wrong_boundary = FabricDef {
            graph_hierarchy: subtree_rows.clone(),
            ..FabricDef::default()
        };
        let boundary_error = wrong_boundary
            .finalize_graph_hierarchy_subtree("different-row")
            .expect_err("a subtree must not admit an undeclared external parent");
        assert!(
            boundary_error.contains("unknown explicit parent 'external-row'"),
            "unexpected error: {boundary_error}"
        );

        let mut subtree = FabricDef {
            graph_hierarchy: subtree_rows,
            ..FabricDef::default()
        };
        subtree
            .finalize_graph_hierarchy_subtree("external-row")
            .expect("declared exact boundary parent is valid for an isolated subtree");
        assert_eq!(
            subtree
                .graph_hierarchy
                .iter()
                .map(|node| (
                    node.path.as_str(),
                    node.parent_path.as_deref(),
                    node.sibling_order,
                    node.traversal_order,
                ))
                .collect::<Vec<_>>(),
            vec![
                ("opaque-rack", Some("external-row"), 0, 0),
                ("opaque-device", Some("opaque-rack"), 0, 1),
            ]
        );

        let mut two_boundary_roots = FabricDef {
            graph_hierarchy: vec![
                hierarchy_row("rack-a", "rack-a", Some("external-row"), NodeKind::Rack, 0),
                hierarchy_row("rack-b", "rack-b", Some("external-row"), NodeKind::Rack, 1),
            ],
            ..FabricDef::default()
        };
        let multiple_roots_error = two_boundary_roots
            .finalize_graph_hierarchy_subtree("external-row")
            .expect_err("one cached subtree must have exactly one boundary-attached root");
        assert!(
            multiple_roots_error.contains("exactly one root attached")
                && multiple_roots_error.contains("found 2"),
            "unexpected error: {multiple_roots_error}"
        );

        let mut unparented_root = FabricDef {
            graph_hierarchy: vec![hierarchy_row(
                "rack",
                "opaque-rack",
                None,
                NodeKind::Rack,
                0,
            )],
            ..FabricDef::default()
        };
        let unparented_error = unparented_root
            .finalize_graph_hierarchy_subtree("external-row")
            .expect_err("a subtree root must explicitly retain its external parent identity");
        assert!(
            unparented_error.contains("has no explicit parent")
                && unparented_error.contains("external-row"),
            "unexpected error: {unparented_error}"
        );
    }

    /// RT-ARCH-766 (F5): installed capacity is exact bit/s, so a 2.5 Gb/s
    /// module persists; zero and the superseded whole-Gbps field fail closed.
    #[test]
    fn transceiver_capacity_bps_round_trips_sub_gigabit() {
        let transceiver = TransceiverDef {
            id: "x".into(),
            catalog_ref: None,
            form_factor: Some("SFP".into()),
            capacity_bps: 2_500_000_000,
            bind_port: "d/p0".into(),
            connector_ids: vec!["d/p0".into()],
            connector_types: vec!["LcDuplex".into()],
            connector_lane_ports: vec![],
            device_path: None,
            port_index: None,
            port_label: None,
            part: None,
        };
        let value = serde_json::to_value(&transceiver).unwrap();
        assert_eq!(value["capacity_bps"], 2_500_000_000u64);
        assert!(value.get("capacity_gbps").is_none());
        let back: TransceiverDef = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(back.capacity_bps, 2_500_000_000);
        transceiver.validate_standard_physical_model().unwrap();

        let mut zero = value.clone();
        zero["capacity_bps"] = 0.into();
        let error = serde_json::from_value::<TransceiverDef>(zero).unwrap_err();
        assert!(error.to_string().contains("capacity_bps"), "{error}");

        let mut old = value;
        old.as_object_mut().unwrap().remove("capacity_bps");
        old["capacity_gbps"] = 400.into();
        assert!(serde_json::from_value::<TransceiverDef>(old).is_err());
    }

    #[test]
    fn runtime_transceiver_rejects_stale_authored_lane_fields() {
        let base = r#""id": "rack.node.xcvr0",
"form_factor": "OSFP",
"capacity_bps": 400000000000,
"bind_port": "rack.node.nic0",
"connector_ids": ["rack.node.nic0"],
"connector_types": ["Mpo8"],
"part": null,"#;

        for stale_field in [r#""lanes": 4"#, r#""lane_speed_gbps": 100"#] {
            let error = serde_json::from_str::<TransceiverDef>(&format!("{{{base}{stale_field}}}"))
                .expect_err("redundant authored lane metadata must fail closed")
                .to_string();
            assert!(error.contains("unknown field"), "unexpected error: {error}");
            assert!(
                error.contains(stale_field.split(':').next().unwrap().trim_matches('"')),
                "unexpected error: {error}"
            );
        }
    }

    #[test]
    fn connection_def_mate_key_default() {
        let conn = ConnectionDef {
            src_path: "a".into(),
            dst_path: "b".into(),
            positions: 2,
            length_nm: Some(crate::length::Length::from_cm(100).unwrap()),
            length_unknown: None,
            cable_name: None,
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: None,
            polarity: None,
            segment_cable_ids: Vec::new(),
        };
        assert!(conn.mate_key.is_none());
    }

    #[test]
    fn connection_def_mate_key_serde_default() {
        // Physical medium is authoritative; only the optional mate key defaults.
        let json = r#"{"src_path": "a", "dst_path": "b", "positions": 2, "length_nm": 1000000000, "medium": "fiber"}"#;
        let conn: ConnectionDef = serde_json::from_str(json).unwrap();
        assert!(conn.mate_key.is_none());
    }

    #[test]
    fn connection_def_mate_key_round_trip() {
        let conn = ConnectionDef {
            src_path: "a".into(),
            dst_path: "b".into(),
            positions: 2,
            length_nm: Some(crate::length::Length::from_cm(100).unwrap()),
            length_unknown: None,
            cable_name: None,
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: Some("breakout-group-1".into()),
            polarity: None,
            segment_cable_ids: Vec::new(),
        };
        let json = serde_json::to_string(&conn).unwrap();
        let deserialized: ConnectionDef = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.mate_key, Some("breakout-group-1".into()));
    }

    #[test]
    fn rack_template_provenance_is_sparse_and_round_trips() {
        let mut rack = RackDef {
            id: "rack0".into(),
            row: None,
            position: None,
            position_3d: None,
            rack_type: "standard".into(),
            template: None,
            part: None,
            rotation_udeg: None,
            orientation: None,
            envelope_mm: None,
        };
        let without_template = serde_json::to_string(&rack).unwrap();
        assert!(!without_template.contains("\"template\""));

        rack.template = Some("gpu_rack".into());
        let with_template = serde_json::to_string(&rack).unwrap();
        assert!(with_template.contains("\"template\":\"gpu_rack\""));
        let decoded: RackDef = serde_json::from_str(&with_template).unwrap();
        assert_eq!(decoded.template.as_deref(), Some("gpu_rack"));
    }
}

impl crate::internal_topology::InternalTopologyInstance {
    /// Each two-ended conductor of this instance with the part terminal at either end, the
    /// paths absolute under the owner (see [`FabricDef::conductor_ends`]). The term track reads
    /// the same rows with the owner path relative to its term.
    pub fn conductor_ends(&self) -> Vec<ConductorEnds> {
        use crate::internal_graph::component_path;
        let mut out = Vec::new();
        for conductor in self.topology.components.iter().filter(|c| c.is_conductor()) {
            let ends: Vec<(String, String)> = self
                .topology
                .links
                .iter()
                .filter_map(|link| {
                    let other = if link.from.component == conductor.id {
                        &link.to
                    } else if link.to.component == conductor.id {
                        &link.from
                    } else {
                        return None;
                    };
                    Some((
                        component_path(&self.owner_path, &other.component),
                        other.port.clone()?,
                    ))
                })
                .collect();
            let Ok(ends) = <[(String, String); 2]>::try_from(ends) else {
                continue;
            };
            out.push(ConductorEnds {
                conductor: component_path(&self.owner_path, &conductor.id),
                parent: conductor
                    .parent_component
                    .as_deref()
                    .map(|parent| component_path(&self.owner_path, parent)),
                ends,
            });
        }
        out
    }
}

/// The place a domain key names: the placement of a named domain (`domain:` and the escaped
/// `placement:name`), the cell path of a cell-scope domain, the top for a named domain of the root.
fn domain_place(key: &str) -> String {
    let Some(escaped) = key.strip_prefix("domain:") else {
        return key.to_owned();
    };
    let bytes = escaped.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[at + 1]), hex(bytes[at + 2])) {
                out.push((h * 16 + l) as u8);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    let name = String::from_utf8_lossy(&out).into_owned();
    name.rsplit_once(':')
        .map_or_else(String::new, |(place, _)| place.to_owned())
}

/// The order of the domains of `required_reachability_domains`: natural path order of the
/// place, then the key.
fn domain_key_order(a: &str, b: &str) -> std::cmp::Ordering {
    crate::path_order::compare_paths(&domain_place(a), &domain_place(b)).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod domain_order_tests {
    use super::*;

    /// The first failure is named in natural path order of the domain's place: `rows[2]` before
    /// `rows[10]`, whose keys sort the other way as strings.
    #[test]
    fn the_first_invalid_domain_is_the_first_in_natural_path_order() {
        let mut fabric = FabricDef::default();
        for row in [2, 10] {
            fabric.required_reachability_domains.insert(
                format!("domain:rows%5B{row}%5D%3Anet"),
                vec![format!("rows[{row}]/x")],
            );
        }
        let error = fabric.validate_required_reachability_domains().unwrap_err();
        assert!(error.contains("rows[2]/x in domain:rows%5B2%5D"), "{error}");
        assert_eq!(
            domain_key_order("domain:rows%5B2%5D%3Anet", "domain:rows%5B10%5D%3Anet"),
            std::cmp::Ordering::Less
        );
        assert_eq!(domain_place("domain:net"), "");
    }
}
