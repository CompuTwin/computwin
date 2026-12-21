//! Latency paths read from term wiring and effective operating modes.
use super::*;

thread_local! {
    static TERM_EDGE_WORK: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// Number of component walks and visited terminals on this oracle thread.
pub fn term_edge_work_on_this_thread() -> (usize, usize) {
    TERM_EDGE_WORK.with(std::cell::Cell::get)
}

type DomainReader<'a> = dyn FnMut(&crate::verilog_hops::Bound, &[String]) -> Result<fabric_model::latency::LatencyDomain>
    + 'a;

/// Read a component directly from its normalized term nets, forwarding owners,
/// logical incidences and enclosing placements. Weighted physical-edge rows
/// and physical failure-unit membership are not inputs to this walk.
fn with_term_domain_reader<T>(
    cand_stored: &StoredModel,
    cand_resolved: &ResolvedLinkModes,
    objectives: &[String],
    source_plan: Option<&crate::term_graph::folds::AuthoredClausePlan>,
    read: impl FnOnce(
        &fabric_model::normalized::Model,
        &Classifier<'_, '_>,
        &BTreeMap<TermKey, CableTypeRow>,
        &mut DomainReader<'_>,
    ) -> Result<T>,
) -> Result<T> {
    use crate::build::flat_order::{
        device_info_of, DeviceInfo, EdgeKey, PassivePathStart, PortOrder, Seq, Tier, TierFold,
        VertexKey,
    };
    use crate::build::wiring::{lane_path_from, render_chain, render_terminal};
    use crate::verilog_latency::{
        forwarding_figure_of, link_figure,
        paths::{Ancestors, Wire, WireKind},
        Figure, Gap,
    };
    use crate::verilog_optical::{EndKey, UNBOUND, UNSELECTED_MODE};
    use fabric_model::normalized::{absolutize, join, RowKey};
    use std::collections::{HashSet, VecDeque};

    const ALL_TABLES: [Table; 10] = [
        Table::CableTypes,
        Table::Cables,
        Table::PassiveMaps,
        Table::Faces,
        Table::Nets,
        Table::DomainDecls,
        Table::TopoInstances,
        Table::TopoLogicalLinks,
        Table::TopoDeviceForwarding,
        Table::RequiredReachabilityDomains,
    ];
    let has_missing_variant_rows = cand_stored.model.terms.iter().any(|(&term, info)| {
        info.variant_of.is_some()
            && ALL_TABLES.iter().any(|&table| {
                let start = RowKey {
                    term,
                    table,
                    key: String::new(),
                };
                let has_own = cand_stored
                    .model
                    .rows
                    .range(start..)
                    .next()
                    .is_some_and(|(k, _)| k.term == term && k.table == table);
                if has_own {
                    return false;
                }
                let mut cur = info.variant_of;
                while let Some(base) = cur {
                    let b_start = RowKey {
                        term: base,
                        table,
                        key: String::new(),
                    };
                    if cand_stored
                        .model
                        .rows
                        .range(b_start..)
                        .next()
                        .is_some_and(|(k, _)| k.term == base && k.table == table)
                    {
                        return true;
                    }
                    cur = cand_stored
                        .model
                        .terms
                        .get(&base)
                        .and_then(|t| t.variant_of);
                }
                false
            })
    });
    let materialized_buf = if has_missing_variant_rows {
        let mut materialized = cand_stored.clone();
        let variant_terms: Vec<TermKey> = materialized
            .model
            .terms
            .iter()
            .filter_map(|(&term, info)| info.variant_of.map(|_| term))
            .collect();
        for term in variant_terms {
            for table in ALL_TABLES {
                let start = RowKey {
                    term,
                    table,
                    key: String::new(),
                };
                let has_own = materialized
                    .model
                    .rows
                    .range(start..)
                    .next()
                    .is_some_and(|(k, _)| k.term == term && k.table == table);
                if has_own {
                    continue;
                }
                let mut cur = materialized
                    .model
                    .terms
                    .get(&term)
                    .and_then(|t| t.variant_of);
                while let Some(base) = cur {
                    let b_start = RowKey {
                        term: base,
                        table,
                        key: String::new(),
                    };
                    let inherited: Vec<(String, serde_json::Value)> = materialized
                        .model
                        .rows
                        .range(b_start..)
                        .take_while(|(k, _)| k.term == base && k.table == table)
                        .map(|(k, v)| (k.key.clone(), v.clone()))
                        .collect();
                    if !inherited.is_empty() {
                        for (key, value) in inherited {
                            materialized
                                .model
                                .rows
                                .insert(RowKey { term, table, key }, value);
                        }
                        break;
                    }
                    cur = materialized
                        .model
                        .terms
                        .get(&base)
                        .and_then(|t| t.variant_of);
                }
            }
        }
        Some(materialized)
    } else {
        None
    };
    let stored = materialized_buf.as_ref().unwrap_or(cand_stored);
    let model = &stored.model;
    let root = model.root;

    let mut classifier = Classifier::new_stored(stored)?;
    for (ty, chosen_mode) in &cand_resolved.type_overrides {
        if let Some(bound) = classifier.bounds.get_mut(ty) {
            if bound.modes.contains_key(chosen_mode) {
                let mut narrowed = (**bound).clone();
                narrowed.modes.retain(|name, _| name == chosen_mode);
                for terminal in &mut narrowed.specification.terminals {
                    terminal.modes.retain(|name| name == chosen_mode);
                }
                *bound = Arc::new(narrowed);
            }
        }
    }

    let source = ModelSource::new(model, model);
    let saved_plan;
    let authored_plan = match source_plan {
        Some(plan) => plan,
        None => {
            saved_plan = crate::term_graph::folds::authored_clause_plan_of(stored, objectives)?;
            &saved_plan
        }
    };
    let mut authored_cache = HashMap::new();
    let cable_types: BTreeMap<TermKey, CableTypeRow> = classifier
        .cables
        .iter()
        .map(|(&k, v)| (k, (**v).clone()))
        .collect();
    let faces_by_term: HashMap<TermKey, HashMap<u32, u32>> = classifier
        .faces
        .iter()
        .map(|(&term, rows)| {
            let map = rows
                .iter()
                .map(|(_, row)| (row.pin, row.lane.unwrap_or(0)))
                .collect();
            (term, map)
        })
        .collect();
    let specifications = classifier.specifications();
    let has_internal_view = model.rows.keys().any(|k| {
        matches!(
            k.table,
            Table::TopoInstances | Table::TopoLogicalLinks | Table::TopoDeviceForwarding
        )
    });

    // Build dense TermKey -> u32 mapping for TierFold.
    let term_list: Vec<TermKey> = model.terms.keys().copied().collect();
    let term_dense: HashMap<TermKey, u32> = term_list
        .iter()
        .enumerate()
        .map(|(i, &t)| (t, i as u32))
        .collect();
    let mut devices: Vec<Option<DeviceInfo>> = Vec::with_capacity(term_list.len());
    let mut children: Vec<Vec<u32>> = Vec::with_capacity(term_list.len());
    let mut own: Vec<[Option<Tier>; 2]> = Vec::with_capacity(term_list.len());
    for &term in &term_list {
        let mut info = classifier
            .bound(term)
            .map(|b| device_info_of(b))
            .transpose()?
            .flatten();
        if let Some(ref mut d) = info {
            if d.seq == Seq::Switch && !d.nvswitch {
                let own_rel = fabric_model::normalized::REL.to_string();
                let comp = model
                    .rows
                    .range(
                        RowKey {
                            term,
                            table: Table::TopoInstances,
                            key: String::new(),
                        }..,
                    )
                    .take_while(|(k, _)| k.term == term && k.table == Table::TopoInstances)
                    .any(|(_, row)| {
                        serde_json::from_value::<
                            fabric_model::internal_topology::InternalTopologyInstance,
                        >(row.clone())
                        .is_ok_and(|inst| inst.owner_path == own_rel && inst.has_composite_chips())
                    });
                d.composite = comp;
            }
        }
        let s_tier = info
            .as_ref()
            .filter(|d| d.seq == Seq::Switch)
            .and_then(|d| d.tier);
        let c_tier = info
            .as_ref()
            .filter(|d| d.seq == Seq::Compute)
            .and_then(|d| d.tier);
        own.push([s_tier, c_tier]);
        devices.push(info);
        children.push(
            model
                .cells_of(term)
                .iter()
                .map(|c| term_dense[&c.child])
                .collect(),
        );
    }
    let mut heights = vec![None::<usize>; term_list.len()];
    fn compute_height(idx: usize, children: &[Vec<u32>], heights: &mut [Option<usize>]) -> usize {
        if let Some(h) = heights[idx] {
            return h;
        }
        let h = children[idx]
            .iter()
            .map(|&ch| 1 + compute_height(ch as usize, children, heights))
            .max()
            .unwrap_or(0);
        heights[idx] = Some(h);
        h
    }
    let mut levels: Vec<Vec<u32>> = Vec::new();
    for i in 0..term_list.len() {
        let h = compute_height(i, &children, &mut heights);
        if levels.len() <= h {
            levels.resize(h + 1, Vec::new());
        }
        levels[h].push(i as u32);
    }
    let tier_fold = TierFold::new(children, own, term_dense[&root], &levels);

    let device_info_at = |term: TermKey| -> Option<&DeviceInfo> {
        term_dense
            .get(&term)
            .and_then(|&d| devices[d as usize].as_ref())
    };

    let contexts = crate::build::context_index::ContextIndex::new(model);
    let effective = |chain: &[LocalCell]| {
        let mut base = root;
        let mut context = 0;
        for &cell in chain {
            let child = crate::build::wiring::Structure::child(&source, base, cell);
            context = contexts.child_context(base, context, cell, child);
            base = child;
        }
        contexts.rows_term(base, context)
    };

    let vertex_key_for = |owner_path: &str,
                          chain: &[LocalCell],
                          tail: &str,
                          crossbar: bool|
     -> Result<Option<VertexKey>> {
        let terms = terms_along(&source, root, chain);
        let Some(info) = device_info_at(effective(chain)) else {
            return Ok(crossbar.then(|| VertexKey::Forwarder {
                owner: owner_path.to_owned(),
            }));
        };
        let slot = if crossbar {
            if info.nvswitch || (info.nvlink_envelope && has_internal_view) {
                return Ok(Some(VertexKey::Forwarder {
                    owner: owner_path.to_owned(),
                }));
            }
            u32::MAX
        } else {
            let Some(&slot) = info.slots.get(tail) else {
                return Ok(None);
            };
            slot
        };
        let dense_chain: Vec<(u32, u32)> = chain
            .iter()
            .enumerate()
            .map(|(i, c)| (term_dense[&terms[i]], c.0))
            .collect();
        let at: Vec<u32> = chain.iter().map(|c| c.0).collect();
        Ok(Some(VertexKey::Device {
            rank: tier_fold.rank(info.seq, info.tier, &dense_chain),
            seq: info.seq,
            at,
            slot,
        }))
    };

    let mut cell_indices = HashMap::new();
    let internal_figure = Arc::new(Figure {
        gaps: vec![Gap {
            component: crate::build::composite_steps::INTERNAL_GAP.0.to_owned(),
            term: crate::build::composite_steps::INTERNAL_GAP.1,
        }],
        steps: vec![crate::build::composite_steps::internal_step()],
        ..Default::default()
    });

    let logical_incidence = stored_logical::Incidence::read(model)?;
    let logical_at =
        |chain: &[LocalCell], port: &str| logical_incidence.at_port(&source, root, chain, port);

    // Helper to assess one domain member set on `(cand_stored, cand_resolved)`.
    let mut assess_one = |bound: &crate::verilog_hops::Bound,
                          members: &[String]|
     -> Result<fabric_model::latency::LatencyDomain> {
        TERM_EDGE_WORK.with(|work| {
            let (domains, terminals) = work.get();
            work.set((domains + 1, terminals));
        });
        let mut vert_index: HashMap<String, usize> = HashMap::new();
        let mut vertices: Vec<(VertexKey, String, String)> = Vec::new();
        let mut wires: Vec<Wire<EdgeKey>> = Vec::new();
        let mut attached_modes: HashMap<String, String> = HashMap::new();
        let mut member_pins: HashSet<(Vec<LocalCell>, u32)> = HashSet::new();

        let mut resolve_member = |member: &str| -> Result<(Vec<LocalCell>, u32, TermKey, String)> {
            let (owner_path, tail) = member
                .rsplit_once('/')
                .with_context(|| format!("domain member {member} has no owner"))?;
            let (_, chain_pairs, rem) =
                crate::build::constraint_validation::resolve_model_chain_cached(
                    model,
                    root,
                    owner_path,
                    &mut cell_indices,
                )
                .with_context(|| format!("domain member owner {owner_path} missing"))?;
            anyhow::ensure!(rem.is_empty(), "domain member {owner_path} is not a cell");
            let chain: Vec<LocalCell> = chain_pairs.into_iter().map(|(_, c)| c).collect();
            let term = *terms_along(&source, root, &chain)
                .last()
                .context("empty member chain")?;
            let pin_idx = if let Some(spec) = classifier.spec(term) {
                spec.terminals
                    .iter()
                    .position(|t| fabric_verilog::identity::escape(&t.id) == tail || t.id == tail)
                    .with_context(|| format!("domain member terminal {member} missing"))?
            } else {
                bail!("domain member {member} has no bound specification");
            };
            Ok((chain, pin_idx as u32, term, tail.to_owned()))
        };

        let ensure_vertex = |verts: &mut Vec<(VertexKey, String, String)>,
                             v_idx: &mut HashMap<String, usize>,
                             name: &str,
                             chain: &[LocalCell],
                             tail: &str,
                             term: TermKey,
                             crossbar: bool|
         -> Result<usize> {
            if let Some(&idx) = v_idx.get(name) {
                return Ok(idx);
            }
            let key = vertex_key_for(
                if crossbar {
                    name.strip_suffix("#crossbar").unwrap_or(name)
                } else {
                    name
                },
                chain,
                tail,
                crossbar,
            )?
            .with_context(|| format!("latency vertex {name} has no flat vertex key"))?;
            let spec = classifier
                .spec(term)
                .map_or(UNBOUND, |s| s.id.as_str())
                .to_owned();
            let idx = verts.len();
            verts.push((key, name.to_owned(), spec));
            v_idx.insert(name.to_owned(), idx);
            Ok(idx)
        };

        let mut queue: VecDeque<(Vec<LocalCell>, u32, TermKey, String, String)> = VecDeque::new();
        let mut enqueued_pins: HashSet<(Vec<LocalCell>, u32)> = HashSet::new();
        let mut visited_owners: HashSet<Vec<LocalCell>> = HashSet::new();
        let mut added_logical = HashSet::new();
        let mut added_links: HashSet<(Vec<LocalCell>, u32, Vec<LocalCell>, u32)> = HashSet::new();
        let mut forwarding_ports: Vec<(Vec<LocalCell>, u32, TermKey, String, String, u32)> =
            Vec::new();
        let mut composite_owners: Vec<(Vec<LocalCell>, TermKey, String)> = Vec::new();

        for m in members {
            let (chain, pin, term, tail) = resolve_member(m)?;
            member_pins.insert((chain.clone(), pin));
            ensure_vertex(
                &mut vertices,
                &mut vert_index,
                m,
                &chain,
                &tail,
                term,
                false,
            )?;
            if enqueued_pins.insert((chain.clone(), pin)) {
                queue.push_back((chain, pin, term, tail, m.clone()));
            }
        }

        while let Some((chain, pin, term, tail, port_name)) = queue.pop_front() {
            TERM_EDGE_WORK.with(|work| {
                let (domains, terminals) = work.get();
                work.set((domains, terminals + 1));
            });
            for (peer_name, id) in logical_at(&chain, &port_name)? {
                let (peer_chain, peer_pin, peer_term, peer_tail) = resolve_member(&peer_name)?;
                if enqueued_pins.insert((peer_chain.clone(), peer_pin)) {
                    queue.push_back((
                        peer_chain.clone(),
                        peer_pin,
                        peer_term,
                        peer_tail.clone(),
                        peer_name.clone(),
                    ));
                }
                if !added_logical.insert(id.clone()) {
                    continue;
                }
                let a = ensure_vertex(
                    &mut vertices,
                    &mut vert_index,
                    &port_name,
                    &chain,
                    &tail,
                    term,
                    false,
                )?;
                let b = ensure_vertex(
                    &mut vertices,
                    &mut vert_index,
                    &peer_name,
                    &peer_chain,
                    &peer_tail,
                    peer_term,
                    false,
                )?;
                wires.push(Wire {
                    a,
                    b,
                    order: EdgeKey::Logical { id },
                    figure: Arc::clone(&internal_figure),
                    kind: WireKind::InternalLink,
                });
            }
            let start_pinned = Pinned {
                chain: chain.clone(),
                pin: LocalPin(pin),
            };
            if let Some(lane) = lane_path_from(&source, root, &start_pinned)? {
                let far_name = render_terminal(&source, root, &lane.end)?;
                let far_chain = lane.end.chain.clone();
                let far_pin = lane.end.pin.0;
                let far_term = *terms_along(&source, root, &far_chain)
                    .last()
                    .context("missing far term")?;
                let far_tail = far_name
                    .rsplit_once('/')
                    .map_or(far_name.as_str(), |(_, t)| t)
                    .to_owned();
                let from_idx = ensure_vertex(
                    &mut vertices,
                    &mut vert_index,
                    &port_name,
                    &chain,
                    &tail,
                    term,
                    false,
                )?;
                let to_idx = ensure_vertex(
                    &mut vertices,
                    &mut vert_index,
                    &far_name,
                    &far_chain,
                    &far_tail,
                    far_term,
                    false,
                )?;
                if enqueued_pins.insert((far_chain.clone(), far_pin)) {
                    queue.push_back((
                        far_chain.clone(),
                        far_pin,
                        far_term,
                        far_tail,
                        far_name.clone(),
                    ));
                }

                let cable_count = lane
                    .steps
                    .iter()
                    .filter(|s| matches!(s, crate::build::wiring::Step::Segment { .. }))
                    .count();
                let from_first_end = if cable_count > 1 {
                    fabric_model::path_order::compare_paths(&port_name, &far_name).is_lt()
                } else {
                    match lane.steps.first() {
                        Some(crate::build::wiring::Step::Segment { cable, from, to }) => {
                            let c_ty = &source.term_at(root, cable);
                            let in0 = cable_types
                                .get(&c_ty)
                                .and_then(|r| r.ends.first())
                                .is_none_or(|e| e.pins.contains(&from.0));
                            let far_in0 = cable_types
                                .get(&c_ty)
                                .and_then(|r| r.ends.first())
                                .is_some_and(|e| e.pins.contains(&to.0));
                            if in0 && far_in0 {
                                port_name < far_name
                            } else {
                                in0
                            }
                        }
                        _ => port_name < far_name,
                    }
                };
                if from_first_end
                    && added_links.insert((chain.clone(), pin, far_chain.clone(), far_pin))
                {
                    let mut steps = Vec::with_capacity(lane.steps.len());
                    let mut sig_steps = Vec::with_capacity(lane.steps.len());
                    let mut link_cables = Vec::with_capacity(cable_count);
                    let mut first_cable_row = None;
                    for s in &lane.steps {
                        match s {
                            crate::build::wiring::Step::Segment { cable, from, to } => {
                                let c_ty = *terms_along(&source, root, cable)
                                    .last()
                                    .context("missing cable step term")?;
                                if first_cable_row.is_none() {
                                    first_cable_row = cable_types.get(&c_ty);
                                }
                                link_cables.push((root, cable.clone()));
                                steps.push(StepSig {
                                    cable: true,
                                    ty: c_ty,
                                    pin_in: from.0,
                                    pin_out: to.0,
                                });
                                sig_steps.push(crate::verilog_latency::SigStep {
                                    cable: true,
                                    specification: classifier
                                        .spec(c_ty)
                                        .map_or(UNBOUND, |sp| sp.id.as_str())
                                        .to_owned(),
                                    length_nm: classifier.cable_length_nm(c_ty),
                                });
                            }
                            crate::build::wiring::Step::Crossing { panel, from, to } => {
                                let p_ty = *terms_along(&source, root, panel)
                                    .last()
                                    .context("missing panel step term")?;
                                steps.push(StepSig {
                                    cable: false,
                                    ty: p_ty,
                                    pin_in: from.0,
                                    pin_out: to.0,
                                });
                                sig_steps.push(crate::verilog_latency::SigStep {
                                    cable: false,
                                    specification: classifier
                                        .spec(p_ty)
                                        .map_or(UNBOUND, |sp| sp.id.as_str())
                                        .to_owned(),
                                    length_nm: None,
                                });
                            }
                        }
                    }
                    let link = FlatLink {
                        a: (term, pin),
                        steps,
                        b: (far_term, far_pin),
                    };
                    let mut cable_modes = Vec::with_capacity(link_cables.len());
                    let mut all_resolved = true;
                    for &(_, ref cab_cells) in &link_cables {
                        let cab_terms = terms_along(&source, root, cab_cells);
                        let cab_ty = *cab_terms.last().unwrap();
                        if let Some(m) = cand_resolved.override_for(&cab_terms, cab_cells) {
                            cable_modes.push(m.to_owned());
                        } else if let Some(m) = cand_resolved.type_overrides.get(&cab_ty) {
                            cable_modes.push(m.clone());
                        } else if let Some((m, _)) = classifier.single_mode_of(cab_ty) {
                            cable_modes.push(m);
                        } else {
                            all_resolved = false;
                            break;
                        }
                    }
                    if !all_resolved {
                        let orig_cables: Vec<_> = link_cables
                            .iter()
                            .map(|(_, ch)| (root, ch.clone()))
                            .collect();
                        let link_clauses = crate::term_graph::folds::link_clauses_for_cables(
                            &authored_plan,
                            model,
                            &source,
                            &orig_cables,
                            &mut authored_cache,
                        );
                        cable_modes = classifier
                            .passive_path_modes_with_clauses(
                                &link,
                                true,
                                &link_clauses,
                                objectives,
                            )?
                            .into_iter()
                            .map(|(m, _)| m)
                            .collect();
                    }
                    let (mut a_mode, mut b_mode) =
                        classifier.selected_end_modes(&link, &cable_modes);
                    if !cand_resolved.end_overrides.is_empty() {
                        let find_end = |pinned: &Pinned| -> Option<String> {
                            let terms = terms_along(&source, root, &pinned.chain);
                            for k in (0..=pinned.chain.len()).rev() {
                                if let Some(mode) = cand_resolved.end_overrides.get(&(
                                    terms[k],
                                    pinned.chain[k..].to_vec(),
                                    pinned.pin.0,
                                )) {
                                    return Some(mode.clone());
                                }
                            }
                            None
                        };
                        if classifier.end_key(link.a).1 {
                            if let Some(m) = find_end(&lane.start) {
                                a_mode = m;
                            }
                        }
                        if classifier.end_key(link.b).1 {
                            if let Some(m) = find_end(&lane.end) {
                                b_mode = m;
                            }
                        }
                    }
                    for (end_name, end_term, end_pin, end_mode) in [
                        (&port_name, term, pin, &a_mode),
                        (&far_name, far_term, far_pin, &b_mode),
                    ] {
                        if let Some(spec) = classifier.spec(end_term) {
                            if spec.kind.forwards_network()
                                && spec
                                    .terminals
                                    .get(end_pin as usize)
                                    .is_some_and(|t| t.modes.len() != 1)
                            {
                                match attached_modes.entry(end_name.clone()) {
                                    std::collections::hash_map::Entry::Vacant(e) => {
                                        e.insert(end_mode.clone());
                                    }
                                    std::collections::hash_map::Entry::Occupied(mut e) => {
                                        if e.get() != end_mode {
                                            *e.get_mut() = UNSELECTED_MODE.to_owned();
                                        }
                                    }
                                }
                            }
                        }
                    }
                    let from_spec = classifier
                        .spec(term)
                        .map_or(UNBOUND, |s| s.id.as_str())
                        .to_owned();
                    let to_spec = classifier
                        .spec(far_term)
                        .map_or(UNBOUND, |s| s.id.as_str())
                        .to_owned();
                    let fig = Arc::new(link_figure(
                        &specifications,
                        &(from_spec, a_mode),
                        &(to_spec, b_mode),
                        &sig_steps,
                    )?);
                    let strands = first_cable_row.map_or(1, crate::build::skeleton::cable_strands);
                    let instances: Vec<String> = lane
                        .steps
                        .iter()
                        .map(|s| match s {
                            crate::build::wiring::Step::Segment { cable, .. } => {
                                render_chain(&source, root, cable)
                            }
                            crate::build::wiring::Step::Crossing { panel, .. } => {
                                render_chain(&source, root, panel)
                            }
                        })
                        .collect();
                    let lane_num = faces_by_term
                        .get(&term)
                        .and_then(|m| m.get(&pin).copied())
                        .unwrap_or(0);
                    for strand in 0..strands {
                        let order = if link_cables.len() == 1 {
                            EdgeKey::CableStrand {
                                id: render_chain(&source, root, &link_cables[0].1),
                                lane: lane_num,
                                strand,
                            }
                        } else {
                            EdgeKey::PassiveStrand {
                                start: PassivePathStart(port_name.clone()),
                                strand,
                            }
                        };
                        wires.push(Wire {
                            a: from_idx,
                            b: to_idx,
                            order,
                            figure: Arc::clone(&fig),
                            kind: WireKind::Cable {
                                instances: instances.clone(),
                            },
                        });
                    }
                }
            }

            // Expand through device crossbar or composite/envelope topology once per owner.
            if visited_owners.insert(chain.clone()) {
                if let Some(info) = device_info_at(effective(&chain)) {
                    let owner_path = render_chain(&source, root, &chain);
                    if info.has_crossbar(has_internal_view, info.composite) {
                        let cb_name = format!("{owner_path}#crossbar");
                        ensure_vertex(
                            &mut vertices,
                            &mut vert_index,
                            &cb_name,
                            &chain,
                            "",
                            term,
                            true,
                        )?;
                        let n_terms = classifier.spec(term).map_or(0, |s| s.terminals.len());
                        for p_idx in 0..n_terms {
                            let p_u32 = p_idx as u32;
                            let p_pinned = Pinned {
                                chain: chain.clone(),
                                pin: LocalPin(p_u32),
                            };
                            let is_member = member_pins.contains(&(chain.clone(), p_u32));
                            let is_cabled = lane_path_from(&source, root, &p_pinned)?.is_some();
                            let t_spec = &classifier.spec(term).unwrap().terminals[p_idx];
                            let p_tail = fabric_verilog::identity::escape(&t_spec.id);
                            let p_name = format!("{owner_path}/{p_tail}");
                            let attached = is_cabled || !logical_at(&chain, &p_name)?.is_empty();
                            if attached || is_member {
                                ensure_vertex(
                                    &mut vertices,
                                    &mut vert_index,
                                    &p_name,
                                    &chain,
                                    &p_tail,
                                    term,
                                    false,
                                )?;
                                forwarding_ports.push((
                                    chain.clone(),
                                    p_u32,
                                    term,
                                    p_name.clone(),
                                    cb_name.clone(),
                                    info.slots.get(&p_tail).copied().unwrap_or(p_u32),
                                ));
                                if attached && enqueued_pins.insert((chain.clone(), p_u32)) {
                                    queue.push_back((chain.clone(), p_u32, term, p_tail, p_name));
                                }
                            } else if t_spec.modes.len() == 1 {
                                let spec_ref = classifier.spec(term);
                                let end_key = EndKey {
                                    specification: spec_ref.map_or(UNBOUND, |s| s.id.as_str()),
                                    mode: t_spec.modes[0].as_str(),
                                };
                                let (_, fig) = forwarding_figure_of(spec_ref, &end_key);
                                if !fig.gaps.is_empty() {
                                    ensure_vertex(
                                        &mut vertices,
                                        &mut vert_index,
                                        &p_name,
                                        &chain,
                                        &p_tail,
                                        term,
                                        false,
                                    )?;
                                    forwarding_ports.push((
                                        chain.clone(),
                                        p_u32,
                                        term,
                                        p_name,
                                        cb_name.clone(),
                                        info.slots.get(&p_tail).copied().unwrap_or(p_u32),
                                    ));
                                }
                            }
                        }
                    } else if info.composite || info.is_envelope(has_internal_view) {
                        if let Some(spec) = classifier.spec(term) {
                            for (pin, terminal) in spec.terminals.iter().enumerate() {
                                let pin = pin as u32;
                                if enqueued_pins.insert((chain.clone(), pin)) {
                                    let tail = fabric_verilog::identity::escape(&terminal.id);
                                    let name = join(&owner_path, &tail);
                                    queue.push_back((chain.clone(), pin, term, tail, name));
                                }
                            }
                        }
                        composite_owners.push((chain.clone(), term, owner_path));
                    }
                }
            }
        }

        // Add composite / envelope internal topology if any reachable switch/envelope is composite.
        for (owner_chain, owner_term, owner_path) in composite_owners {
            let row_term = effective(&owner_chain);
            for (_, row) in model
                .rows
                .range(
                    RowKey {
                        term: row_term,
                        table: Table::TopoInstances,
                        key: String::new(),
                    }..,
                )
                .take_while(|(k, _)| k.term == row_term && k.table == Table::TopoInstances)
            {
                let instance: fabric_model::internal_topology::InternalTopologyInstance =
                    serde_json::from_value(absolutize(row.clone(), &owner_path))?;
                let mut fabric = fabric_model::FabricDef::new("verify");
                fabric
                    .graph_hierarchy
                    .push(fabric_model::GraphHierarchyNodeDef {
                        local_id: owner_path
                            .rsplit('/')
                            .next()
                            .unwrap_or(&owner_path)
                            .to_owned(),
                        path: owner_path.clone(),
                        parent_path: None,
                        kind: fabric_model::schema::NodeKind::Compute,
                        logical_plane_ordinal: None,
                        sibling_order: 0,
                        traversal_order: 0,
                    });
                if let Some(info) = device_info_at(row_term) {
                    let mut ports: Vec<_> = info.slots.iter().collect();
                    ports.sort_by_key(|(_, slot)| **slot);
                    let ports: Vec<_> = ports
                        .into_iter()
                        .map(|(t, slot)| fabric_model::PortDef {
                            index: *slot,
                            path: format!("{owner_path}/{t}"),
                            direction: Default::default(),
                        })
                        .collect();
                    match info.seq {
                        Seq::Switch => fabric.switches.push(fabric_model::SwitchDef {
                            path: owner_path.clone(),
                            ports,
                            ..Default::default()
                        }),
                        Seq::Compute => fabric.computes.push(fabric_model::ComputeDef {
                            path: owner_path.clone(),
                            ports,
                            ..Default::default()
                        }),
                    }
                }
                fabric.internal_topology =
                    Some(fabric_model::internal_topology::InternalTopologyView {
                        instances: vec![instance.clone()],
                        ..Default::default()
                    });
                let ig = fabric
                    .internal_graph()
                    .map_err(|e| anyhow::anyhow!("internal graph for {owner_path}: {e}"))?;
                let owner_term_of = |v: &str| -> Option<TermKey> {
                    let owner = v.rsplit_once('/')?.0;
                    let relative = owner.strip_prefix(&owner_path)?.strip_prefix('/')?;
                    let (term, _, tail) = crate::build::constraint_validation::resolve_model_chain(
                        model, owner_term, relative,
                    )?;
                    tail.is_empty().then_some(term)
                };
                let ensure_internal_v = |verts: &mut Vec<(VertexKey, String, String)>,
                                         v_idx: &mut HashMap<String, usize>,
                                         v_path: &str,
                                         local_idx: u32|
                 -> Result<usize> {
                    if let Some(&idx) = v_idx.get(v_path) {
                        return Ok(idx);
                    }
                    let idx = verts.len();
                    verts.push((
                        VertexKey::Internal {
                            owner: owner_path.clone(),
                            local: local_idx,
                        },
                        v_path.to_owned(),
                        owner_term_of(v_path)
                            .and_then(|term| classifier.spec(term))
                            .map_or(UNBOUND, |spec| spec.id.as_str())
                            .to_owned(),
                    ));
                    v_idx.insert(v_path.to_owned(), idx);
                    Ok(idx)
                };
                for (local_i, v) in ig.vertices.iter().enumerate() {
                    let added_owner = if let Some((owner_sub, tail)) = v.path.rsplit_once('/') {
                        if owner_sub == owner_path {
                            ensure_vertex(
                                &mut vertices,
                                &mut vert_index,
                                &v.path,
                                &owner_chain,
                                tail,
                                owner_term,
                                false,
                            )
                            .is_ok()
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if !added_owner {
                        ensure_internal_v(&mut vertices, &mut vert_index, &v.path, local_i as u32)?;
                    }
                }
                for (local_i, link) in ig.links.iter().enumerate() {
                    let a = vert_index[&link.a];
                    let b = vert_index[&link.b];
                    wires.push(Wire {
                        a,
                        b,
                        order: EdgeKey::Link {
                            owner: owner_path.clone(),
                            local: local_i as u32,
                        },
                        figure: Arc::clone(&internal_figure),
                        kind: WireKind::InternalLink,
                    });
                }
                for (local_i, spoke) in ig.spokes.iter().enumerate() {
                    let a = vert_index[&spoke.a];
                    let b = vert_index[&spoke.b];
                    let spec = owner_term_of(&spoke.a).and_then(|term| classifier.spec(term));
                    let tail = spoke
                        .a
                        .rsplit_once('/')
                        .map_or(spoke.a.as_str(), |(_, tail)| tail);
                    let terminal = spec.and_then(|s| {
                        s.terminals
                            .iter()
                            .find(|t| fabric_verilog::identity::escape(&t.id) == tail)
                    });
                    let mode = terminal
                        .and_then(|pin| match pin.modes.as_slice() {
                            [mode] => Some(mode.as_str()),
                            _ => attached_modes.get(&spoke.a).map(String::as_str),
                        })
                        .unwrap_or(UNSELECTED_MODE);
                    let (_, figure) = forwarding_figure_of(
                        spec,
                        &EndKey {
                            specification: spec.map_or(UNBOUND, |s| s.id.as_str()),
                            mode,
                        },
                    );
                    wires.push(Wire {
                        a,
                        b,
                        order: EdgeKey::Spoke {
                            owner: owner_path.clone(),
                            local: local_i as u32,
                        },
                        figure: Arc::new(figure),
                        kind: WireKind::Forwarding,
                    });
                }
            }
        }

        // Emit Forwarding wires for all collected ports using completed `attached_modes`.
        for (chain, pin, term, p_name, cb_name, slot) in forwarding_ports {
            let a = vert_index[&p_name];
            let b = vert_index[&cb_name];
            let spec_ref = classifier.spec(term);
            let mode = spec_ref
                .and_then(|s| s.terminals.get(pin as usize))
                .and_then(|t| {
                    if t.modes.len() == 1 {
                        Some(t.modes[0].as_str())
                    } else {
                        attached_modes.get(&p_name).map(String::as_str)
                    }
                })
                .unwrap_or(UNSELECTED_MODE);
            let end_key = EndKey {
                specification: spec_ref.map_or(UNBOUND, |s| s.id.as_str()),
                mode,
            };
            let (_, fig) = forwarding_figure_of(spec_ref, &end_key);
            let cb_key = vertex_key_for(
                cb_name.strip_suffix("#crossbar").unwrap_or(&cb_name),
                &chain,
                "",
                true,
            )?
            .context("crossbar missing vertex key")?;
            wires.push(Wire {
                a,
                b,
                order: EdgeKey::Crossbar {
                    crossbar: cb_key,
                    port: PortOrder::Slot(slot),
                },
                figure: Arc::new(fig),
                kind: WireKind::Forwarding,
            });
        }

        let mini = Ancestors { vertices, wires }.build();
        mini.assess(bound, members)
    };

    read(model, &classifier, &cable_types, &mut assess_one)
}

pub(in crate::build) fn with_term_edges<T>(
    stored: &StoredModel,
    resolved: &ResolvedLinkModes,
    objectives: &[String],
    plan: &crate::term_graph::folds::AuthoredClausePlan,
    read: impl FnOnce(&mut DomainReader<'_>) -> Result<T>,
) -> Result<T> {
    with_term_domain_reader(
        stored,
        resolved,
        objectives,
        Some(plan),
        |_, _, _, assess| read(assess),
    )
}
