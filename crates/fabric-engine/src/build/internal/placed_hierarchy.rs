use super::{reference_nets::Frame, universe_body::PartBody, TermKey};
use crate::verilog_internal::{
    parent, reference, relative, BoundEntry, ComponentLookup, HierarchyLookup,
};
use anyhow::{ensure, Result};
use fabric_verilog::identity::{HierarchyPath, PathSegment};
use fabric_verilog::specification::BoundSpecification;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// Each placement retains a parent ordinal and borrows its local authored
/// segments from the owning term. The name index shares each canonical label.
pub(super) struct PlacedHierarchy<'a> {
    root: HierarchyPath,
    by_name: BTreeMap<Arc<str>, usize>,
    nodes: Vec<Node<'a>>,
    shared: Option<NamedBodies>,
    component_order: Vec<usize>,
    export_roots: BTreeMap<usize, TermKey>,
    checked_interiors: BTreeSet<usize>,
    cell_boundaries: bool,
}

struct NamedBodies {
    body: Arc<Frame>,
    names: Vec<Arc<str>>,
}

struct Node<'a> {
    name: Arc<str>,
    parent: usize,
    segments: &'a [PathSegment],
    bound: Option<Arc<BoundSpecification>>,
}

fn cell_boundary(segments: &[PathSegment]) -> bool {
    matches!(segments.split_last(), Some((PathSegment::Instance { .. }, prefix))
        if prefix.iter().all(|part| matches!(part, PathSegment::Generate { .. })))
}

impl<'a> PlacedHierarchy<'a> {
    pub(super) fn new(root: &HierarchyPath) -> Self {
        let mut hierarchy = Self::directory(root);
        let name = Arc::clone(hierarchy.by_name.keys().next().expect("the root name"));
        hierarchy.nodes.push(Node {
            name,
            parent: 0,
            segments: &[],
            bound: None,
        });
        hierarchy
    }

    pub(super) fn new_shared(root: &HierarchyPath, body: Arc<Frame>) -> Self {
        let mut hierarchy = Self::directory(root);
        let name = Arc::clone(hierarchy.by_name.keys().next().expect("the root name"));
        hierarchy.shared = Some(NamedBodies {
            body,
            names: vec![name],
        });
        hierarchy
    }

    fn directory(root: &HierarchyPath) -> Self {
        let name = Arc::<str>::from(root.canonical());
        Self {
            root: root.clone(),
            by_name: BTreeMap::from([(name, 0)]),
            nodes: Vec::new(),
            shared: None,
            component_order: Vec::new(),
            export_roots: BTreeMap::new(),
            checked_interiors: BTreeSet::new(),
            cell_boundaries: cell_boundary(&root.0),
        }
    }

    pub(super) fn insert_shared(
        &mut self,
        name: &str,
        ordinal: usize,
        segments: &[PathSegment],
    ) -> Result<()> {
        let shared = self.shared.as_mut().expect("a shared body hierarchy");
        let name = Arc::<str>::from(name);
        // The body emits the same typed preorder that its ordinal lookup uses.
        debug_assert_eq!(shared.names.len(), ordinal);
        ensure!(
            self.by_name.insert(Arc::clone(&name), ordinal).is_none(),
            "duplicate or ambiguous elaborated hierarchy identity {name}"
        );
        self.cell_boundaries &= cell_boundary(segments);
        shared.names.push(name);
        Ok(())
    }

    pub(super) fn insert(
        &mut self,
        name: &str,
        parent: usize,
        segments: &'a [PathSegment],
    ) -> Result<usize> {
        let index = self.nodes.len();
        let name = Arc::<str>::from(name);
        ensure!(
            self.by_name.insert(Arc::clone(&name), index).is_none(),
            "duplicate or ambiguous elaborated hierarchy identity {name}"
        );
        self.cell_boundaries &= cell_boundary(segments);
        self.nodes.push(Node {
            name,
            parent,
            segments,
            bound: None,
        });
        Ok(index)
    }

    pub(super) fn ordinal(&self, path: &str) -> Option<usize> {
        self.by_name.get(path).copied()
    }

    pub(super) fn name_at(&self, ordinal: usize) -> &str {
        self.name_at_index(ordinal)
            .expect("a placed name at its ordinal")
    }

    fn name_at_index(&self, ordinal: usize) -> Option<&str> {
        match &self.shared {
            Some(shared) => shared.names.get(ordinal).map(Arc::as_ref),
            None => self.nodes.get(ordinal).map(|node| node.name.as_ref()),
        }
    }

    pub(super) fn part_body(&self, path: &str) -> Option<&PartBody> {
        self.shared.as_ref()?.body.at(self.ordinal(path)?).own()
    }

    fn export_term(&self, ordinal: usize) -> Option<TermKey> {
        match &self.shared {
            Some(shared) => shared.body.at(ordinal).export_term(),
            None => self.export_roots.get(&ordinal).copied(),
        }
    }

    pub(super) fn bind(&mut self, node: usize, bound: Arc<BoundSpecification>) {
        self.nodes[node].bound = Some(bound);
    }

    /// A complete child takes the same local branches in the same order
    /// wherever its term appears. The root omits branches in some projections.
    pub(super) fn mark_complete_exports(&mut self, node: usize, term: TermKey) {
        if self.nodes[node].bound.as_ref().is_some_and(|bound| {
            bound
                .specification
                .terminals
                .iter()
                .any(|port| port.export.is_some())
        }) {
            self.export_roots.insert(node, term);
        }
    }

    pub(super) fn mark_checked_interior(&mut self, node: usize) {
        self.checked_interiors.insert(node);
    }

    pub(super) fn order_components(&mut self) {
        if self.shared.is_some() {
            return;
        }
        self.component_order = self
            .by_name
            .values()
            .copied()
            .filter(|&node| self.nodes[node].bound.is_some())
            .collect();
    }

    pub(super) fn component_storage_bytes(&self) -> usize {
        self.component_order.capacity() * std::mem::size_of::<usize>()
            + self.component_order.len() * std::mem::size_of::<Arc<BoundSpecification>>()
    }

    fn depth(&self, mut node: usize) -> usize {
        let mut depth = self.root.0.len();
        while node != 0 {
            depth += self.nodes[node].segments.len();
            node = self.nodes[node].parent;
        }
        depth
    }

    fn append(&self, node: usize, segments: &mut Vec<PathSegment>) {
        if node == 0 {
            segments.extend_from_slice(&self.root.0);
        } else {
            let node = &self.nodes[node];
            self.append(node.parent, segments);
            segments.extend_from_slice(node.segments);
        }
    }

    pub(super) fn verify_shape(&self, placed: &Self) -> Result<()> {
        ensure!(
            self.by_name == placed.by_name,
            "a shared body changes placed path ordinals"
        );
        for name in self.by_name.keys() {
            ensure!(
                self.path(name) == placed.path(name),
                "typed path changes at {name}"
            );
            ensure!(
                self.parent_of(name, &|_| true) == placed.parent_of(name, &|_| true),
                "nearest typed parent changes at {name}"
            );
            ensure!(
                self.parent_of(name, &|at| self.contains_key(at))
                    == placed.parent_of(name, &|at| placed.contains_key(at)),
                "nearest bound parent changes at {name}"
            );
        }
        let actual = self.iter().collect::<Vec<_>>();
        let expected = placed.iter().collect::<Vec<_>>();
        ensure!(
            actual.len() == expected.len()
                && actual
                    .iter()
                    .zip(expected)
                    .all(|((name, bound), (other, expected))| *name == other
                        && Arc::ptr_eq(bound, expected)),
            "a shared body changes component identity or canonical order"
        );
        Ok(())
    }

    pub(super) fn storage_bytes(&self) -> usize {
        self.shared.as_ref().map_or_else(
            || self.nodes.capacity() * std::mem::size_of::<Node<'_>>(),
            |shared| shared.names.capacity() * std::mem::size_of::<Arc<str>>(),
        ) + self.by_name.len() * std::mem::size_of::<(Arc<str>, usize)>()
            + self.export_roots.len() * std::mem::size_of::<(usize, TermKey)>()
            + self.checked_interiors.len() * std::mem::size_of::<usize>()
            + self.by_name.keys().map(|name| name.len()).sum::<usize>()
            + self.root.0.capacity() * std::mem::size_of::<PathSegment>()
            + self
                .root
                .0
                .iter()
                .map(|part| match part {
                    PathSegment::Instance { name } | PathSegment::Generate { name, .. } => {
                        name.capacity()
                    }
                })
                .sum::<usize>()
    }
}

/// Share relative destination ordinals, while returning the canonical path at
/// the current placement. Net and specification checks still use that path.
pub(super) struct ExportTargets<'a, 'b> {
    hierarchy: &'a PlacedHierarchy<'b>,
    plans: BTreeMap<TermKey, BTreeMap<Vec<String>, ExportTarget>>,
    last_owner: usize,
    probes: usize,
    shared: usize,
}

struct ExportTarget {
    relative: String,
    offset: usize,
}

impl<'a, 'b> ExportTargets<'a, 'b> {
    pub(super) fn new(hierarchy: &'a PlacedHierarchy<'b>) -> Self {
        Self {
            hierarchy,
            plans: BTreeMap::new(),
            last_owner: 0,
            probes: 0,
            shared: 0,
        }
    }

    pub(super) fn resolve(&mut self, name: &str, selector: &[String]) -> Result<String> {
        let paths = self.hierarchy;
        if !paths.cell_boundaries {
            return self.probe(name, selector);
        }
        if paths.name_at(self.last_owner) != name {
            self.last_owner = paths.by_name[name];
        }
        let owner = self.last_owner;
        let Some(term) = paths.export_term(owner) else {
            return self.probe(name, selector);
        };

        if let Some(plan) = self.plans.get(&term).and_then(|plans| plans.get(selector)) {
            if let Some(target) = owner
                .checked_add(plan.offset)
                .and_then(|i| paths.name_at_index(i))
            {
                if target
                    .strip_prefix(name)
                    .and_then(|tail| tail.strip_prefix('/'))
                    == Some(plan.relative.as_str())
                {
                    {
                        self.shared += 1;
                    }
                    return Ok(target.to_owned());
                }
            }
            return self.probe(name, selector);
        }

        let target = self.probe(name, selector)?;
        let offset = paths.by_name[target.as_str()] - owner;
        self.plans.entry(term).or_default().insert(
            selector.to_vec(),
            ExportTarget {
                relative: selector.join("/"),
                offset,
            },
        );
        Ok(target)
    }

    fn probe(&mut self, owner: &str, selector: &[String]) -> Result<String> {
        {
            self.probes += 1;
        }
        reference(owner, selector, self.hierarchy)
    }

    pub(super) fn observations(&self) -> (usize, usize) {
        (self.probes, self.shared)
    }
}

impl ComponentLookup for PlacedHierarchy<'_> {
    fn get(&self, path: &str) -> Option<&Arc<BoundSpecification>> {
        match &self.shared {
            Some(shared) => shared
                .body
                .at(self.ordinal(path)?)
                .own()
                .map(|part| &part.bound),
            None => self.nodes[self.ordinal(path)?].bound.as_ref(),
        }
    }

    fn iter(&self) -> Box<dyn Iterator<Item = BoundEntry<'_>> + '_> {
        if let Some(shared) = &self.shared {
            return Box::new(self.by_name.iter().filter_map(|(name, &ordinal)| {
                let part = shared.body.at(ordinal).own()?;
                Some((name.as_ref(), &part.bound))
            }));
        }
        Box::new(self.component_order.iter().map(|&index| {
            let node = &self.nodes[index];
            (
                &*node.name,
                node.bound.as_ref().expect("a bound component ordinal"),
            )
        }))
    }
}

impl HierarchyLookup for PlacedHierarchy<'_> {
    fn has_checked_interior(&self, key: &str) -> bool {
        !self.checked_interiors.is_empty()
            && self
                .by_name
                .get(key)
                .is_some_and(|index| self.checked_interiors.contains(index))
    }

    fn typed_entry(&self, key: &str) -> Option<(&str, Cow<'_, HierarchyPath>)> {
        let index = self.ordinal(key)?;
        let name = self.name_at(index);
        if index == 0 {
            return Some((name, Cow::Borrowed(&self.root)));
        }
        if let Some(shared) = &self.shared {
            let mut segments = self.root.0.clone();
            shared
                .body
                .visit_segments(index, |cell| segments.extend_from_slice(cell));
            return Some((name, Cow::Owned(HierarchyPath(segments))));
        }
        let mut segments = Vec::with_capacity(self.depth(index));
        self.append(index, &mut segments);
        Some((name, Cow::Owned(HierarchyPath(segments))))
    }

    fn parent_of(&self, name: &str, eligible: &dyn Fn(&str) -> bool) -> Option<&str> {
        if !self.cell_boundaries {
            return parent(self.path(name).into_owned(), self, eligible);
        }
        let mut index = self.by_name[name];
        if let Some(shared) = &self.shared {
            return shared.body.nearest(index, 0, &|parent| {
                let name = self.name_at(parent);
                eligible(name).then_some(name)
            });
        }
        while index != 0 {
            index = self.nodes[index].parent;
            if eligible(&self.nodes[index].name) {
                return Some(&self.nodes[index].name);
            }
        }
        None
    }

    fn relative_to(&self, owner: &str, child: &str) -> Result<String> {
        self.relative_ref(owner, child).map(Cow::into_owned)
    }

    fn relative_ref<'p>(&self, owner: &str, child: &'p str) -> Result<Cow<'p, str>> {
        if !self.cell_boundaries {
            return relative(&self.path(owner), &self.path(child)).map(Cow::Owned);
        }
        let owner_index = self.by_name[owner];
        let mut child_index = self.by_name[child];
        if let Some(shared) = &self.shared {
            let ancestor = shared.body.nearest(child_index, 0, &|parent| {
                (parent == owner_index).then_some(parent)
            });
            anyhow::ensure!(
                ancestor.is_some(),
                "component is outside its physical owner"
            );
            return Ok(Cow::Borrowed(
                child
                    .strip_prefix(owner)
                    .and_then(|tail| tail.strip_prefix('/'))
                    .expect("a typed ancestor is a canonical prefix"),
            ));
        }
        while child_index != 0 {
            child_index = self.nodes[child_index].parent;
            if child_index == owner_index {
                return Ok(Cow::Borrowed(
                    child
                        .strip_prefix(owner)
                        .and_then(|tail| tail.strip_prefix('/'))
                        .expect("a typed ancestor is a canonical prefix"),
                ));
            }
        }
        anyhow::bail!("component is outside its physical owner")
    }

    fn has_path(&self, key: &str) -> bool {
        self.by_name.contains_key(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bound_components_follow_canonical_order_under_generated_cells() {
        let specification = serde_json::from_value(serde_json::json!({
            "id": "test.order.v1",
            "revision": "1",
            "kind": "computer",
            "source": {"title": "Fixture", "reference": "test", "revision": "1"},
            "interfaces": {},
            "terminals": [],
            "modes": []
        }))
        .unwrap();
        let bound = Arc::new(BoundSpecification {
            specification,
            service_resources: Default::default(),
            facts: Default::default(),
            modes: Default::default(),
            cable: None,
            numa: None,
        });
        let root = HierarchyPath(vec![PathSegment::Instance {
            name: "site".into(),
        }]);
        let generated = [2, 9, 10].map(|index| {
            [
                PathSegment::Generate {
                    name: "rack".into(),
                    index: Some(index),
                },
                PathSegment::Instance {
                    name: "server".into(),
                },
            ]
        });
        let mut index = PlacedHierarchy::new(&root);
        let paths = generated
            .each_ref()
            .map(|local| root.joined(local).canonical());
        for (name, local) in paths.iter().zip(&generated) {
            let node = index.insert(name, 0, local).unwrap();
            if local != &generated[1] {
                index.bind(node, Arc::clone(&bound));
            }
        }
        index.bind(0, Arc::clone(&bound));
        index.order_components();
        let expected = crate::verilog::BoundComponents::from([
            (paths[0].clone(), Arc::clone(&bound)),
            (paths[2].clone(), Arc::clone(&bound)),
            (root.canonical(), Arc::clone(&bound)),
        ]);
        assert!(index
            .iter()
            .map(|(path, _)| path)
            .eq(expected.keys().map(String::as_str)));
        assert!(index.get(&paths[1]).is_none());
        assert!(index.get("missing").is_none());
        assert!(Arc::ptr_eq(index.get(&paths[0]).unwrap(), &bound));
        assert!(Arc::ptr_eq(index.get(&paths[2]).unwrap(), &bound));
    }

    #[test]
    fn placed_hierarchy_preserves_typed_splits_and_exact_ancestry() {
        let instance = |name: &str| PathSegment::Instance { name: name.into() };
        let root = HierarchyPath(vec![instance("site")]);
        let carrier = [instance("carrier")];
        let nested = [instance("chip")];
        let generated = [
            PathSegment::Generate {
                name: "carrier".into(),
                index: None,
            },
            instance("peer"),
        ];
        let compound = [instance("carrier"), instance("adaptor")];
        let mut hierarchy = PlacedHierarchy::new(&root);
        let mut flat = BTreeMap::from([(root.canonical(), root.clone())]);
        let carrier_path = root.joined(&carrier);
        let owner = hierarchy
            .insert(&carrier_path.canonical(), 0, &carrier)
            .unwrap();
        flat.insert(carrier_path.canonical(), carrier_path.clone());
        for (parent, typed, segments) in [
            (owner, &carrier_path, nested.as_slice()),
            (0, &root, generated.as_slice()),
        ] {
            let path = typed.joined(segments);
            hierarchy
                .insert(&path.canonical(), parent, segments)
                .unwrap();
            flat.insert(path.canonical(), path);
        }
        let check = |placed: &PlacedHierarchy<'_>, flat: &BTreeMap<String, HierarchyPath>| {
            for (name, path) in flat {
                assert_eq!(&*placed.path(name), path);
                assert_eq!(
                    placed.parent_of(name, &|_| true),
                    flat.parent_of(name, &|_| true)
                );
                for owner in flat.keys() {
                    assert_eq!(
                        placed.relative_to(owner, name).ok(),
                        flat.relative_to(owner, name).ok()
                    );
                }
            }
        };
        check(&hierarchy, &flat);
        assert!(hierarchy
            .relative_to("site/carrier", "site/carrier/peer")
            .is_err());
        let path = root.joined(&compound);
        hierarchy.insert(&path.canonical(), 0, &compound).unwrap();
        flat.insert(path.canonical(), path);
        check(&hierarchy, &flat);
        assert_eq!(
            hierarchy.parent_of("site/carrier/adaptor", &|_| true),
            Some("site/carrier")
        );
    }
    #[test]
    fn shared_export_ordinals_keep_the_actual_owner_and_defer_unproved_shapes() {
        let instance = |name: &str| PathSegment::Instance { name: name.into() };
        let root = HierarchyPath(vec![instance("site")]);
        let frames = [10, 2, 1, 0].map(|index| {
            [
                PathSegment::Generate {
                    name: "racks".into(),
                    index: Some(index),
                },
                instance("server"),
            ]
        });
        let leaf = [instance("chip")];
        let spare = [instance("spare")];
        let mut index = PlacedHierarchy::new(&root);
        let names = frames
            .each_ref()
            .map(|segments| root.joined(segments).canonical());
        for (i, (name, segments)) in names.iter().zip(&frames).enumerate() {
            let owner = index.insert(name, 0, segments).unwrap();
            if i != 2 {
                index.export_roots.insert(owner, TermKey(1));
            }
            if i >= 2 {
                index
                    .insert(&format!("{name}/spare"), owner, &spare)
                    .unwrap();
            }
            if i != 2 {
                index.insert(&format!("{name}/chip"), owner, &leaf).unwrap();
            }
        }

        let mut targets = ExportTargets::new(&index);
        let selector = ["chip".to_owned()];
        assert_eq!(
            targets.resolve(&names[0], &selector).unwrap(),
            format!("{}/chip", names[0])
        );
        assert_eq!(
            targets.resolve(&names[1], &selector).unwrap(),
            format!("{}/chip", names[1])
        );
        let fault = targets.resolve(&names[2], &selector).unwrap_err();
        assert_eq!(
            fault.to_string(),
            format!("missing or ambiguous component reference {}/chip", names[2])
        );
        // A stale offset points at the spare. The exact selector must still
        // resolve the actual target when traversal differs.
        assert_eq!(
            targets.resolve(&names[3], &selector).unwrap(),
            format!("{}/chip", names[3])
        );
        assert_eq!(targets.observations(), (3, 1));
    }
}
