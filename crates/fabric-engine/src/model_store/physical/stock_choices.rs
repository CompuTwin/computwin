//! Replay non-selected stock alternatives for mode and optical rejections during rack search.
use super::*;
use crate::build::{
    fixed_routes_terms,
    internal::{End, LocalNet, LocalPin, NetEnd, PinsOf},
    passive_requirements::{self, stock_modes, stock_modes::Decision, ModeSource},
    routes::ModelSource,
    scoped::{
        evaluation_capture::Capture,
        net_bindings::{self, NamedNetAncestry},
    },
    wiring::{Attached, ExportMap, Held, Structure, WireSource},
};
use crate::verilog_constraints::{ConstraintRejection, PortChoice};
use crate::verilog_link_requests::{candidate_count, stock_picks, Slot};
use fabric_verilog::{
    constraints::{ConstraintObligation, ConstraintSet, SetRef},
    specification::{BoundSpecification, ComponentKind},
};
use std::sync::Arc;

struct SyntheticNode {
    real_term: TermKey,
    children: BTreeMap<LocalCell, TermKey>,
    pins: Option<Arc<PinsOf>>,
    exports: Option<Arc<ExportMap>>,
}

struct CandidateSource<'a> {
    base: &'a ModelSource<'a>,
    model: &'a Model,
    root_children: BTreeMap<LocalCell, TermKey>,
    root_pins: Option<Arc<PinsOf>>,
    nodes: Vec<SyntheticNode>,
    base_offset: u32,
    adjusted_counts: BTreeMap<TermKey, u128>,
}

impl<'a> CandidateSource<'a> {
    fn for_ports(
        stored: &StoredModel,
        model: &'a Model,
        base: &'a ModelSource<'a>,
        optimum_ports: &[PortChoice],
        cand_ports: &[PortChoice],
        bounds: &mut BTreeMap<TermKey, Arc<BoundSpecification>>,
    ) -> Result<Self> {
        ensure!(
            cand_ports.len() == optimum_ports.len(),
            "persisted port candidate differs from winning slot count"
        );
        let mut resolver = ModelResolver::new(model);
        let base_term_of = |term: TermKey| -> Result<TermKey> {
            Ok(model
                .terms
                .get(&term)
                .context("missing port candidate term")?
                .variant_of
                .unwrap_or(term))
        };
        let mut by_owner: BTreeMap<&str, (TermKey, BTreeMap<LocalPin, LocalPin>)> = BTreeMap::new();
        for (win, cand) in optimum_ports.iter().zip(cand_ports) {
            ensure!(
                win.owner == cand.owner
                    && win.interface == cand.interface
                    && win.position == cand.position,
                "persisted port candidate differs from winning slot identity"
            );
            if win.terminal == cand.terminal {
                continue;
            }
            let base_term = if let Some((base_term, _)) = by_owner.get(cand.owner.as_str()) {
                *base_term
            } else {
                let at = resolver.resolve_instance(&cand.owner)?;
                ensure!(!at.chain.is_empty(), "ranked port owner has no placement");
                let base_term = base_term_of(at.term)?;
                if let std::collections::btree_map::Entry::Vacant(entry) = bounds.entry(base_term) {
                    entry.insert(Arc::new(ranked_fixed_routes::installation::bound(
                        model,
                        &stored.bindings,
                        base_term,
                    )?));
                }
                base_term
            };
            let bound = &bounds[&base_term];
            ensure!(
                win.specification == bound.specification.id
                    && cand.specification == bound.specification.id,
                "persisted port candidate specification differs from owner specification"
            );
            let pin_of = |terminal: &str| -> Result<LocalPin> {
                let idx = bound
                    .specification
                    .terminals
                    .iter()
                    .position(|t| t.id == terminal)
                    .with_context(|| format!("port candidate terminal {terminal} is missing"))?;
                Ok(LocalPin(u32::try_from(idx)?))
            };
            let win_pin = pin_of(&win.terminal)?;
            let cand_pin = pin_of(&cand.terminal)?;
            let (_, pin_map) = by_owner
                .entry(cand.owner.as_str())
                .or_insert_with(|| (base_term, BTreeMap::new()));
            ensure!(
                pin_map.insert(win_pin, cand_pin).is_none(),
                "duplicate winning pin in port candidate substitution"
            );
        }

        let max_term = model
            .terms
            .keys()
            .chain(model.placement_counts.keys())
            .map(|t| t.0)
            .max()
            .unwrap_or(0);
        let base_offset = max_term
            .checked_add(1)
            .context("synthetic term key overflow")?;
        let mut root_children = BTreeMap::new();
        let mut root_pins: Option<Arc<PinsOf>> = None;
        let mut nodes: Vec<SyntheticNode> = Vec::new();
        let mut adjusted_counts = BTreeMap::new();
        let mut prefix_to_syn: BTreeMap<Vec<LocalCell>, TermKey> = BTreeMap::new();
        let mut modified_pins_nodes: BTreeSet<Option<usize>> = BTreeSet::new();

        for (owner, (base_term, pin_map)) in by_owner {
            let at = resolver.resolve_instance(owner)?;
            let len = at.chain.len();
            ensure!(len >= 1, "ranked port owner has no placement");
            let mut parent_syn: Option<usize> = None;
            let mut prefix = Vec::with_capacity(len - 1);
            for depth in 0..(len - 1) {
                let cell = at.chain[depth].1;
                let child_real = base_term_of(at.chain[depth + 1].0)?;
                prefix.push(cell);
                let syn_idx = if let Some(&syn) = prefix_to_syn.get(&prefix) {
                    (syn.0 - base_offset) as usize
                } else {
                    let idx = nodes.len();
                    let syn = TermKey(
                        base_offset
                            .checked_add(u32::try_from(idx)?)
                            .context("synthetic term key overflow")?,
                    );
                    nodes.push(SyntheticNode {
                        real_term: child_real,
                        children: BTreeMap::new(),
                        pins: None,
                        exports: None,
                    });
                    if let Some(p_idx) = parent_syn {
                        nodes[p_idx].children.insert(cell, syn);
                    } else {
                        root_children.insert(cell, syn);
                    }
                    adjusted_counts.insert(syn, 1);
                    if let Some(&orig) = model.placement_counts.get(&child_real) {
                        let entry = adjusted_counts.entry(child_real).or_insert(orig);
                        *entry = entry
                            .checked_sub(1)
                            .context("synthetic placement count underflow")?;
                    }
                    prefix_to_syn.insert(prefix.clone(), syn);
                    idx
                };
                parent_syn = Some(syn_idx);
            }

            let owner_cell = at.chain[len - 1].1;
            let real_parent = base_term_of(at.chain[len - 1].0)?;
            let pins_slot = match parent_syn {
                None => &mut root_pins,
                Some(idx) => &mut nodes[idx].pins,
            };
            if pins_slot.is_none() {
                *pins_slot = Some(Arc::new((*base.pins(real_parent)?).clone()));
            }
            let pins = Arc::make_mut(pins_slot.as_mut().expect("initialized parent pins"));
            for net in &mut pins.nets {
                let needs_split = net.ends.iter().any(|e| {
                    matches!(
                        e.end,
                        End::Part { cell, pin }
                            if cell == owner_cell
                                && (0..e.len).any(|k| {
                                    pin_map.contains_key(&LocalPin(pin.0 + k as u32))
                                })
                    )
                });
                if !needs_split {
                    continue;
                }
                let mut updated = Vec::with_capacity(net.ends.len());
                for end in std::mem::take(&mut net.ends) {
                    match end.end {
                        End::Part { cell, pin }
                            if cell == owner_cell
                                && (0..end.len)
                                    .any(|k| pin_map.contains_key(&LocalPin(pin.0 + k as u32))) =>
                        {
                            for k in 0..end.len {
                                let orig = LocalPin(pin.0 + k as u32);
                                let mapped = pin_map.get(&orig).copied().unwrap_or(orig);
                                updated.push(NetEnd {
                                    offset: end.offset + k,
                                    len: 1,
                                    end: End::Part { cell, pin: mapped },
                                });
                            }
                        }
                        _ => updated.push(end),
                    }
                }
                net.ends = updated;
            }
            modified_pins_nodes.insert(parent_syn);

            if bounds[&base_term].specification.kind == ComponentKind::NicController {
                let mut depth = len;
                loop {
                    depth = depth
                        .checked_sub(1)
                        .context("ranked NIC has no fixed wrapper export")?;
                    let (step_parent, _) = at.chain[depth];
                    match base.kind(base_term_of(step_parent)?)? {
                        None => continue,
                        Some(ComponentKind::Computer) => break,
                        Some(_) => bail!("ranked port export is not a computer boundary"),
                    }
                }
                let computer_prefix: Vec<LocalCell> =
                    at.chain[..depth].iter().map(|&(_, c)| c).collect();
                let syn_computer = prefix_to_syn[&computer_prefix];
                let comp_idx = (syn_computer.0 - base_offset) as usize;
                let real_computer = nodes[comp_idx].real_term;
                if nodes[comp_idx].exports.is_none() {
                    nodes[comp_idx].exports =
                        Some(Arc::new((*base.exports(real_computer)?).clone()));
                }
                let exports = Arc::make_mut(
                    nodes[comp_idx]
                        .exports
                        .as_mut()
                        .expect("initialized exports"),
                );
                let wrapper_chain: Vec<LocalCell> =
                    at.chain[depth..].iter().map(|&(_, c)| c).collect();
                for (_outer_pin, (below, inner_pin)) in exports.iter_mut() {
                    if below.as_slice() == wrapper_chain.as_slice() {
                        if let Some(&mapped) = pin_map.get(inner_pin) {
                            *inner_pin = mapped;
                        }
                    }
                }
            }
        }

        for idx in modified_pins_nodes {
            match idx {
                None => Arc::make_mut(root_pins.as_mut().expect("initialized root pins")).index(),
                Some(i) => {
                    Arc::make_mut(nodes[i].pins.as_mut().expect("initialized node pins")).index()
                }
            }
        }

        Ok(Self {
            base,
            model,
            root_children,
            root_pins,
            nodes,
            base_offset,
            adjusted_counts,
        })
    }

    fn synthetic(&self, term: TermKey) -> Option<&SyntheticNode> {
        term.0
            .checked_sub(self.base_offset)
            .and_then(|idx| self.nodes.get(idx as usize))
    }

    fn real_term(&self, term: TermKey) -> TermKey {
        self.synthetic(term).map_or(term, |node| node.real_term)
    }

    fn placement_count(&self, term: TermKey) -> Option<u128> {
        self.adjusted_counts
            .get(&term)
            .copied()
            .or_else(|| self.model.placement_counts.get(&term).copied())
    }
}

impl Structure for CandidateSource<'_> {
    fn root(&self) -> TermKey {
        self.base.root()
    }

    fn child(&self, term: TermKey, cell: LocalCell) -> TermKey {
        if term == self.base.root() {
            if let Some(&syn) = self.root_children.get(&cell) {
                return syn;
            }
        } else if let Some(node) = self.synthetic(term) {
            if let Some(&syn) = node.children.get(&cell) {
                return syn;
            }
            return self.base.child(node.real_term, cell);
        }
        self.base.child(term, cell)
    }

    fn render_cell(&self, term: TermKey, cell: LocalCell) -> String {
        self.base.render_cell(self.real_term(term), cell)
    }

    fn cell_count(&self, term: TermKey) -> usize {
        self.base.cell_count(self.real_term(term))
    }
}

impl WireSource for CandidateSource<'_> {
    fn named_net_above(
        &self,
        parent: TermKey,
        cell: LocalCell,
        net: LocalNet,
        offset: u64,
    ) -> Result<Option<(LocalNet, u64)>> {
        self.base
            .named_net_above(self.real_term(parent), cell, net, offset)
    }

    fn named_net_has_exit(&self, term: TermKey, net: LocalNet, offset: u64) -> Result<bool> {
        self.base
            .named_net_has_exit(self.real_term(term), net, offset)
    }

    fn pins(&self, term: TermKey) -> Result<Held<'_, PinsOf>> {
        if term == self.base.root() {
            if let Some(pins) = &self.root_pins {
                return Ok(Held::Borrowed(pins));
            }
        } else if let Some(node) = self.synthetic(term) {
            if let Some(pins) = &node.pins {
                return Ok(Held::Borrowed(pins));
            }
        }
        self.base.pins(self.real_term(term))
    }

    fn exports(&self, term: TermKey) -> Result<Held<'_, ExportMap>> {
        if let Some(node) = self.synthetic(term) {
            if let Some(exports) = &node.exports {
                return Ok(Held::Borrowed(exports));
            }
        }
        self.base.exports(self.real_term(term))
    }

    fn kind(&self, term: TermKey) -> Result<Option<ComponentKind>> {
        self.base.kind(self.real_term(term))
    }

    fn terminal_id(&self, term: TermKey, pin: LocalPin) -> Result<String> {
        self.base.terminal_id(self.real_term(term), pin)
    }

    fn cable_partner(&self, term: TermKey, pin: LocalPin) -> Result<Option<LocalPin>> {
        self.base.cable_partner(self.real_term(term), pin)
    }

    fn panel_across(&self, term: TermKey, pin: LocalPin) -> Result<Option<LocalPin>> {
        self.base.panel_across(self.real_term(term), pin)
    }
}

impl ModeSource for CandidateSource<'_> {
    fn definition(&self, term: TermKey) -> &str {
        self.base.definition(self.real_term(term))
    }

    fn first_placement(&self, term: TermKey) -> Option<String> {
        self.base.first_placement(self.real_term(term))
    }
}

fn named_ends_in(
    stored: &StoredModel,
    resolver: &mut ModelResolver<'_>,
    src: &impl ModeSource,
    stored_wire_nets: &mut BTreeMap<TermKey, BTreeMap<String, (u32, u64)>>,
    name: &str,
    owner: Option<&[LocalCell]>,
) -> Result<Option<Vec<Attached>>> {
    let by_term = resolver.resolve(name)?;
    if let std::collections::btree_map::Entry::Vacant(entry) = stored_wire_nets.entry(by_term.term)
    {
        let raw = stored
            .graph
            .term_fact(i64::from(by_term.term.0), net_bindings::FACT)
            .context("ranked stock mode net has no saved identity")?;
        entry.insert(serde_json::from_str(raw)?);
    }
    let &(class, offset) = stored_wire_nets[&by_term.term]
        .get(&by_term.rest)
        .context("ranked stock mode net has no saved coordinate")?;
    ensure!(
        (class as usize) < src.pins(by_term.term)?.nets.len(),
        "invalid ranked stock mode net class"
    );
    ensure!(
        src.holds_chain(&by_term.chain),
        "ranked stock mode net has a different owner"
    );
    let path: Vec<_> = by_term.chain.iter().map(|&(_, cell)| cell).collect();
    if let Some(owner) = owner {
        ensure!(
            path.starts_with(owner),
            "saved ranked stock mode net lies outside its declaring block"
        );
    }
    passive_requirements::scoped_wire_ends(src, src.root(), &path, LocalNet(class), offset)
}

fn ranked_net_set_wires(
    stored: &StoredModel,
    capture: &Capture,
    source: &ModelSource<'_>,
    rules: Vec<(&SetRef, &ConstraintObligation)>,
    requests: &BTreeSet<Vec<LocalCell>>,
    modes: &mut ConstraintSet,
) -> Result<stock_modes::selectors::SelectedWires> {
    let model = &stored.model;
    let facts = stored.graph.rows("term_fact");
    let inventory = net_bindings::saved_wire_inventory(
        model,
        facts.iter().filter_map(|row| match row.as_slice() {
            [Val::Int(term), Val::Text(name), Val::Text(raw)] if name == net_bindings::FACT => {
                Some((*term, raw.as_str()))
            }
            _ => None,
        }),
    )?;
    let mut resolver = ModelResolver::new(model);
    let mut arena = crate::build::set_nodes::SetArena::new();
    let mut selected = Vec::with_capacity(rules.len());
    for (selector, rule) in rules {
        ensure!(
            capture.is_captured_root(model) && selector.scope == capture.root_block(),
            "saved ranked stock selector has a different author"
        );
        let mut rebased = selector.clone();
        rebased.scope = source.root().0;
        let set = arena
            .add_ref(&inventory.blocks, &rebased, 0, &inventory.cells)?
            .context("saved ranked stock selector has no members")?;
        selected.push((set, rule));
    }
    stock_modes::selectors::place_rules(
        source,
        &mut arena,
        selected.iter().map(|(set, rule)| (set, *rule)),
        requests,
        ComponentKind::Cable,
        |term, name| Ok(inventory.net_of(term, name)),
        |name| {
            let at = resolver.resolve(name)?;
            let (net, offset) = inventory
                .net_of(at.term, &at.rest)
                .context("ranked stock mode net has no saved coordinate")?;
            ensure!(
                (net.0 as usize) < source.pins(at.term)?.nets.len()
                    && source.holds_chain(&at.chain),
                "invalid ranked stock mode net class or owner"
            );
            let chain: Vec<_> = at.chain.iter().map(|&(_, cell)| cell).collect();
            passive_requirements::selected_wire_ends(source, source.root(), &chain, net, offset)
                .map(Some)
        },
        modes,
    )?
    .context("saved ranked stock selector failed closure placement")
}

pub(super) fn verify_stock_rejections(
    stored: &StoredModel,
    capture: &Capture,
    saved_resolution: &resolution_ranks::SavedResolution,
    slots: &[Slot<'_>],
    proofs: &mut RejectionProofs,
) -> Result<()> {
    if slots.is_empty() {
        return Ok(());
    }
    let Some(recorded) = stored
        .producer
        .get(stock_modes::FACT)
        .or_else(|| stored.producer.get(fixed_routes_terms::stock::FACT))
        .or_else(|| stored.producer.get(STOCK_ALTERNATIVE_BINDINGS_FACT))
    else {
        return Ok(());
    };
    let references =
        serde_json::from_value::<stock_modes::References>(recorded.clone())?.by_request(slots)?;
    ensure!(
        references.len() == slots.len()
            && slots.iter().all(|slot| references
                .get(&slot.target)
                .is_some_and(|ids| ids.keys().eq(slot.allowed.iter()))),
        "stock alternative bindings do not cover the authored stock set"
    );
    let mut alternatives = BTreeMap::new();
    for (request, options) in &references {
        let mut by_stock = BTreeMap::new();
        for (stock, binding) in options {
            let bound = crate::verilog_persistence::bound_from_tables(
                &stored.bindings.specifications,
                &stored.bindings.bindings,
                binding,
            )?;
            by_stock.insert(stock.clone(), Arc::new(bound));
        }
        alternatives.insert(request.clone(), by_stock);
    }
    ensure!(
        stock_modes::retain_alternatives(&alternatives, &mut TermBindings::default())?
            .by_request(slots)?
            == references,
        "stock alternative binding content differs from its identity"
    );
    let model = &stored.model;
    if !net_bindings::uniform_wiring(model) {
        return Ok(());
    }
    let source = ModelSource::new(model, model);
    let root_sets = capture.ranked_root_net_sets();
    let ancestry = root_sets
        .as_ref()
        .map(|_| {
            let facts = stored.graph.rows("term_fact");
            NamedNetAncestry::from_rows(
                model,
                &source,
                facts.iter().filter_map(|row| match row.as_slice() {
                    [Val::Int(term), Val::Text(name), Val::Text(raw)]
                        if name == NamedNetAncestry::FACT =>
                    {
                        Some((*term, raw.as_str()))
                    }
                    _ => None,
                }),
            )
        })
        .transpose()?;
    let source = match &ancestry {
        Some(ancestry) => source.with_named_net_ancestry(ancestry),
        None => source,
    };
    let mut resolver = ModelResolver::new(model);
    let mut placements = BTreeMap::new();
    for (index, slot) in slots.iter().enumerate() {
        let at = resolver.resolve_instance(&slot.target)?;
        ensure!(
            source.holds_chain(&at.chain),
            "stock alternative cable has a different owner"
        );
        let &(parent, ordinal) = at
            .chain
            .last()
            .context("stock alternative request has no placing cell")?;
        let cell = model
            .cells_of(parent)
            .get(ordinal.index())
            .context("stock alternative request has no cell")?;
        let stock = if let Some(spec) = &cell.specification {
            spec.clone()
        } else {
            let fact = stored
                .graph
                .term_fact(i64::from(parent.0), LINK_REQUESTS_FACT)
                .context("stock search has no placing-term realization")?;
            crate::verilog_link_requests::decode_term_fact(fact)?
                .realizations
                .into_iter()
                .find(|r| r.request == cell.name)
                .context("stock search has no realized request at its placement")?
                .stock
        };
        let realized = ranked_fixed_routes::installation::bound(model, &stored.bindings, at.term)?;
        let expected = alternatives[&slot.target]
            .get(&stock)
            .context("realized stock is absent from authored alternatives")?;
        ensure!(
            &realized == expected.as_ref(),
            "stock alternative winner differs from its realized binding"
        );
        let chain: Vec<_> = at.chain.iter().map(|&(_, cell)| cell).collect();
        ensure!(
            placements.insert(chain, index).is_none(),
            "stock alternative requests share a cable placement"
        );
    }

    let resolution = saved_resolution.evidence();
    let saved_optical = stored.optical_budgets()?;
    let latency = stored.latency_bounds()?;
    let has_mode_objective = resolution
        .objectives
        .iter()
        .any(|objective| objective == stock_modes::OBJECTIVE);
    let mode_objectives = if has_mode_objective {
        vec![stock_modes::OBJECTIVE.to_owned()]
    } else {
        Vec::new()
    };
    let (mut scope, blocks) = match capture.ranked_stock_modes_with(slots, true) {
        Some((scope, blocks))
            if stock_modes::Scope::blocks_admissible(
                model.root,
                blocks.iter().map(|b| (b.author, &b.constraints)),
            ) =>
        {
            (scope, blocks)
        }
        _ => (
            stock_modes::Scope {
                requests: slots.iter().map(|slot| slot.target.clone()).collect(),
                modes: crate::verilog_constraints::uninvoked(),
                owners: BTreeMap::new(),
                has_root_net_sets: false,
                selector_cables: Default::default(),
            },
            Vec::new(),
        ),
    };
    if !scope.modes.obligations.is_empty() {
        if let Some((_, rules)) = root_sets {
            if let Ok(cables) = ranked_net_set_wires(
                stored,
                capture,
                &source,
                rules,
                &placements.keys().cloned().collect(),
                &mut scope.modes,
            ) {
                scope.has_root_net_sets = true;
                scope.selector_cables = cables;
            }
        }
    }
    let mut declarations = BTreeMap::new();
    let mut first = BTreeMap::new();
    for block in &blocks {
        let types: BTreeSet<TermKey> = if capture.has_passive_mode_classes() {
            capture.passive_mode_terms(model, block.author)?
        } else {
            Capture::effective_authors(model, block.author, block.definition, block.placements)?
                .into_iter()
                .collect()
        };
        for term in types {
            let count = model.placement_counts.get(&term).copied().unwrap_or(0);
            declarations.insert(term, (count, &block.constraints));
            if count == 1 {
                let prefix = model
                    .family_path_at(term, 0)?
                    .context("ranked passive block has no placing occurrence")?;
                let at = resolver.resolve_instance(&prefix)?;
                first.insert(term, at.chain.into_iter().map(|(_, cell)| cell).collect());
            }
        }
    }
    let Some(local_nets) = stock_modes::Scope::single_owner_nets(&source, &declarations, &first)
    else {
        return Ok(());
    };
    let local_nets: BTreeMap<String, Vec<LocalCell>> = local_nets
        .into_iter()
        .map(|(k, v)| (k, v.to_vec()))
        .collect();
    let base_scope = scope.clone();
    let base_first = first.clone();
    let mut bounds = BTreeMap::new();
    let mut stored_wire_nets = BTreeMap::new();
    let Some(routes) = stock_modes::complete_routes(
        &source,
        placements.keys().cloned().collect(),
        &base_scope,
        local_nets
            .iter()
            .map(|(k, v)| (k.clone(), v.as_slice()))
            .collect(),
        |term| model.placement_counts.get(&term).copied(),
        |term| {
            if let std::collections::btree_map::Entry::Vacant(entry) = bounds.entry(term) {
                entry.insert(Arc::new(ranked_fixed_routes::installation::bound(
                    model,
                    &stored.bindings,
                    term,
                )?));
            }
            Ok(Some(bounds[&term].specification.terminals.len()))
        },
        |name, owner| {
            named_ends_in(
                stored,
                &mut resolver,
                &source,
                &mut stored_wire_nets,
                name,
                owner,
            )
        },
    )?
    else {
        return Ok(());
    };
    let Some(scope) = scope.place_on_routes(&source, &routes, &declarations, |term| {
        Ok(first.remove(&term))
    })?
    else {
        return Ok(());
    };

    let entries: Vec<fabric_model::authored_connectors::AuthoredConnector> = model
        .root_facts
        .get("authored_connectors")
        .cloned()
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default();
    let catalog = fabric_model::authored_connectors::design_connector_catalog(&entries)
        .map_err(anyhow::Error::msg)?;
    let selected_candidates: Vec<_> = resolution
        .candidates
        .iter()
        .enumerate()
        .filter(|(_, candidate)| candidate.parameters == resolution.selected)
        .collect();
    let Some(optimum) = saved_resolution.canonical_optimum() else {
        return Ok(());
    };
    let stocks = candidate_count(slots)?;
    let mut cand_overlays: BTreeMap<
        &[PortChoice],
        Option<(
            CandidateSource<'_>,
            stock_modes::ClosedRoutes,
            stock_modes::Scope,
        )>,
    > = BTreeMap::new();
    let mut current_outer: Option<(
        &[PortChoice],
        &[crate::verilog_placement_choice::PlacementChoice],
        &[crate::verilog_route_choice::RouteChoice],
    )> = None;
    let mut stock_ordinal = 0usize;
    let mut checked_warnings: Vec<(usize, usize)> = Vec::new();
    let mut winner_matches_saved = false;

    for &(cand_index, candidate) in &selected_candidates {
        let outer = (
            candidate.ports.as_slice(),
            candidate.placements.as_slice(),
            candidate.routes.as_slice(),
        );
        if current_outer.is_some_and(|prev| prev != outer) {
            stock_ordinal = 0;
        }
        current_outer = Some(outer);
        if stock_ordinal >= stocks {
            break;
        }
        if proofs.port.contains_key(&cand_index) || proofs.mode.contains_key(&cand_index) {
            stock_ordinal += 1;
            continue;
        }
        let picks = stock_picks(slots, stock_ordinal)?;
        let bindings: Vec<_> = slots
            .iter()
            .zip(&picks)
            .map(|(slot, stock)| &alternatives[&slot.target][*stock])
            .collect();
        let cand_overlay = if candidate.ports == optimum.ports {
            None
        } else {
            let key = candidate.ports.as_slice();
            if !cand_overlays.contains_key(key) {
                let cand_src = CandidateSource::for_ports(
                    stored,
                    model,
                    &source,
                    &optimum.ports,
                    key,
                    &mut bounds,
                )?;
                let overlay = if let Some(cand_routes) = stock_modes::complete_routes(
                    &cand_src,
                    placements.keys().cloned().collect(),
                    &base_scope,
                    local_nets
                        .iter()
                        .map(|(k, v)| (k.clone(), v.as_slice()))
                        .collect(),
                    |term| cand_src.placement_count(term),
                    |term| {
                        let real = cand_src.real_term(term);
                        if let std::collections::btree_map::Entry::Vacant(entry) =
                            bounds.entry(real)
                        {
                            entry.insert(Arc::new(ranked_fixed_routes::installation::bound(
                                model,
                                &stored.bindings,
                                real,
                            )?));
                        }
                        Ok(Some(bounds[&real].specification.terminals.len()))
                    },
                    |name, owner| {
                        named_ends_in(
                            stored,
                            &mut resolver,
                            &cand_src,
                            &mut stored_wire_nets,
                            name,
                            owner,
                        )
                    },
                )? {
                    let mut cand_first = base_first.clone();
                    base_scope
                        .clone()
                        .place_on_routes(&source, &cand_routes, &declarations, |term| {
                            Ok(cand_first.remove(&term))
                        })?
                        .map(|cand_scope| (cand_src, cand_routes, cand_scope))
                } else {
                    None
                };
                cand_overlays.insert(key, overlay);
            }
            let Some(overlay) = cand_overlays[key].as_ref() else {
                stock_ordinal += 1;
                continue;
            };
            Some(overlay)
        };
        let decision_opt = if let Some((cand_src, cand_routes, cand_scope)) = cand_overlay {
            stock_modes::decide_with_objectives(
                cand_src,
                cand_scope,
                cand_routes,
                stock_modes::LengthProof::Varies,
                saved_optical.constraints,
                &catalog,
                &mode_objectives,
                |name, boundary| {
                    let owner = boundary
                        .map(|boundary| {
                            cand_scope
                                .owners
                                .get(boundary)
                                .map(|(_, path)| path.as_slice())
                                .context("stock alternative net has no saved declaring block")
                        })
                        .transpose()?;
                    named_ends_in(
                        stored,
                        &mut resolver,
                        cand_src,
                        &mut stored_wire_nets,
                        name,
                        owner,
                    )
                },
                |term, chain| {
                    if let Some(&index) = placements.get(chain) {
                        return Ok(Some(Arc::clone(bindings[index])));
                    }
                    let real = cand_src.real_term(term);
                    if let std::collections::btree_map::Entry::Vacant(entry) = bounds.entry(real) {
                        entry.insert(Arc::new(ranked_fixed_routes::installation::bound(
                            model,
                            &stored.bindings,
                            real,
                        )?));
                    }
                    Ok(Some(Arc::clone(&bounds[&real])))
                },
            )?
        } else {
            stock_modes::decide_with_objectives(
                &source,
                &scope,
                &routes,
                stock_modes::LengthProof::Varies,
                saved_optical.constraints,
                &catalog,
                &mode_objectives,
                |name, boundary| {
                    let owner = boundary
                        .map(|boundary| {
                            scope
                                .owners
                                .get(boundary)
                                .map(|(_, path)| path.as_slice())
                                .context("stock alternative net has no saved declaring block")
                        })
                        .transpose()?;
                    named_ends_in(
                        stored,
                        &mut resolver,
                        &source,
                        &mut stored_wire_nets,
                        name,
                        owner,
                    )
                },
                |term, chain| {
                    if let Some(&index) = placements.get(chain) {
                        return Ok(Some(Arc::clone(bindings[index])));
                    }
                    if let std::collections::btree_map::Entry::Vacant(entry) = bounds.entry(term) {
                        entry.insert(Arc::new(ranked_fixed_routes::installation::bound(
                            model,
                            &stored.bindings,
                            term,
                        )?));
                    }
                    Ok(Some(Arc::clone(&bounds[&term])))
                },
            )?
        };
        match decision_opt {
            Some(Decision::Selected(_, Some(optical))) => {
                if std::ptr::eq(candidate, optimum) {
                    winner_matches_saved = optical.budgets == saved_optical;
                }
                if candidate.feasible && latency.is_none() {
                    let opt_w = crate::verilog_resolution::optical_warnings_of(&optical.budgets);
                    checked_warnings.push((cand_index, opt_w));
                }
                if let Err(error) = crate::verilog_optical::enforce(&optical.budgets) {
                    let typed = &error
                        .downcast_ref::<ConstraintRejection>()
                        .context("stock alternative optical rejection has no typed verdict")?
                        .0;
                    proofs
                        .optical
                        .entry(cand_index)
                        .or_insert_with(|| (format!("{error:#}"), typed.clone()));
                }
            }
            Some(Decision::Rejected(_, error)) => {
                let typed = &error
                    .downcast_ref::<ConstraintRejection>()
                    .context("stock alternative mode rejection has no typed verdict")?
                    .0;
                proofs
                    .mode
                    .entry(cand_index)
                    .or_insert_with(|| (format!("{error:#}"), typed.clone()));
            }
            Some(Decision::Incomplete(error)) => return Err(error),
            _ => {}
        }
        stock_ordinal += 1;
    }
    if winner_matches_saved {
        for (cand_index, expected_warnings) in checked_warnings {
            ensure!(
                resolution.candidates[cand_index].constraint_warnings == expected_warnings,
                "persisted candidate {cand_index} constraint_warnings ({}) differs from stock optical replay ({expected_warnings})",
                resolution.candidates[cand_index].constraint_warnings
            );
            proofs.verified_warnings.insert(cand_index);
        }
    }
    Ok(())
}
