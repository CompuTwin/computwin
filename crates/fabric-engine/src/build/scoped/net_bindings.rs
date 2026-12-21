//! Resolve a Tcl net name through the same saved wiring that connects component terminals.
use super::evaluation_capture::Capture;
use crate::build::{
    constraints::{cell_index, resolve_from, resolve_through, selected_wire, term_in, term_of},
    internal::LocalNet,
    routes::ModelSource,
    wiring::{climb_and_resolve_named_net, named_net_export_in, render_chain, WireSource},
    BuildCx,
};
use crate::{model_store::StoredModel, term_graph::chains::ChainSource};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{join, Model, Table, TermKey};
use fabric_verilog::{
    constraints::{ClauseTarget, Evaluated, ObjectKind, SetRef},
    specification::ComponentKind,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

mod ancestry;
pub(crate) mod installed_stock;
mod sets;
pub(crate) use ancestry::NamedNetAncestry;
pub(super) use sets::names_within;
pub(crate) use sets::{saved_wire_inventory, verify_selectors};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum NetTarget<'a> {
    Name(&'a str),
    Set(&'a SetRef),
}

pub(crate) const FACT: &str = "constrained_net_bindings";

// A source spelling identifies a wire by its local net class and offset in the declaring term.
type Bindings = BTreeMap<String, (u32, u64)>;
type Cables = BTreeMap<String, BTreeSet<String>>;
type NetPoint = (LocalNet, u64);
type OpenExports<'a> = BTreeMap<TermKey, BTreeMap<(TermKey, &'a str, NetPoint), String>>;

enum CableSelection {
    Closed(BTreeSet<String>),
    Export(NetPoint),
}

impl CableSelection {
    fn closed(self) -> Option<BTreeSet<String>> {
        match self {
            Self::Closed(cables) => Some(cables),
            Self::Export(_) => None,
        }
    }
}

pub(crate) fn uniform_wiring(model: &Model) -> bool {
    let wiring_table = |table| matches!(table, Table::Nets | Table::Faces);
    model.variant_contexts.is_empty()
        && !model
            .context_overrides
            .iter()
            .any(|entry| wiring_table(entry.table))
        && !model
            .placement_overrides
            .iter()
            .any(|entry| wiring_table(entry.table))
}

pub(crate) fn write(
    cx: &BuildCx<'_>,
    evaluated: &Evaluated,
    model: &Model,
    graph: &mut crate::term_graph::TermGraphs,
) -> Result<()> {
    if !uniform_wiring(model) {
        return Ok(());
    }
    let mut targets: BTreeSet<_> = evaluated
        .root
        .obligations
        .iter()
        .filter(|clause| clause.kind == ObjectKind::Net)
        .map(|clause| (model.root, clause.target.clone()))
        .collect();
    let mut selectors = BTreeSet::new();
    for clause in &evaluated.scoped {
        if clause.obligation.kind == ObjectKind::Net {
            match &clause.obligation.target {
                ClauseTarget::Name(name) => {
                    targets.insert((TermKey(clause.term), name.clone()));
                }
                ClauseTarget::Set(selector) => {
                    selectors.insert(selector);
                }
            }
        }
    }
    if !selectors.is_empty() {
        sets::collect_wire_names(cx, selectors, &mut targets)?;
    }
    let mut terms = BTreeMap::<TermKey, Bindings>::new();
    for (scope, target) in targets {
        let at = resolve_from(cx, scope, &target)?;
        let (term, name) = at.as_ref().map_or((scope, target.as_str()), |at| {
            (term_of(cx.ids(), &at.chain), at.tail.as_str())
        });
        if let Some(wire) = selected_wire(cx, term, name) {
            let Some(coordinate) = cx.design().nets.types[cx.ids().name(term)].class_of_wire(wire)
            else {
                return Ok(());
            };
            terms
                .entry(term)
                .or_default()
                .insert(name.to_owned(), coordinate);
        } else if !name.contains('[') {
            let module = &cx.design().modules[cx.ids().name(term)];
            let net_types = &cx.design().nets.types[cx.ids().name(term)];
            let mut matched_bus = false;
            for (id, net) in &module.netnames {
                if fabric_verilog::identity::escape(id) == name && net.bits.len() > 1 {
                    matched_bus = true;
                    let width = net.bits.len();
                    for (pos, bit) in net.bits.iter().enumerate() {
                        if let fabric_verilog::elaborate::Bit::Wire(w) = bit {
                            let index = net.offset
                                + if net.upto == 0 {
                                    pos as i64
                                } else {
                                    (width - 1 - pos) as i64
                                };
                            let Some(coordinate) = net_types.class_of_wire(w) else {
                                return Ok(());
                            };
                            terms
                                .entry(term)
                                .or_default()
                                .insert(format!("{name}[{index}]"), coordinate);
                        }
                    }
                    break;
                }
            }
            if !matched_bus {
                return Ok(());
            }
        } else {
            return Ok(());
        }
    }
    ancestry::write(cx, model, &terms, graph)?;
    for (term, bindings) in terms {
        graph.set_term_fact(i64::from(term.0), FACT, serde_json::to_string(&bindings)?);
    }
    Ok(())
}

pub(crate) fn cables(stored: &StoredModel) -> Result<serde_json::Value> {
    let capture = Capture::read(stored)?.context("the saved net names have no evaluated Tcl")?;
    let model = &stored.model;
    let source = ModelSource::new(model, model);
    let ancestry = NamedNetAncestry::read(stored, &source)?;
    let source = source.with_named_net_ancestry(&ancestry);
    let mut indices = HashMap::new();
    let mut definitions = BTreeMap::<TermKey, Bindings>::new();
    let request = stored
        .producer
        .contains_key(installed_stock::request::FACT)
        .then(|| capture.scoped_request_stock(model))
        .transpose()?
        .flatten();
    let (blocks, stock_names) = if let Some((_, (term, ref clause))) = request {
        (
            BTreeMap::from([(term, BTreeSet::from([NetTarget::Name(&clause.target)]))]),
            vec![(term, clause.clone())],
        )
    } else {
        let blocks = capture.block_nets(model)?;
        let mut stock_names = capture.installed_cable_stock_scopes(model)?;
        stock_names.extend(capture.installed_cable_stock_preferences(model)?);
        (blocks, stock_names)
    };
    let stock_names: BTreeSet<_> = stock_names
        .into_iter()
        .map(|(term, clause)| (term, clause.target))
        .collect();
    ensure!(
        blocks.is_empty() || uniform_wiring(model),
        "saved block net bindings have placement-specific wiring"
    );
    let mut cables_for = |scope, target: &str| -> Result<CableSelection> {
        let at = resolve_through(model, scope, target, &mut |term| {
            Ok(Arc::clone(
                indices
                    .entry(term)
                    .or_insert_with(|| Arc::new(cell_index(model, term))),
            ))
        })?;
        let (term, chain, name) = at.as_ref().map_or((scope, &[][..], target), |at| {
            (
                term_in(model, &at.chain),
                at.chain.as_slice(),
                at.tail.as_str(),
            )
        });
        if let std::collections::btree_map::Entry::Vacant(entry) = definitions.entry(term) {
            let aliases = stored
                .graph
                .term_fact(i64::from(term.0), FACT)
                .with_context(|| format!("no wire binding for {target}"))?;
            entry.insert(serde_json::from_str(aliases)?);
        }
        let &(class, offset) = definitions[&term]
            .get(name)
            .with_context(|| format!("no wire binding for {target}"))?;
        let pins = source.pins(term)?;
        ensure!(
            (class as usize) < pins.nets.len(),
            "invalid net class for {target}"
        );
        let cells: Vec<_> = chain.iter().map(|&(_, cell)| cell).collect();
        let net = LocalNet(class);
        if scope != model.root {
            if let Some(wire) = named_net_export_in(&source, scope, &cells, net, offset)? {
                return Ok(CableSelection::Export(wire));
            }
        }
        let ends = climb_and_resolve_named_net(&source, scope, &cells, net, offset)?;
        Ok(CableSelection::Closed(
            ends.into_iter()
                .filter(|end| end.kind == ComponentKind::Cable)
                .map(|end| render_chain(&source, scope, &end.leaf.chain))
                .collect(),
        ))
    };
    let mut root = BTreeMap::new();
    for target in capture.named_root_nets() {
        let cables = cables_for(model.root, target)?
            .closed()
            .with_context(|| leaves_block(model, model.root, target))?;
        root.insert(target.to_owned(), cables);
    }
    if blocks.is_empty() {
        return Ok(serde_json::to_value(root)?);
    }
    let mut block_cables = BTreeMap::<u32, Cables>::new();
    let mut open = OpenExports::new();
    let mut selectors = Vec::new();
    let mut named_stock = Vec::new();
    for (term, targets) in blocks {
        let mut cables = Cables::new();
        for target in targets {
            match target {
                NetTarget::Name(name) => {
                    let wire = match cables_for(term, name)? {
                        CableSelection::Closed(local) => {
                            cables.insert(name.to_owned(), local);
                            continue;
                        }
                        CableSelection::Export(wire) => wire,
                    };
                    if stock_names.contains(&(term, name.to_owned())) {
                        named_stock.push((term, name));
                        continue;
                    }
                    if model.placement_counts.get(&term) != Some(&1) {
                        open.entry(term)
                            .or_default()
                            .insert((term, name, wire), name.to_owned());
                        continue;
                    }
                    let placement = model
                        .family_path_at(term, 0)?
                        .with_context(|| leaves_block(model, term, name))?;
                    let absolute = join(&placement, name);
                    if let std::collections::btree_map::Entry::Vacant(entry) = root.entry(absolute)
                    {
                        let resolved = cables_for(model.root, entry.key())?
                            .closed()
                            .with_context(|| leaves_block(model, model.root, entry.key()))?;
                        entry.insert(resolved);
                    }
                }
                NetTarget::Set(selector) => selectors.push((term, selector)),
            }
        }
        if !cables.is_empty() {
            block_cables.insert(term.0, cables);
        }
    }
    if !open.is_empty() {
        let mut lifted = close_repeated_exports(model, open, &mut cables_for)?;
        if let Some(absolute) = lifted.remove(&model.root) {
            root.extend(absolute);
        }
        for (term, cables) in lifted {
            block_cables.entry(term.0).or_default().extend(cables);
        }
    }
    let mut report = serde_json::json!({"root": root, "blocks": block_cables});
    if !selectors.is_empty() || !named_stock.is_empty() {
        let (sets, nodes, members) =
            sets::cable_sets(stored, &source, selectors, named_stock, |term, name| {
                cables_for(term, name)?
                    .closed()
                    .with_context(|| leaves_block(model, term, name))
            })?;
        report["sets"] = serde_json::to_value(sets)?;
        report["nodes"] = serde_json::to_value(nodes)?;
        if !members.is_empty() {
            report["members"] = serde_json::to_value(members)?;
        }
    }
    Ok(report)
}

fn leaves_block(model: &Model, term: TermKey, target: &str) -> String {
    format!(
        "saved net selector {target} can leave its declaring block {}",
        model.terms[&term].label
    )
}

/// Carry an open selector through immediate child cells once per enclosing
/// definition. Its first closed ancestor supplies paths relative to that
/// ancestor, so one row still serves every placement of a repeated enclosure.
fn close_repeated_exports(
    model: &Model,
    mut open: OpenExports<'_>,
    mut cables_for: impl FnMut(TermKey, &str) -> Result<CableSelection>,
) -> Result<BTreeMap<TermKey, Cables>> {
    let mut closed = BTreeMap::<TermKey, Cables>::new();
    for term in model.terms_bottom_up() {
        if model
            .placement_counts
            .get(&term)
            .copied()
            .unwrap_or_default()
            == 0
        {
            continue;
        }
        let mut still_open = open.remove(&term).unwrap_or_default();
        for cell in model.cells_of(term) {
            let Some(exports) = open.get(&cell.child) else {
                continue;
            };
            for (&(author, name, _), relative) in exports {
                let path = join(&cell.name, relative);
                match cables_for(term, &path)? {
                    CableSelection::Closed(cables) => {
                        closed.entry(term).or_default().insert(path, cables);
                    }
                    CableSelection::Export(wire) => {
                        // Distinct boundary wires retain independent ancestor
                        // bindings. Equal-wire aliases need a shared path node
                        // before they can both be carried to the next term.
                        ensure!(
                            still_open.insert((author, name, wire), path).is_none(),
                            "{}",
                            leaves_block(model, author, name)
                        );
                    }
                }
            }
        }
        if !still_open.is_empty() {
            open.insert(term, still_open);
        }
    }
    Ok(closed)
}
