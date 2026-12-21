//! Resolve GraphIR vertex and hierarchy names in the stored physical graph.
use anyhow::Result;
use fabric_engine::term_graph::{
    connectivity::{Addr, Target, TermId},
    local_graph::{LocalGraphs, Path, PhysicalKind, PortNode, VClass, VertexInfo},
    physical_hops::{Distances, Terminal},
};
use fabric_model::normalized::{Model, Table, REL};
use fabric_model::{internal_graph::component_path, internal_topology::InternalTopologyInstance};
use fabric_model::{nvlink_projection::bound_nvlink_chip_kind, schema::NodeKind};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Names {
    nodes: BTreeMap<String, HierarchyOwner>,
    children: BTreeMap<String, Vec<String>>,
    owned: BTreeMap<String, Vec<u32>>,
    nvlink_owners: BTreeMap<String, (PortNode, String)>,
}

struct HierarchyOwner {
    parent: Option<String>,
    kind: String,
    physical: bool,
}

impl Names {
    fn exported_port_owner(&self, info: &VertexInfo) -> Option<&str> {
        let (role, owner) = self.nvlink_owners.get(info.pin_name.as_deref()?)?;
        (*role == info.node && self.nodes.contains_key(owner)).then_some(owner.as_str())
    }
}

pub(crate) struct Selector<'a> {
    graphs: &'a LocalGraphs,
    ranked: Option<fabric_engine::build::rack_hierarchy::RackHierarchy<'a>>,
    names: BTreeMap<TermId, Names>,
}

fn relative(path: &str) -> &str {
    path.strip_prefix(REL)
        .unwrap_or(path)
        .trim_start_matches('/')
}

fn owning_path(vertex: &str) -> &str {
    vertex
        .split_once('#')
        .map(|(owner, _)| owner)
        .or_else(|| vertex.rsplit_once('/').map(|(owner, _)| owner))
        .unwrap_or_default()
}

fn under(holder: &str, local: &str) -> String {
    if holder.is_empty() {
        local.to_owned()
    } else if local.is_empty() {
        holder.to_owned()
    } else {
        format!("{holder}/{local}")
    }
}

impl<'a> Selector<'a> {
    pub(crate) fn new(graphs: &'a LocalGraphs, model: &'a Model) -> Result<Self> {
        let mut names = BTreeMap::<_, Names>::new();
        for (key, row) in &model.rows {
            let Some(&term) = graphs.ids.get(&i64::from(key.term.0)) else {
                continue;
            };
            match key.table {
                Table::GraphHierarchy => {
                    if let Some(path) = row["path"].as_str() {
                        names.entry(term).or_default().nodes.insert(
                            relative(path).to_owned(),
                            HierarchyOwner {
                                parent: row["parent_path"].as_str().map(str::to_owned),
                                kind: row["kind"]
                                    .as_str()
                                    .ok_or_else(|| anyhow::anyhow!("a hierarchy node has no kind"))?
                                    .to_owned(),
                                physical: true,
                            },
                        );
                    }
                }
                Table::TopoInstances => {
                    let instance: InternalTopologyInstance = serde_json::from_value(row.clone())?;
                    let local = names.entry(term).or_default();
                    for binding in &instance.bindings {
                        let Some(component) = instance
                            .topology
                            .components
                            .iter()
                            .find(|component| component.id == binding.endpoint.component)
                        else {
                            continue;
                        };
                        let role = match bound_nvlink_chip_kind(
                            component,
                            binding.endpoint.port.as_deref(),
                        ) {
                            Ok(NodeKind::Gpu) => PortNode::NvlinkPort,
                            Ok(NodeKind::NvSwitch) => PortNode::NvSwitchPort,
                            _ => continue,
                        };
                        let owner = component_path(&instance.owner_path, &component.id);
                        let prior = local.nvlink_owners.insert(
                            relative(&binding.fabric_port_path).to_owned(),
                            (role, relative(&owner).to_owned()),
                        );
                        anyhow::ensure!(
                            prior.is_none(),
                            "ambiguous stored NVLink boundary ownership"
                        );
                    }
                    for component in &instance.topology.components {
                        if component.kind.is_device() {
                            continue;
                        }
                        let path = component_path(&instance.owner_path, &component.id);
                        let parent = component
                            .parent_component
                            .as_deref()
                            .map(|id| component_path(&instance.owner_path, id))
                            .unwrap_or_else(|| instance.owner_path.clone());
                        local
                            .nodes
                            .entry(relative(&path).to_owned())
                            .or_insert_with(|| HierarchyOwner {
                                parent: (path != parent).then_some(parent),
                                kind: fabric_model::internal_graph::node_kind_name(component)
                                    .to_owned(),
                                physical: false,
                            });
                    }
                }
                _ => {}
            }
        }
        for term in 0..graphs.terms.len() {
            let local = names.entry(term).or_default();
            for (child, node) in &local.nodes {
                if let Some(parent) = &node.parent {
                    local
                        .children
                        .entry(relative(parent).to_owned())
                        .or_default()
                        .push(child.clone());
                }
            }
            for vertex in 0..graphs.own_vertices[term] {
                let info = &graphs.info[term][vertex as usize];
                let owner = local
                    .exported_port_owner(info)
                    .or_else(|| info.pin_name.as_deref().map(owning_path))
                    .unwrap_or_default()
                    .to_owned();
                local.owned.entry(owner).or_default().push(vertex);
            }
        }
        let ranked = fabric_engine::build::rack_hierarchy::RackHierarchy::from_model(model)?;
        Ok(Self {
            graphs,
            ranked,
            names,
        })
    }

    fn enclosing<'n>(&self, name: &'n str) -> Vec<(Path, TermId, &'n str)> {
        let mut enclosing = vec![(Path::new(), self.graphs.root, name)];
        for (end, _) in name.match_indices('/') {
            if let Ok(scope) = self.graphs.resolve_scope(&name[..end]) {
                enclosing.push((scope.path, scope.term, &name[end + 1..]));
            }
        }
        if !name.is_empty() {
            if let Ok(scope) = self.graphs.resolve_scope(name) {
                enclosing.push((scope.path, scope.term, ""));
            }
        }
        enclosing
    }

    /// An exact terminal or crossbar takes precedence over its containing hierarchy node.
    pub(super) fn cuts(&self, name: &str) -> Vec<Addr> {
        let exact = self.graphs.resolve_terminal(name).or_else(|| {
            let scope = self
                .graphs
                .resolve_device(name.strip_suffix("#crossbar")?)
                .ok()?;
            let mut crossbars = scope.vertices?.filter(|&vertex| {
                let info = &self.graphs.info[scope.term][vertex as usize];
                info.pin_name.is_none() && info.physical_kind == PhysicalKind::Crossbar
            });
            let vertex = crossbars.next()?;
            crossbars
                .next()
                .is_none()
                .then_some((scope.path, scope.term, vertex))
        });
        if let Some((path, _, vertex)) = exact {
            return vec![Addr {
                path,
                target: Target::Vertex(vertex),
            }];
        }
        self.hierarchy_cuts(name)
    }

    fn has_hierarchy_node(&self, name: &str) -> bool {
        !name.is_empty()
            && (self
                .enclosing(name)
                .iter()
                .any(|(_, term, tail)| self.names[term].nodes.contains_key(*tail))
                || self
                    .ranked
                    .as_ref()
                    .is_some_and(|index| index.node(name).is_ok_and(|node| node.is_some())))
    }

    /// Read the same qualified hierarchy used to resolve scope ownership.
    pub(super) fn owner_kind(&self, name: &str) -> Option<&str> {
        self.enclosing(name)
            .iter()
            .filter_map(|(_, term, tail)| self.names[term].nodes.get(*tail))
            .max_by_key(|node| node.physical)
            .map(|node| node.kind.as_str())
    }

    /// Match the hierarchy owner used by the public whole-device report.
    pub(super) fn owner_of_vertex<'n>(&self, name: &'n str) -> Option<&'n str> {
        let base = name.split_once('#').map_or(name, |(base, _)| base);
        if base != name && self.has_hierarchy_node(base) {
            return Some(base);
        }
        let (parent, _) = base.rsplit_once('/')?;
        self.has_hierarchy_node(parent).then_some(parent)
    }

    /// The actual hierarchy node that owns a selected vertex. An exported
    /// NVLink pin keeps its envelope spelling but belongs to its bound chip.
    pub(super) fn scope_owner(&self, term: TermId, at: &Terminal, name: &str) -> Option<String> {
        let info = self.graphs.info[term].get(at.vertex as usize)?;
        if let Some(owner) = self.names[&term].exported_port_owner(info) {
            return Some(under(&self.graphs.name_of(&at.path), owner));
        }
        self.owner_of_vertex(name).map(str::to_owned)
    }

    /// Resolve the same physical parent chain used to classify a GraphIR vertex.
    /// Component hierarchy augments explicit physical rows. A conductor takes
    /// its transit rule from its enclosing devices, even across term boundaries.
    pub(crate) fn routing_class(
        &self,
        distances: &Distances<'_>,
        at: &Terminal,
    ) -> Option<fabric_analysis::valley_free_summary::VertexClass> {
        use fabric_analysis::valley_free_summary::VertexClass;
        use fabric_engine::term_graph::local_graph::TierRole;
        use fabric_graph::HierarchyKind;

        let name = distances.name(at)?;
        let mut owner = self.scope_owner(distances.term_at(&at.path), at, &name)?;
        let mut seen = BTreeSet::new();
        let mut conductor = false;
        loop {
            let first = seen.is_empty();
            if !seen.insert(owner.clone()) {
                return None;
            }
            let enclosing = self.enclosing(&owner);
            let (holder, node) = enclosing
                .iter()
                .filter_map(|(path, term, tail)| {
                    self.names[term].nodes.get(*tail).map(|node| (path, node))
                })
                .max_by_key(|(_, node)| node.physical)?;
            let kind = HierarchyKind::from_name(&node.kind);
            if first {
                conductor = fabric_model::internal_graph::is_conductor_kind_name(&node.kind);
                if kind == Some(HierarchyKind::PatchPanel) {
                    return Some(VertexClass::Passive);
                }
            }
            if conductor && kind.is_some_and(HierarchyKind::blocks_transit) {
                return Some(VertexClass::Blocked);
            }
            if !conductor && kind == Some(HierarchyKind::Switch) {
                let scope = self.graphs.resolve_scope(&owner).ok()?;
                let tier = self.graphs.info[scope.term]
                    .iter()
                    .find(|info| {
                        info.physical_kind == PhysicalKind::Crossbar
                            && info.class == VClass::Switching
                    })?
                    .tier?;
                return Some(VertexClass::Rank(match tier {
                    TierRole::Leaf => 0,
                    TierRole::Spine => 1,
                    TierRole::Core => 2,
                    TierRole::Other => return None,
                }));
            }
            let Some(parent) = &node.parent else {
                return Some(if conductor {
                    VertexClass::Passive
                } else {
                    VertexClass::Blocked
                });
            };
            owner = fabric_model::normalized::absolutize_str(parent, &self.graphs.name_of(holder));
        }
    }

    /// Walk the stored hierarchy's children of the selected node. A path
    /// prefix alone cannot prove ownership. For example a panel mounted on a
    /// board can have the chassis as its GraphIR parent.
    fn hierarchy_cuts(&self, name: &str) -> Vec<Addr> {
        if !self.has_hierarchy_node(name) {
            return Vec::new();
        }
        self.hierarchy_vertices(vec![name.to_owned()])
    }

    /// A scope can name a hierarchy node, a structural prefix, or both. Keep
    /// syntactic descendants and follow the explicit hierarchy's child links.
    pub(super) fn scope_cuts(&self, name: &str, placements: &[(Path, TermId)]) -> Vec<Addr> {
        if name.is_empty() {
            return Vec::new();
        }
        let mut pending = Vec::new();
        for (path, term, tail) in self.enclosing(name) {
            let holder = self.graphs.name_of(&path);
            for local in self.names[&term].nodes.range(tail.to_owned()..) {
                let local = local.0;
                let Some(suffix) = local.strip_prefix(tail) else {
                    break;
                };
                if tail.is_empty() || suffix.is_empty() || suffix.starts_with('/') {
                    pending.push(under(&holder, local));
                }
            }
        }
        let mut placed = placements.to_vec();
        while let Some((path, term)) = placed.pop() {
            let local = &self.names[&term];
            if local.nodes.is_empty() && self.graphs.cell_child[term].is_empty() {
                continue;
            }
            let holder = self.graphs.name_of(&path);
            pending.extend(local.nodes.keys().map(|name| under(&holder, name)));
            for (&at, &child) in self.graphs.cell_at[term]
                .iter()
                .zip(&self.graphs.cell_child[term])
            {
                if !self.names[&child].nodes.is_empty() || !self.graphs.cell_child[child].is_empty()
                {
                    let mut next = path.clone();
                    next.push(at);
                    placed.push((next, child));
                }
            }
        }
        self.hierarchy_vertices(pending)
    }

    fn hierarchy_vertices(&self, mut pending: Vec<String>) -> Vec<Addr> {
        let mut cuts = Vec::new();
        let mut visited = BTreeSet::new();
        while let Some(name) = pending.pop() {
            if !visited.insert(name.clone()) {
                continue;
            }
            for (path, term, tail) in self.enclosing(&name) {
                let local = &self.names[&term];
                if let Some(vertices) = local.owned.get(tail) {
                    cuts.extend(vertices.iter().map(|&vertex| Addr {
                        path: path.clone(),
                        target: Target::Vertex(vertex),
                    }));
                }
                if let Some(children) = local.children.get(tail) {
                    let holder = self.graphs.name_of(&path);
                    pending.extend(children.iter().map(|child| under(&holder, child)));
                }
            }
        }
        cuts
    }

    pub(super) fn failed_parts(&self, removed: &BTreeSet<Terminal>) -> Vec<String> {
        let topology = Distances::new(self.graphs);
        let mut owners = BTreeSet::new();
        let mut owned = BTreeMap::new();
        for vertex in removed {
            let Some(path) = topology.name(vertex) else {
                continue;
            };
            let base = path.split_once('#').map_or(path.as_str(), |(base, _)| base);
            let candidates = (base != path)
                .then_some(base)
                .into_iter()
                .chain(base.rsplit_once('/').map(|(owner, _)| owner));
            for owner in candidates {
                let ports = owned
                    .entry(owner.to_owned())
                    .or_insert_with(|| self.hierarchy_cuts(owner));
                if !ports.is_empty() {
                    owners.insert(owner.to_owned());
                    break;
                }
            }
        }
        owners
            .iter()
            .filter(|owner| {
                !owner
                    .match_indices('/')
                    .any(|(end, _)| owners.contains(&owner[..end]))
                    && self.graphs.resolve_conductor(owner).is_none()
                    && owned[*owner].iter().all(|cut| {
                        let Target::Vertex(vertex) = cut.target else {
                            return false;
                        };
                        topology
                            .owned(Terminal {
                                path: cut.path.clone(),
                                vertex,
                            })
                            .is_some_and(|vertex| removed.contains(&vertex))
                    })
            })
            .cloned()
            .collect()
    }
}
