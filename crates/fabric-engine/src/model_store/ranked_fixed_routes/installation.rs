//! Reconstruct installed route operands from the normalized wiring and bound hardware.
use super::*;
use crate::build::fixed_routes_terms::StoredRoutes;
use crate::model_store::ModelResolver;
use fabric_model::face_geometry::PortFace;

/// The bindings and physical cables named by a fixed-route installation. Resolve
/// the same normalized placement paths for live and detached report checking.
pub(super) fn operands(
    model: &Model,
    bindings: &TermBindings,
    stored: &StoredRoutes,
    constraints: &ConstraintSet,
    faces: &[(String, PortFace)],
) -> Result<(
    BoundComponents,
    Vec<Vec<LocalCell>>,
    Vec<(String, PortFace)>,
)> {
    let mut resolver = ModelResolver::new(model);
    let mut components = BoundComponents::new();
    route_context(model, bindings, &mut resolver, &mut components)?;
    let mut cables = BTreeMap::<String, Vec<LocalCell>>::new();
    let source = ModelSource::new(model, model);
    for clause in constraints
        .obligations
        .iter()
        .filter(|obligation| fixed::relevant(obligation.property))
    {
        let pin = if clause.property == ConstraintProperty::ConnectorPositionMm {
            Some(
                stored
                    .pins
                    .pins
                    .get(&clause.target)
                    .context("ranked fixed route connector pin lacks a saved binding")?,
            )
        } else {
            None
        };
        let owner = pin.map_or_else(|| clause.target.clone(), |pin| pin.owner.canonical());
        let placement = resolver.resolve_instance(&owner)?;
        let bound = bound(model, bindings, placement.term)?;
        let cable = bound.specification.kind == ComponentKind::Cable;
        components.insert(owner.clone(), Arc::new(bound));
        let chain = placement.chain.iter().map(|(_, cell)| *cell).collect();
        if cable {
            cables.insert(owner, chain);
        } else if let Some(pin) = pin {
            let terminal = fixed_routes_terms::pin_of(&source, placement.term, &pin.terminal)?
                .context("ranked fixed route pin has no normalized terminal")?;
            let path = lane_path(
                &source,
                &Pinned {
                    chain,
                    pin: terminal,
                },
            )?
            .context("ranked fixed route pin has no physical cable path")?;
            let Some(Step::Segment { cable, .. }) = path.steps.first() else {
                anyhow::bail!("ranked fixed route pin has no first physical cable");
            };
            cables.insert(render_chain(&source, model.root, cable), cable.clone());
        }
    }
    let connected =
        fixed_routes_terms::include_ranked_face_cables(&source, faces, &mut cables, |owner| {
            let placement = resolver.resolve_instance(owner)?;
            Ok((
                placement.term,
                placement.chain.into_iter().map(|(_, cell)| cell).collect(),
            ))
        })?;
    Ok((components, cables.into_values().collect(), connected))
}

fn route_context(
    model: &fabric_model::normalized::Model,
    bindings: &TermBindings,
    resolver: &mut ModelResolver<'_>,
    components: &mut BoundComponents,
) -> Result<()> {
    for (&term, id) in &bindings.terms {
        let specification = bindings
            .bindings
            .get(id)
            .and_then(|bound| bound["specification_id"].as_str())
            .and_then(|id| bindings.specifications.get(id))
            .context("ranked route operand has an incomplete normalized binding")?;
        if specification["physical_context"].is_null() {
            continue;
        }
        let count = *model
            .placement_counts
            .get(&term)
            .context("missing physical context placement count")?;
        if count == 0 {
            continue;
        }
        ensure!(
            count == 1,
            "ranked route physical context has multiple placements"
        );
        let path = model
            .family_path_at(term, 0)?
            .context("ranked route physical context has no owner")?;
        let component = bound(model, bindings, term)?;
        if let Some(context) = &component.specification.physical_context {
            for rack in context
                .trunk_overrides
                .iter()
                .flat_map(|trunk| &trunk.racks)
            {
                let target = format!("{path}/{rack}");
                let term = resolver.resolve_instance(&target)?.term;
                components.insert(target, Arc::new(bound(model, bindings, term)?));
            }
        }
        components.insert(path, Arc::new(component));
    }
    Ok(())
}

pub(in crate::model_store) fn bound(
    model: &Model,
    bindings: &TermBindings,
    term: TermKey,
) -> Result<BoundSpecification> {
    let base = model
        .terms
        .get(&term)
        .context("missing route operand definition")?
        .variant_of
        .unwrap_or(term);
    let id = bindings
        .terms
        .get(&base)
        .context("ranked route operand has no normalized binding")?;
    crate::verilog_persistence::bound_from_tables(&bindings.specifications, &bindings.bindings, id)
}

pub(super) fn positioned(
    model: &Model,
    stored: &StoredRoutes,
    constraints: &ConstraintSet,
    components: &BoundComponents,
    routes: crate::build::routes::Routes,
) -> Result<(FabricDef, HashMap<ConnectorId, BTreeSet<String>>)> {
    let mut physical: FabricDef = serde_json::from_value(stored.inputs.clone())?;
    ensure!(
        physical.cable_route_assignments == stored.assignments,
        "persisted chosen routes differ from their physical inputs"
    );
    physical.connectors = routes.connectors;
    physical.cable_assemblies = routes.cable_assemblies;
    StoredPositions::new(model)?
        .context("ranked fixed route search has no positioned input")?
        .apply_to(&mut physical.connectors);
    let positioned_by =
        fixed::validate_persisted_positions(&stored.pins, components, constraints, &physical)?;
    Ok((physical, positioned_by))
}

pub(super) fn verify_inputs(
    model: &Model,
    stored: &StoredRoutes,
    physical: &FabricDef,
) -> Result<FabricDef> {
    let routed = fixed_routes_terms::reduced_inputs(physical);
    ensure!(
            serde_json::to_value(&routed)? == stored.inputs,
            "persisted route connector stock differs from its bound cable or normalized physical inputs"
        );
    ensure!(
        fixed_routes_terms::recheck(model)? == stored.findings,
        "persisted fixed route findings differ from the physical assessment"
    );
    Ok(routed)
}

pub(super) fn positions_only(routes: &StoredRoutes) -> bool {
    !(routes.positions.is_empty()
        || !routes.assignments.is_empty()
        || !routes.findings.routes.is_empty()
        || !routes.findings.selections.is_empty()
        || routes.splits != 0
        || routes.pins.pins.values().any(|pin| pin.hdl_index.is_some()))
}

pub(super) fn direct_positioned_wiring(model: &Model, routes: &StoredRoutes) -> bool {
    !(model
        .root_facts
        .contains_key(fixed_routes_terms::assignment_classes::FACT)
        || model
            .root_facts
            .contains_key(fixed_routes_terms::pin_classes::FACT)
        || !crate::build::scoped::net_bindings::uniform_wiring(model)
        || !model.placement_overrides.is_empty()
        || model.rows.iter().any(|(key, row)| {
            matches!(key.table, Table::Panels | Table::PassiveMaps)
                || (key.table == Table::CableTypes
                    && (!row["harness"].is_null() || !row["binary_map"].is_null()))
        })
        || routes.positions.iter().any(|position| {
            position.term != model.root.0
                || position.placements != 1
                || !position.chain.is_empty()
                || !position.ranges.is_empty()
        }))
}

pub(super) fn hold_position_set(
    routes: &StoredRoutes,
    positions: &HashMap<ConnectorId, BTreeSet<String>>,
) -> Result<()> {
    let recorded: HashSet<_> = routes
        .positions
        .iter()
        .map(|row| ConnectorId::parse(&row.connector))
        .collect();
    ensure!(
        recorded.len() == routes.positions.len()
            && recorded.len() == positions.len()
            && recorded.iter().all(|id| positions.contains_key(id)),
        "saved connector positions do not cover the exact physical connectors"
    );
    Ok(())
}

/// Replay the selected named installation using only its checked wiring, bound
/// stock, authored world coordinates and the original ordered route constraints.
pub(in crate::model_store) fn verify_named_installation(
    stored: &crate::model_store::StoredModel,
) -> Result<bool> {
    let model = &stored.model;
    let Some(routes) = fixed_routes_terms::stored_findings(model)? else {
        return Ok(false);
    };
    let Some(capture) = Capture::read(stored)? else {
        return Ok(false);
    };
    let position_only = routes.assignments.is_empty();
    let constraints = if position_only {
        if !positions_only(&routes) || !direct_positioned_wiring(model, &routes) {
            return Ok(false);
        }
        capture.root_connector_position_constraints()
    } else {
        capture.root_fixed_route_constraints()
    };
    let Some(constraints) = constraints else {
        return Ok(false);
    };
    let (components, chains, _) = operands(model, &stored.bindings, &routes, constraints, &[])?;
    let wiring = expand_cable_routes(model, model, &chains)?;
    let (physical, positions) = positioned(model, &routes, constraints, &components, wiring)?;
    verify_inputs(model, &routes, &physical)?;
    if position_only {
        hold_position_set(&routes, &positions)?;
        return Ok(true);
    }
    let decision = stored
        .producer
        .get("resolution")
        .context("installed route has no selection evidence")?;
    let saved = resolution_ranks::read(&serde_json::to_string(decision)?)?;
    choice::validate_saved_routes(
        saved.evidence(),
        constraints,
        saved.canonical_optimum(),
        &physical,
    )?;
    use crate::build::fixed_routes_terms::{assignment_classes, pin_classes};
    if routes.splits != 0
        || model.root_facts.contains_key(pin_classes::FACT)
        || !assignment_classes::exact_named_root_classes(model, &routes.assignments, |path| {
            model
                .chain_of_path(path)
                .context("fixed route has no cable placement")
        })?
        || !crate::build::scoped::net_bindings::uniform_wiring(model)
    {
        return Ok(false);
    }
    verify_route_stock_search(stored, &capture, constraints, &saved, physical)
}

/// A complete Cartesian search has one route-major, stock-minor candidate for
/// every authored combination. The physics checker evaluates these same picks.
fn verify_route_stock_search(
    stored: &crate::model_store::StoredModel,
    capture: &Capture,
    constraints: &ConstraintSet,
    saved: &resolution_ranks::SavedResolution,
    physical: FabricDef,
) -> Result<bool> {
    use super::fixed_route_stock::{bound_alternatives, replay_candidates};
    use crate::build::{fixed_routes_terms::stock, passive_requirements::stock_modes::References};
    use crate::verilog_link_requests as requests;
    let resolution = saved.evidence();
    if resolution.objectives.len() != 2
        || !requests::ranks_stock_with_route(&resolution.objectives)
        || resolution.candidates.iter().any(|c| {
            c.parameters != resolution.selected || !c.ports.is_empty() || !c.placements.is_empty()
        })
    {
        return Ok(false);
    }
    let shared_axis = saved.shared_stock_axis();
    let (slots, alternatives) = if shared_axis.is_some() {
        if !capture.only_installed_stock_preferences() || stored.producer.contains_key(stock::FACT)
        {
            return Ok(false);
        }
        use crate::build::scoped::net_bindings::installed_stock::ranked;
        ensure!(
            ranked::saved_ranks(stored)?.as_ref() == saved.stock_ranks(),
            "installed stock ranks differ from the physical wires"
        );
        (Vec::new(), BTreeMap::new())
    } else {
        if capture.pinned_stock_constraints().is_none() {
            return Ok(false);
        }
        let Some(slots) = stock::paired_slots(constraints)? else {
            return Ok(false);
        };
        let Some(refs) = stored.producer.get(stock::FACT) else {
            return Ok(false);
        };
        let references = serde_json::from_value::<References>(refs.clone())?.by_request(&slots)?;
        ensure!(
            references.len() == slots.len()
                && slots.iter().all(|s| references
                    .get(&s.target)
                    .is_some_and(|v| v.keys().eq(s.allowed.iter()))),
            "stock alternatives differ from authored choices"
        );
        let alternatives = bound_alternatives(&stored.bindings, &slots, &references)?;
        (slots, alternatives)
    };
    let model = &stored.model;
    let mut resolver = ModelResolver::new(model);
    let mut selected = Vec::with_capacity(slots.len());
    for slot in &slots {
        let at = resolver.resolve_instance(&slot.target)?;
        let &(parent, ordinal) = at
            .chain
            .last()
            .context("stock request has no placing cell")?;
        let cell = model
            .cells_of(parent)
            .get(ordinal.index())
            .context("stock request has no cell")?;
        let fact = stored
            .graph
            .term_fact(i64::from(parent.0), crate::model_store::LINK_REQUESTS_FACT)
            .context("stock search has no placing-term realization")?;
        let declarations = requests::decode_term_fact(fact)?;
        let actual = declarations
            .realizations
            .iter()
            .find(|r| r.request == cell.name)
            .context("stock search has no realized request at its placement")?;
        ensure!(
            cell.specification.as_deref() == Some(actual.stock.as_str())
                && actual.sources == slot.sources()
                && slot.allowed.contains(&actual.stock),
            "installed stock or request provenance differs from the authored choice"
        );
        for option in alternatives[&slot.target].values() {
            requests::compatible_stock(&actual.request_specification, &option.specification)?;
        }
        selected.push(actual.stock.clone());
    }
    let selected_picks: Vec<_> = selected.iter().map(String::as_str).collect();
    let mut preferences = requests::stock_preferences(&slots, &selected_picks)?;
    crate::build::passive_requirements::sort_assessments(&mut preferences);
    ensure!(
        stored.producer.get("preference_assessments")
            == shared_axis
                .is_none()
                .then(|| serde_json::to_value(preferences))
                .transpose()?
                .as_ref(),
        "stock preference assessment differs from the authored order"
    );
    let (_, route_count) = choice::saved_candidate(constraints, 0)?;
    let stocks = requests::candidate_count(&slots)?;
    let count = stocks
        .checked_mul(route_count)
        .context("route and stock candidate count overflow")?;
    ensure!(
        resolution.candidates.len() == count,
        "installation search omits authored candidates"
    );
    let optimum = saved
        .canonical_index()
        .context("installation has no feasible candidate")?;
    for (route_ordinal, group) in resolution.candidates.chunks_exact(stocks).enumerate() {
        let (route, _) = choice::saved_candidate(constraints, route_ordinal)?;
        for (stock_ordinal, candidate) in group.iter().enumerate() {
            let index = route_ordinal * stocks + stock_ordinal;
            ensure!(
                candidate.routes == route.choices,
                "route candidate {index} differs from the authored order"
            );
            let picks = requests::stock_picks(&slots, stock_ordinal)?;
            if index == optimum {
                ensure!(
                    picks == selected_picks,
                    "installed stock differs from the canonical winner"
                );
            }
            if candidate.feasible {
                ensure!(
                    candidate.constraint_failure.is_none()
                        && candidate
                            .objective_ranks
                            .as_ref()
                            .is_some_and(|r| r.len() == resolution.objectives.len()),
                    "invalid feasible candidate {index}"
                );
                let mut preferences = requests::stock_preferences(&slots, &picks)?;
                crate::build::passive_requirements::sort_assessments(&mut preferences);
                for (axis, name) in resolution.objectives.iter().enumerate() {
                    if Some(axis) == shared_axis {
                        continue;
                    }
                    let ranks: Vec<_> = if name == "RT_PREFERRED_ROUTE" {
                        route.assessments.iter().map(|p| p.rank).collect()
                    } else {
                        preferences.iter().map(|p| p.rank).collect()
                    };
                    ensure!(
                        saved.objective_axis_equal(index, axis, &ranks),
                        "candidate {index} ranks differ from authored preferences"
                    );
                }
            } else {
                ensure!(
                    candidate.objective_ranks.is_none(),
                    "rejected candidate {index} has ranks"
                );
            }
        }
    }
    replay_candidates(
        stored,
        constraints,
        saved,
        &slots,
        &selected,
        &alternatives,
        physical,
        &mut Default::default(),
    )?;
    Ok(true)
}

pub(super) fn optional_binding(
    model: &Model,
    bindings: &TermBindings,
    term: TermKey,
) -> Result<Option<Arc<BoundSpecification>>> {
    let base = model
        .terms
        .get(&term)
        .context("missing rack component definition")?
        .variant_of
        .unwrap_or(term);
    bindings
        .terms
        .contains_key(&base)
        .then(|| bound(model, bindings, term).map(Arc::new))
        .transpose()
}

pub(in crate::model_store) fn rack_geometry(
    sources: &[crate::model_store::SourceArtifact],
    constraints: &ConstraintSet,
    model: &Model,
    bindings: &TermBindings,
    ports: Option<&[PortChoice]>,
) -> Result<Option<rack_choice::RouteRackGeometry>> {
    use fabric_verilog::constraint_diagnostics::{ConstraintDocument, ConstraintSourceReference};

    let mut resolver = ModelResolver::new(model);
    let resolve = |target: &str| Ok(resolver.resolve_instance(target)?.chain);
    let binding = |term| optional_binding(model, bindings, term);
    let declaration = |chain: &[(TermKey, LocalCell)]| {
        let Some(&(parent, cell)) = chain.last() else {
            return Ok(None);
        };
        let source = &model
            .cells_of(parent)
            .get(cell.0 as usize)
            .context("saved rack declaration has no placing cell")?
            .source;
        Ok(
            crate::build::origins::stored_cell_origin(source, sources)?.and_then(
                |(document, span)| {
                    span.filter(|span| span.start_line > 0)
                        .map(|span| ConstraintSourceReference {
                            document: ConstraintDocument {
                                path: document.path,
                                sha256: Some(document.sha256),
                            },
                            line: Some(span.start_line),
                        })
                },
            ),
        )
    };
    match ports {
        Some(ports) => rack_choice::route_rack_geometry(
            constraints,
            model,
            resolve,
            binding,
            declaration,
            ports,
        ),
        None => {
            rack_choice::rack_placement_geometry(constraints, model, resolve, binding, declaration)
        }
    }
}

pub(super) fn verify_connector_port_faces(
    model: &Model,
    bindings: &TermBindings,
    physical: &FabricDef,
    geometry: &FabricDef,
) -> Result<()> {
    let mut resolver = ModelResolver::new(model);
    let mut cache: HashMap<String, BoundSpecification> = HashMap::new();
    for connector in &physical.connectors {
        let Some(port) = connector.bind_port.as_deref() else {
            continue;
        };
        let Some((owner, terminal)) = port.rsplit_once('/') else {
            continue;
        };
        let bound = match cache.get(owner) {
            Some(bound) => bound,
            None => {
                let instance = resolver.resolve_instance(owner)?;
                let loaded = bound(model, bindings, instance.term)?;
                cache.entry(owner.to_owned()).or_insert(loaded)
            }
        };
        let unescaped = fabric_verilog::identity::unescape(terminal)?;
        if let Some((_, expected)) = bound
            .specification
            .port_faces_nm()
            .map_err(anyhow::Error::msg)?
            .into_iter()
            .find(|(id, _)| id == &unescaped)
        {
            ensure!(
                geometry.port_faces.get(port) == Some(&expected),
                "ranked rack route moving port {port} geometry differs from its bound face"
            );
        }
    }
    Ok(())
}

pub(super) fn collect_selected_port_connectors(
    model: &Model,
    bindings: &TermBindings,
    selected_ports: &[PortChoice],
    physical: &FabricDef,
    geometry: &FabricDef,
) -> Result<(Vec<(usize, usize)>, BTreeSet<String>, BTreeSet<String>)> {
    let mut resolver = ModelResolver::new(model);
    let mut slot_connectors = Vec::with_capacity(selected_ports.len());
    let mut authored_face_ports = BTreeSet::new();
    let mut bound_faces = BTreeSet::new();
    if selected_ports.is_empty() {
        return Ok((slot_connectors, authored_face_ports, bound_faces));
    }
    let index = fabric_model::cable_reach::CableReachIndex::build(geometry)?;
    let mut seen_owners = BTreeSet::new();
    for (slot_idx, choice) in selected_ports.iter().enumerate() {
        let name = format!(
            "{}/{}",
            choice.owner,
            fabric_verilog::identity::escape(&choice.terminal)
        );
        let mut ends = physical
            .connectors
            .iter()
            .enumerate()
            .filter(|(_, end)| end.bind_port.as_deref() == Some(name.as_str()));
        let Some((conn_idx, _)) = ends.next() else {
            continue;
        };
        ensure!(
            ends.next().is_none(),
            "ranked pool slot corresponds to several cable ends"
        );
        if seen_owners.insert(choice.owner.clone()) {
            let instance = resolver.resolve_instance(&choice.owner)?;
            let component = bound(model, bindings, instance.term)?;
            let has_rack_face = geometry
                .device_rack_placements
                .get(&choice.owner)
                .map(|placement| -> Result<bool> {
                    if geometry
                        .rack_face_geometry
                        .contains_key(&placement.rack_path)
                    {
                        return Ok(true);
                    }
                    let rack = resolver.resolve_instance(&placement.rack_path)?;
                    let rack_bound = bound(model, bindings, rack.term)?;
                    if rack_bound
                        .specification
                        .rack_u_frame_nm()
                        .map_err(anyhow::Error::msg)?
                        .is_none()
                    {
                        return Ok(false);
                    }
                    let row_path = geometry
                        .racks
                        .iter()
                        .find(|r| r.id == placement.rack_path)
                        .and_then(|r| r.row.as_deref());
                    if let Some(row_path) = row_path {
                        let row = resolver.resolve_instance(row_path)?;
                        let row_bound = bound(model, bindings, row.term)?;
                        return Ok(row_bound.specification.rack_facing.is_some());
                    }
                    for &(term, _) in rack.chain.iter().rev() {
                        let base = model
                            .terms
                            .get(&term)
                            .context("missing rack ancestor definition")?
                            .variant_of
                            .unwrap_or(term);
                        if !bindings.terms.contains_key(&base) {
                            continue;
                        }
                        let part = bound(model, bindings, term)?;
                        if part.specification.kind == ComponentKind::Row {
                            return Ok(part.specification.rack_facing.is_some());
                        }
                    }
                    Ok(false)
                })
                .transpose()?
                .unwrap_or(false);
            for (id, face) in component
                .specification
                .port_faces_nm()
                .map_err(anyhow::Error::msg)?
            {
                let port_name =
                    format!("{}/{}", choice.owner, fabric_verilog::identity::escape(&id));
                if has_rack_face || geometry.port_faces.contains_key(&port_name) {
                    authored_face_ports.insert(port_name.clone());
                }
                if geometry.port_faces.get(&port_name) == Some(&face)
                    && matches!(
                        index.port_end(&port_name),
                        Some(fabric_model::cable_reach::ReachEnd::Derived { .. })
                    )
                {
                    bound_faces.insert(port_name);
                }
            }
        }
        slot_connectors.push((slot_idx, conn_idx));
    }
    Ok((slot_connectors, authored_face_ports, bound_faces))
}

pub(super) fn cable_geometry(
    model: &Model,
    capture: &Capture,
    routes: &crate::build::routes::Routes,
) -> Result<(
    FabricDef,
    Vec<fabric_verilog::constraints::ConstraintObligation>,
)> {
    let mut resolver = ModelResolver::new(model);
    let owners = fixed_routes_terms::cable_end_targets(routes);
    let chains = owners
        .into_iter()
        .map(|path| {
            let mut context = 0;
            resolver
                .resolve(path)?
                .chain
                .into_iter()
                .map(|(parent, cell)| {
                    let row = model
                        .cells_of(parent)
                        .get(cell.index())
                        .context("saved cable geometry owner has no placing cell")?;
                    let child = row.child;
                    context = model
                        .child_context(parent, context, cell.0, child)
                        .unwrap_or(0);
                    let term = model.variant_in_context(child, context).unwrap_or(child);
                    Ok(crate::scoped_records::ChainLink {
                        local: row.name.clone(),
                        index: cell.0,
                        term,
                        context,
                    })
                })
                .collect::<Result<Vec<_>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    let clauses = fixed_routes_terms::saved_geometry_clauses(model, capture, &chains)?;
    let geometry = crate::scoped_records::ScopedRecords::named_cable_geometry(model, &chains)?;
    Ok((geometry, clauses))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn route_inputs(
    model: &Model,
    bindings: &TermBindings,
    constraints: &ConstraintSet,
    authored: &Capture,
    rack_geometry: Option<&rack_choice::RouteRackGeometry>,
    root_report: bool,
    positioned_stock: bool,
    strict_faces: bool,
) -> Result<(FabricDef, Option<RankedReach>, bool)> {
    let stored = fixed_routes_terms::stored_findings(model)?
        .context("ranked fixed route search has no realized assignments")?;
    let faces = rack_geometry
        .as_ref()
        .map_or(&[][..], |rack| rack.moving_faces());
    let (components, chains, connected_faces) =
        operands(model, bindings, &stored, constraints, faces)?;
    let routes = expand_cable_routes(model, model, &chains)?;
    let geometry = if faces.is_empty() {
        None
    } else {
        Some(cable_geometry(model, authored, &routes)?)
    };
    let (physical, positioned_by) = positioned(model, &stored, constraints, &components, routes)?;
    let routed = verify_inputs(model, &stored, &physical)?;
    let reach = if let Some((geometry, clauses)) = geometry {
        let constraints =
            fixed_routes_terms::with_geometry_clauses(constraints, clauses)?.into_owned();
        if !connected_faces.is_empty() {
            if strict_faces {
                fixed_routes_terms::prove_ranked_route_faces(
                    &physical,
                    Some(&geometry),
                    &connected_faces,
                    &constraints,
                )?;
            } else {
                let connector_faces: Vec<_> = connected_faces
                    .iter()
                    .filter(|(face, _)| {
                        physical
                            .connectors
                            .iter()
                            .any(|c| c.bind_port.as_deref() == Some(face.as_str()))
                    })
                    .cloned()
                    .collect();
                fixed_routes_terms::verify_ranked_face_geometry(
                    Some(&geometry),
                    &connector_faces,
                    &constraints,
                )?;
            }
        }
        verify_connector_port_faces(model, bindings, &physical, &geometry)?;
        fixed::straight_line_reach(&constraints, &physical, &positioned_by, &geometry)?;
        Some(RankedReach {
            cables: physical,
            geometry,
            positioned_by,
            constraints,
        })
    } else if positioned_stock {
        ensure!(
            physical.cable_assemblies.is_empty() && physical.cable_route_assignments.is_empty(),
            "stock search requires directly positioned cable ends"
        );
        Some(RankedReach {
            cables: physical,
            geometry: FabricDef::new("positioned cable stock"),
            positioned_by,
            constraints: constraints.clone(),
        })
    } else {
        None
    };
    let root_report = root_report
        && stored.splits == 0
        && !model
            .root_facts
            .contains_key(fixed_routes_terms::pin_classes::FACT)
        && fixed_routes_terms::assignment_classes::exact_named_root_classes(
            model,
            &stored.assignments,
            |path| {
                model
                    .chain_of_path(path)
                    .context("ranked route has no cable placement")
            },
        )?;
    Ok((routed, reach, root_report))
}

/// Qualify the named rack and port search against the installed cable ends,
/// every available port face, and all candidate rack starts.
pub(in crate::model_store) fn verify_rack_ports(
    stored: &crate::model_store::StoredModel,
) -> Result<Option<crate::model_store::ReportProofs>> {
    use crate::build::port_pools;
    use crate::model_store::{ranked_ports, RejectionProofs, ReportProofs};
    let Some(value) = stored.producer.get("resolution") else {
        return Ok(None);
    };
    if !value["objectives"]
        .as_array()
        .is_some_and(|axes| axes.iter().any(|axis| axis == "RT_PREFERRED_RACK_U"))
    {
        return Ok(None);
    }
    let saved = resolution_ranks::read(&serde_json::to_string(value)?)?;
    let evidence = saved.evidence();
    if !port_pools::port_rack_objectives(&evidence.objectives) {
        return Ok(None);
    }
    let capture =
        Capture::read(stored)?.context("ranked port search has no captured source constraints")?;
    let constraints = capture.root_constraints();
    if !port_pools::port_rack_constraints(constraints, capture.has_non_port_scoped())
        || !crate::build::scoped::net_bindings::uniform_wiring(&stored.model)
        || stored.optical_budgets()?.constraints != fabric_model::optical::ConstraintMode::Strict
        || !evidence.selected.is_empty()
        || evidence
            .candidates
            .iter()
            .any(|c| !c.parameters.is_empty() || !c.routes.is_empty())
        || stored.producer.contains_key("isolation_constraints")
    {
        return Ok(None);
    }
    let model = &stored.model;
    let bindings = &stored.bindings;
    let Some(rack) = rack_geometry(
        &stored.sources,
        constraints,
        model,
        bindings,
        Some(&evidence.selected_ports),
    )?
    else {
        return Ok(None);
    };
    let (_, reach, fixed_routes) = route_inputs(
        model,
        bindings,
        constraints,
        &capture,
        Some(&rack),
        true,
        false,
        false,
    )?;
    let Some(reach) = reach else { return Ok(None) };
    rack_choice::validate_saved_starts(evidence, constraints, saved.canonical_optimum(), |path| {
        Ok(reach
            .geometry
            .device_rack_placements
            .get(path)
            .map(|row| u64::from(row.start_u)))
    })?;
    let replay =
        RackPortReplay::with_reach(model, bindings, &evidence.selected_ports, rack, reach, true)?;
    let wiring = serde_json::from_value(
        stored
            .producer
            .get(port_pools::FACT)
            .context("ranked port search has no saved slot wiring")?
            .clone(),
    )?;
    let (rack_port_faces, _) = ranked_ports::verify_wiring(
        stored,
        wiring,
        &saved,
        constraints,
        Some(replay),
        &mut RejectionProofs::default(),
        |_| Ok(None),
        |_| anyhow::bail!("rack and port search unexpectedly ranked cable modes"),
    )?;
    Ok(Some(ReportProofs {
        fixed_routes,
        rack_port_faces,
    }))
}
