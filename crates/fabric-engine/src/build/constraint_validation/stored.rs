//! Saved-model constraint, designator, power-budget, and cable-stock verification.
use super::*;

// -------------------------------------------------------------------------------------------------
// Store-side unified verification entrypoint

/// Verify all `RT-ARCH-1019` constraints and persisted evidence in `Store::verify_graph`:
/// 1. Reference designators (completeness + uniqueness + row structure).
/// 2. Power budgets (assessments + membership + authored caps, including `PathSet` scopes).
/// 3. Cable hard requirements (`RT_REQUIRE_MODE`, `RT_REQUIRE_RATE_BPS`, `RT_MIN_RATE_BPS`,
///    `RT_MAX_LENGTH_MM`), `PreferredMode`, missing-objective errors, and `tg_cable_mode`.
/// 4. Cable stock assertions & preferences (`Net` + installed `Cable` `Cell`).
pub(crate) fn verify_stored(
    stored: &StoredModel,
    has_constraint_artifact: bool,
    ports_verified_modes: bool,
    resolved_bandwidth: &super::super::path_classes::ResolvedLinkModes,
    verified_cables: &mut BTreeSet<(TermKey, Vec<LocalCell>)>,
    tg_cable_mode_at: &mut dyn FnMut(
        TermKey,
        &[LocalCell],
        TermKey,
    ) -> Result<(String, Option<u64>)>,
) -> Result<()> {
    let capture = Capture::read(stored)?;
    let model = &stored.model;
    let bound_cache: std::cell::RefCell<HashMap<TermKey, Option<Arc<BoundSpecification>>>> =
        std::cell::RefCell::new(HashMap::new());
    let bound_of = |term: TermKey| -> Result<Option<Arc<BoundSpecification>>> {
        if let Some(cached) = bound_cache.borrow().get(&term) {
            return Ok(cached.clone());
        }
        let found = match stored.bindings.terms.get(&term) {
            Some(oid) => Some(Arc::new(crate::verilog_persistence::bound_from_tables(
                &stored.bindings.specifications,
                &stored.bindings.bindings,
                oid,
            )?)),
            None => None,
        };
        bound_cache.borrow_mut().insert(term, found.clone());
        Ok(found)
    };

    // 1. Reference designators.
    let authored_desig = capture
        .as_ref()
        .map(|c| AuthoredDesignator::from_capture(model, c))
        .transpose()?;
    validate_designators(model, authored_desig.as_deref(), &bound_of)?;

    // 1b. Cross-check stored CableTypes length_nm against bound specifications.
    for (key, row) in &stored.model.rows {
        if key.table != Table::CableTypes {
            continue;
        }
        if row.get("harness").is_some_and(|v| !v.is_null()) {
            continue;
        }
        if let Some(bound) = bound_of(key.term)? {
            let label = stored
                .model
                .terms
                .get(&key.term)
                .map_or("", |t| t.label.as_str());
            let (length, _) = crate::verilog_cable_rows::cable_length(label, &bound)?;
            let row_length = row.get("length_nm").and_then(Value::as_u64);
            ensure!(
                row_length == length.map(fabric_model::Length::nm),
                "stored CableTypes length_nm disagrees with specification for term {}",
                key.term.0
            );
        }
    }

    // 2. Power budgets.
    verify_power_budgets(stored, capture.as_ref())?;

    let has_constraint_artifact =
        has_constraint_artifact || stored.sources.iter().any(|s| s.kind == "constraint");
    let Some(capture) = capture.as_ref() else {
        let has_constraint_objective = stored.producer.get("resolution").is_some_and(|res| {
            res.get("objectives")
                .and_then(Value::as_array)
                .is_some_and(|objs| {
                    objs.iter().any(|o| {
                        matches!(
                            o.as_str(),
                            Some("RT_PREFERRED_CABLE_STOCK" | "RT_PREFERRED_MODE")
                        )
                    })
                })
        });
        let has_verdict_facts = stored.producer.contains_key("preference_assessments")
            || stored
                .producer
                .contains_key(crate::model_store::SCOPED_PASSIVE_DEFAULTS_FACT)
            || stored
                .producer
                .contains_key(crate::model_store::STOCK_ALTERNATIVE_BINDINGS_FACT)
            || stored.producer.contains_key("power_budgets")
            || stored
                .producer
                .contains_key(super::super::power_membership::FACT)
            || stored
                .producer
                .contains_key(super::super::power_membership::POLICY_FACT)
            || has_constraint_objective
            || stored.graph.rows("term_fact").iter().any(|row| {
                matches!(
                    row.get(1),
                    Some(crate::term_graph::Val::Text(name))
                        if name == net_bindings::FACT
                            || name == crate::model_store::ROOTED_HARD_CABLE_MODES_LAYOUT
                )
            });
        ensure!(
            !has_verdict_facts,
            "stored constraint verdicts lack constraint_evaluation"
        );
        if has_constraint_artifact {
            let legacy_val = stored
                .producer
                .get("constraints")
                .context("model has constraint source artifacts without constraint_evaluation")?;
            let legacy: fabric_verilog::constraints::ConstraintSet =
                serde_json::from_value(legacy_val.clone())
                    .context("invalid legacy constraints fact")?;
            ensure!(
                !legacy.obligations.is_empty() && !legacy.source_documents.is_empty(),
                "legacy constraints cannot replace constraint_evaluation"
            );
            legacy.validate_source_origins()?;
            for digest in legacy.source_documents.values() {
                ensure!(
                    stored
                        .sources
                        .iter()
                        .any(|s| s.kind == "constraint" && &s.sha256 == digest),
                    "legacy constraints name an uncaptured source digest"
                );
            }
            for src in stored.sources.iter().filter(|s| s.kind == "constraint") {
                ensure!(
                    legacy
                        .source_documents
                        .values()
                        .any(|digest| digest == &src.sha256),
                    "legacy constraints omit a constraint source artifact"
                );
            }
            ensure!(
                legacy.obligations.iter().all(|o| !matches!(
                    o.property,
                    P::ReferenceDesignator
                        | P::PowerMembers
                        | P::MaxPowerMilliwatts
                        | P::RequireRateBps
                        | P::MinRateBps
                        | P::RequireMode
                        | P::MaxLengthMm
                        | P::PreferredMode
                        | P::AllowedCableStock
                        | P::PreferredCableStock
                )),
                "legacy constraints contain clauses requiring constraint_evaluation"
            );
            ensure!(
                stored
                    .producer
                    .contains_key("device_preference_assessments")
                    || stored.producer.contains_key("isolation_constraints")
                    || stored.producer.contains_key("resolution"),
                "legacy constraints lack supported legacy verdicts"
            );
        }
        return Ok(());
    };

    // Extract manifest objectives & resolution (if any).
    let resolution_val = stored
        .producer
        .get("resolution")
        .map(|v| serde_json::to_string(v))
        .transpose()?
        .map(|s| resolution_ranks::read(&s))
        .transpose()?;
    let objectives: Vec<String> = resolution_val
        .as_ref()
        .map(|r| r.evidence().objectives.clone())
        .unwrap_or_default();

    // 3. Hard cable requirements & mode preferences against realized tg_cable_mode / CableTypes.
    let has_cable_mode_clauses = capture.has_mode_constraints();
    if has_cable_mode_clauses {
        ensure!(
            stored.from_physical_snapshot
                || stored
                    .producer
                    .get(crate::model_store::LOCAL_CABLE_MODES_FACT)
                    == Some(&Value::Bool(true)),
            "cable mode/requirement clauses lack local_cable_modes proof"
        );
        verify_stored_cable_requirements(
            stored,
            capture,
            &objectives,
            ports_verified_modes,
            resolved_bandwidth,
            verified_cables,
            &bound_of,
            tg_cable_mode_at,
        )?;
    }

    // 4. Installed Cable-cell stock & Net stock assertions/preferences.
    let stock_clauses = AuthoredStockClause::from_capture(model, capture)?;
    let has_non_request_stock = stock_clauses.iter().any(|c| {
        c.kind == ObjectKind::Net || {
            // Check whether any target cell is a non-LinkRequest Cable cell.
            true
        }
    });
    if has_non_request_stock && !stock_clauses.is_empty() {
        let source = ModelSource::new(model, model);
        let ancestry = NamedNetAncestry::from_rows(
            model,
            &source,
            stored.graph.rows("term_fact").iter().filter_map(|row| match row.as_slice() {
                [crate::term_graph::Val::Int(t), crate::term_graph::Val::Text(n), crate::term_graph::Val::Text(v)]
                    if n == NamedNetAncestry::FACT =>
                {
                    Some((*t, v.as_str()))
                }
                _ => None,
            }),
        )?;
        let source = source.with_named_net_ancestry(&ancestry);
        let wire_inventory = net_bindings::saved_wire_inventory(
            model,
            stored.graph.rows("term_fact").iter().filter_map(|row| match row.as_slice() {
                [crate::term_graph::Val::Int(t), crate::term_graph::Val::Text(n), crate::term_graph::Val::Text(v)]
                    if n == net_bindings::FACT =>
                {
                    Some((*t, v.as_str()))
                }
                _ => None,
            }),
        )?;
        let mut wire_at = |term: TermKey, name: &str| Ok(wire_inventory.net_of(term, name));
        let link_requests: HashSet<(TermKey, String)> = stored
            .graph
            .rows("term_fact")
            .iter()
            .filter_map(|row| match row.as_slice() {
                [crate::term_graph::Val::Int(t), crate::term_graph::Val::Text(n), crate::term_graph::Val::Text(v)]
                    if n == "link_requests" =>
                {
                    let decoded = crate::verilog_link_requests::decode_term_fact(v).ok()?;
                    let term = TermKey(*t as u32);
                    Some(
                        decoded
                            .realizations
                            .into_iter()
                            .map(move |r| (term, r.request)),
                    )
                }
                _ => None,
            })
            .flatten()
            .collect();
        let is_link_request = |author: TermKey, abs_target: &str| -> Result<bool> {
            let Some((leaf_term, chain, tail)) = resolve_model_chain(model, model.root, abs_target)
            else {
                return Ok(false);
            };
            if !tail.is_empty() {
                return Ok(false);
            }
            if let Some(&(owner, cell)) = chain.last() {
                let local = model.cells_of(owner)[cell.index()].name.clone();
                if link_requests.contains(&(owner, local)) {
                    return Ok(true);
                }
                let orig_mod = &model.cells_of(owner)[cell.index()].original_module;
                let mut base = leaf_term;
                while let Some(orig) = model.terms.get(&base).and_then(|t| t.variant_of) {
                    base = orig;
                }
                let label = &model.terms[&base].label;
                if label != orig_mod && label.contains("@#cable_stock=") {
                    return Ok(true);
                }
            }
            let _ = author;
            Ok(false)
        };
        let (assessments, mut expected_lr_prefs) = validate_cable_stock_partitioned(
            &source,
            model,
            &stock_clauses,
            &objectives,
            &mut wire_at,
            &bound_of,
            &is_link_request,
            Some((&wire_inventory.blocks, &wire_inventory.cells, 0)),
            resolution_val.is_some(),
        )?;
        super::super::passive_requirements::sort_assessments(&mut expected_lr_prefs);
        let has_cell_stock = stock_clauses.iter().any(|c| c.kind == ObjectKind::Cell);
        let has_set_stock = stock_clauses.iter().any(|c| c.target_set.is_some());
        let has_root_preferred_stock = capture
            .root_constraints()
            .obligations
            .iter()
            .any(|o| o.property == P::PreferredCableStock);
        let scoped_net_preferred_count = capture
            .block_scopes()
            .into_iter()
            .flat_map(|(_, _, _, obs)| obs)
            .filter(|c| {
                c.obligation.kind == ObjectKind::Net
                    && c.obligation.property == P::PreferredCableStock
            })
            .count();
        let shared_stock_axis_valid = net_bindings::uniform_wiring(model)
            && !has_cell_stock
            && !has_set_stock
            && !has_root_preferred_stock
            && scoped_net_preferred_count == 1;
        let uses_shared_stock_axis = stored
            .producer
            .get("resolution")
            .is_some_and(resolution_ranks::has_stock_axis);
        if uses_shared_stock_axis {
            ensure!(
                shared_stock_axis_valid,
                "unexpected stock_ranks axis in resolution"
            );
        }
        let expected_stock_prefs: Vec<_> = assessments
            .iter()
            .filter(|a| {
                a.property == P::PreferredCableStock
                    && !(uses_shared_stock_axis && shared_stock_axis_valid)
            })
            .cloned()
            .collect();
        if !stored
            .producer
            .contains_key(crate::build::passive_requirements::stock_modes::FACT)
        {
            let stored_prefs: Vec<PreferenceAssessment> = stored
                .producer
                .get("preference_assessments")
                .map(|v| serde_json::from_value(v.clone()))
                .transpose()?
                .unwrap_or_default();
            let mut stored_non_lr_prefs = Vec::new();
            let mut stored_lr_prefs = Vec::new();
            let expected_lr_keys: BTreeSet<(&str, &str)> = expected_lr_prefs
                .iter()
                .map(|a| (a.target.as_str(), a.cable.as_str()))
                .collect();
            for p in stored_prefs {
                if p.property != P::PreferredCableStock {
                    continue;
                }
                if expected_lr_keys.contains(&(p.target.as_str(), p.cable.as_str())) {
                    stored_lr_prefs.push(p);
                } else {
                    stored_non_lr_prefs.push(p);
                }
            }
            ensure!(
                stored_non_lr_prefs == expected_stock_prefs,
                "stored preference_assessments differs from derived installed stock assessment"
            );
            if stored.producer.contains_key("preference_assessments")
                || (resolution_val.is_some() && !expected_lr_prefs.is_empty())
            {
                super::super::passive_requirements::sort_assessments(&mut stored_lr_prefs);
                ensure!(
                    stored_lr_prefs == expected_lr_prefs,
                    "stored LinkRequest preference_assessments differs from authored link-request stock assessment"
                );
            }
            let has_lr_prefs = !expected_lr_prefs.is_empty();
            let has_lr_cable_prefs = expected_stock_prefs.iter().try_fold(false, |acc, p| {
                Ok::<_, anyhow::Error>(acc || is_link_request(model.root, &p.cable)?)
            })?;
            if let Some(saved) = &resolution_val {
                if !expected_stock_prefs.is_empty() && !has_lr_prefs {
                    let best = saved
                        .canonical_index()
                        .context("persisted resolution records no feasible candidate")?;
                    let has_stock_alternatives = stored.producer.contains_key(
                        crate::build::scoped::net_bindings::installed_stock::request::FACT,
                    ) || stored
                        .producer
                        .contains_key(crate::model_store::STOCK_ALTERNATIVE_BINDINGS_FACT);
                    let stock_axis = saved
                        .evidence()
                        .objectives
                        .iter()
                        .position(|o| o == "RT_PREFERRED_CABLE_STOCK")
                        .context("missing RT_PREFERRED_CABLE_STOCK objective in resolution")?;
                    let expected_stock_ranks: Vec<u64> =
                        expected_stock_prefs.iter().map(|a| a.rank).collect();
                    for (cand_index, candidate) in saved.evidence().candidates.iter().enumerate() {
                        if candidate.parameters == saved.evidence().selected
                            && candidate.feasible
                            && (cand_index == best
                                || (!has_lr_cable_prefs && !has_stock_alternatives))
                        {
                            ensure!(
                                saved.objective_axis_equal(
                                    cand_index,
                                    stock_axis,
                                    &expected_stock_ranks
                                ),
                                "resolution candidate {cand_index} objective_ranks differs from derived installed stock ranks"
                            );
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

pub(super) fn verify_stored_cable_requirements(
    stored: &StoredModel,
    capture: &Capture,
    objectives: &[String],
    ports_verified_modes: bool,
    resolved_bandwidth: &super::super::path_classes::ResolvedLinkModes,
    verified_cables: &mut BTreeSet<(TermKey, Vec<LocalCell>)>,
    bound_of: &dyn Fn(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    tg_cable_mode_at: &mut dyn FnMut(
        TermKey,
        &[LocalCell],
        TermKey,
    ) -> Result<(String, Option<u64>)>,
) -> Result<()> {
    let model = &stored.model;
    let source = ModelSource::new(model, model);
    let ancestry = NamedNetAncestry::from_rows(
        model,
        &source,
        stored.graph.rows("term_fact").iter().filter_map(|row| match row.as_slice() {
            [crate::term_graph::Val::Int(t), crate::term_graph::Val::Text(n), crate::term_graph::Val::Text(v)]
                if n == NamedNetAncestry::FACT =>
            {
                Some((*t, v.as_str()))
            }
            _ => None,
        }),
    )?;
    let source = source.with_named_net_ancestry(&ancestry);
    let wire_inventory = net_bindings::saved_wire_inventory(
        model,
        stored.graph.rows("term_fact").iter().filter_map(|row| match row.as_slice() {
            [crate::term_graph::Val::Int(t), crate::term_graph::Val::Text(n), crate::term_graph::Val::Text(v)]
                if n == net_bindings::FACT =>
            {
                Some((*t, v.as_str()))
            }
            _ => None,
        }),
    )?;
    let parents = model_parents(model);
    let mut arena = SetArena::new();
    // Both root selection and cable checks rebuild the same authored sets over
    // this immutable wire inventory. Include the claimed digest and pattern so
    // a second, inconsistent claim still goes through independent admission.
    let mut rebuilt_sets = BTreeMap::<SetRef, Option<super::super::set_nodes::RelSet>>::new();
    let mut rebuild_set = |arena: &mut SetArena,
                           set: &SetRef,
                           owner: TermKey|
     -> Result<Option<super::super::set_nodes::RelSet>> {
        use std::collections::btree_map::Entry;
        let mut key = set.clone();
        key.scope = owner.0;
        match rebuilt_sets.entry(key) {
            Entry::Occupied(entry) => Ok(entry.get().clone()),
            Entry::Vacant(entry) => {
                let rebuilt = arena.add_ref(
                    &wire_inventory.blocks,
                    entry.key(),
                    0,
                    &wire_inventory.cells,
                )?;
                Ok(entry.insert(rebuilt).clone())
            }
        }
    };
    let mut exports = NetExports::default();
    let mut wire_at = |term: TermKey, name: &str| Ok(wire_inventory.net_of(term, name));

    let is_req = |p: P| {
        matches!(
            p,
            P::RequireRateBps | P::MinRateBps | P::RequireMode | P::MaxLengthMm | P::PreferredMode
        )
    };
    let mut val_table: Vec<(ConstraintValue, bool)> = Vec::new();
    let mut intern_val = |ob: &ConstraintObligation| -> u32 {
        if let Some(pos) = val_table
            .iter()
            .position(|(v, d)| *v == ob.value && *d == ob.is_default)
        {
            pos as u32
        } else {
            let id = val_table.len() as u32;
            val_table.push((ob.value.clone(), ob.is_default));
            id
        }
    };
    let mut clauses: Vec<(Vec<TermKey>, Option<SetRef>, ConstraintObligation, u32)> = Vec::new();
    for o in &capture.root_constraints().obligations {
        if o.kind == ObjectKind::Net && is_req(o.property) {
            let val_id = intern_val(o);
            clauses.push((vec![model.root], None, o.clone(), val_id));
        }
    }
    let mut scoped_entries = Vec::new();
    for (id, def, placements, obligations) in capture.block_scopes() {
        let relevant: Vec<_> = obligations
            .iter()
            .filter(|c| c.obligation.kind == ObjectKind::Net && is_req(c.obligation.property))
            .collect();
        if relevant.is_empty() {
            continue;
        }
        let authors = Capture::effective_authors(model, TermKey(id), def, placements)?;
        for entry in relevant {
            ensure!(
                entry.value_sets.is_empty(),
                "cable requirement does not support value sets"
            );
            scoped_entries.push((entry.ordinal, authors.clone(), entry));
        }
    }
    scoped_entries.sort_by_key(|(ord, _, _)| *ord);
    for (_, authors, entry) in scoped_entries {
        let val_id = intern_val(&entry.obligation);
        clauses.push((
            authors,
            entry.target_set.clone(),
            entry.obligation.clone(),
            val_id,
        ));
    }
    if clauses.is_empty() {
        return Ok(());
    }

    let has_mode_objective = objectives.iter().any(|o| o == "RT_PREFERRED_MODE");
    let resolution_val = stored
        .producer
        .get("resolution")
        .map(|v| serde_json::to_string(v))
        .transpose()?
        .map(|s| resolution_ranks::read(&s))
        .transpose()?;
    let has_resolution = resolution_val.is_some();
    let passive_classes = capture.has_passive_mode_classes();
    let has_stock_modes_fact = stored
        .producer
        .contains_key(crate::build::passive_requirements::stock_modes::FACT);
    let mut expected_mode_entries: Vec<(PreferenceAssessment, Option<String>, u32)> = Vec::new();
    let mut expected_mode_assessments: Vec<PreferenceAssessment> = Vec::new();
    let mut unfolded_mode_assessment_targets: Vec<String> = Vec::new();
    let mut placed_mode_obligations: Vec<ConstraintObligation> = Vec::new();
    let mut placed_ob_index: HashMap<(String, &'static str, Option<String>, u32), usize> =
        HashMap::new();
    let mut net_cables: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut mode_check_records: BTreeMap<
        String,
        (
            TermKey,
            Vec<LocalCell>,
            String,
            String,
            Option<u64>,
            Option<String>,
        ),
    > = BTreeMap::new();

    #[derive(Clone, Default)]
    struct ActiveTrieNode {
        children: BTreeMap<LocalCell, usize>,
    }
    #[derive(Clone)]
    struct ActiveTrie {
        nodes: Vec<ActiveTrieNode>,
    }
    impl ActiveTrie {
        fn new() -> Self {
            Self {
                nodes: vec![ActiveTrieNode::default()],
            }
        }
        fn insert_chain(&mut self, chain: &[(TermKey, LocalCell)]) {
            let mut cur = 0usize;
            for &(_, cell) in chain {
                let next = if let Some(&idx) = self.nodes[cur].children.get(&cell) {
                    idx
                } else {
                    let idx = self.nodes.len();
                    self.nodes.push(ActiveTrieNode::default());
                    self.nodes[cur].children.insert(cell, idx);
                    idx
                };
                cur = next;
            }
        }
        fn node_at(&self, chain: &[LocalCell]) -> Option<usize> {
            let mut cur = 0usize;
            for &cell in chain {
                cur = *self.nodes[cur].children.get(&cell)?;
            }
            Some(cur)
        }
    }

    let mut active_trie = ActiveTrie::new();
    let mut cell_indices: HashMap<TermKey, Arc<HashMap<String, LocalCell>>> = HashMap::new();
    let mut run_starts_cache: HashMap<TermKey, Vec<LocalCell>> = HashMap::new();
    let uniform = net_bindings::uniform_wiring(model);
    let has_cable_or_port_overrides =
        model.context_overrides.iter().any(|e| {
            matches!(
                e.table,
                Table::CableTypes | Table::Cables | Table::PassiveMaps
            )
        }) || model.placement_overrides.iter().any(|e| {
            matches!(
                e.table,
                Table::CableTypes | Table::Cables | Table::PassiveMaps
            )
        }) || (stored.producer.contains_key(crate::build::port_pools::FACT)
            && !ports_verified_modes);
    let (pref_clauses, hard_clauses): (Vec<_>, Vec<_>) = clauses
        .iter()
        .partition(|(_, _, ob, _)| ob.property == P::PreferredMode);

    if uniform {
        let insert_root_cells = |trie: &mut ActiveTrie, cells: &[LocalCell]| {
            let terms = terms_along(&source, model.root, cells);
            let pairs: Vec<(TermKey, LocalCell)> =
                terms.iter().copied().zip(cells.iter().copied()).collect();
            trie.insert_chain(&pairs);
        };
        let mut owner_pfx_cache: HashMap<TermKey, Vec<Vec<LocalCell>>> = HashMap::new();
        let mut owner_first_prefixes = |owner: TermKey| -> Vec<Vec<LocalCell>> {
            owner_pfx_cache
                .entry(owner)
                .or_insert_with(|| {
                    if owner == model.root {
                        vec![Vec::new()]
                    } else {
                        super::super::placement_runs::contexts_of(&source, owner)
                            .into_iter()
                            .map(|ctx| {
                                super::super::placement_runs::natural_first_chain(&source, &ctx)
                                    .into_iter()
                                    .map(|(_, c)| c)
                                    .collect()
                            })
                            .collect()
                    }
                })
                .clone()
        };
        for &(owner, ref subchain) in resolved_bandwidth.cable_overrides.keys() {
            for mut pfx in owner_first_prefixes(owner) {
                pfx.extend_from_slice(subchain);
                insert_root_cells(&mut active_trie, &pfx);
            }
        }
        for (&owner, entries) in &resolved_bandwidth.hop_cable_overrides {
            let pfxs = owner_first_prefixes(owner);
            for (hops, suffix, _) in entries {
                let first: Vec<LocalCell> = hops
                    .iter()
                    .map(|h| LocalCell(h.run.start))
                    .chain(suffix.iter().copied())
                    .collect();
                let last: Vec<LocalCell> = hops
                    .iter()
                    .map(|h| LocalCell(h.run.end - 1))
                    .chain(suffix.iter().copied())
                    .collect();
                for pfx in &pfxs {
                    let mut c0 = pfx.clone();
                    c0.extend_from_slice(&first);
                    insert_root_cells(&mut active_trie, &c0);
                    if last != first {
                        let mut c1 = pfx.clone();
                        c1.extend_from_slice(&last);
                        insert_root_cells(&mut active_trie, &c1);
                    }
                }
            }
        }
        let valid_root_cells = |cells: &[LocalCell]| -> bool {
            let mut at = model.root;
            for &c in cells {
                let Some(next) = model.cells_of(at).get(c.index()) else {
                    return false;
                };
                at = next.child;
            }
            true
        };
        for row in stored.graph.rows("tg_cable_mode") {
            if let [crate::term_graph::Val::Int(term_id), _, _, _, _, crate::term_graph::Val::Int(cells), crate::term_graph::Val::Text(path_json)] =
                row.as_slice()
            {
                let Ok(owner_u32) = u32::try_from(*term_id) else {
                    continue;
                };
                let owner = TermKey(owner_u32);
                let cols: Vec<(i64, Vec<i64>)> = serde_json::from_str(path_json)?;
                let ch0: Option<Vec<LocalCell>> = cols
                    .iter()
                    .map(|(base, _)| u32::try_from(*base).ok().map(LocalCell))
                    .collect();
                if let Some(ch0) = ch0 {
                    let pfxs = owner_first_prefixes(owner);
                    for pfx in &pfxs {
                        let mut full = pfx.clone();
                        full.extend_from_slice(&ch0);
                        ensure!(
                            valid_root_cells(&full),
                            "tg_cable_mode row names invalid cell chain"
                        );
                        insert_root_cells(&mut active_trie, &full);
                    }
                    if *cells > 1 {
                        let ch1: Option<Vec<LocalCell>> = cols
                            .iter()
                            .map(|(base, coefs)| {
                                let step =
                                    coefs.iter().rev().copied().find(|&c| c != 0).unwrap_or(0);
                                u32::try_from(*base + step).ok().map(LocalCell)
                            })
                            .collect();
                        if let Some(ch1) = ch1.filter(|c| *c != ch0) {
                            for pfx in &pfxs {
                                let mut full = pfx.clone();
                                full.extend_from_slice(&ch1);
                                ensure!(
                                    valid_root_cells(&full),
                                    "tg_cable_mode row names invalid cell chain"
                                );
                                insert_root_cells(&mut active_trie, &full);
                            }
                        }
                    }
                }
            }
        }
        for (authors, target_set, obligation, _) in &clauses {
            if !authors.contains(&model.root) {
                continue;
            }
            if let Some(set_ref) = target_set {
                let Some(set) = rebuild_set(&mut arena, set_ref, model.root)? else {
                    continue;
                };
                let located = exports
                    .relocate(&mut arena, &source, &set, &mut wire_at)?
                    .unwrap_or(set);
                let mut stack = vec![(located.digest, Vec::<(TermKey, LocalCell)>::new())];
                let mut seen_digests = HashSet::new();
                while let Some((digest, pfx_chain)) = stack.pop() {
                    if !seen_digests.insert((digest.clone(), pfx_chain.clone())) {
                        continue;
                    }
                    let view = arena.view(&digest);
                    if !view.tails.is_empty() || !arena.wire_groups(&digest).is_empty() {
                        active_trie.insert_chain(&pfx_chain);
                    }
                    for (run, below) in &view.runs {
                        if run.is_empty() {
                            continue;
                        }
                        let mut c0 = pfx_chain.clone();
                        c0.push((view.term, LocalCell(run.start)));
                        stack.push((below.clone(), c0));
                        if run.end > run.start + 1 {
                            let mut c1 = pfx_chain.clone();
                            c1.push((view.term, LocalCell(run.end - 1)));
                            stack.push((below.clone(), c1));
                        }
                    }
                }
            } else if let Some((_, chain, _)) =
                resolve_model_chain_cached(model, model.root, &obligation.target, &mut cell_indices)
            {
                active_trie.insert_chain(&chain);
            }
        }
    }

    struct DeferredPrefTemplate {
        author: TermKey,
        obligation: ConstraintObligation,
        val_id: u32,
        pfx_from_author: String,
        rel_net: String,
        is_exported: bool,
        view_term: TermKey,
        raw_chain: Vec<LocalCell>,
        coords: Vec<(LocalNet, u64)>,
        internal_cables: Vec<(Vec<LocalCell>, String)>,
    }
    let mut deferred_pref_templates: Vec<DeferredPrefTemplate> = Vec::new();
    let mut mode_suffix_index: HashMap<(TermKey, Vec<LocalCell>), Vec<(String, String)>> =
        HashMap::new();
    let mut cable_authors: HashMap<String, BTreeSet<(TermKey, bool)>> = HashMap::new();
    let mut checked_author_prefixes: BTreeMap<TermKey, Vec<String>> = BTreeMap::new();
    let frozen_trie = active_trie.clone();

    for pass in [0u8, 1u8] {
        let pass_clauses = if pass == 0 {
            &pref_clauses
        } else {
            if !passive_classes && !has_stock_modes_fact && has_mode_objective {
                for c_name in mode_check_records.keys() {
                    if let Some((_, chain, tail)) =
                        resolve_model_chain_cached(model, model.root, c_name, &mut cell_indices)
                    {
                        if tail.is_empty() {
                            active_trie.insert_chain(&chain);
                            let rc_cells: Vec<LocalCell> = chain.iter().map(|&(_, c)| c).collect();
                            let terms = terms_along(&source, model.root, &rc_cells);
                            for d in 0..rc_cells.len() {
                                mode_suffix_index
                                    .entry((terms[d], rc_cells[d..].to_vec()))
                                    .or_default()
                                    .push((
                                        c_name.clone(),
                                        wiring::render_chain(&source, model.root, &rc_cells[..d]),
                                    ));
                            }
                        }
                    }
                }
                for target in &unfolded_mode_assessment_targets {
                    if let Some((_, chain, _)) =
                        resolve_model_chain_cached(model, model.root, target, &mut cell_indices)
                    {
                        active_trie.insert_chain(&chain);
                    }
                }
            }
            &hard_clauses
        };

        for (authors, target_set, obligation, val_id) in pass_clauses {
            if obligation.property == P::PreferredMode && has_resolution {
                ensure!(
                    has_mode_objective,
                    "authored preference RT_PREFERRED_MODE requires its manifest objective"
                );
            }
            for &author in authors {
                let count = model.placement_counts.get(&author).copied().unwrap_or(0);
                if count == 0 {
                    continue;
                }
                let enumerate_placements =
                    obligation.property == P::PreferredMode && !passive_classes && !uniform;
                let first_author_prefix = if author == model.root {
                    String::new()
                } else {
                    model_first_path(model, author)
                };
                let placement_prefixes: Vec<String> = if author == model.root {
                    vec![String::new()]
                } else if enumerate_placements {
                    (0..count)
                        .map(|ord| {
                            model
                                .family_path_at(author, ord)?
                                .context("authored mode block has no placement")
                        })
                        .collect::<Result<_>>()?
                } else {
                    let mut out = vec![first_author_prefix.clone()];
                    if uniform {
                        let mut seen = HashSet::from([first_author_prefix.clone()]);
                        fn walk_active_ctx(
                            source: &ModelSource<'_>,
                            frozen_trie: &ActiveTrie,
                            active_trie: &ActiveTrie,
                            ctx: &[super::super::placement_runs::Hop],
                            depth: usize,
                            t0_node: Option<usize>,
                            p1_node: Option<usize>,
                            cur: &mut Vec<(TermKey, LocalCell)>,
                            out: &mut Vec<String>,
                            seen: &mut HashSet<String>,
                        ) {
                            if depth == ctx.len() {
                                let rendered = wiring::render_chain(
                                    source,
                                    source.root(),
                                    &cur.iter().map(|&(_, c)| c).collect::<Vec<_>>(),
                                );
                                if seen.insert(rendered.clone()) {
                                    out.push(rendered);
                                }
                                return;
                            }
                            let hop = &ctx[depth];
                            let mut visited_cells: BTreeSet<LocalCell> = BTreeSet::new();
                            if let Some(p1_ni) = p1_node {
                                let p1_children = &active_trie.nodes[p1_ni].children;
                                let t0_children = t0_node.map(|ni| &frozen_trie.nodes[ni].children);
                                for (&cell, &next_p1) in p1_children {
                                    if hop.run.start <= cell.0 && cell.0 < hop.run.end {
                                        visited_cells.insert(cell);
                                        let next_t0 =
                                            t0_children.and_then(|c| c.get(&cell).copied());
                                        cur.push((hop.parent, cell));
                                        walk_active_ctx(
                                            source,
                                            frozen_trie,
                                            active_trie,
                                            ctx,
                                            depth + 1,
                                            next_t0,
                                            Some(next_p1),
                                            cur,
                                            out,
                                            seen,
                                        );
                                        cur.pop();
                                    }
                                }
                            }
                            let rep = match t0_node {
                                Some(t0_ni) => {
                                    let t0_children = &frozen_trie.nodes[t0_ni].children;
                                    let matched_count = t0_children
                                        .keys()
                                        .filter(|c| hop.run.start <= c.0 && c.0 < hop.run.end)
                                        .count();
                                    if matched_count < hop.run.len() as usize {
                                        (hop.run.start..hop.run.end)
                                            .map(LocalCell)
                                            .find(|c| !t0_children.contains_key(c))
                                    } else {
                                        None
                                    }
                                }
                                None => (hop.run.start < hop.run.end)
                                    .then_some(LocalCell(hop.run.start)),
                            };
                            if let Some(unmatched) = rep {
                                if !visited_cells.contains(&unmatched) {
                                    cur.push((hop.parent, unmatched));
                                    walk_active_ctx(
                                        source,
                                        frozen_trie,
                                        active_trie,
                                        ctx,
                                        depth + 1,
                                        None,
                                        None,
                                        cur,
                                        out,
                                        seen,
                                    );
                                    cur.pop();
                                }
                            }
                        }
                        for ctx in super::super::placement_runs::contexts_of(&source, author) {
                            let mut cur = Vec::with_capacity(ctx.len());
                            walk_active_ctx(
                                &source,
                                &frozen_trie,
                                &active_trie,
                                &ctx,
                                0,
                                Some(0),
                                Some(0),
                                &mut cur,
                                &mut out,
                                &mut seen,
                            );
                        }
                    }
                    checked_author_prefixes.insert(author, out.clone());
                    out
                };
                let set = if let Some(set_ref) = target_set {
                    let Some(rel) = rebuild_set(&mut arena, set_ref, author)? else {
                        continue;
                    };
                    rel
                } else {
                    let Some((term, chain, tail)) = resolve_model_chain_cached(
                        model,
                        author,
                        &obligation.target,
                        &mut cell_indices,
                    ) else {
                        bail!(
                            "{}: {} on {}: target net not found",
                            obligation.source_description(),
                            obligation.property.name(),
                            obligation.target
                        );
                    };
                    arena.named_net(term, &chain, &tail)
                };
                let located = match exports.relocate(&mut arena, &source, &set, &mut wire_at)? {
                    Some(rel) => {
                        if obligation.property == P::PreferredMode {
                            set.clone()
                        } else {
                            rel
                        }
                    }
                    None if author != model.root => set.clone(),
                    None if target_set.is_none() && !obligation.target.contains('[') => {
                        let set_term = arena.view(&set.digest).term;
                        let bus_pfx = format!(
                            "{}.",
                            obligation
                                .target
                                .rsplit('/')
                                .next()
                                .unwrap_or(&obligation.target)
                        );
                        let _ = bus_pfx;
                        let tail_name = obligation
                            .target
                            .rsplit('/')
                            .next()
                            .unwrap_or(&obligation.target);
                        let bracket_pfx = format!("{tail_name}[");
                        let has_bus = wire_inventory
                            .blocks
                            .terms
                            .get(set_term.0 as usize)
                            .is_some_and(|t| {
                                t.nets.iter().any(|b| {
                                    b.path.starts_with(&bracket_pfx)
                                        && b.path.ends_with(']')
                                        && b.path[bracket_pfx.len()..b.path.len() - 1]
                                            .parse::<i64>()
                                            .is_ok()
                                })
                            });
                        if has_bus {
                            set.clone()
                        } else {
                            bail!(
                                "{}: {} on {}: unproved exported net",
                                obligation.source_description(),
                                obligation.property.name(),
                                obligation.target
                            );
                        }
                    }
                    None => bail!(
                        "{}: {} on {}: unproved exported net",
                        obligation.source_description(),
                        obligation.property.name(),
                        obligation.target
                    ),
                };

                for author_prefix in placement_prefixes {
                    let author_chain: Vec<(TermKey, LocalCell)> = if author == model.root {
                        Vec::new()
                    } else {
                        resolve_model_chain_cached(
                            model,
                            model.root,
                            &author_prefix,
                            &mut cell_indices,
                        )
                        .map(|(_, chain, _)| chain)
                        .unwrap_or_default()
                    };
                    struct PendingRootFold {
                        view_term: TermKey,
                        a: u32,
                        b: u32,
                        parent_pfx: String,
                        below_digest: String,
                        cancelled: bool,
                    }
                    let mut pending_folds: HashMap<
                        String,
                        std::rc::Rc<std::cell::RefCell<PendingRootFold>>,
                    > = HashMap::new();
                    let mut stack = vec![(located.digest.clone(), author_prefix.clone())];
                    let mut checked = HashSet::new();
                    while let Some((digest, pfx)) = stack.pop() {
                        if uniform
                            && (obligation.property != P::PreferredMode || author != model.root)
                            && !checked.insert((digest.clone(), pfx.clone()))
                        {
                            continue;
                        }
                        let view = arena.view(&digest);
                        let wire_groups = arena.wire_groups(&digest);
                        let pfx_from_author = if author == model.root {
                            pfx.clone()
                        } else if pfx == author_prefix {
                            String::new()
                        } else {
                            pfx.strip_prefix(&author_prefix)
                                .map(|s| s.trim_start_matches('/').to_owned())
                                .unwrap_or_default()
                        };
                        let active_fold = pending_folds
                            .remove(&pfx)
                            .filter(|f| !f.borrow().cancelled && f.borrow().below_digest == digest);
                        if let Some(ref fold_rc) = active_fold {
                            if !view.runs.is_empty() || view.tails.len() + wire_groups.len() != 1 {
                                let mut f = fold_rc.borrow_mut();
                                f.cancelled = true;
                                let parent_cells = model.cells_of(f.view_term);
                                for idx in (f.a + 1)..f.b {
                                    let c_name = &parent_cells[idx as usize].name;
                                    stack.push((digest.clone(), join(&f.parent_pfx, c_name)));
                                }
                            }
                        }
                        let mut verify_net = |rel_net: &str| -> Result<()> {
                            let Some((net_term, chain, tail)) = resolve_model_chain_cached(
                                model,
                                view.term,
                                rel_net,
                                &mut cell_indices,
                            ) else {
                                bail!(
                                    "{}: {} on {}: net not found",
                                    obligation.source_description(),
                                    obligation.property.name(),
                                    join(&pfx, rel_net)
                                );
                            };
                            let coords: Vec<(LocalNet, u64)> =
                                if let Some(coord) = wire_at(net_term, &tail)? {
                                    vec![coord]
                                } else if !tail.contains('[') {
                                    let bracket_pfx = format!("{tail}[");
                                    let mut found = Vec::new();
                                    if let Some(inv_term) =
                                        wire_inventory.blocks.terms.get(net_term.0 as usize)
                                    {
                                        for bus in &inv_term.nets {
                                            if bus.path.starts_with(&bracket_pfx)
                                                && bus.path.ends_with(']')
                                                && bus.path[bracket_pfx.len()..bus.path.len() - 1]
                                                    .parse::<i64>()
                                                    .is_ok()
                                            {
                                                if let Some(coord) = wire_at(net_term, &bus.path)? {
                                                    found.push(coord);
                                                }
                                            }
                                        }
                                    }
                                    if found.is_empty() {
                                        bail!(
                                            "{}: {} on {}: net has no proved coordinate",
                                            obligation.source_description(),
                                            obligation.property.name(),
                                            join(&pfx, rel_net)
                                        );
                                    }
                                    found
                                } else {
                                    bail!(
                                        "{}: {} on {}: net has no proved coordinate",
                                        obligation.source_description(),
                                        obligation.property.name(),
                                        join(&pfx, rel_net)
                                    );
                                };

                            let raw_chain: Vec<_> = chain.iter().map(|&(_, c)| c).collect();
                            let full_chain: Vec<(TermKey, LocalCell)> = resolve_model_chain_cached(
                                model,
                                model.root,
                                &join(&pfx, rel_net),
                                &mut cell_indices,
                            )
                            .map(|(_, fc, _)| fc)
                            .unwrap_or_else(|| author_chain.clone());
                            let abs_net = join(&pfx, rel_net);
                            let author_scope =
                                (author != model.root).then(|| author_prefix.clone());
                            let strip_tail = |view_pfx: &str| -> Option<String> {
                                if author == model.root {
                                    return None;
                                }
                                if pfx_from_author.is_empty() {
                                    Some(view_pfx.to_owned())
                                } else if view_pfx == pfx_from_author {
                                    Some(String::new())
                                } else {
                                    view_pfx
                                        .strip_suffix(&format!("/{pfx_from_author}"))
                                        .map(str::to_owned)
                                }
                            };
                            let mut cable_chains: BTreeSet<(
                                TermKey,
                                String,
                                Vec<LocalCell>,
                                String,
                                Option<String>,
                            )> = BTreeSet::new();
                            let mut internal_cables: Vec<(Vec<LocalCell>, String)> = Vec::new();
                            let mut any_exported = false;
                            let mut extra_placed_obs: BTreeSet<(String, Option<String>)> =
                                BTreeSet::new();
                            let is_set_clause = target_set.is_some();
                            for &(net, offset) in &coords {
                                let ends = climb_and_resolve_named_net(
                                    &source, view.term, &raw_chain, net, offset,
                                )?;
                                let mut bit_cables = false;
                                for end in
                                    ends.into_iter().filter(|e| e.kind == ComponentKind::Cable)
                                {
                                    bit_cables = true;
                                    let rel_c =
                                        wiring::render_chain(&source, view.term, &end.leaf.chain);
                                    internal_cables.push((end.leaf.chain.clone(), rel_c));
                                    cable_chains.insert((
                                        view.term,
                                        pfx.clone(),
                                        end.leaf.chain,
                                        abs_net.clone(),
                                        author_scope.clone(),
                                    ));
                                }
                                let exported_pt = if view.term != model.root {
                                    wiring::named_net_export_in(
                                        &source, view.term, &raw_chain, net, offset,
                                    )?
                                } else {
                                    None
                                };
                                if exported_pt.is_some() {
                                    any_exported = true;
                                }
                                // If the net exports out of `view.term`, climb `parents` for cable leaves.
                                if exported_pt.is_some() || (!bit_cables && net_term != model.root)
                                {
                                    if author != model.root
                                        && uniform
                                        && author_prefix == first_author_prefix
                                    {
                                        let (start_term, start_net, start_off) = exported_pt
                                            .map(|(en, eo)| (view.term, en, eo))
                                            .unwrap_or((net_term, net, offset));
                                        let mut open = vec![(
                                            start_term,
                                            start_net,
                                            start_off,
                                            Vec::<LocalCell>::new(),
                                        )];
                                        let mut seen =
                                            HashSet::from([(start_term, start_net, start_off)]);
                                        while let Some((t, n, off, view_rel)) = open.pop() {
                                            for (parent, cells) in
                                                parents.get(t.0 as usize).into_iter().flatten()
                                            {
                                                for &cell in cells {
                                                    if let Some((above, bit)) = source
                                                        .named_net_above(*parent, cell, n, off)?
                                                    {
                                                        if !seen.insert((*parent, above, bit)) {
                                                            continue;
                                                        }
                                                        let mut next_rel =
                                                            Vec::with_capacity(1 + view_rel.len());
                                                        next_rel.push(cell);
                                                        next_rel.extend_from_slice(&view_rel);
                                                        let p_ends = climb_and_resolve_named_net(
                                                            &source,
                                                            *parent,
                                                            &[],
                                                            above,
                                                            bit,
                                                        )?;
                                                        let canon_base_pfx =
                                                            if *parent == model.root {
                                                                String::new()
                                                            } else {
                                                                model_first_path(model, *parent)
                                                            };
                                                        let rel_to_view = wiring::render_chain(
                                                            &source, *parent, &next_rel,
                                                        );
                                                        let canon_view_pfx =
                                                            join(&canon_base_pfx, &rel_to_view);
                                                        let canon_abs_net =
                                                            join(&canon_view_pfx, rel_net);
                                                        let canon_scope =
                                                            strip_tail(&canon_view_pfx);
                                                        for end in p_ends.into_iter().filter(|e| {
                                                            e.kind == ComponentKind::Cable
                                                        }) {
                                                            if end.leaf.chain.starts_with(&next_rel)
                                                            {
                                                                continue;
                                                            }
                                                            if let Some(matches) = mode_suffix_index
                                                                .get(&(
                                                                    *parent,
                                                                    end.leaf.chain.clone(),
                                                                ))
                                                            {
                                                                for (m_c_name, m_base_pfx) in
                                                                    matches
                                                                {
                                                                    let exact_view_pfx = join(
                                                                        m_base_pfx,
                                                                        &rel_to_view,
                                                                    );
                                                                    let exact_abs_net = join(
                                                                        &exact_view_pfx,
                                                                        rel_net,
                                                                    );
                                                                    let exact_scope =
                                                                        strip_tail(&exact_view_pfx);
                                                                    net_cables
                                                                        .entry(
                                                                            exact_abs_net.clone(),
                                                                        )
                                                                        .or_default()
                                                                        .insert(m_c_name.clone());
                                                                    cable_authors
                                                                        .entry(m_c_name.clone())
                                                                        .or_default()
                                                                        .insert((
                                                                            author,
                                                                            is_set_clause,
                                                                        ));
                                                                    extra_placed_obs.insert((
                                                                        exact_abs_net,
                                                                        exact_scope,
                                                                    ));
                                                                }
                                                            }
                                                            cable_chains.insert((
                                                                *parent,
                                                                canon_base_pfx.clone(),
                                                                end.leaf.chain,
                                                                canon_abs_net.clone(),
                                                                canon_scope.clone(),
                                                            ));
                                                        }
                                                        if *parent != model.root {
                                                            open.push((
                                                                *parent, above, bit, next_rel,
                                                            ));
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    } else if net_term != model.root {
                                        let (start_term, start_net, start_off) = exported_pt
                                            .map(|(en, eo)| (view.term, en, eo))
                                            .unwrap_or((net_term, net, offset));
                                        let mut open = vec![(
                                            start_term,
                                            start_net,
                                            start_off,
                                            Vec::<LocalCell>::new(),
                                        )];
                                        let mut seen =
                                            HashSet::from([(start_term, start_net, start_off)]);
                                        while let Some((t, n, off, view_rel)) = open.pop() {
                                            let pinned_step = full_chain.iter().find(|&&(p, c)| {
                                                model.cells_of(p)[c.index()].child == t
                                            });
                                            for (parent, cells) in
                                                parents.get(t.0 as usize).into_iter().flatten()
                                            {
                                                for &cell in cells {
                                                    if let Some(&(pin_p, pin_c)) = pinned_step {
                                                        if *parent != pin_p || cell != pin_c {
                                                            continue;
                                                        }
                                                    }
                                                    if let Some((above, bit)) = source
                                                        .named_net_above(*parent, cell, n, off)?
                                                    {
                                                        if !seen.insert((*parent, above, bit)) {
                                                            continue;
                                                        }
                                                        let mut next_rel =
                                                            Vec::with_capacity(1 + view_rel.len());
                                                        next_rel.push(cell);
                                                        next_rel.extend_from_slice(&view_rel);
                                                        let p_ends = climb_and_resolve_named_net(
                                                            &source,
                                                            *parent,
                                                            &[],
                                                            above,
                                                            bit,
                                                        )?;
                                                        let p_prefix = if *parent == model.root {
                                                            String::new()
                                                        } else if let Some(pos) = full_chain
                                                            .iter()
                                                            .position(|&(p, _)| p == *parent)
                                                        {
                                                            wiring::render_chain(
                                                                &source,
                                                                model.root,
                                                                &full_chain[..pos]
                                                                    .iter()
                                                                    .map(|&(_, c)| c)
                                                                    .collect::<Vec<_>>(),
                                                            )
                                                        } else {
                                                            model_first_path(model, *parent)
                                                        };
                                                        for end in p_ends.into_iter().filter(|e| {
                                                            e.kind == ComponentKind::Cable
                                                        }) {
                                                            if end.leaf.chain.starts_with(&next_rel)
                                                            {
                                                                continue;
                                                            }
                                                            cable_chains.insert((
                                                                *parent,
                                                                p_prefix.clone(),
                                                                end.leaf.chain,
                                                                abs_net.clone(),
                                                                author_scope.clone(),
                                                            ));
                                                        }
                                                        if *parent != model.root {
                                                            open.push((
                                                                *parent, above, bit, next_rel,
                                                            ));
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            ensure!(
                                !cable_chains.is_empty(),
                                "net has no realized physical cable; cannot enforce network requirement"
                            );
                            let had_extra_obs = !extra_placed_obs.is_empty();
                            let mut push_placed = |target: &str, scope: Option<String>| {
                                let key = (
                                    target.to_owned(),
                                    obligation.property.name(),
                                    scope.clone(),
                                    *val_id,
                                );
                                if let Some(&idx) = placed_ob_index.get(&key) {
                                    let existing = &mut placed_mode_obligations[idx];
                                    if obligation
                                        .origins
                                        .iter()
                                        .any(|o| !existing.origins.contains(o))
                                    {
                                        existing.origins.extend(obligation.origins.iter().cloned());
                                        existing.origins.sort();
                                        existing.origins.dedup();
                                    }
                                } else {
                                    placed_ob_index.insert(key, placed_mode_obligations.len());
                                    let mut placed_net_ob = obligation.clone();
                                    placed_net_ob.target = target.to_owned();
                                    placed_net_ob.scope = scope;
                                    placed_mode_obligations.push(placed_net_ob);
                                }
                            };
                            push_placed(&abs_net, author_scope.clone());
                            for (extra_net, extra_scope) in extra_placed_obs {
                                push_placed(&extra_net, extra_scope);
                            }

                            let defer_pref = obligation.property == P::PreferredMode
                                && author != model.root
                                && uniform
                                && !passive_classes
                                && !has_stock_modes_fact;
                            if defer_pref && author_prefix == first_author_prefix {
                                internal_cables.sort();
                                internal_cables.dedup();
                                deferred_pref_templates.push(DeferredPrefTemplate {
                                    author,
                                    obligation: obligation.clone(),
                                    val_id: *val_id,
                                    pfx_from_author: pfx_from_author.clone(),
                                    rel_net: rel_net.to_owned(),
                                    is_exported: any_exported,
                                    view_term: view.term,
                                    raw_chain: raw_chain.clone(),
                                    coords: coords.clone(),
                                    internal_cables,
                                });
                            }

                            let mut folded_interior = false;
                            let can_fold_net =
                                active_fold.as_ref().is_some_and(|f| !f.borrow().cancelled)
                                    && !any_exported
                                    && !had_extra_obs
                                    && coords.len() == 1
                                    && cable_chains.len() == 1
                                    && !defer_pref
                                    && obligation.property == P::PreferredMode;

                            for (base_term, base_pfx, c_chain, cable_abs_net, cable_scope) in
                                cable_chains
                            {
                                let Some(_cell) = c_chain.last().copied() else {
                                    continue;
                                };
                                push_placed(&cable_abs_net, cable_scope.clone());
                                let c_terms = terms_along(&source, base_term, &c_chain);
                                let c_term = *c_terms.last().context("missing cable term")?;
                                let c_bound =
                                    bound_of(c_term)?.context("missing cable specification")?;
                                let c_rel_name = wiring::render_chain(&source, base_term, &c_chain);
                                let c_name = join(&base_pfx, &c_rel_name);
                                let (tg_mode, tg_rate) = if base_term != model.root {
                                    if let Some((_, rc, _)) = resolve_model_chain_cached(
                                        model,
                                        model.root,
                                        &c_name,
                                        &mut cell_indices,
                                    )
                                    .filter(|(_, _, tail)| tail.is_empty())
                                    {
                                        let root_cells: Vec<LocalCell> =
                                            rc.into_iter().map(|(_, c)| c).collect();
                                        tg_cable_mode_at(model.root, &root_cells, c_term)?
                                    } else {
                                        tg_cable_mode_at(base_term, &c_chain, c_term)?
                                    }
                                } else {
                                    tg_cable_mode_at(base_term, &c_chain, c_term)?
                                };
                                let mode_facts = c_bound
                                .modes
                                .get(&tg_mode)
                                .with_context(|| format!("tg_cable_mode mode {tg_mode} absent from specification at {c_name}"))?;
                                ensure!(
                                    tg_rate == mode_facts.rate_bps,
                                    "tg_cable_mode rate disagrees with specification at {c_name}"
                                );
                                let (length, unknown) =
                                    crate::verilog_cable_rows::cable_length(&c_name, &c_bound)?;
                                if let Some(row) = stored.model.rows.get(&RowKey {
                                    term: c_term,
                                    table: Table::CableTypes,
                                    key: String::new(),
                                }) {
                                    if row.get("harness").is_none_or(Value::is_null) {
                                        let row_length =
                                            row.get("length_nm").and_then(Value::as_u64);
                                        ensure!(
                                        row_length == length.map(fabric_model::Length::nm),
                                        "stored CableTypes length_nm disagrees with specification at {c_name}"
                                    );
                                    }
                                }
                                net_cables
                                    .entry(cable_abs_net.clone())
                                    .or_default()
                                    .insert(c_name.clone());
                                cable_authors
                                    .entry(c_name.clone())
                                    .or_default()
                                    .insert((author, is_set_clause));
                                mode_check_records.entry(c_name.clone()).or_insert_with(|| {
                                    (
                                        base_term,
                                        c_chain.clone(),
                                        c_rel_name.clone(),
                                        tg_mode.clone(),
                                        tg_rate,
                                        unknown.clone(),
                                    )
                                });
                                let configured = ConfiguredCable {
                                    mode: tg_mode.clone(),
                                    rate_bps: tg_rate,
                                    length_nm: length.map(fabric_model::Length::nm),
                                };
                                match obligation.property {
                                    P::RequireMode
                                    | P::RequireRateBps
                                    | P::MinRateBps
                                    | P::MaxLengthMm => {
                                        validate_cable_requirement(
                                            obligation,
                                            &c_name,
                                            &configured,
                                            unknown.as_deref(),
                                        )?;
                                    }
                                    P::PreferredMode if !defer_pref => {
                                        let mut placed_net_ob = obligation.clone();
                                        placed_net_ob.target = cable_abs_net;
                                        placed_net_ob.scope = cable_scope.clone();
                                        let base_assess = assess_network_preference(
                                            &placed_net_ob,
                                            &c_name,
                                            &tg_mode,
                                        )?;
                                        unfolded_mode_assessment_targets
                                            .push(base_assess.target.clone());
                                        expected_mode_entries.push((
                                            base_assess.clone(),
                                            cable_scope.clone(),
                                            *val_id,
                                        ));
                                        if can_fold_net && base_term == view.term && base_pfx == pfx
                                        {
                                            if let Some(ref fold_rc) = active_fold {
                                                let f = fold_rc.borrow();
                                                let parent_rc = if f.view_term == model.root {
                                                    Some(Vec::new())
                                                } else {
                                                    resolve_model_chain_cached(
                                                        model,
                                                        model.root,
                                                        &f.parent_pfx,
                                                        &mut cell_indices,
                                                    )
                                                    .filter(|(_, _, tail)| tail.is_empty())
                                                    .map(|(_, ch, _)| {
                                                        ch.into_iter()
                                                            .map(|(_, c)| c)
                                                            .collect::<Vec<_>>()
                                                    })
                                                };
                                                if let Some(parent_rc) = parent_rc {
                                                    let parent_cells = model.cells_of(f.view_term);
                                                    for idx in (f.a + 1)..f.b {
                                                        let cell_name_i =
                                                            &parent_cells[idx as usize].name;
                                                        let pfx_i =
                                                            join(&f.parent_pfx, cell_name_i);
                                                        let abs_net_i = join(&pfx_i, rel_net);
                                                        let c_name_i = join(&pfx_i, &c_rel_name);
                                                        let mut rc_i = Vec::with_capacity(
                                                            parent_rc.len() + 1 + c_chain.len(),
                                                        );
                                                        rc_i.extend_from_slice(&parent_rc);
                                                        rc_i.push(LocalCell(idx));
                                                        rc_i.extend_from_slice(&c_chain);
                                                        let (tg_m_i, tg_r_i) = tg_cable_mode_at(
                                                            model.root, &rc_i, c_term,
                                                        )?;
                                                        ensure!(
                                                            tg_m_i == tg_mode && tg_r_i == tg_rate,
                                                            "tg_cable_mode differs across folded run at {c_name_i} (({tg_m_i}, {tg_r_i:?}) vs ({tg_mode}, {tg_rate:?}))"
                                                        );
                                                        push_placed(
                                                            &abs_net_i,
                                                            cable_scope.clone(),
                                                        );
                                                        net_cables
                                                            .entry(abs_net_i.clone())
                                                            .or_default()
                                                            .insert(c_name_i.clone());
                                                        cable_authors
                                                            .entry(c_name_i.clone())
                                                            .or_default()
                                                            .insert((author, is_set_clause));
                                                        let mut assess_i = base_assess.clone();
                                                        assess_i.target = abs_net_i;
                                                        assess_i.cable = c_name_i;
                                                        expected_mode_entries.push((
                                                            assess_i,
                                                            cable_scope.clone(),
                                                            *val_id,
                                                        ));
                                                    }
                                                    folded_interior = true;
                                                }
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            if let Some(ref fold_rc) = active_fold {
                                if !fold_rc.borrow().cancelled && !folded_interior {
                                    fold_rc.borrow_mut().cancelled = true;
                                }
                            }
                            Ok(())
                        };

                        for tail in &view.tails {
                            verify_net(tail)?;
                        }
                        for group in wire_groups {
                            verify_net(&group.first)?;
                        }
                        if let Some(ref fold_rc) = active_fold {
                            if fold_rc.borrow().cancelled && view.runs.is_empty() {
                                let f = fold_rc.borrow();
                                let parent_cells = model.cells_of(f.view_term);
                                for idx in (f.a + 1)..f.b {
                                    let c_name = &parent_cells[idx as usize].name;
                                    stack.push((digest.clone(), join(&f.parent_pfx, c_name)));
                                }
                            }
                        }
                        let can_fold_root_pref = author == model.root
                            && obligation.property == P::PreferredMode
                            && has_resolution
                            && uniform
                            && !has_cable_or_port_overrides
                            && !passive_classes
                            && !has_stock_modes_fact;
                        for (run, below) in &view.runs {
                            if can_fold_root_pref
                                || (uniform
                                    && (obligation.property != P::PreferredMode
                                        || author != model.root))
                            {
                                let mut split_pts = BTreeSet::new();
                                split_pts.insert(run.start);
                                if can_fold_root_pref {
                                    split_pts.insert(run.end);
                                }
                                let view_cells = model.cells_of(view.term);
                                if can_fold_root_pref {
                                    let mut prev_child = None;
                                    for idx in run.start..run.end {
                                        let ch = view_cells[idx as usize].child;
                                        if prev_child.is_some_and(|p| p != ch) {
                                            split_pts.insert(idx);
                                        }
                                        prev_child = Some(ch);
                                    }
                                }
                                if !active_trie.nodes[0].children.is_empty() {
                                    let pfx_cells: Vec<LocalCell> = if pfx.is_empty() {
                                        Vec::new()
                                    } else {
                                        resolve_model_chain_cached(
                                            model,
                                            model.root,
                                            &pfx,
                                            &mut cell_indices,
                                        )
                                        .map(|(_, ch, _)| ch.into_iter().map(|(_, c)| c).collect())
                                        .unwrap_or_default()
                                    };
                                    if let Some(ni) = active_trie.node_at(&pfx_cells) {
                                        for &cell in active_trie.nodes[ni].children.keys() {
                                            if run.start <= cell.0 && cell.0 < run.end {
                                                split_pts.insert(cell.0);
                                                if can_fold_root_pref && cell.0 + 1 < run.end {
                                                    split_pts.insert(cell.0 + 1);
                                                }
                                            }
                                        }
                                    }
                                }
                                if can_fold_root_pref {
                                    let rs = run_starts_cache
                                        .entry(view.term)
                                        .or_insert_with(|| run_starts_of_model(model, view.term));
                                    for c in rs.iter().copied() {
                                        if run.start <= c.0 && c.0 < run.end {
                                            split_pts.insert(c.0);
                                            if c.0 + 1 < run.end {
                                                split_pts.insert(c.0 + 1);
                                            }
                                        }
                                    }
                                    let pts: Vec<u32> = split_pts.into_iter().collect();
                                    for w in pts.windows(2) {
                                        let (a, end) = (w[0], w[1]);
                                        if a >= end {
                                            continue;
                                        }
                                        let b = end - 1;
                                        if b - a >= 2 {
                                            let rep_pfx = join(&pfx, &view_cells[a as usize].name);
                                            let end_pfx = join(&pfx, &view_cells[b as usize].name);
                                            let fold = std::rc::Rc::new(std::cell::RefCell::new(
                                                PendingRootFold {
                                                    view_term: view.term,
                                                    a,
                                                    b,
                                                    parent_pfx: pfx.clone(),
                                                    below_digest: below.clone(),
                                                    cancelled: false,
                                                },
                                            ));
                                            pending_folds.insert(rep_pfx.clone(), fold);
                                            stack.push((below.clone(), end_pfx));
                                            stack.push((below.clone(), rep_pfx));
                                        } else {
                                            for idx in a..end {
                                                let c_name = &view_cells[idx as usize].name;
                                                stack.push((below.clone(), join(&pfx, c_name)));
                                            }
                                        }
                                    }
                                } else {
                                    for idx in split_pts {
                                        let c_name = &view_cells[idx as usize].name;
                                        stack.push((below.clone(), join(&pfx, c_name)));
                                    }
                                }
                            } else {
                                for idx in run.start..run.end {
                                    let c_name =
                                        model.cells_of(view.term)[idx as usize].name.clone();
                                    stack.push((below.clone(), join(&pfx, &c_name)));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut solved_mode_by_root_cells: HashMap<Vec<LocalCell>, String> = HashMap::new();
    let mut mode_by_base_cable: HashMap<(TermKey, Vec<LocalCell>), String> = HashMap::new();
    let mut unoverridden_mode_by_base_cable: HashMap<(TermKey, Vec<LocalCell>), String> =
        HashMap::new();
    let mut indexed_selector_holder = None;
    let placed_set_holder;

    if !passive_classes && !has_stock_modes_fact {
        if let Some(saved) = resolution_val.as_ref().filter(|_| has_mode_objective) {
            let _ = saved;
            placed_set_holder = fabric_verilog::constraints::ConstraintSet {
                obligations: placed_mode_obligations.clone(),
                ..crate::verilog_constraints::uninvoked()
            };
            let selector = crate::verilog_constraints::CableModeConstraints::new(
                &placed_set_holder,
                objectives,
            );
            let indexed_selector = selector.index_net_cables(&net_cables);
            let classifier = super::super::path_classes::Classifier::new_stored(stored)?;
            let mut cable_types: BTreeMap<TermKey, super::super::routes::CableTypeRow> =
                BTreeMap::new();
            for (k, v) in &model.rows {
                if k.table == Table::CableTypes {
                    cable_types.insert(k.term, serde_json::from_value(v.clone())?);
                }
            }
            let ranked_targets: BTreeMap<String, usize> = placed_mode_obligations
                .iter()
                .map(|ob| ob.target.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .enumerate()
                .map(|(i, t)| (t, i))
                .collect();
            let record_verified = |verified: &mut BTreeSet<(TermKey, Vec<LocalCell>)>,
                                   scope: TermKey,
                                   chain: &[LocalCell]| {
                let terms = terms_along(&source, scope, chain);
                for k in 0..chain.len() {
                    verified.insert((terms[k], chain[k..].to_vec()));
                }
            };
            let mut cand_scope_cache: HashMap<
                (TermKey, Vec<LocalCell>, String),
                Option<Vec<ConfiguredCable>>,
            > = HashMap::new();
            for (c_name, (base_term, c_chain, c_rel_name, tg_mode, tg_rate, unknown)) in
                &mode_check_records
            {
                let root_cells_opt: Option<Vec<LocalCell>> =
                    resolve_model_chain_cached(model, model.root, c_name, &mut cell_indices)
                        .filter(|(_, _, tail)| tail.is_empty())
                        .map(|(_, rc, _)| rc.into_iter().map(|(_, c)| c).collect());
                let bw_override = root_cells_opt
                    .as_ref()
                    .and_then(|rc| {
                        let terms = terms_along(&source, model.root, rc);
                        resolved_bandwidth.override_for(&terms, rc)
                    })
                    .or_else(|| {
                        let terms = terms_along(&source, *base_term, c_chain);
                        resolved_bandwidth.override_for(&terms, c_chain)
                    });
                if let Some(bw_mode) = bw_override {
                    ensure!(
                        tg_mode == bw_mode,
                        "stored tg_cable_mode differs from bandwidth-solved mode at {c_name} ({tg_mode} vs {bw_mode})"
                    );
                    record_verified(verified_cables, *base_term, c_chain);
                    if let Some(rc) = &root_cells_opt {
                        record_verified(verified_cables, model.root, rc);
                        solved_mode_by_root_cells.insert(rc.clone(), bw_mode.to_owned());
                    }
                    mode_by_base_cable
                        .entry((*base_term, c_chain.clone()))
                        .or_insert_with(|| bw_mode.to_owned());
                    continue;
                }
                let cache_key = (*base_term, c_chain.clone(), c_rel_name.clone());
                let mut candidates = if let Some(cached) = cand_scope_cache.get(&cache_key) {
                    cached.clone()
                } else {
                    let computed = cable_candidates_for_scope(
                        &source, &parents, *base_term, c_chain, c_rel_name, bound_of,
                    )?;
                    cand_scope_cache.insert(cache_key, computed.clone());
                    computed
                };
                if candidates.is_none() && *base_term != model.root {
                    if let Some(root_cells) = &root_cells_opt {
                        let rkey = (model.root, root_cells.clone(), c_name.clone());
                        candidates = if let Some(cached) = cand_scope_cache.get(&rkey) {
                            cached.clone()
                        } else {
                            let computed = cable_candidates_for_scope(
                                &source, &parents, model.root, root_cells, c_name, bound_of,
                            )?;
                            cand_scope_cache.insert(rkey, computed.clone());
                            computed
                        };
                    }
                }
                let mut verified_mode = tg_mode.clone();
                if let Some(candidates) = candidates.filter(|c| !c.is_empty()) {
                    let mut panel_verified = false;
                    if let Some(root_cells) = &root_cells_opt {
                        let mut touches = false;
                        if let Some(ty) =
                            terms_along(&source, model.root, root_cells).last().copied()
                        {
                            let npins = match bound_of(ty)? {
                                Some(b) => b.specification.terminals.len(),
                                None => {
                                    crate::build::power::PartSource::terminal_count(&source, ty)?
                                }
                            };
                            for idx in 0..npins {
                                let pin = Pinned {
                                    chain: root_cells.clone(),
                                    pin: LocalPin(idx as u32),
                                };
                                if let Some(ends) = wiring::net_ends(&source, model.root, &pin)? {
                                    if ends.iter().any(|e| e.kind == ComponentKind::Panel) {
                                        touches = true;
                                        break;
                                    }
                                }
                            }
                            if touches {
                                if let Some((link, link_cables, cable_step_idx)) =
                                    super::super::path_classes::closed_link_crossing_cable(
                                        &source,
                                        &cable_types,
                                        model.root,
                                        root_cells,
                                        ty,
                                    )?
                                {
                                    let link_clauses = link_clauses_from_placed(
                                        &source,
                                        model,
                                        &link_cables,
                                        &placed_mode_obligations,
                                        &net_cables,
                                        &ranked_targets,
                                    );
                                    let solved = classifier.passive_path_modes_with_clauses(
                                        &link,
                                        true,
                                        &link_clauses,
                                        objectives,
                                    )?;
                                    let cable_step_tys: Vec<TermKey> = link
                                        .steps
                                        .iter()
                                        .filter(|s| s.cable)
                                        .map(|s| s.ty)
                                        .collect();
                                    for (step_idx, (sc, ch)) in link_cables.iter().enumerate() {
                                        let (m, r) =
                                            tg_cable_mode_at(*sc, ch, cable_step_tys[step_idx])?;
                                        let (exp_mode, exp_rate) = &solved[step_idx];
                                        ensure!(
                                            m == *exp_mode && r == *exp_rate,
                                            "stored tg_cable_mode differs from passive path mode on panel link step {step_idx} at {c_name} (tg=({m}, {r:?}) vs opt=({exp_mode}, {exp_rate:?}))"
                                        );
                                        record_verified(verified_cables, *sc, ch);
                                    }
                                    verified_mode = solved[cable_step_idx].0.clone();
                                    panel_verified = true;
                                }
                            }
                        }
                    }
                    if !panel_verified {
                        let optimal =
                            indexed_selector.select(c_name, &candidates, unknown.as_deref())?;
                        ensure!(
                            *tg_mode == optimal.mode && *tg_rate == optimal.rate_bps,
                            "stored tg_cable_mode differs from optimal constrained mode at {c_name} (tg=({tg_mode}, {tg_rate:?}) vs opt=({}, {:?}), cands={:?})",
                            optimal.mode,
                            optimal.rate_bps,
                            candidates.iter().map(|c| (&c.mode, c.rate_bps)).collect::<Vec<_>>()
                        );
                        record_verified(verified_cables, *base_term, c_chain);
                        if let Some(rc) = &root_cells_opt {
                            record_verified(verified_cables, model.root, rc);
                        }
                        verified_mode = optimal.mode;
                    }
                }
                if let Some(rc) = &root_cells_opt {
                    solved_mode_by_root_cells.insert(rc.clone(), verified_mode.clone());
                }
                let is_unoverridden = cable_authors.get(c_name).is_none_or(|authors| {
                    !authors.iter().any(|&(a, is_set)| a == model.root || is_set)
                });
                if is_unoverridden {
                    unoverridden_mode_by_base_cable
                        .entry((*base_term, c_chain.clone()))
                        .or_insert_with(|| verified_mode.clone());
                }
                mode_by_base_cable
                    .entry((*base_term, c_chain.clone()))
                    .or_insert(verified_mode);
            }
            indexed_selector_holder = Some((&placed_set_holder, selector));
        } else {
            for (c_name, (base_term, c_chain, _, tg_mode, _, _)) in &mode_check_records {
                if let Some((_, rc, tail)) =
                    resolve_model_chain_cached(model, model.root, c_name, &mut cell_indices)
                {
                    if tail.is_empty() {
                        let root_cells: Vec<LocalCell> = rc.into_iter().map(|(_, c)| c).collect();
                        solved_mode_by_root_cells.insert(root_cells, tg_mode.clone());
                    }
                }
                let is_unoverridden = cable_authors.get(c_name).is_none_or(|authors| {
                    !authors.iter().any(|&(a, is_set)| a == model.root || is_set)
                });
                if is_unoverridden {
                    unoverridden_mode_by_base_cable
                        .entry((*base_term, c_chain.clone()))
                        .or_insert_with(|| tg_mode.clone());
                }
                mode_by_base_cable
                    .entry((*base_term, c_chain.clone()))
                    .or_insert_with(|| tg_mode.clone());
            }
        }

        if !deferred_pref_templates.is_empty() {
            let mut above_cables_memo: HashMap<(TermKey, LocalNet, u64), Vec<Vec<LocalCell>>> =
                HashMap::new();
            let mut rel_name_memo: HashMap<(TermKey, Vec<LocalCell>), String> = HashMap::new();
            let render_from_terms = |terms: &[TermKey], cells: &[LocalCell]| -> String {
                let mut s = String::new();
                for (i, &c) in cells.iter().enumerate() {
                    if i > 0 {
                        s.push('/');
                    }
                    s.push_str(&model.cells_of(terms[i])[c.index()].name);
                }
                s
            };
            for tpl in &deferred_pref_templates {
                let ctxs = super::super::placement_runs::contexts_of(&source, tpl.author);
                let placed_sources = crate::verilog_route_choice::clause_sources([&tpl.obligation]);
                let mut rank_cache: HashMap<String, u64> = HashMap::new();
                let mut rank_of = |mode: &str| -> Result<u64> {
                    if let Some(&r) = rank_cache.get(mode) {
                        return Ok(r);
                    }
                    let r = assess_network_preference(&tpl.obligation, "", mode)?.rank;
                    rank_cache.insert(mode.to_owned(), r);
                    Ok(r)
                };
                let view_rel_cells: Vec<LocalCell> = if tpl.pfx_from_author.is_empty() {
                    Vec::new()
                } else {
                    resolve_model_chain_cached(
                        model,
                        tpl.author,
                        &tpl.pfx_from_author,
                        &mut cell_indices,
                    )
                    .map(|(_, ch, _)| ch.into_iter().map(|(_, c)| c).collect())
                    .unwrap_or_default()
                };
                let abs_net_rel = join(&tpl.pfx_from_author, &tpl.rel_net);
                let export_pts: Vec<(LocalNet, u64)> = if tpl.is_exported {
                    let mut pts = Vec::new();
                    for &(net, offset) in &tpl.coords {
                        if let Some(ep) = wiring::named_net_export_in(
                            &source,
                            tpl.view_term,
                            &tpl.raw_chain,
                            net,
                            offset,
                        )? {
                            pts.push(ep);
                        }
                    }
                    pts
                } else {
                    Vec::new()
                };

                for ctx in &ctxs {
                    let first_cells: Vec<LocalCell> =
                        super::super::placement_runs::first_chain(ctx)
                            .into_iter()
                            .map(|(_, c)| c)
                            .collect();
                    let ctx_author_terms = terms_along(&source, model.root, &first_cells);
                    let ctx_view_terms = if view_rel_cells.is_empty() {
                        ctx_author_terms.clone()
                    } else {
                        let mut vc = first_cells.clone();
                        vc.extend_from_slice(&view_rel_cells);
                        terms_along(&source, model.root, &vc)
                    };

                    // Resolve un-overridden default mode for each internal cable in this context.
                    struct InternalSpec<'a> {
                        c_chain: &'a [LocalCell],
                        c_full_rel: String,
                        full_terms: Vec<TermKey>,
                        default_mode: Option<String>,
                    }
                    let mut internal_specs = Vec::with_capacity(tpl.internal_cables.len());
                    for (c_chain, c_rel_name) in &tpl.internal_cables {
                        let c_full_rel = join(&tpl.pfx_from_author, c_rel_name);
                        let mut sample_cells = first_cells.clone();
                        sample_cells.extend_from_slice(&view_rel_cells);
                        sample_cells.extend_from_slice(c_chain);
                        let full_terms = terms_along(&source, model.root, &sample_cells);

                        let mut view_c_chain = view_rel_cells.clone();
                        view_c_chain.extend_from_slice(c_chain);
                        let mut default_mode = None;
                        if let Some(pfxs) = checked_author_prefixes.get(&tpl.author) {
                            let mut fallback_mode = None;
                            for pfx_str in pfxs {
                                let Some((_, a_chain, _)) =
                                    resolve_model_chain(model, model.root, pfx_str)
                                else {
                                    continue;
                                };
                                if super::super::placement_runs::ordinal_of(ctx, &a_chain).is_none()
                                {
                                    continue;
                                }
                                let mut full_c: Vec<LocalCell> =
                                    a_chain.into_iter().map(|(_, c)| c).collect();
                                full_c.extend_from_slice(&view_c_chain);
                                let c_name = join(pfx_str, &c_full_rel);
                                if resolved_bandwidth
                                    .override_for(&full_terms, &full_c)
                                    .is_some()
                                {
                                    continue;
                                }
                                let Some(mode) = solved_mode_by_root_cells.get(&full_c) else {
                                    continue;
                                };
                                let pure_author =
                                    cable_authors.get(&c_name).is_none_or(|authors| {
                                        authors
                                            .iter()
                                            .all(|&(a, is_set)| a == tpl.author && !is_set)
                                    });
                                if pure_author {
                                    default_mode = Some(mode.clone());
                                    break;
                                }
                                fallback_mode.get_or_insert_with(|| mode.clone());
                            }
                            if default_mode.is_none() {
                                default_mode = fallback_mode;
                            }
                        }
                        if default_mode.is_none() {
                            default_mode = mode_by_base_cable
                                .get(&(tpl.view_term, c_chain.clone()))
                                .cloned()
                                .or_else(|| {
                                    mode_by_base_cable
                                        .get(&(tpl.author, view_c_chain.clone()))
                                        .cloned()
                                });
                        }
                        internal_specs.push(InternalSpec {
                            c_chain,
                            c_full_rel,
                            full_terms,
                            default_mode,
                        });
                    }

                    let total = super::super::placement_runs::count(ctx);
                    for ord in 0..total {
                        let author_chain = super::super::placement_runs::chain_at(ctx, ord);
                        let author_cells: Vec<LocalCell> =
                            author_chain.iter().map(|&(_, c)| c).collect();
                        let author_prefix = render_from_terms(&ctx_author_terms, &author_cells);
                        let abs_net = join(&author_prefix, &abs_net_rel);

                        for spec in &internal_specs {
                            let c_name = join(&author_prefix, &spec.c_full_rel);
                            let mut full_cells = Vec::with_capacity(
                                author_cells.len() + view_rel_cells.len() + spec.c_chain.len(),
                            );
                            full_cells.extend_from_slice(&author_cells);
                            full_cells.extend_from_slice(&view_rel_cells);
                            full_cells.extend_from_slice(spec.c_chain);
                            let mode = resolved_bandwidth
                                .override_for(&spec.full_terms, &full_cells)
                                .or_else(|| {
                                    solved_mode_by_root_cells
                                        .get(&full_cells)
                                        .map(String::as_str)
                                })
                                .or(spec.default_mode.as_deref())
                                .with_context(|| {
                                    format!("missing verified default cable mode for {c_name}")
                                })?;
                            expected_mode_entries.push((
                                PreferenceAssessment {
                                    property: P::PreferredMode,
                                    target: abs_net.clone(),
                                    cable: c_name,
                                    rank: rank_of(mode)?,
                                    sources: placed_sources.clone(),
                                },
                                Some(author_prefix.clone()),
                                tpl.val_id,
                            ));
                        }

                        if !export_pts.is_empty() {
                            let mut view_cells = author_cells;
                            view_cells.extend_from_slice(&view_rel_cells);
                            let mut ext_cables: BTreeSet<(TermKey, usize, Vec<LocalCell>)> =
                                BTreeSet::new();
                            for &(exp_net, exp_off) in &export_pts {
                                let mut cur_net = exp_net;
                                let mut cur_off = exp_off;
                                for k in (1..=view_cells.len()).rev() {
                                    let parent = ctx_view_terms[k - 1];
                                    let cell = view_cells[k - 1];
                                    let Some((above, bit)) =
                                        source.named_net_above(parent, cell, cur_net, cur_off)?
                                    else {
                                        break;
                                    };
                                    let leaves = if let Some(cached) =
                                        above_cables_memo.get(&(parent, above, bit))
                                    {
                                        cached
                                    } else {
                                        let found = climb_and_resolve_named_net(
                                            &source,
                                            parent,
                                            &[],
                                            above,
                                            bit,
                                        )?
                                        .into_iter()
                                        .filter(|e| e.kind == ComponentKind::Cable)
                                        .map(|e| e.leaf.chain)
                                        .collect::<Vec<_>>();
                                        above_cables_memo
                                            .entry((parent, above, bit))
                                            .or_insert(found)
                                    };
                                    for c_chain in leaves {
                                        if !c_chain.starts_with(&view_cells[k - 1..]) {
                                            ext_cables.insert((parent, k - 1, c_chain.clone()));
                                        }
                                    }
                                    if k == 1 || !source.named_net_has_exit(parent, above, bit)? {
                                        break;
                                    }
                                    cur_net = above;
                                    cur_off = bit;
                                }
                            }
                            for (base_term, base_depth, c_chain) in ext_cables {
                                let base_cells = &view_cells[..base_depth];
                                let base_pfx =
                                    render_from_terms(&ctx_view_terms[..base_depth], base_cells);
                                let c_rel_name = if let Some(cached) =
                                    rel_name_memo.get(&(base_term, c_chain.clone()))
                                {
                                    cached.clone()
                                } else {
                                    let r = wiring::render_chain(&source, base_term, &c_chain);
                                    rel_name_memo.insert((base_term, c_chain.clone()), r.clone());
                                    r
                                };
                                let c_name = join(&base_pfx, &c_rel_name);
                                let mut full_cells =
                                    Vec::with_capacity(base_cells.len() + c_chain.len());
                                full_cells.extend_from_slice(base_cells);
                                full_cells.extend_from_slice(&c_chain);
                                let full_terms = terms_along(&source, model.root, &full_cells);
                                let mode = resolved_bandwidth
                                    .override_for(&full_terms, &full_cells)
                                    .or_else(|| {
                                        solved_mode_by_root_cells
                                            .get(&full_cells)
                                            .map(String::as_str)
                                    })
                                    .or_else(|| {
                                        unoverridden_mode_by_base_cable
                                            .get(&(base_term, c_chain.clone()))
                                            .map(String::as_str)
                                    })
                                    .or_else(|| {
                                        mode_by_base_cable
                                            .get(&(base_term, c_chain.clone()))
                                            .map(String::as_str)
                                    })
                                    .with_context(|| {
                                        format!("missing verified exported cable mode for {c_name}")
                                    })?;
                                expected_mode_entries.push((
                                    PreferenceAssessment {
                                        property: P::PreferredMode,
                                        target: abs_net.clone(),
                                        cable: c_name,
                                        rank: rank_of(mode)?,
                                        sources: placed_sources.clone(),
                                    },
                                    Some(author_prefix.clone()),
                                    tpl.val_id,
                                ));
                            }
                        }
                    }
                }
            }
        }

        expected_mode_entries.sort_by(|left, right| {
            (left.0.property, &left.0.target, &left.0.cable).cmp(&(
                right.0.property,
                &right.0.target,
                &right.0.cable,
            ))
        });
        let mut group_key: Option<(P, String, String)> = None;
        let mut group_entries: Vec<(Option<String>, u32, usize)> = Vec::new();
        for (assess, scope, val_id) in expected_mode_entries {
            let key = (assess.property, assess.target.clone(), assess.cable.clone());
            if group_key.as_ref() != Some(&key) {
                group_key = Some(key);
                group_entries.clear();
            }
            if let Some(&(_, _, idx)) = group_entries
                .iter()
                .find(|(s, v, _)| *s == scope && *v == val_id)
            {
                let existing = &mut expected_mode_assessments[idx];
                ensure!(
                    existing.rank == assess.rank,
                    "overlapping PreferredMode assessments disagree on rank for {} ({})",
                    existing.target,
                    existing.cable
                );
                if assess.sources.iter().any(|s| !existing.sources.contains(s)) {
                    existing.sources.extend(assess.sources);
                    existing.sources.sort();
                    existing.sources.dedup();
                }
            } else {
                let idx = expected_mode_assessments.len();
                group_entries.push((scope, val_id, idx));
                expected_mode_assessments.push(assess);
            }
        }
        let check_prefs = stored.producer.contains_key("preference_assessments")
            || (resolution_val.is_some() && has_mode_objective);
        if check_prefs && (!expected_mode_assessments.is_empty() || !ports_verified_modes) {
            let stored_prefs: Vec<PreferenceAssessment> = stored
                .producer
                .get("preference_assessments")
                .map(|v| serde_json::from_value(v.clone()))
                .transpose()?
                .unwrap_or_default();
            let stored_modes: Vec<_> = stored_prefs
                .into_iter()
                .filter(|p| p.property == P::PreferredMode)
                .collect();
            ensure!(
                stored_modes == expected_mode_assessments,
                "stored PreferredMode preference_assessments differs from realized tg_cable_mode"
            );
        }
    }

    if (!expected_mode_assessments.is_empty() || !ports_verified_modes)
        && !passive_classes
        && !has_stock_modes_fact
    {
        if let Some(saved) = &resolution_val {
            if has_mode_objective {
                let (placed_set_ref, selector_owned);
                let selector = if let Some((_, ref sel)) = indexed_selector_holder {
                    sel
                } else {
                    placed_set_ref = fabric_verilog::constraints::ConstraintSet {
                        obligations: placed_mode_obligations.clone(),
                        ..crate::verilog_constraints::uninvoked()
                    };
                    selector_owned = crate::verilog_constraints::CableModeConstraints::new(
                        &placed_set_ref,
                        objectives,
                    );
                    &selector_owned
                };
                let indexed_selector = selector.index_net_cables(&net_cables);
                let mode_axis = saved
                    .evidence()
                    .objectives
                    .iter()
                    .position(|o| o == "RT_PREFERRED_MODE")
                    .context("missing RT_PREFERRED_MODE objective in resolution")?;
                let expected_mode_ranks: Vec<u64> =
                    expected_mode_assessments.iter().map(|a| a.rank).collect();
                let mut port_dependent_indices = BTreeSet::new();
                if !ports_verified_modes {
                    if let Some(pool_val) = stored.producer.get(crate::build::port_pools::FACT) {
                        let pool_wiring: crate::build::port_pools::PoolWiring =
                            serde_json::from_value(pool_val.clone())?;
                        let mut differing_owners: BTreeSet<TermKey> = BTreeSet::new();
                        for owner_path in pool_wiring.keys() {
                            let Some((owner_term, _, tail)) = resolve_model_chain_cached(
                                model,
                                model.root,
                                owner_path,
                                &mut cell_indices,
                            ) else {
                                continue;
                            };
                            if !tail.is_empty() {
                                continue;
                            }
                            let Some(bound) = bound_of(owner_term)? else {
                                continue;
                            };
                            let has_differing =
                                bound.specification.interfaces.values().any(|iface| {
                                    let fabric_verilog::specification::TerminalBinding::Pool {
                                        allowed,
                                        ..
                                    } = &iface.binding
                                    else {
                                        return false;
                                    };
                                    let mut mode_sets = allowed.iter().filter_map(|tid| {
                                        bound
                                            .specification
                                            .terminals
                                            .iter()
                                            .find(|t| t.id == *tid)
                                            .map(|t| {
                                                t.modes.iter().cloned().collect::<BTreeSet<_>>()
                                            })
                                    });
                                    let Some(first) = mode_sets.next() else {
                                        return false;
                                    };
                                    mode_sets.any(|s| s != first)
                                });
                            if has_differing {
                                differing_owners.insert(owner_term);
                            }
                        }
                        if !differing_owners.is_empty() {
                            let mut closed_touch_cache: HashMap<
                                (TermKey, LocalCell),
                                Option<bool>,
                            > = HashMap::new();
                            for (idx, assessment) in expected_mode_assessments.iter().enumerate() {
                                let c_name = assessment.cable.as_str();
                                if c_name.is_empty() {
                                    continue;
                                }
                                let (scope_term, scope_chain) =
                                    if let Some(resolved) =
                                        resolve_through(model, model.root, c_name, &mut |term| {
                                            Ok(Arc::clone(cell_indices.entry(term).or_insert_with(
                                                || Arc::new(cell_index(model, term)),
                                            )))
                                        })?
                                        .filter(|r| r.tail.is_empty())
                                    {
                                        (
                                            model.root,
                                            resolved
                                                .chain
                                                .into_iter()
                                                .map(|(_, c)| c)
                                                .collect::<Vec<_>>(),
                                        )
                                    } else if let Some((base_term, c_chain, _, _, _, _)) =
                                        mode_check_records.get(c_name)
                                    {
                                        (*base_term, c_chain.clone())
                                    } else {
                                        continue;
                                    };
                                let scope_terms = terms_along(&source, scope_term, &scope_chain);
                                let c_term = *scope_terms.last().context("missing cable term")?;
                                let Some(c_bound) = bound_of(c_term)? else {
                                    continue;
                                };
                                let touches_opt = if scope_chain.len() >= 2
                                    && scope_terms.len() >= 2
                                {
                                    let owner = scope_terms[scope_terms.len() - 2];
                                    let c_cell = *scope_chain.last().unwrap();
                                    if let Some(cached) = closed_touch_cache.get(&(owner, c_cell)) {
                                        *cached
                                    } else {
                                        let res = cable_touches_differing_owner(
                                            &source,
                                            owner,
                                            &[c_cell],
                                            c_bound.specification.terminals.len(),
                                            &differing_owners,
                                            true,
                                        )?;
                                        closed_touch_cache.insert((owner, c_cell), res);
                                        res
                                    }
                                } else {
                                    None
                                };
                                if let Some(touches) = touches_opt {
                                    if touches {
                                        port_dependent_indices.insert(idx);
                                    }
                                    continue;
                                }
                                if cable_touches_differing_owner(
                                    &source,
                                    scope_term,
                                    &scope_chain,
                                    c_bound.specification.terminals.len(),
                                    &differing_owners,
                                    false,
                                )? == Some(true)
                                {
                                    port_dependent_indices.insert(idx);
                                }
                            }
                        }
                    }
                }
                if ports_verified_modes
                    && stored.producer.contains_key(crate::build::port_pools::FACT)
                {
                    let best = saved
                        .canonical_index()
                        .context("persisted resolution records no feasible candidate")?;
                    ensure!(
                        saved.objective_axis_equal(best, mode_axis, &expected_mode_ranks),
                        "resolution candidate {best} objective_ranks differs from derived mode ranks"
                    );
                } else {
                    let mut placed_by_target: HashMap<&str, Vec<&ConstraintObligation>> =
                        HashMap::new();
                    for ob in &placed_mode_obligations {
                        if ob.property == P::PreferredMode {
                            placed_by_target
                                .entry(ob.target.as_str())
                                .or_default()
                                .push(ob);
                        }
                    }
                    let mut panel_ctx: Option<(
                        super::super::path_classes::Classifier<'_, '_>,
                        BTreeMap<TermKey, super::super::routes::CableTypeRow>,
                        BTreeMap<String, usize>,
                    )> = None;
                    let mut cand_expected_by_ports: BTreeMap<
                        &[crate::verilog_constraints::PortChoice],
                        Vec<u64>,
                    > = BTreeMap::new();
                    ensure!(
                        saved.canonical_index().is_some(),
                        "persisted resolution records no feasible candidate"
                    );
                    let mut any_checked = false;
                    for (cand_index, candidate) in saved.evidence().candidates.iter().enumerate() {
                        if candidate.parameters == saved.evidence().selected && candidate.feasible {
                            any_checked = true;
                            let expected_ranks = if candidate.ports
                                == saved.evidence().selected_ports
                                || port_dependent_indices.is_empty()
                            {
                                &expected_mode_ranks
                            } else {
                                if !cand_expected_by_ports.contains_key(candidate.ports.as_slice())
                                {
                                    let mut cand_ranks = expected_mode_ranks.clone();
                                    for &idx in &port_dependent_indices {
                                        let assessment = &expected_mode_assessments[idx];
                                        let c_name = assessment.cable.as_str();
                                        let (_, _, _, _, _, unknown) = mode_check_records
                                            .get(c_name)
                                            .with_context(|| {
                                                format!(
                                                    "missing mode check record for port-dependent cable {c_name}"
                                                )
                                            })?;
                                        let obligation = placed_by_target
                                            .get(assessment.target.as_str())
                                            .and_then(|obs| {
                                                obs.iter().copied().find(|ob| {
                                                    crate::verilog_route_choice::clause_sources([
                                                        *ob,
                                                    ]) == assessment.sources
                                                })
                                            })
                                            .with_context(|| {
                                                format!(
                                                    "missing placed PreferredMode obligation for port-dependent cable {c_name}"
                                                )
                                            })?;
                                        let (c_ty, root_chain, tail) = resolve_model_chain_cached(
                                            model,
                                            model.root,
                                            c_name,
                                            &mut cell_indices,
                                        )
                                        .with_context(|| {
                                            format!(
                                                "port-dependent cable {c_name} missing from model"
                                            )
                                        })?;
                                        ensure!(
                                            tail.is_empty(),
                                            "port-dependent cable {c_name} is not a cell"
                                        );
                                        let root_cells: Vec<_> =
                                            root_chain.into_iter().map(|(_, c)| c).collect();
                                        if panel_ctx.is_none() {
                                            let classifier =
                                                super::super::path_classes::Classifier::new_stored(
                                                    stored,
                                                )?;
                                            let mut cable_types = BTreeMap::new();
                                            for (k, v) in &model.rows {
                                                if k.table == Table::CableTypes {
                                                    cable_types.insert(
                                                        k.term,
                                                        serde_json::from_value(v.clone())?,
                                                    );
                                                }
                                            }
                                            let ranked_targets: BTreeMap<String, usize> =
                                                placed_mode_obligations
                                                    .iter()
                                                    .map(|ob| ob.target.clone())
                                                    .collect::<BTreeSet<_>>()
                                                    .into_iter()
                                                    .enumerate()
                                                    .map(|(i, t)| (t, i))
                                                    .collect();
                                            panel_ctx =
                                                Some((classifier, cable_types, ranked_targets));
                                        }
                                        let (classifier, cable_types, ranked_targets) =
                                            panel_ctx.as_ref().expect("initialized panel_ctx");
                                        let selected_mode = if let Some((
                                            mut link,
                                            link_cables,
                                            cable_step_idx,
                                            a_chain,
                                            b_chain,
                                        )) = super::super::path_classes::closed_link_crossing_cable_with_ends(
                                            &source,
                                            cable_types,
                                            model.root,
                                            &root_cells,
                                            c_ty,
                                        )?
                                        .filter(|(link, _, _, _, _)| {
                                            link.steps.iter().any(|s| !s.cable)
                                        }) {
                                            for (end_pair, end_chain) in
                                                [(&mut link.a, &a_chain), (&mut link.b, &b_chain)]
                                            {
                                                let end_name = wiring::render_chain(
                                                    &source, model.root, end_chain,
                                                );
                                                if let Some(end_bound) = bound_of(end_pair.0)? {
                                                    let cur_tid = &end_bound
                                                        .specification
                                                        .terminals[end_pair.1 as usize]
                                                        .id;
                                                    if let Some(sel) = saved
                                                        .evidence()
                                                        .selected_ports
                                                        .iter()
                                                        .find(|c| {
                                                            c.owner == end_name
                                                                && c.terminal == *cur_tid
                                                        })
                                                    {
                                                        if let Some(cand_c) = candidate
                                                            .ports
                                                            .iter()
                                                            .find(|c| {
                                                                c.owner == sel.owner
                                                                    && c.interface == sel.interface
                                                                    && c.position == sel.position
                                                            })
                                                        {
                                                            let new_pin = end_bound
                                                                .specification
                                                                .terminals
                                                                .iter()
                                                                .position(|t| {
                                                                    t.id == cand_c.terminal
                                                                })
                                                                .with_context(|| {
                                                                    format!(
                                                                        "candidate port terminal {} absent from specification of {}",
                                                                        cand_c.terminal, end_name
                                                                    )
                                                                })?;
                                                            end_pair.1 = new_pin as u32;
                                                        }
                                                    }
                                                }
                                            }
                                            let link_clauses = link_clauses_from_placed(
                                                &source,
                                                model,
                                                &link_cables,
                                                &placed_mode_obligations,
                                                &net_cables,
                                                ranked_targets,
                                            );
                                            let solved = classifier
                                                .passive_path_modes_with_clauses(
                                                    &link,
                                                    true,
                                                    &link_clauses,
                                                    objectives,
                                                )?;
                                            solved[cable_step_idx].0.clone()
                                        } else {
                                            let cands = cable_candidates_for_scope_with_ports(
                                                &source,
                                                &parents,
                                                model.root,
                                                &root_cells,
                                                c_name,
                                                bound_of,
                                                Some((
                                                    &saved.evidence().selected_ports,
                                                    &candidate.ports,
                                                )),
                                            )?
                                            .with_context(|| {
                                                format!(
                                                    "port-dependent cable {c_name} has no mode candidates"
                                                )
                                            })?;
                                            ensure!(
                                                !cands.is_empty(),
                                                "port-dependent cable {c_name} has no compatible modes for candidate {cand_index}"
                                            );
                                            indexed_selector
                                                .select(c_name, &cands, unknown.as_deref())?
                                                .mode
                                        };
                                        cand_ranks[idx] = assess_network_preference(
                                            obligation,
                                            c_name,
                                            &selected_mode,
                                        )?
                                        .rank;
                                    }
                                    cand_expected_by_ports
                                        .insert(candidate.ports.as_slice(), cand_ranks);
                                }
                                &cand_expected_by_ports[candidate.ports.as_slice()]
                            };
                            let _ = candidate
                                .objective_ranks
                                .as_ref()
                                .and_then(|axes| axes.get(mode_axis))
                                .with_context(|| {
                                    format!(
                                        "resolution candidate {cand_index} lacks objective_ranks for mode axis"
                                    )
                                })?;
                            ensure!(
                                saved.objective_axis_equal(
                                    cand_index,
                                    mode_axis,
                                    expected_ranks
                                ),
                                "resolution candidate {cand_index} objective_ranks differs from derived mode ranks"
                            );
                        }
                    }
                    ensure!(
                        any_checked,
                        "persisted resolution records no feasible selected-parameter candidate"
                    );
                }
            }
        }
    }

    Ok(())
}

pub(super) fn link_clauses_from_placed(
    source: &ModelSource<'_>,
    model: &Model,
    link_cables: &[(TermKey, Vec<LocalCell>)],
    placed_mode_obligations: &[ConstraintObligation],
    net_cables: &BTreeMap<String, BTreeSet<String>>,
    ranked_targets: &BTreeMap<String, usize>,
) -> Vec<super::super::passive_requirements::path_modes::PassiveNetClause> {
    use super::super::passive_requirements::path_modes::{
        PassiveClauseProperty, PassiveClauseValue, PassiveNetClause,
    };
    let step_names: Vec<String> = link_cables
        .iter()
        .map(|(sc, ch)| {
            let rel = wiring::render_chain(source, *sc, ch);
            if *sc == model.root {
                rel
            } else {
                join(&model_first_path(model, *sc), &rel)
            }
        })
        .collect();
    let mut link_clauses = Vec::new();
    for ob in placed_mode_obligations {
        let prop = PassiveClauseProperty::from_constraint(ob.property);
        if prop == PassiveClauseProperty::Other {
            continue;
        }
        let Some(cabs) = net_cables.get(&ob.target) else {
            continue;
        };
        let indices: Vec<usize> = step_names
            .iter()
            .enumerate()
            .filter_map(|(i, n)| cabs.contains(n).then_some(i))
            .collect();
        if !indices.is_empty() {
            link_clauses.push(PassiveNetClause {
                target_rank: ranked_targets[&ob.target],
                property: prop,
                value: PassiveClauseValue::from_constraint(ob.property, &ob.value),
                cable_indices: indices,
            });
        }
    }
    link_clauses
}

pub(crate) fn cable_touches_differing_owner(
    source: &ModelSource<'_>,
    scope_term: TermKey,
    cable_chain: &[LocalCell],
    n_pins: usize,
    differing_owners: &BTreeSet<TermKey>,
    require_closed: bool,
) -> Result<Option<bool>> {
    for pin_idx in 0..n_pins {
        let lpin = LocalPin(pin_idx as u32);
        if require_closed && !wiring::terminal_net_closes_in(source, scope_term, cable_chain, lpin)?
        {
            return Ok(None);
        }
        let pin = Pinned {
            chain: cable_chain.to_vec(),
            pin: lpin,
        };
        if let Some(ends) = wiring::net_ends(source, scope_term, &pin)? {
            for end in ends {
                if end.kind == ComponentKind::Cable {
                    continue;
                }
                if end.kind == ComponentKind::Panel {
                    let Some(pty) = terms_along(source, scope_term, &end.leaf.chain)
                        .last()
                        .copied()
                    else {
                        continue;
                    };
                    let Some(across) = source.panel_across(pty, end.leaf.pin)? else {
                        continue;
                    };
                    let next_pin = Pinned {
                        chain: end.leaf.chain.clone(),
                        pin: across,
                    };
                    match wiring::lane_path_from(source, scope_term, &next_pin)? {
                        None => {
                            if require_closed {
                                return Ok(None);
                            }
                        }
                        Some(lane) => {
                            if terms_along(source, scope_term, &lane.end.chain)
                                .last()
                                .is_some_and(|t| differing_owners.contains(t))
                            {
                                return Ok(Some(true));
                            }
                        }
                    }
                } else if terms_along(source, scope_term, &end.leaf.chain)
                    .last()
                    .is_some_and(|t| differing_owners.contains(t))
                {
                    return Ok(Some(true));
                }
            }
        }
    }
    Ok(Some(false))
}
