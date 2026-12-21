//! Saved-model link-mode resolution and bandwidth verification.
use super::*;

/// The configured mode of every cable of a closed path, in the order of the path's cable steps:
/// `(mode name, rate_bps)`. One mode per cable is its `RateKey::Mode`; a cable that has several
/// modes takes the choice of `Specs::choose` (RT-ARCH-1020 (a)); a link whose cables disagree or
/// that has an unbound cable has no configuration and fails loudly (RT-ARCH-1046).
pub struct LinkModes {
    pub(super) specs: Specs,
}

impl LinkModes {
    pub(crate) fn rate_for_mode(&self, ty: TermKey, mode: &str) -> Result<Option<u64>> {
        let bound = self
            .specs
            .specs
            .get(ty.0 as usize)
            .and_then(Option::as_ref)
            .context("cable has no bound specification")?;
        Ok(bound
            .modes
            .get(mode)
            .with_context(|| format!("unsupported cable mode {mode}"))?
            .rate_bps)
    }
    pub fn new(cx: &BuildCx<'_>) -> Result<Self> {
        Ok(Self {
            specs: Specs::new(cx)?,
        })
    }

    /// The mode of a cable type that has exactly one: `RateKey::Mode`'s case, which no neighbour
    /// changes. `None` for a type of several modes (a constraint chooses) or of none.
    pub fn single_mode(&self, ty: TermKey) -> Option<(String, Option<u64>)> {
        let bound = self.specs.specs.get(ty.0 as usize)?.as_ref()?;
        let mut all = bound.modes.iter();
        let (Some((name, mode)), None) = (all.next(), all.next()) else {
            return None;
        };
        Some((name.clone(), mode.rate_bps))
    }

    /// A direct physical link whose two peers admit exactly one cable mode.
    pub(crate) fn unique_direct_mode(&self, link: &FlatLink) -> Option<String> {
        let (_, _, admitted, mode) = self.specs.choose(link);
        (admitted.len() == 1).then_some(mode).flatten()
    }

    /// For each terminal of the part type `ty` (index = terminal), the id of what the terminal
    /// admits to a cable: its kind (device, transparent panel) and its mode tuples. Two terminals
    /// of one id take the same part in `choose`; the ids are local to the type.
    pub fn terminal_classes(&self, ty: TermKey) -> Vec<i64> {
        let Some(bound) = self.specs.specs.get(ty.0 as usize).and_then(Option::as_ref) else {
            return Vec::new();
        };
        let mut seen: Vec<TerminalModeSig> = Vec::new();
        let mut out = Vec::new();
        for pin in 0..bound.specification.terminals.len() {
            let class = self.specs.terminal_sig(ty, pin as u32).unwrap_or_default();
            let id = match seen.iter().position(|c| *c == class) {
                Some(i) => i,
                None => {
                    seen.push(class);
                    seen.len() - 1
                }
            };
            out.push(id as i64);
        }
        out
    }

    /// Whether a bandwidth bound may force this link's cable to a larger mode than the smallest
    /// admitted one (the choice then belongs to the fold's phases, not to the types).
    pub fn may_be_forced(&self, classifier: &Classifier<'_, '_>, link: &FlatLink) -> bool {
        matches!(classifier.rate_key(link), RateKey::ByConstraint) && self.specs.choose(link).1
    }

    pub(crate) fn new_stored(stored: &crate::model_store::StoredModel) -> Result<Self> {
        Ok(Self {
            specs: Specs::new_stored(stored)?,
        })
    }

    pub(crate) fn narrow_type_mode(&mut self, ty: TermKey, selected: &str) -> Result<()> {
        if let Some(bound) = self
            .specs
            .specs
            .get_mut(ty.0 as usize)
            .and_then(Option::as_mut)
        {
            super::super::parts::select_cable_mode(bound, selected)?;
        }
        Ok(())
    }

    pub fn of(
        &self,
        classifier: &Classifier<'_, '_>,
        link: &FlatLink,
    ) -> Result<Vec<(String, Option<u64>)>> {
        match classifier.rate_key(link) {
            RateKey::Mode { modes, .. } => {
                let mut out = Vec::new();
                let mut names = modes.into_iter();
                for step in link.steps.iter().filter(|s| s.cable) {
                    let name = names.next().expect("one mode per cable step");
                    let bound = self.specs.specs[step.ty.0 as usize]
                        .as_ref()
                        .expect("a bound cable");
                    out.push((name.clone(), bound.modes[&name].rate_bps));
                }
                Ok(out)
            }
            RateKey::ByConstraint => classifier.passive_path_modes(link, true),
            RateKey::Inconsistent => {
                bail!("aggregate passive path has inconsistent configured modes")
            }
            RateKey::Unbound => bail!("a closed path has a cable with no specification mode"),
        }
    }
}

/// Resolve a hierarchical relative path string in a stored normalized `Model` using the exact
/// same prefix-matching `Structure` logic as `BuildCx::resolve_from`.
pub(super) fn resolve_model_rel_chain(
    model: &fabric_model::normalized::Model,
    cell_indices: &mut HashMap<TermKey, std::sync::Arc<HashMap<String, LocalCell>>>,
    from: TermKey,
    path: &str,
) -> Result<Option<(TermKey, Chain, String)>> {
    use super::super::constraints::{cell_index, resolve_through, term_in};
    if path.is_empty() {
        return Ok(Some((from, Vec::new(), String::new())));
    }
    let resolved = resolve_through(model, from, path, &mut |term| {
        Ok(std::sync::Arc::clone(
            cell_indices
                .entry(term)
                .or_insert_with(|| std::sync::Arc::new(cell_index(model, term))),
        ))
    })?;
    Ok(resolved.map(|r| {
        let cur = term_in(model, &r.chain);
        (cur, r.chain, r.tail)
    }))
}

pub(super) struct StoredScopeCtx {
    pub(super) author: TermKey,
    pub(super) target: Chain,
    pub(super) target_rel: String,
    pub(super) absolute: String,
    pub(super) down: Vec<Pin>,
    pub(super) up: Vec<Pin>,
    pub(super) bounds: Vec<(u64, u64)>,
    pub(super) protocol: Protocol,
}

/// Verify `term_fact['bandwidth_constraints']`, its membership/clauses/sources against `Model` and
/// `evaluation_capture`, re-evaluate every aggregate bound using the pure symbolic route solver
/// + `choose_passive_path_modes`, cross-check realized `tg_cable_mode`, and return resolved mode
/// splits for `verify_optical_budgets`.
pub(crate) fn verify_stored(
    stored: &crate::model_store::StoredModel,
    objectives: &[String],
    verified_cables: &mut BTreeSet<(TermKey, Vec<LocalCell>)>,
    tg_cable_mode_at: &mut dyn FnMut(
        TermKey,
        &[LocalCell],
        TermKey,
    ) -> Result<(String, Option<u64>)>,
) -> Result<(
    ResolvedLinkModes,
    Option<super::super::paths::ClosedPathClasses>,
)> {
    use super::super::routes::ModelSource;
    use super::super::scoped::evaluation_capture;
    use super::super::set_nodes::SetArena;
    use crate::term_graph::Val;
    use crate::verilog_bandwidth::MEMBERSHIP_ENCODING;
    use fabric_verilog::identity::HierarchyPath;

    let verification = std::time::Instant::now();
    let model = &stored.model;
    let mut bw_captures: BTreeMap<TermKey, Capture> = BTreeMap::new();
    for row in stored.graph.rows("term_fact") {
        if let [Val::Int(term_id), Val::Text(name), Val::Text(json_str)] = row.as_slice() {
            if name == FACT {
                let term = TermKey(u32::try_from(*term_id)?);
                let cap: Capture = serde_json::from_str(json_str)
                    .context("invalid term_fact bandwidth_constraints JSON")?;
                bw_captures.insert(term, cap);
            }
        }
    }

    let ev_opt = evaluation_capture::Capture::read(stored)?;
    let Some(ev) = ev_opt else {
        ensure!(
            bw_captures.is_empty(),
            "term_fact['bandwidth_constraints'] present without evaluation_capture"
        );
        return Ok((ResolvedLinkModes::default(), None));
    };

    // Reconstruct expected `relevant` obligations per authoring `TermKey`.
    let mut expected_clauses: BTreeMap<TermKey, Vec<ConstraintObligation>> = BTreeMap::new();
    let mut net_clauses_raw: Vec<(
        TermKey,
        Option<fabric_verilog::constraints::SetRef>,
        ConstraintObligation,
    )> = Vec::new();
    for o in ev.root_constraints().obligations.iter() {
        if relevant(o.property) {
            expected_clauses
                .entry(model.root)
                .or_default()
                .push(o.clone());
        } else if o.kind == ObjectKind::Net && is_cable_clause(o.property) {
            net_clauses_raw.push((model.root, None, o.clone()));
        }
    }
    let has_relevant_sets = ev.block_scopes().into_iter().any(|(_, _, _, obs)| {
        obs.iter().any(|c| {
            relevant(c.obligation.property) && (c.target_set.is_some() || !c.value_sets.is_empty())
        })
    });
    let mut cached_wire_inventory = if has_relevant_sets {
        Some(super::super::scoped::net_bindings::saved_wire_inventory(
            model,
            stored
                .graph
                .rows("term_fact")
                .iter()
                .filter_map(|row| match row.as_slice() {
                    [Val::Int(t), Val::Text(n), Val::Text(v)]
                        if n == super::super::scoped::net_bindings::FACT =>
                    {
                        Some((*t, v.as_str()))
                    }
                    _ => None,
                }),
        )?)
    } else {
        None
    };
    let mut arena = SetArena::new();
    for (id, def, placements, obligations) in ev.block_scopes() {
        let has_rel_or_cable = obligations.iter().any(|c| {
            relevant(c.obligation.property)
                || (c.obligation.kind == ObjectKind::Net && is_cable_clause(c.obligation.property))
        });
        if !has_rel_or_cable {
            continue;
        }
        let authors =
            evaluation_capture::Capture::effective_authors(model, TermKey(id), def, placements)?;
        for c in obligations {
            let prop = c.obligation.property;
            if relevant(prop) {
                for &author in &authors {
                    let mut ob = c.obligation.clone();
                    ob.scope = Some(String::new());
                    if let Some(target_set) = &c.target_set {
                        let wire_inv = cached_wire_inventory
                            .as_ref()
                            .expect("wire inventory loaded for relevant sets");
                        let mut rebased = target_set.clone();
                        rebased.scope = author.0;
                        let Some(rel) =
                            arena.add_ref(&wire_inv.blocks, &rebased, 0, &wire_inv.cells)?
                        else {
                            continue;
                        };
                        let mut members = Vec::new();
                        arena.members(&rel.digest, &mut members);
                        for (chain, tail) in members {
                            let prefix: Vec<String> = chain
                                .iter()
                                .map(|&(t, cell)| model.cells_of(t)[cell.index()].name.clone())
                                .collect();
                            let pfx = prefix.join("/");
                            let t = match tail {
                                Some(t) if pfx.is_empty() => t,
                                Some(t) => format!("{pfx}/{t}"),
                                None => pfx,
                            };
                            let mut ob2 = ob.clone();
                            ob2.target = t;
                            expected_clauses.entry(author).or_default().push(ob2);
                        }
                    } else if !c.value_sets.is_empty() {
                        let wire_inv = cached_wire_inventory
                            .as_ref()
                            .expect("wire inventory loaded for relevant sets");
                        let mut members = Vec::new();
                        for s in &c.value_sets {
                            let mut rebased = s.clone();
                            rebased.scope = author.0;
                            if let Some(rel) =
                                arena.add_ref(&wire_inv.blocks, &rebased, 0, &wire_inv.cells)?
                            {
                                arena.members(&rel.digest, &mut members);
                            }
                        }
                        let extras: Vec<String> = members
                            .into_iter()
                            .map(|(chain, tail)| {
                                let pfx = chain
                                    .iter()
                                    .map(|&(t, cell)| model.cells_of(t)[cell.index()].name.clone())
                                    .collect::<Vec<_>>()
                                    .join("/");
                                match tail {
                                    Some(t) if pfx.is_empty() => t,
                                    Some(t) => format!("{pfx}/{t}"),
                                    None => pfx,
                                }
                            })
                            .collect();
                        match &mut ob.value {
                            V::PinReferences { pins } => pins.extend(extras),
                            V::CellReferences { cells } => cells.extend(extras),
                            _ => {}
                        }
                        expected_clauses.entry(author).or_default().push(ob);
                    } else {
                        expected_clauses.entry(author).or_default().push(ob);
                    }
                }
            } else if c.obligation.kind == ObjectKind::Net && is_cable_clause(prop) {
                for &author in &authors {
                    net_clauses_raw.push((author, c.target_set.clone(), c.obligation.clone()));
                }
            }
        }
    }

    let expected_keys: BTreeSet<TermKey> = expected_clauses.keys().copied().collect();
    let stored_keys: BTreeSet<TermKey> = bw_captures.keys().copied().collect();
    ensure!(
        expected_keys == stored_keys,
        "term_fact['bandwidth_constraints'] terms {stored_keys:?} differ from authored bandwidth scopes {expected_keys:?}"
    );
    if bw_captures.is_empty() {
        return Ok((ResolvedLinkModes::default(), None));
    }

    let specs = Specs::new_stored(stored)?;
    let classifier = Classifier::new_stored(stored)?;
    let source = ModelSource::new(model, model);
    let mut parents: ParentsMap = HashMap::new();
    for &term in model.terms.keys() {
        let mut by_child: HashMap<TermKey, Vec<LocalCell>> = HashMap::new();
        for (idx, cell) in model.cells_of(term).iter().enumerate() {
            by_child
                .entry(cell.child)
                .or_default()
                .push(LocalCell(idx as u32));
        }
        for (child, cells) in by_child {
            parents.entry(child).or_default().push((term, cells));
        }
    }

    let sort_key = |c: &ConstraintObligation| {
        (
            c.target.clone(),
            c.kind,
            c.property,
            c.scope.clone(),
            serde_json::to_string(&c.value).unwrap_or_default(),
        )
    };
    let source_paths: Vec<&std::path::Path> = stored
        .sources
        .iter()
        .map(|s| std::path::Path::new(&s.path))
        .collect();

    // Validate every Capture against Model & sources, and build Scope contexts.
    let mut scope_contexts: Vec<StoredScopeCtx> = Vec::new();
    let mut cell_indices: HashMap<TermKey, std::sync::Arc<HashMap<String, LocalCell>>> =
        HashMap::new();

    for (&author, cap) in &bw_captures {
        let mut exp = expected_clauses.remove(&author).unwrap_or_default();
        let mut got = cap.clauses.clone();
        exp.sort_by_key(sort_key);
        got.sort_by_key(sort_key);
        ensure!(
            exp == got,
            "stored bandwidth_constraints clauses for term {} differ from authored constraints",
            author.0
        );

        ensure!(
            cap.membership.encoding.as_deref()
                == (!cap.membership.cells.is_empty()).then_some(MEMBERSHIP_ENCODING),
            "stored bandwidth_constraints membership encoding mismatch for term {}",
            author.0
        );
        if !cap.membership.cells.is_empty() {
            crate::verilog_bandwidth::validate_member_sources_paths(
                &cap.membership,
                source_paths.iter().copied(),
            )?;
        }

        // Validate scopes map.
        let mut expected_scopes: BTreeMap<String, HierarchyPath> = BTreeMap::new();
        let mut by_target: BTreeMap<String, (Chain, Vec<&ConstraintObligation>)> = BTreeMap::new();
        for clause in &cap.clauses {
            let (chain, tail) = if clause.target.is_empty() {
                ensure!(author != model.root, "{}", words::BOUNDARY_MISMATCH);
                (Vec::new(), String::new())
            } else {
                resolve_model_rel_chain(model, &mut cell_indices, author, &clause.target)?
                    .map(|(_, c, t)| (c, t))
                    .context(words::BOUNDARY_MISMATCH)?
            };
            ensure!(tail.is_empty(), "{}", words::BOUNDARY_MISMATCH);
            let hpath = HierarchyPath(
                chain
                    .iter()
                    .flat_map(|&(t, c)| {
                        fabric_verilog::identity::cell_segments(&model.cells_of(t)[c.index()].name)
                            .unwrap_or_default()
                    })
                    .collect(),
            );
            expected_scopes.insert(hpath.canonical(), hpath);
            by_target
                .entry(clause.target.clone())
                .or_insert_with(|| (chain, Vec::new()))
                .1
                .push(clause);
        }
        ensure!(
            cap.membership.scopes == expected_scopes,
            "stored bandwidth_constraints scopes differ from resolved targets for term {}",
            author.0
        );

        // Validate captured pins against model & BoundSpecification.
        for (selector, ev_pin) in &cap.membership.pins {
            let owner_path = ev_pin.owner.canonical();
            let (dev_term, _, tail) =
                resolve_model_rel_chain(model, &mut cell_indices, author, &owner_path)?
                    .with_context(|| format!("invalid bandwidth pin owner {owner_path}"))?;
            ensure!(
                tail.is_empty(),
                "bandwidth pin owner {owner_path} has tail {tail}"
            );
            let bound = specs.specs[dev_term.0 as usize]
                .as_ref()
                .context("bandwidth pin owner has no bound specification")?;
            ensure!(
                bound.specification.kind.is_device(),
                "bandwidth pin owner is not a device"
            );
            let iface = bound
                .specification
                .interfaces
                .get(&ev_pin.interface)
                .context("missing bandwidth pin interface")?;
            ensure!(
                iface.binding.width() == 1 || ev_pin.hdl_index.is_some(),
                "multi-bit bandwidth pin missing HDL index at {selector}"
            );
            match &iface.binding {
                TerminalBinding::Fixed { terminals } => {
                    ensure!(
                        terminals.get(ev_pin.position) == Some(&ev_pin.terminal),
                        "bandwidth pin terminal disagrees with fixed binding at {selector}"
                    );
                }
                TerminalBinding::Pool { allowed, width } => {
                    ensure!(
                        ev_pin.position < *width && allowed.contains(&ev_pin.terminal),
                        "bandwidth pool pin outside declared pool at {selector}"
                    );
                }
                TerminalBinding::Template { .. } => bail!("unexpanded template in bandwidth pin"),
            }
            let expected_base = format!("{}/{}", owner_path, escape(&ev_pin.interface));
            let expected_sel = ev_pin.hdl_index.map_or(expected_base.clone(), |idx| {
                format!("{expected_base}[{idx}]")
            });
            ensure!(
                expected_sel == *selector,
                "bandwidth pin selector mismatch: {selector} vs {expected_sel}"
            );
        }

        // Validate captured cells against model & BoundSpecification.
        for (cell_name, cell_mem) in &cap.membership.cells {
            let (cell_term, chain, tail) =
                resolve_model_rel_chain(model, &mut cell_indices, author, cell_name)?
                    .with_context(|| format!("invalid bandwidth cell {cell_name}"))?;
            ensure!(
                tail.is_empty() && !chain.is_empty(),
                "invalid bandwidth cell {cell_name}"
            );
            let &(parent, cell) = chain.last().expect("non-empty cell chain");
            ensure!(
                cell_mem.source == model.cells_of(parent)[cell.index()].source,
                "bandwidth cell {cell_name} source differs from model"
            );
            let chain_cells: Vec<LocalCell> = chain.iter().map(|&(_, c)| c).collect();
            let cell_owner_rel = super::super::wiring::render_chain(&source, author, &chain_cells);
            let device_bound_opt = specs.specs[cell_term.0 as usize].as_ref();
            let is_device = device_bound_opt.is_some_and(|b| b.specification.kind.is_device());
            ensure!(
                cell_mem.hierarchy == !is_device,
                "bandwidth cell {cell_name} hierarchy flag differs from model"
            );
            if is_device {
                let bound =
                    device_bound_opt.context("bandwidth device cell has no bound specification")?;
                let expected_ports: BTreeMap<String, usize> = bound
                    .specification
                    .interfaces
                    .iter()
                    .map(|(n, i)| (n.clone(), i.binding.width()))
                    .collect();
                ensure!(
                    !expected_ports.is_empty(),
                    "bandwidth device cell {cell_name} has no ports"
                );
                ensure!(
                    cell_mem.ports == expected_ports,
                    "bandwidth cell {cell_name} ports differ from specification"
                );
                let expected_pins: Vec<String> = expected_ports
                    .keys()
                    .map(|n| join(&cell_owner_rel, &escape(n)))
                    .collect();
                ensure!(
                    cell_mem.pins == expected_pins,
                    "bandwidth cell {cell_name} pins differ from specification"
                );
                for (iface_name, &width) in &expected_ports {
                    if width == 1 {
                        let expected_sel = join(&cell_owner_rel, &escape(iface_name));
                        let ev_pin = cap.membership.pins.get(&expected_sel).with_context(|| {
                            format!(
                                "bandwidth cell {cell_name} pin {expected_sel} missing from membership.pins"
                            )
                        })?;
                        ensure!(
                            ev_pin.owner.canonical() == cell_owner_rel
                                && ev_pin.interface == *iface_name
                                && ev_pin.position == 0,
                            "bandwidth cell {cell_name} pin mismatch at {expected_sel}"
                        );
                    } else {
                        let positions: BTreeSet<usize> = cap
                            .membership
                            .pins
                            .values()
                            .filter(|ev_pin| {
                                ev_pin.owner.canonical() == cell_owner_rel
                                    && ev_pin.interface == *iface_name
                                    && ev_pin.hdl_index.is_some()
                            })
                            .map(|ev_pin| ev_pin.position)
                            .collect();
                        ensure!(
                            positions.len() == width && positions.iter().copied().eq(0..width),
                            "bandwidth cell {cell_name} multi-bit port {iface_name} missing positions in membership.pins"
                        );
                    }
                }
            } else {
                let cell_pins_of = source.pins(cell_term)?;
                let mut by_port: BTreeMap<String, Vec<(u64, u64)>> = BTreeMap::new();
                for s in &cell_pins_of.stubs {
                    by_port
                        .entry(s.port.clone())
                        .or_default()
                        .push((s.offset, s.offset + s.len));
                }
                let mut expected_ports: BTreeMap<String, usize> = BTreeMap::new();
                for (port_name, mut spans) in by_port {
                    spans.sort_unstable();
                    let mut cur = 0u64;
                    for (lo, hi) in spans {
                        ensure!(
                            lo == cur && hi > lo,
                            "bandwidth hierarchy cell {cell_name} port {port_name} has non-contiguous stubs"
                        );
                        cur = hi;
                    }
                    ensure!(
                        cur > 0,
                        "bandwidth hierarchy cell {cell_name} port {port_name} has zero width"
                    );
                    expected_ports.insert(port_name, usize::try_from(cur)?);
                }
                ensure!(
                    !expected_ports.is_empty(),
                    "bandwidth hierarchy cell {cell_name} declares no connected ports"
                );
                ensure!(
                    cell_mem.ports == expected_ports,
                    "bandwidth cell {cell_name} ports differ from model"
                );
                let total_bits: usize = expected_ports.values().sum();
                ensure!(
                    cell_mem.pins.len() == total_bits,
                    "bandwidth cell {cell_name} pins length mismatch"
                );
                let mut pin_idx = 0usize;
                for (port_name, &width) in &expected_ports {
                    for k in 0..width {
                        let stub = cell_pins_of
                            .stubs
                            .iter()
                            .find(|s| {
                                s.port == *port_name
                                    && s.offset <= k as u64
                                    && (k as u64) < s.offset + s.len
                            })
                            .with_context(|| {
                                format!(
                                    "bandwidth cell {cell_name} missing stub for {port_name}[{k}]"
                                )
                            })?;
                        let offset = stub.net_offset + (k as u64 - stub.offset);
                        let mut reached = Vec::new();
                        for (below, pin) in resolve_net_in(&source, cell_term, stub.net, offset)? {
                            let terms = terms_along(&source, cell_term, &below);
                            let part = *terms.last().expect("a part");
                            if source.kind(part)?.is_some_and(|kind| kind.is_device()) {
                                reached.push((below, pin));
                            }
                        }
                        ensure!(
                            reached.len() == 1,
                            "bandwidth cell {cell_name} port {port_name}[{k}] reaches {} devices",
                            reached.len()
                        );
                        let (below, pin) = reached.remove(0);
                        let expected_owner = join(
                            &cell_owner_rel,
                            &super::super::wiring::render_chain(&source, cell_term, &below),
                        );
                        let device_ty = &source.term_at(cell_term, &below);
                        let device_bound = specs.specs[device_ty.0 as usize]
                            .as_ref()
                            .context("missing device spec")?;
                        let expected_terminal_id = &device_bound
                            .specification
                            .terminals
                            .get(pin.0 as usize)
                            .context("missing device terminal")?
                            .id;
                        let sel = &cell_mem.pins[pin_idx];
                        let ev_pin = cap.membership.pins.get(sel).with_context(|| {
                            format!(
                                "bandwidth cell {cell_name} pin {sel} missing from membership.pins"
                            )
                        })?;
                        ensure!(
                            ev_pin.owner.canonical() == expected_owner
                                && ev_pin.terminal == *expected_terminal_id
                                && ev_pin.hdl_index.is_some(),
                            "bandwidth cell {cell_name} pin {sel} disagrees with model net"
                        );
                        pin_idx += 1;
                    }
                }
            }
        }

        // Reconstruct `StoredScopeCtx` per target cell.
        let pin_from_selector =
            |cell_indices: &mut HashMap<TermKey, std::sync::Arc<HashMap<String, LocalCell>>>,
             sel: &str|
             -> Result<Pin> {
                let ev_pin = cap
                    .membership
                    .pins
                    .get(sel)
                    .with_context(|| format!("missing bandwidth membership pin {sel}"))?;
                let owner_path = ev_pin.owner.canonical();
                let (ty, chain, _) =
                    resolve_model_rel_chain(model, cell_indices, author, &owner_path)?
                        .with_context(|| format!("invalid pin owner {owner_path}"))?;
                let bound = specs.specs[ty.0 as usize]
                    .as_ref()
                    .context("missing device spec")?;
                let terminal = bound
                    .specification
                    .terminals
                    .iter()
                    .position(|t| t.id == ev_pin.terminal)
                    .context("missing terminal id")? as u32;
                Ok(Pin {
                    chain,
                    ty,
                    selector: sel.to_owned(),
                    terminal,
                    interface: ev_pin.interface.clone(),
                    position: ev_pin.position,
                    hdl_index: ev_pin.hdl_index,
                })
            };

        let expand_bandwidth_pin_selectors =
            |cell_indices: &mut HashMap<TermKey, std::sync::Arc<HashMap<String, LocalCell>>>,
             p: &str|
             -> Result<Vec<String>> {
                if cap.membership.pins.contains_key(p) {
                    return Ok(vec![p.to_owned()]);
                }
                let prefix = format!("{p}[");
                let mut matches: Vec<String> = cap
                    .membership
                    .pins
                    .iter()
                    .filter(|(k, ev)| {
                        k.starts_with(&prefix)
                            && format!("{}/{}", ev.owner.canonical(), escape(&ev.interface)) == *p
                            && ev.hdl_index.is_some()
                    })
                    .map(|(k, _)| k.clone())
                    .collect();
                ensure!(!matches.is_empty(), "{}", words::PIN_MISMATCH);
                matches.sort();
                let first_ev = &cap.membership.pins[&matches[0]];
                let owner_path = first_ev.owner.canonical();
                let (dev_term, _, _) =
                    resolve_model_rel_chain(model, cell_indices, author, &owner_path)?
                        .with_context(|| format!("invalid pin owner {owner_path}"))?;
                let bound = specs.specs[dev_term.0 as usize]
                    .as_ref()
                    .context("missing device spec")?;
                let iface = bound
                    .specification
                    .interfaces
                    .get(&first_ev.interface)
                    .context("missing bandwidth pin interface")?;
                let width = iface.binding.width();
                let mut by_position = vec![None; width];
                for sel in &matches {
                    let ev = &cap.membership.pins[sel];
                    ensure!(
                        ev.position < width && by_position[ev.position].is_none(),
                        "{}",
                        words::PIN_MISMATCH
                    );
                    by_position[ev.position] = ev.hdl_index;
                }
                let indices = by_position
                    .into_iter()
                    .collect::<Option<Vec<i64>>>()
                    .context(words::PIN_MISMATCH)?;
                let contiguous = |step: i64| {
                    indices.iter().enumerate().all(|(pos, idx)| {
                        i64::try_from(pos)
                            .ok()
                            .and_then(|pos| indices[0].checked_add(step * pos))
                            == Some(*idx)
                    })
                };
                ensure!(
                    width > 1 && matches.len() == width && (contiguous(1) || contiguous(-1)),
                    "{}",
                    words::PIN_MISMATCH
                );
                Ok(matches)
            };

        let mut referenced_cells: BTreeSet<String> = BTreeSet::new();
        let mut referenced_pins: BTreeSet<String> = BTreeSet::new();
        let author_prefix = if author == model.root {
            String::new()
        } else {
            super::super::constraint_validation::model_least_path_by(model, author, str::cmp)
                .unwrap_or_default()
        };
        for (target_rel, (target_chain, scope_obs)) in by_target {
            let mut down: Option<(BTreeSet<(Chain, u32)>, Vec<Pin>)> = None;
            let mut up: Option<(BTreeSet<(Chain, u32)>, Vec<Pin>)> = None;
            let mut bounds = Vec::new();
            let mut protocols = Vec::new();
            for clause in scope_obs {
                match (clause.property, &clause.value) {
                    (
                        P::BandwidthDownlinks
                        | P::BandwidthUplinks
                        | P::BandwidthDownlinkCells
                        | P::BandwidthUplinkCells,
                        _,
                    ) => {
                        let selectors: Vec<String> = match &clause.value {
                            V::PinReferences { pins } => {
                                ensure!(!pins.is_empty(), "{}", words::EMPTY_SET);
                                let mut out = Vec::new();
                                for p in pins {
                                    out.extend(expand_bandwidth_pin_selectors(
                                        &mut cell_indices,
                                        p,
                                    )?);
                                }
                                out
                            }
                            V::CellReferences { cells } => {
                                ensure!(!cells.is_empty(), "{}", words::EMPTY_SET);
                                let mut out = Vec::new();
                                for c in cells {
                                    referenced_cells.insert(c.clone());
                                    let mem =
                                        cap.membership.cells.get(c).with_context(|| {
                                            format!("missing cell membership {c}")
                                        })?;
                                    for p in &mem.pins {
                                        out.extend(expand_bandwidth_pin_selectors(
                                            &mut cell_indices,
                                            p,
                                        )?);
                                    }
                                }
                                out
                            }
                            _ => bail!(words::INVALID_CLAUSE),
                        };
                        referenced_pins.extend(selectors.iter().cloned());
                        let mut seen = HashSet::new();
                        let mut selected = BTreeSet::new();
                        let mut members = Vec::new();
                        for sel in selectors {
                            ensure!(seen.insert(sel.clone()), "{}", words::DUPLICATE_PIN);
                            let pin = pin_from_selector(&mut cell_indices, &sel)?;
                            ensure!(
                                pin.chain.starts_with(&target_chain),
                                "{}",
                                words::OUTSIDE_BOUNDARY
                            );
                            let bound = specs.specs[pin.ty.0 as usize].as_ref().expect("bound");
                            let term = &bound.specification.terminals[pin.terminal as usize];
                            ensure!(!term.modes.is_empty(), "missing endpoint modes");
                            for id in &term.modes {
                                let m = bound.modes.get(id).context("missing mode")?;
                                if !protocols.contains(&m.protocol) {
                                    protocols.push(m.protocol.clone());
                                }
                            }
                            ensure!(
                                selected.insert((pin.chain.clone(), pin.terminal)),
                                "{}",
                                words::DUPLICATE_ROUTE
                            );
                            members.push(pin);
                        }
                        let slot = if matches!(
                            clause.property,
                            P::BandwidthDownlinks | P::BandwidthDownlinkCells
                        ) {
                            &mut down
                        } else {
                            &mut up
                        };
                        match slot {
                            Some((prev, _)) => {
                                ensure!(*prev == selected, "{}", words::CONFLICTING_MEMBERSHIP)
                            }
                            None => *slot = Some((selected, members)),
                        }
                    }
                    (
                        P::MaxOversubscription,
                        V::Ratio {
                            numerator,
                            denominator,
                        },
                    ) => {
                        ratio(*numerator, *denominator)?;
                        bounds.push((*numerator, *denominator));
                    }
                    _ => bail!(words::INVALID_CLAUSE),
                }
            }
            ensure!(protocols.len() == 1, "{}", words::protocols(&protocols));
            let (_, down) = down.context(words::NEEDS_DOWNLINKS)?;
            let (_, up) = up.context(words::NEEDS_UPLINKS)?;
            ensure!(!bounds.is_empty(), "{}", words::NEEDS_BOUND);
            let dk: HashSet<(Vec<LocalCell>, u32)> = down
                .iter()
                .map(|p| (p.chain.iter().map(|(_, c)| *c).collect(), p.terminal))
                .collect();
            let uk: HashSet<(Vec<LocalCell>, u32)> = up
                .iter()
                .map(|p| (p.chain.iter().map(|(_, c)| *c).collect(), p.terminal))
                .collect();
            ensure!(dk.is_disjoint(&uk), "{}", words::OVERLAP);
            let absolute = join(&author_prefix, &target_rel);
            scope_contexts.push(StoredScopeCtx {
                author,
                target: target_chain,
                target_rel,
                absolute,
                down,
                up,
                bounds,
                protocol: protocols.pop().expect("one"),
            });
        }
        ensure!(
            cap.membership
                .cells
                .keys()
                .cloned()
                .collect::<BTreeSet<_>>()
                == referenced_cells,
            "bandwidth membership cells differ from referenced cells for term {}",
            author.0
        );
        ensure!(
            cap.membership.pins.keys().cloned().collect::<BTreeSet<_>>() == referenced_pins,
            "bandwidth membership pins differ from referenced pins for term {}",
            author.0
        );
    }
    scope_contexts.sort_by(|x, y| x.absolute.cmp(&y.absolute));

    if !scope_contexts.is_empty()
        && net_clauses_raw.is_empty()
        && objectives.is_empty()
        && stored
            .producer
            .get(crate::model_store::LOCAL_CABLE_MODES_FACT)
            == Some(&serde_json::Value::Bool(true))
    {
        if let Some(classes) = fixed_members::verify(stored, &scope_contexts, &specs, &classifier)?
        {
            #[cfg(test)]
            FIXED_MEMBER_PROOFS.set(FIXED_MEMBER_PROOFS.get() + 1);
            crate::term_graph::stage_mark("verify bandwidth by closed path classes", verification);
            return Ok((ResolvedLinkModes::default(), Some(classes)));
        }
    }

    // Build NetClause lookup over StoredModel if any net clauses exist.
    let mut stored_net_entries: Vec<(
        TermKey,
        usize,
        PassiveClauseProperty,
        PassiveClauseValue,
        Vec<Vec<LocalCell>>,
    )> = Vec::new();
    let mut unique_author_bases: HashMap<TermKey, Vec<LocalCell>> = HashMap::new();
    if !net_clauses_raw.is_empty() {
        let wire_inventory = match cached_wire_inventory.take() {
            Some(inv) => inv,
            None => super::super::scoped::net_bindings::saved_wire_inventory(
                model,
                stored
                    .graph
                    .rows("term_fact")
                    .iter()
                    .filter_map(|row| match row.as_slice() {
                        [Val::Int(t), Val::Text(n), Val::Text(v)]
                            if n == super::super::scoped::net_bindings::FACT =>
                        {
                            Some((*t, v.as_str()))
                        }
                        _ => None,
                    }),
            )?,
        };
        let mut ranked_targets = BTreeSet::new();
        let mut tmp = Vec::new();
        for (author, target_set, ob) in &net_clauses_raw {
            let pfx = if *author == model.root {
                String::new()
            } else {
                super::super::constraint_validation::model_least_path_by(model, *author, str::cmp)
                    .unwrap_or_default()
            };
            let mut targets = Vec::new();
            if let Some(set_ref) = target_set {
                let mut rebased = set_ref.clone();
                rebased.scope = author.0;
                if let Some(rel) =
                    arena.add_ref(&wire_inventory.blocks, &rebased, 0, &wire_inventory.cells)?
                {
                    let mut members = Vec::new();
                    arena.members(&rel.digest, &mut members);
                    for (chain, tail) in members {
                        let rel_chain = super::super::constraints::render_chain_in(model, &chain);
                        let t = match tail {
                            Some(t) if rel_chain.is_empty() => t,
                            Some(t) => format!("{rel_chain}/{t}"),
                            None => rel_chain,
                        };
                        targets.push(t);
                    }
                }
            } else {
                targets.push(ob.target.clone());
            }
            for target in targets {
                let abs_target = join(&pfx, &target);
                ranked_targets.insert(abs_target.clone());
                let mut chains = BTreeSet::new();
                let (net_term, chain, tail) =
                    resolve_model_rel_chain(model, &mut cell_indices, *author, &target)?
                        .unwrap_or_else(|| (*author, Vec::new(), target));
                if let Some((net, offset)) = wire_inventory.net_of(net_term, &tail) {
                    let raw_chain: Vec<LocalCell> = chain.iter().map(|(_, c)| *c).collect();
                    for end in super::super::wiring::climb_and_resolve_named_net(
                        &source, *author, &raw_chain, net, offset,
                    )? {
                        if end.kind == ComponentKind::Cable {
                            chains.insert(end.leaf.chain);
                        }
                    }
                }
                tmp.push((
                    *author,
                    abs_target,
                    PassiveClauseProperty::from_constraint(ob.property),
                    PassiveClauseValue::from_constraint(ob.property, &ob.value),
                    chains.into_iter().collect::<Vec<_>>(),
                ));
            }
        }
        let rank_map: HashMap<String, usize> = ranked_targets
            .into_iter()
            .enumerate()
            .map(|(i, s)| (s, i))
            .collect();
        for (author, abs_target, prop, val, chains) in tmp {
            stored_net_entries.push((author, rank_map[&abs_target], prop, val, chains));
        }
    }
    crate::term_graph::stage_mark("verify bandwidth membership", verification);
    let placements_of = |t: TermKey| model.placement_counts.get(&t).copied().unwrap_or(0);
    for &term in model.terms.keys() {
        if term != model.root && placements_of(term) == 1 {
            if let Some(base) = super::super::placement_runs::first_placement(&source, term) {
                unique_author_bases.insert(term, base.into_iter().map(|(_, c)| c).collect());
            }
        }
    }
    let clauses_for_stored = |route_cables: &[(TermKey, Vec<LocalCell>)]| -> Vec<PassiveNetClause> {
        let mut out = Vec::new();
        for (author, tr, prop, val, cab_list) in &stored_net_entries {
            let mut indices = Vec::new();
            for (ci, (scope, chain)) in route_cables.iter().enumerate() {
                let terms = terms_along(&source, *scope, chain);
                let mut matched = (0..=chain.len()).any(|k| {
                    terms[k] == *author && cab_list.iter().any(|c| c.as_slice() == &chain[k..])
                });
                if !matched && *author == model.root && *scope != model.root {
                    if let Some(base) = unique_author_bases.get(scope) {
                        let mut full = base.clone();
                        full.extend_from_slice(chain);
                        if cab_list.iter().any(|c| *c == full) {
                            matched = true;
                        }
                    }
                }
                if matched {
                    indices.push(ci);
                }
            }
            if !indices.is_empty() {
                out.push(PassiveNetClause {
                    target_rank: *tr,
                    property: *prop,
                    value: val.clone(),
                    cable_indices: indices,
                });
            }
        }
        out
    };
    struct ProvisionalTgCheck {
        prov_idx: usize,
        tg_scope: TermKey,
        tg_chain: Vec<LocalCell>,
        c_ty: TermKey,
        c_mode: String,
        rate: Option<u64>,
        parent_term: TermKey,
        last_cell: LocalCell,
    }
    let all_members: HashSet<(TermKey, u32)> = scope_contexts
        .iter()
        .flat_map(|sc| sc.down.iter().chain(&sc.up))
        .map(|pin| (pin.ty, pin.terminal))
        .collect();
    let mut member_scope_counts: HashMap<(TermKey, u32), usize> = HashMap::new();
    for sc in &scope_contexts {
        let unique: HashSet<(TermKey, u32)> = sc
            .down
            .iter()
            .chain(&sc.up)
            .map(|pin| (pin.ty, pin.terminal))
            .collect();
        for member in unique {
            *member_scope_counts.entry(member).or_default() += 1;
        }
    }
    let empty_set = crate::verilog_constraints::uninvoked();
    let mut resolved_modes = ResolvedLinkModes::default();
    let mut recorded_phys: HashSet<(TermKey, Vec<LocalCell>, u32)> = HashSet::new();
    let mut provisional_sums: Vec<(usize, ScopeSum)> = Vec::new();
    let mut prov_searched: Vec<bool> = Vec::new();
    let mut provisional_splits: Vec<ProvisionalSplit> = Vec::new();
    let mut provisional_cable_overrides: Vec<(usize, TermKey, Vec<LocalCell>, String)> = Vec::new();
    let mut provisional_end_overrides: Vec<(usize, TermKey, Vec<LocalCell>, u32, String)> =
        Vec::new();
    let mut provisional_tg_checks: Vec<ProvisionalTgCheck> = Vec::new();
    let mut seeds: Vec<usize> = Vec::new();
    let mut type_rates: HashMap<(TermKey, u32), (u64, Protocol)> = HashMap::new();
    let mut members_read = 0usize;

    'contexts: for (ci, sc) in scope_contexts.iter().enumerate() {
        let weight = placements_of(sc.author);
        if weight == 0 {
            continue;
        }
        let down_set: HashSet<(Vec<LocalCell>, u32)> = sc
            .down
            .iter()
            .map(|p| (p.chain.iter().map(|(_, c)| *c).collect(), p.terminal))
            .collect();
        let up_set: HashSet<(Vec<LocalCell>, u32)> = sc
            .up
            .iter()
            .map(|p| (p.chain.iter().map(|(_, c)| *c).collect(), p.terminal))
            .collect();

        let mut pin_evals = Vec::new();
        let mut coupled = false;
        let mut any_flexible = false;
        for (pin, is_down) in sc
            .down
            .iter()
            .map(|p| (p, true))
            .chain(sc.up.iter().map(|p| (p, false)))
        {
            members_read += 1;
            let traces =
                resolve_member_routes_with(&source, &placements_of, &parents, sc.author, pin)?;
            ensure!(!traces.is_empty(), "{}", words::NO_COMPLETED_ROUTE);
            let mut evals = Vec::with_capacity(traces.len());
            for tr in traces {
                let MemberTrace::Completed(route) = tr else {
                    bail!(words::NO_COMPLETED_ROUTE);
                };
                if let Some(far_key) = &route.same_scope_far {
                    if is_down {
                        ensure!(!up_set.contains(far_key), "{}", words::OVERLAP);
                        ensure!(!down_set.contains(far_key), "{}", words::DUPLICATE_ROUTE);
                    } else {
                        ensure!(!down_set.contains(far_key), "{}", words::OVERLAP);
                        ensure!(!up_set.contains(far_key), "{}", words::DUPLICATE_ROUTE);
                    }
                }
                if all_members.contains(&route.link.b)
                    || member_scope_counts.get(&route.link.a).copied().unwrap_or(0) > 1
                {
                    coupled = true;
                }
                let nc = clauses_for_stored(&route.cables);
                let choices = match specs.eval_link(
                    &classifier,
                    &route.link,
                    &nc,
                    objectives,
                    None,
                    &empty_set,
                    &[],
                ) {
                    Ok(RouteEval::Choices(c)) => c,
                    Ok(RouteEval::Incomplete) => bail!(words::INCOMPLETE),
                    Ok(RouteEval::NoMode) => {
                        bail!("no configured mode satisfies aggregate route hard clauses")
                    }
                    Err(Stop::Fail(e)) => return Err(e),
                };
                for ch in &choices {
                    ensure!(
                        ch.protocol == sc.protocol,
                        "aggregate route uses protocol {:?}, not its group's {:?}",
                        ch.protocol,
                        sc.protocol
                    );
                }
                if choices.iter().any(|c| c.rate != choices[0].rate) {
                    any_flexible = true;
                }
                evals.push((route, choices));
            }
            pin_evals.push((pin, is_down, evals));
        }

        // Cross-check bounds & realized `tg_cable_mode` for each placement variant.
        let mut order: Vec<usize> = (0..pin_evals.len()).collect();
        order.sort_by(|&a, &b| {
            fabric_model::path_order::compare_paths(
                &pin_evals[a].0.selector,
                &pin_evals[b].0.selector,
            )
        });
        let all_uniform = pin_evals.iter().all(|(_, _, evs)| {
            let first = &evs[0].1;
            evs.iter().all(|(_, choices)| {
                choices.len() == first.len()
                    && choices
                        .iter()
                        .zip(first)
                        .all(|(a, b)| a.rate == b.rate && a.cables == b.cables)
            })
        });
        struct StoredGroupEntry<'g> {
            weight: u128,
            per_pin: Vec<(&'g Pin, bool, &'g CompletedRoute, &'g [ChoiceOption])>,
        }
        let groups_for_context: Vec<StoredGroupEntry<'_>> = if all_uniform {
            vec![StoredGroupEntry {
                weight,
                per_pin: pin_evals
                    .iter()
                    .map(|(p, d, evs)| (*p, *d, &evs[0].0, evs[0].1.as_slice()))
                    .collect(),
            }]
        } else {
            let mut by_var: BTreeMap<Vec<(TermKey, LocalCell)>, Vec<Option<usize>>> =
                BTreeMap::new();
            for (pi, (_, _, evs)) in pin_evals.iter().enumerate() {
                for (ei, (r, _)) in evs.iter().enumerate() {
                    let row = by_var
                        .entry(r.variant_key.clone())
                        .or_insert_with(|| vec![None; pin_evals.len()]);
                    row[pi] = Some(ei);
                }
            }
            by_var
                .into_values()
                .map(|idxs| {
                    let mut w = weight;
                    let mut per_pin = Vec::with_capacity(pin_evals.len());
                    for (pi, opt_ei) in idxs.into_iter().enumerate() {
                        let ei = opt_ei.unwrap_or(0);
                        let (p, d, evs) = &pin_evals[pi];
                        let (route, choices) = &evs[ei];
                        w = route.weight;
                        per_pin.push((*p, *d, route, choices.as_slice()));
                    }
                    StoredGroupEntry { weight: w, per_pin }
                })
                .collect()
        };

        for group in &groups_for_context {
            let default_down: Vec<u64> = group
                .per_pin
                .iter()
                .filter(|(_, d, _, _)| *d)
                .map(|(_, _, _, choices)| choices[0].rate)
                .collect();
            let default_up: Vec<u64> = group
                .per_pin
                .iter()
                .filter(|(_, d, _, _)| !*d)
                .map(|(_, _, _, choices)| choices[0].rate)
                .collect();
            let mut holds = true;
            for &(n, d) in &sc.bounds {
                holds &= within(
                    default_down.iter().copied(),
                    default_up.iter().copied(),
                    n,
                    d,
                )?;
            }
            let mut chosen_idx = vec![0usize; group.per_pin.len()];
            let mut searched = false;
            if !holds {
                ensure!(any_flexible, "{}", words::BOUND_EXCEEDED);
                if coupled {
                    seeds.push(ci);
                    continue 'contexts;
                }
                searched = true;
                let runs: Vec<CableRun> = order
                    .iter()
                    .map(|&pi| CableRun {
                        count: 1,
                        down: group.per_pin[pi].1,
                        rates: group.per_pin[pi].3.iter().map(|c| c.rate).collect(),
                    })
                    .collect();
                let phases = mode_phases(&runs, &sc.bounds).context(words::BOUND_EXCEEDED)?;
                for (&pi, phase) in order.iter().zip(&phases) {
                    chosen_idx[pi] = phase[0].0;
                }
            }
            let down_rates: Vec<u64> = group
                .per_pin
                .iter()
                .enumerate()
                .filter(|(_, (_, d, _, _))| *d)
                .map(|(pi, (_, _, _, choices))| choices[chosen_idx[pi]].rate)
                .collect();
            let up_rates: Vec<u64> = group
                .per_pin
                .iter()
                .enumerate()
                .filter(|(_, (_, d, _, _))| !*d)
                .map(|(pi, (_, _, _, choices))| choices[chosen_idx[pi]].rate)
                .collect();
            for &(n, d) in &sc.bounds {
                ensure!(
                    within(down_rates.iter().copied(), up_rates.iter().copied(), n, d)?,
                    "the mode phases of a scope do not meet its bound"
                );
            }
            let prov_idx = provisional_sums.len();
            for (pi, (pin, _, route, choices)) in group.per_pin.iter().enumerate() {
                let ch = &choices[chosen_idx[pi]];
                let member = (pin.ty, pin.terminal);
                if !searched && all_uniform {
                    type_rates.insert(member, (ch.rate, ch.protocol.clone()));
                } else {
                    type_rates.remove(&member);
                }
                let evs_for_pin: &[(&CompletedRoute, &[ChoiceOption])] = if all_uniform {
                    &[]
                } else {
                    &[(route, choices)]
                };
                let mut push_route_cables = |r: &CompletedRoute| {
                    for ((c_scope, c_chain), c_mode) in r.cables.iter().zip(&ch.cables) {
                        let (tg_scope, tg_chain) =
                            lift_cable_to_closing_term(&source, &r.variant_key, *c_scope, c_chain);
                        provisional_cable_overrides.push((
                            prov_idx,
                            tg_scope,
                            tg_chain.clone(),
                            c_mode.clone(),
                        ));
                        if let Some((&last_cell, prefix_cells)) = c_chain.split_last() {
                            let c_terms = terms_along(&source, *c_scope, prefix_cells);
                            let parent_term = *c_terms.last().expect("parent");
                            let c_ty = source.child(parent_term, last_cell);
                            provisional_tg_checks.push(ProvisionalTgCheck {
                                prov_idx,
                                tg_scope,
                                tg_chain,
                                c_ty,
                                c_mode: c_mode.clone(),
                                rate: Some(ch.rate),
                                parent_term,
                                last_cell,
                            });
                        }
                    }
                };
                if all_uniform {
                    for (r, _) in &pin_evals[pi].2 {
                        push_route_cables(r);
                    }
                } else {
                    for (r, _) in evs_for_pin {
                        push_route_cables(r);
                    }
                }
                let (a_mode, b_mode) = classifier.selected_end_modes(&route.link, &ch.cables);
                provisional_end_overrides.push((
                    prov_idx,
                    sc.author,
                    pin.chain.iter().map(|(_, c)| *c).collect(),
                    pin.terminal,
                    a_mode.clone(),
                ));
                if all_uniform {
                    let first_canon = route.link.clone().canonical();
                    let same_canon = pin_evals[pi]
                        .2
                        .iter()
                        .all(|(r, _)| r.link.clone().canonical() == first_canon);
                    if same_canon {
                        if recorded_phys.insert(route.physical_key.clone()) {
                            let flipped = first_canon != route.link;
                            let end_modes = if flipped {
                                (b_mode, a_mode)
                            } else {
                                (a_mode, b_mode)
                            };
                            provisional_splits.push(ProvisionalSplit {
                                prov_idx,
                                canon: first_canon,
                                end_modes,
                                weight: group.weight,
                            });
                        }
                    } else {
                        for (r, _) in &pin_evals[pi].2 {
                            if recorded_phys.insert(r.physical_key.clone()) {
                                let (ea, eb) = classifier.selected_end_modes(&r.link, &ch.cables);
                                let canon = r.link.clone().canonical();
                                let flipped = canon != r.link;
                                let end_modes = if flipped { (eb, ea) } else { (ea, eb) };
                                provisional_splits.push(ProvisionalSplit {
                                    prov_idx,
                                    canon,
                                    end_modes,
                                    weight: r.weight,
                                });
                            }
                        }
                    }
                } else if recorded_phys.insert(route.physical_key.clone()) {
                    let canon = route.link.clone().canonical();
                    let flipped = canon != route.link;
                    let end_modes = if flipped {
                        (b_mode, a_mode)
                    } else {
                        (a_mode, b_mode)
                    };
                    provisional_splits.push(ProvisionalSplit {
                        prov_idx,
                        canon,
                        end_modes,
                        weight: group.weight,
                    });
                }
            }
            prov_searched.push(searched);
            provisional_sums.push((
                ci,
                ScopeSum {
                    term: sc.author,
                    target: sc.target.clone(),
                    target_rel: sc.target_rel.clone(),
                    weight: group.weight,
                    instance: None,
                    except: Vec::new(),
                    under: None,
                    except_under: Vec::new(),
                    down_bps: down_rates.iter().map(|r| u128::from(*r)).sum(),
                    up_bps: up_rates.iter().map(|r| u128::from(*r)).sum(),
                    bounds: sc.bounds.clone(),
                    member_rates: Vec::new(),
                },
            ));
        }
    }

    crate::term_graph::stage_mark("verify bandwidth member route choices", verification);
    let record_verified = |verified_cables: &mut BTreeSet<(TermKey, Vec<LocalCell>)>,
                           tg_scope: TermKey,
                           tg_chain: &[LocalCell]| {
        let terms = terms_along(&source, tg_scope, tg_chain);
        for k in 0..tg_chain.len() {
            verified_cables.insert((terms[k], tg_chain[k..].to_vec()));
        }
    };

    if !seeds.is_empty() {
        let orig_weights: Vec<u128> = provisional_sums.iter().map(|(_, s)| s.weight).collect();
        let coupled_contexts: Vec<Context> = scope_contexts
            .iter()
            .map(|sc| Context {
                a: sc.author,
                target: sc.target.clone(),
                target_rel: sc.target_rel.clone(),
                absolute: sc.absolute.clone(),
                clauses: Vec::new(),
            })
            .collect();
        let coupled_scopes: Vec<Scope> = scope_contexts
            .iter()
            .map(|sc| Scope {
                down: sc.down.clone(),
                up: sc.up.clone(),
                bounds: sc.bounds.clone(),
                protocol: sc.protocol.clone(),
            })
            .collect();
        let mut list_placements = |t: TermKey| -> R<Vec<Chain>> {
            Ok(super::super::constraints::placements_in(&source, t))
        };
        let mut coupled = match coupled_summary_with(
            &source,
            &classifier,
            &specs,
            &coupled_contexts,
            &coupled_scopes,
            &[],
            &empty_set,
            &seeds,
            provisional_sums,
            provisional_splits,
            members_read,
            0,
            type_rates,
            resolved_modes,
            &clauses_for_stored,
            objectives,
            &placements_of,
            &mut list_placements,
        ) {
            Ok(res) => res,
            Err(Stop::Fail(e)) => return Err(e),
        };
        let mut coupled_override_sets: Vec<(
            TermKey,
            Vec<super::super::placement_runs::Hop>,
            Vec<LocalCell>,
        )> = Vec::new();
        for (tg_scope, tg_hops, tg_suffix, c_ty, c_mode, rate) in &coupled.coupled_tg_checks {
            let rep_chain: Vec<LocalCell> = tg_hops
                .iter()
                .map(|h| LocalCell(h.run.start))
                .chain(tg_suffix.iter().copied())
                .collect();
            let (tg_mode, tg_rate) = tg_cable_mode_at(*tg_scope, &rep_chain, *c_ty)?;
            ensure!(
                tg_mode == *c_mode && tg_rate == *rate,
                "stored tg_cable_mode ({tg_mode}, {tg_rate:?}) disagrees with coupled bandwidth-solved ({c_mode}, {rate:?}) at term {} cell {}",
                tg_scope.0,
                rep_chain.last().map_or(0, |c| c.0)
            );
            coupled_override_sets.push((*tg_scope, tg_hops.clone(), tg_suffix.clone()));
            record_verified(verified_cables, *tg_scope, &rep_chain);
        }
        let ov_matches_at = |ov_scope: TermKey,
                             ov_hops: &[super::super::placement_runs::Hop],
                             ov_suffix: &[LocalCell],
                             terms_at_scope: &[TermKey],
                             chain_at_scope: &[LocalCell]|
         -> bool {
            terms_at_scope[0] == ov_scope
                && chain_at_scope.len() == ov_hops.len() + ov_suffix.len()
                && ov_hops.iter().enumerate().all(|(i, h)| {
                    terms_at_scope[i] == h.parent
                        && h.run.start <= chain_at_scope[i].0
                        && chain_at_scope[i].0 < h.run.end
                })
                && chain_at_scope[ov_hops.len()..] == ov_suffix[..]
        };
        for chk in provisional_tg_checks {
            let rem = coupled.main_weights.get(chk.prov_idx).copied().unwrap_or(0);
            if rem == 0 {
                continue;
            }
            let chk_terms = terms_along(&source, chk.tg_scope, &chk.tg_chain);
            let directly_or_desc_covered = (0..chk.tg_chain.len()).any(|k| {
                coupled_override_sets
                    .iter()
                    .any(|(ov_scope, ov_hops, ov_suffix)| {
                        ov_matches_at(
                            *ov_scope,
                            ov_hops,
                            ov_suffix,
                            &chk_terms[k..],
                            &chk.tg_chain[k..],
                        )
                    })
            });
            if directly_or_desc_covered {
                continue;
            }
            struct MatchedOv {
                ov_scope: TermKey,
                prefix_hops: Vec<super::super::placement_runs::Hop>,
            }
            let matching_ovs: Vec<MatchedOv> = if chk.tg_scope != model.root {
                coupled_override_sets
                    .iter()
                    .filter_map(|(ov_scope, ov_hops, ov_suffix)| {
                        let ov_full_len = ov_hops.len() + ov_suffix.len();
                        let prefix_len = ov_full_len.checked_sub(chk.tg_chain.len())?;
                        if prefix_len == 0 {
                            return None;
                        }
                        let ov_rep_chain: Vec<LocalCell> = ov_hops
                            .iter()
                            .map(|h| LocalCell(h.run.start))
                            .chain(ov_suffix.iter().copied())
                            .collect();
                        let ov_terms = terms_along(&source, *ov_scope, &ov_rep_chain);
                        if ov_terms[prefix_len] != chk.tg_scope {
                            return None;
                        }
                        for i in prefix_len..ov_hops.len() {
                            let c = chk.tg_chain[i - prefix_len];
                            if ov_terms[i] != ov_hops[i].parent
                                || c.0 < ov_hops[i].run.start
                                || c.0 >= ov_hops[i].run.end
                            {
                                return None;
                            }
                        }
                        let suffix_start_in_chk = ov_hops.len().saturating_sub(prefix_len);
                        if chk.tg_chain[suffix_start_in_chk..]
                            != ov_rep_chain[prefix_len + suffix_start_in_chk..]
                        {
                            return None;
                        }
                        let prefix_hops: Vec<super::super::placement_runs::Hop> = (0..prefix_len)
                            .map(|i| {
                                if i < ov_hops.len() {
                                    ov_hops[i]
                                } else {
                                    super::super::placement_runs::hop_of(
                                        ov_terms[i],
                                        ov_rep_chain[i],
                                    )
                                }
                            })
                            .collect();
                        Some(MatchedOv {
                            ov_scope: *ov_scope,
                            prefix_hops,
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            if matching_ovs.is_empty() {
                let (tg_mode, tg_rate) = tg_cable_mode_at(chk.tg_scope, &chk.tg_chain, chk.c_ty)?;
                ensure!(
                    tg_mode == chk.c_mode && tg_rate == chk.rate,
                    "stored tg_cable_mode ({tg_mode}, {tg_rate:?}) disagrees with bandwidth-solved ({}, {:?}) at term {} cell {}",
                    chk.c_mode,
                    chk.rate,
                    chk.parent_term.0,
                    chk.last_cell.0
                );
                record_verified(verified_cables, chk.tg_scope, &chk.tg_chain);
            } else {
                let first_scope = matching_ovs[0].ov_scope;
                let check_scope = if matching_ovs.iter().all(|m| m.ov_scope == first_scope) {
                    first_scope
                } else {
                    model.root
                };
                let mut rems =
                    super::super::placement_runs::contexts_from(&source, check_scope, chk.tg_scope);
                for MatchedOv {
                    ov_scope,
                    prefix_hops,
                } in matching_ovs
                {
                    let base_hops_list = if ov_scope == check_scope {
                        vec![Vec::new()]
                    } else {
                        super::super::placement_runs::contexts_from(&source, check_scope, ov_scope)
                    };
                    for base_hops in base_hops_list {
                        let mut full_ov = base_hops;
                        full_ov.extend(prefix_hops.iter().copied());
                        rems = rems
                            .into_iter()
                            .flat_map(|ctx| super::super::placement_runs::subtract(&ctx, &full_ov))
                            .collect();
                    }
                }
                for rem_ctx in rems {
                    if super::super::placement_runs::count(&rem_ctx) == 0 {
                        continue;
                    }
                    let mut full_chain: Vec<LocalCell> =
                        rem_ctx.iter().map(|h| LocalCell(h.run.start)).collect();
                    full_chain.extend_from_slice(&chk.tg_chain);
                    let (tg_mode, tg_rate) = tg_cable_mode_at(check_scope, &full_chain, chk.c_ty)?;
                    ensure!(
                        tg_mode == chk.c_mode && tg_rate == chk.rate,
                        "stored tg_cable_mode ({tg_mode}, {tg_rate:?}) disagrees with bandwidth-solved ({}, {:?}) at term {} cell {}",
                        chk.c_mode,
                        chk.rate,
                        chk.parent_term.0,
                        chk.last_cell.0
                    );
                    record_verified(verified_cables, check_scope, &full_chain);
                }
            }
        }
        let mut rem_cable_overrides: HashMap<(TermKey, Vec<LocalCell>), (String, bool)> =
            HashMap::new();
        for (prov_idx, tg_scope, tg_chain, mode) in provisional_cable_overrides {
            let rem = coupled.main_weights.get(prov_idx).copied().unwrap_or(0);
            if rem > 0 {
                let is_searched = prov_searched.get(prov_idx).copied().unwrap_or(false);
                rem_cable_overrides
                    .entry((tg_scope, tg_chain))
                    .and_modify(|(prev_m, prev_s)| {
                        if is_searched && !*prev_s {
                            *prev_m = mode.clone();
                            *prev_s = true;
                        }
                    })
                    .or_insert((mode, is_searched));
            }
        }
        for ((tg_scope, tg_chain), (mode, is_searched)) in rem_cable_overrides {
            if !is_searched {
                let terms = terms_along(&source, tg_scope, &tg_chain);
                if coupled
                    .summary
                    .resolved_modes
                    .override_for(&terms, &tg_chain)
                    .is_some()
                {
                    continue;
                }
            }
            coupled
                .summary
                .resolved_modes
                .cable_overrides
                .entry((tg_scope, tg_chain))
                .or_insert(mode);
        }
        let mut rem_end_overrides: HashMap<(TermKey, Vec<LocalCell>, u32), String> = HashMap::new();
        for (prov_idx, author, pin_chain, terminal, mode) in provisional_end_overrides {
            let rem = coupled.main_weights.get(prov_idx).copied().unwrap_or(0);
            if rem > 0 && rem == orig_weights.get(prov_idx).copied().unwrap_or(0) {
                rem_end_overrides.insert((author, pin_chain, terminal), mode);
            }
        }
        for (key, mode) in rem_end_overrides {
            coupled
                .summary
                .resolved_modes
                .end_overrides
                .entry(key)
                .or_insert(mode);
        }
        return Ok((coupled.summary.resolved_modes, None));
    }

    for (_, tg_scope, tg_chain, mode) in provisional_cable_overrides {
        resolved_modes
            .cable_overrides
            .insert((tg_scope, tg_chain), mode);
    }
    for (_, author, pin_chain, terminal, mode) in provisional_end_overrides {
        resolved_modes
            .end_overrides
            .insert((author, pin_chain, terminal), mode);
    }
    for split in provisional_splits {
        commit_link_split(
            &mut resolved_modes,
            split.canon,
            split.end_modes,
            split.weight,
        );
    }
    for chk in provisional_tg_checks {
        let (tg_mode, tg_rate) = tg_cable_mode_at(chk.tg_scope, &chk.tg_chain, chk.c_ty)?;
        ensure!(
            tg_mode == chk.c_mode && tg_rate == chk.rate,
            "stored tg_cable_mode ({tg_mode}, {tg_rate:?}) disagrees with bandwidth-solved ({}, {:?}) at term {} cell {}",
            chk.c_mode,
            chk.rate,
            chk.parent_term.0,
            chk.last_cell.0
        );
        record_verified(verified_cables, chk.tg_scope, &chk.tg_chain);
    }

    Ok((resolved_modes, None))
}
