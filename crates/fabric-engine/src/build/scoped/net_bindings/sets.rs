//! Match the original selector over module definitions, then disclose cable bindings once per
//! selected net and repeated child range. The saved model needs only each selected wire's name.
use super::{Bindings, FACT};
use crate::{
    build::{
        internal::LocalNet,
        scoped::block_inventory,
        set_nodes::{saved_cell_inventory, NetExports, RelSet, SetArena},
        wiring::WireSource,
        BuildCx, LocalCell,
    },
    model_store::StoredModel,
    term_graph::Val,
};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::{
    constraints::{BlockBus, BlockInventory, SetRef},
    constraints_paths::{Kind, NodeId, PathSets},
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn collect_wire_names(
    cx: &BuildCx<'_>,
    selectors: BTreeSet<&SetRef>,
    targets: &mut BTreeSet<(TermKey, String)>,
) -> Result<()> {
    let inventory = block_inventory(cx.design())?;
    for selector in selectors {
        let mut selected = PathSets::of_kind_at(
            &inventory,
            selector.scope,
            selector.compile()?,
            Kind::Net,
            u64::MAX,
        )?;
        ensure!(
            selected.digest() == selector.digest,
            "authored net selector differs from its evaluated members"
        );
        for i in 0..selected.node_count() {
            let node = selected.get(NodeId(u32::try_from(i)?));
            targets.extend(
                node.tails
                    .iter()
                    .map(|tail| (TermKey(node.term), tail.clone())),
            );
        }
    }
    Ok(())
}

#[derive(Serialize)]
pub(super) struct CableNode {
    term: u32,
    cables: BTreeMap<String, BTreeSet<String>>,
    runs: Vec<([u32; 2], String)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    groups: Vec<CableGroup>,
}

#[derive(Serialize)]
struct CableGroup {
    members: String,
    cables: BTreeSet<String>,
}

#[derive(Serialize)]
pub(super) struct AliasNode {
    term: u32,
    aliases: Vec<String>,
    runs: Vec<([u32; 2], String)>,
}

type ScopeSets = BTreeMap<u32, BTreeMap<String, String>>;

pub(crate) struct WireInventory {
    pub(crate) blocks: BlockInventory,
    pub(crate) cells: Vec<Vec<LocalCell>>,
    wires: BTreeMap<TermKey, Bindings>,
}

impl WireInventory {
    pub(crate) fn net_of(&self, term: TermKey, path: &str) -> Option<(LocalNet, u64)> {
        self.wires
            .get(&term)
            .and_then(|bindings| bindings.get(path))
            .map(|&(net, offset)| (LocalNet(net), offset))
    }

    fn locate_selector(
        &self,
        source: &impl WireSource,
        selector: &SetRef,
        arena: &mut SetArena,
        exports: &mut NetExports,
    ) -> Result<Option<RelSet>> {
        let selected = arena
            .add_ref(&self.blocks, selector, 0, &self.cells)?
            .context("saved net selector has no members")?;
        exports.relocate(arena, source, &selected, &mut |term, path| {
            Ok(self.net_of(term, path))
        })
    }
}

pub(crate) fn saved_wire_inventory(
    model: &fabric_model::normalized::Model,
    facts: impl IntoIterator<Item = (i64, impl AsRef<str>)>,
) -> Result<WireInventory> {
    let (mut inventory, slots) = saved_cell_inventory(model)?;
    let mut wire_points = BTreeMap::new();
    for (term, raw) in facts {
        let definition = inventory
            .terms
            .get_mut(usize::try_from(term)?)
            .context("saved wire bindings name a missing term")?;
        let bindings: Bindings = serde_json::from_str(raw.as_ref())?;
        // Indexed wire names are already resolved individually. The selector digest authenticates
        // the entire matching set, including which child cells contribute each name.
        definition.nets = bindings
            .keys()
            .map(|path| BlockBus {
                path: path.clone(),
                width: 0,
                offset: 0,
                upto: false,
            })
            .collect();
        wire_points.insert(TermKey(u32::try_from(term)?), bindings);
    }
    Ok(WireInventory {
        blocks: inventory,
        cells: slots,
        wires: wire_points,
    })
}

pub(super) fn disclosed_inventory(stored: &StoredModel) -> Result<WireInventory> {
    let facts = stored.graph.rows("term_fact");
    let bindings = facts.iter().filter_map(|row| match row.as_slice() {
        [Val::Int(term), Val::Text(name), Val::Text(raw)] if name == FACT => {
            Some((*term, raw.as_str()))
        }
        _ => None,
    });
    saved_wire_inventory(&stored.model, bindings)
}

/// Rebuild the authored membership before a saved model can disclose checks on those wires.
pub(crate) fn verify_selectors(stored: &StoredModel, capture: &super::Capture) -> Result<()> {
    use super::{ModelSource, NamedNetAncestry, ObjectKind};
    let mut selectors = capture
        .block_scopes()
        .flat_map(|(_, _, _, clauses)| clauses)
        .filter(|clause| clause.obligation.kind == ObjectKind::Net)
        .filter_map(|clause| clause.target_set.as_ref())
        .peekable();
    if selectors.peek().is_none() || !super::uniform_wiring(&stored.model) {
        return Ok(());
    }
    let inventory = disclosed_inventory(stored)?;
    let source = ModelSource::new(&stored.model, &stored.model);
    let ancestry = NamedNetAncestry::read(stored, &source)?;
    let source = source.with_named_net_ancestry(&ancestry);
    let mut arena = SetArena::new();
    let mut exports = NetExports::default();
    for selector in selectors {
        // A wire can leave its declaring scope. The traversal still checks each recorded
        // crossing and the digest of the complete set before returning an open result.
        inventory.locate_selector(&source, selector, &mut arena, &mut exports)?;
    }
    Ok(())
}

/// Check exact set membership against an already named output. Shapes that
/// only have a class projection never expand their placements here.
pub(in crate::build::scoped) fn names_within(
    stored: &StoredModel,
    selectors: Vec<&SetRef>,
    named: &BTreeSet<&str>,
) -> Result<Option<Vec<BTreeSet<String>>>> {
    let inventory = disclosed_inventory(stored)?;
    let mut arena = SetArena::new();
    let mut result = Vec::with_capacity(selectors.len());
    for selector in selectors {
        let set = arena
            .add_ref(&inventory.blocks, selector, 0, &inventory.cells)?
            .context("saved net selector has no members")?;
        let count = arena.count(&set.digest);
        if count > named.len() as u128 {
            return Ok(None);
        }
        let mut targets = BTreeSet::new();
        arena.visit_members(&set.digest, |chain, alias| {
            if let Some(alias) = alias {
                let path = chain
                    .iter()
                    .map(|&(term, cell)| stored.model.cells_of(term)[cell.index()].name.as_str())
                    .chain([alias])
                    .collect::<Vec<_>>()
                    .join("/");
                if named.contains(path.as_str()) {
                    targets.insert(path);
                }
            }
        });
        if targets.len() as u128 != count {
            return Ok(None);
        }
        result.push(targets);
    }
    Ok(Some(result))
}

pub(super) fn cable_sets(
    stored: &StoredModel,
    source: &impl WireSource,
    selectors: Vec<(TermKey, &SetRef)>,
    named: Vec<(TermKey, &str)>,
    mut cables_for: impl FnMut(TermKey, &str) -> Result<BTreeSet<String>>,
) -> Result<(
    ScopeSets,
    BTreeMap<String, CableNode>,
    BTreeMap<String, AliasNode>,
)> {
    let inventory = disclosed_inventory(stored)?;
    let mut arena = SetArena::new();
    let mut exports = NetExports::default();
    let mut net_of = |term, path: &str| Ok(inventory.net_of(term, path));
    let mut scopes = ScopeSets::new();
    let mut pending = Vec::new();
    let mut indices = std::collections::HashMap::new();
    for (owner, name) in named {
        use crate::build::constraints::{cell_index, resolve_through, term_in};
        use std::sync::Arc;
        let model = &stored.model;
        let at = resolve_through(model, owner, name, &mut |term| {
            Ok(Arc::clone(
                indices
                    .entry(term)
                    .or_insert_with(|| Arc::new(cell_index(model, term))),
            ))
        })?;
        let (term, chain, tail) = at.as_ref().map_or((owner, &[][..], name), |at| {
            (
                term_in(model, &at.chain),
                at.chain.as_slice(),
                at.tail.as_str(),
            )
        });
        let original = arena
            .model_term_net(model, owner, term, chain, tail)
            .context("saved stock selector has no members")?;
        let located = exports
            .relocate(&mut arena, source, &original, &mut net_of)?
            .context("saved stock selector has unproved exported members")?;
        scopes
            .entry(owner.0)
            .or_default()
            .insert(original.digest, located.digest.clone());
        pending.push(located.digest);
    }
    for (term, selector) in selectors {
        let set = inventory
            .locate_selector(source, selector, &mut arena, &mut exports)?
            .with_context(|| {
                format!(
                    "saved net selector {} has unproved exported members",
                    selector.digest
                )
            })?;
        scopes
            .entry(term.0)
            .or_default()
            .insert(selector.digest.clone(), set.digest.clone());
        pending.push(set.digest);
    }
    let mut nodes = BTreeMap::new();
    let mut pending_members = Vec::new();
    while let Some(digest) = pending.pop() {
        if nodes.contains_key(&digest) {
            continue;
        }
        let view = arena.view(&digest);
        let mut cables = BTreeMap::new();
        for tail in view.tails {
            let selected = cables_for(view.term, &tail)?;
            ensure!(
                !selected.is_empty(),
                "saved net selector {tail} has no proved cable"
            );
            cables.insert(tail, selected);
        }
        let runs = view
            .runs
            .into_iter()
            .map(|(run, child)| {
                pending.push(child.clone());
                ([run.start, run.end], child)
            })
            .collect();
        let mut groups = Vec::new();
        for group in arena.wire_groups(&digest) {
            let selected = cables_for(view.term, &group.first)?;
            ensure!(
                !selected.is_empty(),
                "saved net selector {} has no proved cable",
                group.first
            );
            pending_members.push(group.members.clone());
            groups.push(CableGroup {
                members: group.members.clone(),
                cables: selected,
            });
        }
        nodes.insert(
            digest,
            CableNode {
                term: view.term.0,
                cables,
                runs,
                groups,
            },
        );
    }
    let mut members = BTreeMap::new();
    while let Some(digest) = pending_members.pop() {
        if members.contains_key(&digest) {
            continue;
        }
        let view = arena.view(&digest);
        let runs = view
            .runs
            .into_iter()
            .map(|(run, child)| {
                pending_members.push(child.clone());
                ([run.start, run.end], child)
            })
            .collect();
        members.insert(
            digest,
            AliasNode {
                term: view.term.0,
                aliases: view.tails,
                runs,
            },
        );
    }
    Ok((scopes, nodes, members))
}
