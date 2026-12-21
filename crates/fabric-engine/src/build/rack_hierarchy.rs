//! Physical siblings whose intervening HDL scopes are transparent.
//!
//! The model retains the owning term. Its cell definitions and typed wire rows give the
//! ranks and the exact ancestry, including the local identity supplied by the elaborator.

use crate::build::parts::{bound_of, Bound, Parts};
use crate::build::{BuildCx, LocalCell};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{join, Model, RowKey, Table, TermKey, REL};
use fabric_model::schema::NodeKind;
use fabric_verilog::constraints::ConstraintProperty;
use fabric_verilog::identity::{cell_segments, elaborated_local_name};
use fabric_verilog::specification::ComponentKind;
use serde_json::Value;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, BinaryHeap},
    ops::Range,
    sync::OnceLock,
};

pub const FACT: &str = "ranked_rack_hierarchy_owner";

/// The unbound root or sole physical site can own a repeated physical frontier.
/// Check the actual child facts for implicit rows, specialized roles and authored order.
pub(super) fn source_owns_frontier(cx: &BuildCx<'_>, owner: TermKey) -> Result<bool> {
    let ids = cx.ids();
    let root = ids.root();
    if !cx.ranked_rack_hierarchy
        || (root != owner
            && (ids.block(root).cells.len() != 1 || ids.child(root, LocalCell(0)) != owner))
    {
        return Ok(false);
    }
    if cx.scoped().is_some_and(|evaluated| {
        evaluated
            .root
            .obligations
            .iter()
            .map(|row| row.property)
            .chain(evaluated.scoped.iter().map(|row| row.obligation.property))
            .any(|property| {
                matches!(
                    property,
                    ConstraintProperty::Row | ConstraintProperty::SiblingOrder
                )
            })
    }) {
        return Ok(false);
    }
    let mut seen = BTreeMap::new();
    let mut repeated = false;
    for index in 0..ids.block(owner).cells.len() {
        let child = ids.child(owner, LocalCell(index as u32));
        if let Some(&nonempty) = seen.get(&child) {
            repeated |= nonempty;
            continue;
        }
        let bound = cx.get::<Bound>(child)?;
        if bound_of(&bound)
            .is_some_and(|b| crate::verilog::hierarchy_node_kind(&b.specification).is_some())
        {
            return Ok(false);
        }
        let part = cx.get::<Parts>(child)?;
        if part.exposed.iter().any(|node| {
            node.plane.is_some()
                || !matches!(node.kind, NodeKind::Compute | NodeKind::Switch)
                    && !(root != owner && node.kind == NodeKind::Rack)
        }) {
            return Ok(false);
        }
        seen.insert(child, !part.exposed.is_empty());
    }
    Ok(repeated
        && cx
            .get::<super::internal::NvlinkPorts>(cx.internal_class(owner))?
            .chips
            .is_empty())
}

struct Child {
    slot: usize,
    start: usize,
    end: usize,
}

enum Class {
    Physical(NodeKind),
    Transparent {
        children: Vec<Child>,
        count: usize,
        slot_order: OnceLock<SlotOrder>,
    },
}

impl Class {
    fn count(&self) -> usize {
        match self {
            Self::Physical(_) => 1,
            Self::Transparent { count, .. } => *count,
        }
    }

    fn children(&self) -> &[Child] {
        match self {
            Self::Physical(_) => &[],
            Self::Transparent { children, .. } => children,
        }
    }
}

/// Select the lowest physical sibling rank in a range of raw cell slots.
/// Only a nonmonotone order needs the range-minimum index over the local definition.
enum SlotOrder {
    Monotone,
    Permuted { leaves: usize, minimum: Vec<usize> },
}

impl SlotOrder {
    fn new(children: &[Child]) -> Self {
        if children.windows(2).all(|pair| pair[0].slot < pair[1].slot) {
            return Self::Monotone;
        }
        let leaves = children.iter().map(|child| child.slot).max().unwrap() + 1;
        let mut minimum = vec![usize::MAX; 2 * leaves];
        for (rank, child) in children.iter().enumerate() {
            minimum[leaves + child.slot] = rank;
        }
        for i in (1..leaves).rev() {
            minimum[i] = minimum[2 * i].min(minimum[2 * i + 1]);
        }
        Self::Permuted { leaves, minimum }
    }

    fn first_in(&self, children: &[Child], span: Range<usize>) -> Option<usize> {
        match self {
            Self::Monotone => {
                let rank = children.partition_point(|child| child.slot < span.start);
                children
                    .get(rank)
                    .filter(|child| child.slot < span.end)
                    .map(|_| rank)
            }
            Self::Permuted { leaves, minimum } => {
                let mut start = span.start.min(*leaves) + leaves;
                let mut end = span.end.min(*leaves) + leaves;
                let mut rank = usize::MAX;
                while start < end {
                    if start % 2 != 0 {
                        rank = rank.min(minimum[start]);
                        start += 1;
                    }
                    if end % 2 != 0 {
                        end -= 1;
                        rank = rank.min(minimum[end]);
                    }
                    start /= 2;
                    end /= 2;
                }
                (rank != usize::MAX).then_some(rank)
            }
        }
    }
}

/// The ordered descendants of the saved physical owner. This builds one small index per
/// reachable term, even when each term has many repeated placements.
pub struct RackHierarchy<'a> {
    model: &'a Model,
    owner: TermKey,
    parent: &'a str,
    classes: BTreeMap<TermKey, Class>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RackNode {
    pub kind: NodeKind,
    pub path: String,
    pub local_id: String,
    pub sibling_order: u32,
}

impl<'a> RackHierarchy<'a> {
    pub fn from_model(model: &'a Model) -> Result<Option<Self>> {
        let Some(owner) = model.root_facts.get(FACT) else {
            return Ok(None);
        };
        let owner = TermKey(serde_json::from_value(owner.clone())?);
        let parent = if model.root == owner {
            ensure!(
                kind(model, owner)?.is_none(),
                "a bare hierarchy owner has a physical binding"
            );
            ""
        } else {
            let [cell] = model.cells_of(model.root) else {
                anyhow::bail!("a structural rack owner is the sole cell of the design");
            };
            ensure!(
                cell.child == owner && kind(model, owner)? == Some(ComponentKind::Datacenter),
                "the saved structural rack owner is not the physical site"
            );
            let root_nodes = model
                .rows
                .range(
                    RowKey {
                        term: model.root,
                        table: Table::GraphHierarchy,
                        key: String::new(),
                    }..,
                )
                .take_while(|(row, _)| {
                    row.term == model.root && row.table == Table::GraphHierarchy
                });
            let mut root_nodes = root_nodes.map(|(_, node)| node);
            let site_kind = serde_json::json!(NodeKind::Datacenter);
            ensure!(
                root_nodes
                    .next()
                    .is_some_and(|node| node["path"] == cell.name
                        && node["kind"] == site_kind
                        && node["parent_path"].is_null())
                    && root_nodes.next().is_none(),
                "the structural rack group has no unique physical site node"
            );
            &cell.name
        };
        ensure!(
            !model
                .root_facts
                .contains_key(crate::build::hierarchy_order::FACT)
                && !model
                    .terms
                    .values()
                    .any(|term| term.variant_of == Some(owner))
                && [Table::GraphHierarchy, Table::TopoHierarchy]
                    .into_iter()
                    .all(|table| {
                        !model
                            .rows
                            .range(
                                RowKey {
                                    term: owner,
                                    table,
                                    key: String::new(),
                                }..,
                            )
                            .next()
                            .is_some_and(|(key, _)| key.term == owner && key.table == table)
                    }),
            "the structural rack group also has explicit hierarchy"
        );
        let mut result = Self {
            model,
            owner,
            parent,
            classes: BTreeMap::new(),
        };
        result.read(owner, &mut BTreeSet::new())?;
        ensure!(!result.is_empty(), "a structural rack group has no racks");
        Ok(Some(result))
    }

    fn read(&mut self, term: TermKey, visiting: &mut BTreeSet<TermKey>) -> Result<usize> {
        if let Some(class) = self.classes.get(&term) {
            return Ok(class.count());
        }
        ensure!(visiting.insert(term), "cyclic structural rack hierarchy");
        let kind = kind(self.model, term)?;
        let physical = kind.and_then(crate::verilog::physical_kind);
        let frontier = physical.filter(|kind| {
            term != self.owner
                && matches!(kind, NodeKind::Switch | NodeKind::Compute | NodeKind::Rack)
        });
        let class = if let Some(kind) = frontier {
            Class::Physical(kind)
        } else {
            ensure!(
                term == self.owner || kind.and_then(crate::verilog::physical_kind).is_none(),
                "a structural rack group crosses another physical owner"
            );
            let mut ordered = Vec::new();
            for (slot, cell) in self.model.cells_of(term).iter().enumerate() {
                let count = self.read(cell.child, visiting)?;
                if count != 0 {
                    ordered.push((cell_segments(&cell.name)?, slot, count));
                }
            }
            ordered.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            ensure!(
                ordered.windows(2).all(|pair| pair[0].0 != pair[1].0),
                "duplicate structural rack cell identity"
            );
            let mut count = 0usize;
            let mut children = Vec::with_capacity(ordered.len());
            for (_, slot, length) in ordered {
                let end = count
                    .checked_add(length)
                    .context("rack sibling count overflow")?;
                children.push(Child {
                    slot,
                    start: count,
                    end,
                });
                count = end;
            }
            Class::Transparent {
                children,
                count,
                slot_order: OnceLock::new(),
            }
        };
        visiting.remove(&term);
        let count = class.count();
        self.classes.insert(term, class);
        Ok(count)
    }

    pub fn owner(&self) -> TermKey {
        self.owner
    }

    pub fn parent(&self) -> &str {
        self.parent
    }

    pub fn len(&self) -> usize {
        self.classes[&self.owner].count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) fn rack_terms(&self) -> impl Iterator<Item = u32> + '_ {
        self.classes.iter().filter_map(|(term, class)| {
            matches!(class, Class::Physical(NodeKind::Rack)).then_some(term.0)
        })
    }

    pub(super) fn frontier_kind(&self, term: TermKey) -> Option<&NodeKind> {
        match self.classes.get(&term) {
            Some(Class::Physical(kind)) => Some(kind),
            _ => None,
        }
    }

    /// Direct children in selected raw spans, in physical sibling order.
    pub(super) fn frontier_cells_in_spans(
        &self,
        term: TermKey,
        spans: Vec<Range<usize>>,
    ) -> impl Iterator<Item = LocalCell> + '_ {
        let class = &self.classes[&term];
        let children = class.children();
        let all = matches!(
            spans.as_slice(), [span] if span.start == 0 && span.end == self.model.cells_of(term).len()
        );
        let order = match class {
            Class::Transparent { slot_order, .. } if !all && !spans.is_empty() => {
                Some(slot_order.get_or_init(|| {
                    super::root_checks::count(|trips| {
                        trips.coverage_rank_slots += children.len() as u64
                    });
                    SlotOrder::new(children)
                }))
            }
            _ => None,
        };
        let mut ordinary = all.then(|| children.iter());
        let mut pending = BinaryHeap::new();
        let push = move |pending: &mut BinaryHeap<_>, span: Range<usize>| {
            if let Some(rank) = order.and_then(|order| order.first_in(children, span.clone())) {
                pending.push(Reverse((rank, span.start, span.end)));
            }
        };
        for span in spans {
            push(&mut pending, span);
        }
        std::iter::from_fn(move || {
            if let Some(iter) = ordinary.as_mut() {
                return iter.next().map(|child| LocalCell(child.slot as u32));
            }
            let Reverse((rank, start, end)) = pending.pop()?;
            let slot = children[rank].slot;
            push(&mut pending, start..slot);
            push(&mut pending, slot + 1..end);
            Some(LocalCell(slot as u32))
        })
    }

    /// Physical frontier types, each shared definition counted once.
    pub fn frontier_terms(&self) -> impl Iterator<Item = (u32, &NodeKind)> {
        self.classes.iter().filter_map(|(term, class)| match class {
            Class::Physical(kind) => Some((term.0, kind)),
            _ => None,
        })
    }

    /// A checked report may treat the marker as a representation detail once the
    /// authenticated specification bindings independently confirm the frontier kinds.
    pub fn verify_stored(stored: &'a crate::model_store::StoredModel) -> Result<()> {
        Self::verified(stored).map(|_| ())
    }

    /// The ranked frontier with the physical types checked against bound specifications.
    pub fn verified(stored: &'a crate::model_store::StoredModel) -> Result<Option<Self>> {
        let Some(racks) = Self::from_model(&stored.model)? else {
            return Ok(None);
        };
        for &term in racks.classes.keys() {
            let bound = stored
                .bindings
                .terms
                .get(&term)
                .map(|binding| {
                    let binding = stored
                        .bindings
                        .bindings
                        .get(binding)
                        .context("missing structural rack binding")?;
                    let id = binding["specification_id"]
                        .as_str()
                        .context("a structural rack binding lacks a specification")?;
                    let spec = stored
                        .bindings
                        .specifications
                        .get(id)
                        .context("missing structural rack specification")?;
                    if let Some(Class::Physical(expected)) = racks.classes.get(&term) {
                        let spec: fabric_verilog::specification::ComponentSpecification =
                            serde_json::from_value(spec.clone())?;
                        ensure!(crate::verilog::hierarchy_node_kind(&spec).as_ref() == Some(expected),
                            "physical hierarchy kind differs from the bound specification of term {}", term.0);
                    }
                    Ok::<ComponentKind, anyhow::Error>(serde_json::from_value(
                        spec["kind"].clone(),
                    )?)
                })
                .transpose()?;
            ensure!(
                kind(&stored.model, term)? == bound,
                "structural rack kind differs from the bound specification of term {}",
                term.0
            );
        }
        Ok(Some(racks))
    }

    /// Select a physical node by its sibling rank.
    pub fn at(&self, rank: usize) -> Result<RackNode> {
        ensure!(rank < self.len(), "rack sibling rank is out of bounds");
        let (mut term, mut remaining) = (self.owner, rank);
        let mut local = String::new();
        loop {
            let children = self.classes[&term].children();
            let child = &children[children.partition_point(|child| child.end <= remaining)];
            let cell = &self.model.cells_of(term)[child.slot];
            local = join(&local, &cell.name);
            term = cell.child;
            remaining -= child.start;
            if let Class::Physical(kind) = &self.classes[&term] {
                let id = elaborated_local_name(&cell_segments(&cell.name)?)
                    .context("a structural rack has no local identity")?;
                return Ok(RackNode {
                    kind: kind.clone(),
                    path: join(self.parent, &local),
                    local_id: id,
                    sibling_order: u32::try_from(rank)?,
                });
            }
        }
    }

    /// Resolve the exact hierarchy node of a path without visiting its siblings.
    pub fn node(&self, path: &str) -> Result<Option<RackNode>> {
        let Some(local) = self.local_path(path) else {
            return Ok(None);
        };
        let Some(chain) = self.model.chain_of_path_from(self.owner, local) else {
            return Ok(None);
        };
        let (mut term, mut rank) = (self.owner, 0);
        for slot in chain {
            let Some(child) = self.classes[&term]
                .children()
                .iter()
                .find(|child| child.slot == slot as usize)
            else {
                return Ok(None);
            };
            term = self.model.cells_of(term)[child.slot].child;
            rank += child.start;
        }
        if matches!(self.classes[&term], Class::Physical(_)) {
            let node = self.at(rank)?;
            return Ok((node.path == path).then_some(node));
        }
        Ok(None)
    }

    pub(crate) fn projected_rows<'p>(
        &self,
        paths: impl IntoIterator<Item = &'p str>,
    ) -> Result<Vec<(String, Value)>> {
        let mut rows = Vec::new();
        for path in paths {
            if let Some(node) = self.node(path)? {
                let key = crate::normalize::ordinal(u64::from(node.sibling_order));
                rows.push((key, self.relative(node)?));
            }
        }
        Ok(rows)
    }

    fn local_path<'p>(&self, path: &'p str) -> Option<&'p str> {
        if self.parent.is_empty() {
            Some(path)
        } else {
            path.strip_prefix(self.parent)?.strip_prefix('/')
        }
    }

    pub(crate) fn relative(&self, node: RackNode) -> Result<Value> {
        if self.parent.is_empty() {
            return Ok(self.absolute(node));
        }
        let local = self
            .local_path(&node.path)
            .context("physical node has a different parent")?;
        Ok(row(
            node.local_id,
            &format!("{REL}/{local}"),
            Some(&REL.to_string()),
            node.kind,
        ))
    }

    pub(crate) fn absolute(&self, node: RackNode) -> Value {
        row(
            node.local_id,
            &node.path,
            (!self.parent.is_empty()).then_some(self.parent),
            node.kind,
        )
    }
}

fn row(local_id: String, path: &str, parent: Option<&str>, kind: NodeKind) -> Value {
    serde_json::json!({"local_id": local_id, "path": path, "parent_path": parent,
        "kind": kind, "sibling_order": null, "traversal_order": null})
}

fn kind(model: &Model, term: TermKey) -> Result<Option<ComponentKind>> {
    let key = RowKey {
        term,
        table: Table::Nets,
        key: String::new(),
    };
    Ok(model
        .rows
        .get(&key)
        .and_then(|record| record.get("kind"))
        .map(|value| serde_json::from_value(value.clone()))
        .transpose()?)
}
