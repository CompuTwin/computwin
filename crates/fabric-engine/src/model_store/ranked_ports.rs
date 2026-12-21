//! Check the candidate pool, physical mates and selected terminal from normalized wiring.
use super::*;
use crate::build::{internal::LocalNet, port_pools};
use fabric_verilog::constraints::ConstraintSet;

type CableTargets = BTreeMap<String, BTreeSet<String>>;
type CablesOnNet<'a> = dyn FnMut(Resolved, LocalNet, u64) -> Result<BTreeSet<String>> + 'a;

#[allow(clippy::too_many_arguments)]
pub(super) fn verify_wiring(
    stored: &StoredModel,
    wiring: port_pools::PoolWiring,
    saved_resolution: &resolution_ranks::SavedResolution,
    constraints: &ConstraintSet,
    mut rack_replay: Option<ranked_fixed_routes::RackPortReplay>,
    proofs: &mut RejectionProofs,
    mode_targets: impl FnOnce(&mut CablesOnNet<'_>) -> Result<Option<CableTargets>>,
    check_modes: impl FnOnce(&port_pools::CableChoices) -> Result<()>,
) -> Result<(bool, bool)> {
    let model = &stored.model;
    let root = model.root;
    let mut resolver = ModelResolver::new(model);
    let base_of = |term| -> Result<TermKey> {
        Ok(model
            .terms
            .get(&term)
            .context("absent pool term")?
            .variant_of
            .unwrap_or(term))
    };
    let local_nets = |term| match model.rows.get(&RowKey {
        term,
        table: Table::Nets,
        key: String::new(),
    }) {
        Some(row) => crate::build::routes::decode_nets(row),
        None => {
            ensure!(
                !stored.bindings.terms.contains_key(&base_of(term)?),
                "ranked port component lacks its normalized nets"
            );
            Ok(Default::default())
        }
    };
    let bound_at = |term| ranked_fixed_routes::installation::bound(model, &stored.bindings, term);
    let mut scope_pins = BTreeMap::new();
    let mut owners = BTreeMap::new();
    let mut components = crate::verilog::BoundComponents::new();
    let mut placed_terms = BTreeMap::<TermKey, u128>::new();
    for owner in wiring.keys() {
        let found = resolver.resolve_instance(owner)?;
        let (&(parent, cell), ancestors) = found
            .chain
            .split_last()
            .context("ranked port owner has no placement")?;
        ensure!(
            model.cells_of(found.term).is_empty(),
            "ranked port owner is not a leaf"
        );
        let base = base_of(found.term)?;
        *placed_terms.entry(base).or_default() += 1;
        let bound = bound_at(base)?;
        use fabric_verilog::specification::ComponentKind;
        let (scope, declaring, wrapper) = match bound.specification.kind {
            ComponentKind::NicController => {
                let mut depth = found.chain.len();
                loop {
                    depth = depth
                        .checked_sub(1)
                        .context("ranked NIC has no fixed wrapper export")?;
                    let (step_parent, _) = found.chain[depth];
                    match local_nets(step_parent)?.0 {
                        None => continue,
                        Some(ComponentKind::Computer) => break,
                        Some(_) => bail!("ranked port export is not a computer boundary"),
                    }
                }
                let (computer_term, _) = found.chain[depth];
                let (&(declaring, outer), scope) = found.chain[..depth]
                    .split_last()
                    .context("ranked NIC has no fixed wrapper export")?;
                let pins = local_nets(parent)?.1;
                let exports = local_nets(computer_term)?.2;
                let wrapper_chain: Vec<_> = found.chain[depth..].iter().map(|&(_, c)| c).collect();
                (
                    scope,
                    declaring,
                    Some((outer, wrapper_chain, pins, exports)),
                )
            }
            ComponentKind::Computer | ComponentKind::Switch => (ancestors, parent, None),
            _ => bail!("ranked port owner has an unproved export kind"),
        };
        for term in scope
            .iter()
            .map(|&(term, _)| term)
            .chain(std::iter::once(declaring))
            .skip(1)
        {
            ensure!(
                !local_nets(term)?.0.is_some_and(|kind| kind.is_device()),
                "ranked port owner crosses another device boundary"
            );
        }
        if let std::collections::btree_map::Entry::Vacant(entry) = scope_pins.entry(declaring) {
            entry.insert(local_nets(declaring)?.1);
        }
        components.insert(owner.to_owned(), std::sync::Arc::new(bound));
        owners.insert(
            owner.to_owned(),
            port_pools::SavedPoolOwner {
                scope: scope.to_vec(),
                declaring,
                cell,
                wrapper,
            },
        );
    }
    let mut population = BTreeMap::new();
    for (&term, id) in &stored.bindings.terms {
        let count = model.placement_counts.get(&term).copied().unwrap_or(0);
        if count == 0 {
            continue;
        }
        let spec = stored
            .bindings
            .bindings
            .get(id)
            .and_then(|b| b["specification_id"].as_str())
            .and_then(|id| stored.bindings.specifications.get(id))
            .context("ranked port component has no bound specification")?;
        if spec["interfaces"]
            .as_object()
            .is_some_and(|ports| ports.values().any(|port| port["binding"]["kind"] == "pool"))
        {
            population.insert(term, count);
        }
    }
    ensure!(
        population == placed_terms,
        "ranked port search does not cover all placed pool owners"
    );
    let optical = stored.optical_budgets()?;
    let latency = stored
        .latency_bounds()?
        .unwrap_or_else(|| fabric_model::latency::LatencyBounds::none(optical.constraints));
    let warnings = crate::verilog_resolution::constraint_warnings_of(&optical, &latency);
    let mut fabric = fabric_model::FabricDef::default();
    if let Some(authored) = model.root_facts.get("authored_connectors") {
        fabric.authored_connectors = serde_json::from_value(authored.clone())?;
    }
    let catalog = fabric
        .checked_connector_catalog()
        .map_err(anyhow::Error::msg)?;
    // Only load the nets and cells reached by selected cable terminals.
    let cell_at = |term, cell: LocalCell| {
        model
            .cells_of(term)
            .get(cell.index())
            .context("ranked port net names an absent child")
    };
    let child = |term, cell| Ok(cell_at(term, cell)?.child);
    let coordinates = |path: &[LocalCell]| -> Result<_> {
        let mut chain = Vec::with_capacity(path.len());
        let mut name = String::new();
        let mut term = root;
        for &cell in path {
            let leaf = cell_at(term, cell)?;
            chain.push((term, cell));
            name = join_path(&name, &leaf.name);
            term = leaf.child;
        }
        Ok((chain, term, name))
    };
    let attachments =
        |scope: &[(TermKey, LocalCell)], mut term: TermKey, mut net, mut offset| -> Result<_> {
            let mut depth = scope.len();
            while let Some(&(parent, cell)) = scope[..depth].last() {
                let Some((above, position)) = local_nets(parent)?.1.net_above(cell, net, offset)
                else {
                    break;
                };
                depth -= 1;
                term = parent;
                net = above;
                offset = position;
            }
            let local = crate::build::wiring::resolve_net_with(
                term,
                net,
                offset,
                &|term, net, offset| {
                    let decoded;
                    let pins = match scope_pins.get(&term) {
                        Some(pins) => pins,
                        None => {
                            decoded = local_nets(term)?.1;
                            &decoded
                        }
                    };
                    ensure!(
                        (net.0 as usize) < pins.nets.len(),
                        "ranked port wiring names a missing net"
                    );
                    Ok(pins.ends_covering(net, offset))
                },
                &child,
            )?;
            Ok(local
                .into_iter()
                .map(|(below, pin)| {
                    let mut path: Vec<_> = scope[..depth].iter().map(|&(_, cell)| cell).collect();
                    path.extend(below);
                    (path, pin)
                })
                .collect::<Vec<_>>())
        };
    let is_cable = |path: &[LocalCell]| -> Result<bool> {
        let (_, term, _) = coordinates(path)?;
        Ok(local_nets(term)?.0 == Some(fabric_verilog::specification::ComponentKind::Cable))
    };
    let mode_targets = mode_targets(&mut |at, net, offset| {
        let mut paths = BTreeSet::new();
        for (path, _) in attachments(&at.chain, at.term, net, offset)? {
            if is_cable(&path)? {
                paths.insert(coordinates(&path)?.2);
            }
        }
        Ok(paths)
    })?;
    let isolation = stored.producer.get("isolation_constraints");
    let selected_isolation = isolation
        .and_then(|i| i["findings"].as_array())
        .map_or(0, Vec::len);
    let accepts_isolation = isolation.is_some();
    let accepts_warnings = optical.constraints == fabric_model::optical::ConstraintMode::Warn;
    let with_racks = rack_replay.is_some();
    let ports_verified_modes = port_pools::verify_saved(
        wiring,
        saved_resolution,
        constraints,
        &scope_pins,
        &owners,
        &components,
        warnings,
        accepts_warnings,
        accepts_isolation,
        selected_isolation,
        with_racks,
        &catalog,
        mode_targets,
        proofs,
        |ports, placements| {
            rack_replay
                .as_mut()
                .context("rack and port candidate lacks captured geometry")?
                .rejection(ports, placements, constraints)
        },
        check_modes,
        |owner, net, offset, required| {
            let ends = attachments(&owner.scope, owner.declaring, net, offset)?;
            ensure!(
                required.iter().all(|pin| ends.contains(pin)),
                "ranked pool export wiring differs"
            );
            port_pools::mating::cable_on_net(&ends, &is_cable)
        },
        |path| {
            let (_, term, name) = coordinates(path)?;
            let table = model
                .rows
                .get(&RowKey {
                    term,
                    table: Table::CableTypes,
                    key: String::new(),
                })
                .context("ranked pool mate has no cable type")?;
            let ty: crate::build::routes::CableTypeRow = serde_json::from_value(table.clone())?;
            ensure!(
                ty.harness.is_none()
                    && ty.ends.len() == 2
                    && ty.ends.iter().all(|end| end.pins.len() == 1),
                "ranked pool mate is not a direct scalar cable"
            );
            let bound = bound_at(term)?;
            let declared = crate::verilog_cable_rows::cable_ends(&name, &bound.specification)?;
            ensure!(
                !crate::verilog_harness::is_harness(&bound) && declared.len() == 2,
                "ranked pool mate is not a direct scalar cable"
            );
            let mut pins = [crate::build::internal::LocalPin(0); 2];
            for (face, end) in ty.ends.iter().enumerate() {
                let pin = end.pins[0];
                let terminal = bound
                    .specification
                    .terminals
                    .get(pin as usize)
                    .context("ranked pool mate is not an exact cable end")?;
                ensure!(
                    matches!(declared[face].1.as_slice(), [only] if only.id == terminal.id)
                        && terminal.connector.as_deref() == Some(&end.connector)
                        && ty.terminals.get(pin as usize) == Some(&terminal.id),
                    "ranked port cable face differs from its declaration"
                );
                pins[face] = crate::build::internal::LocalPin(pin);
            }
            Ok(port_pools::mating::Cable {
                path: name,
                pins,
                bound: std::sync::Arc::new(bound),
            })
        },
        |path, pin| {
            let (chain, _, _) = coordinates(path)?;
            let (&(parent, cell), scope) = chain
                .split_last()
                .context("ranked pool cable has no placement")?;
            let (net, offset) = local_nets(parent)?
                .1
                .net_of_pin(cell, pin)
                .context("ranked pool cable face has no exact declaring net")?;
            let ends = attachments(scope, parent, net, offset)?;
            port_pools::mating::physical_peer(
                root,
                path,
                pin,
                ends,
                child,
                |term| Ok(std::sync::Arc::new(bound_at(term)?)),
                |term, pin| {
                    let mut cur_term = term;
                    let mut cur_pin = pin;
                    let mut full_below = Vec::new();
                    loop {
                        let (below, inner) = local_nets(cur_term)?
                            .2
                            .get(&cur_pin.0)
                            .cloned()
                            .context("ranked pool peer has no declared export")?;
                        ensure!(!below.is_empty(), "ranked port export has an empty path");
                        for &step in &below {
                            cur_term = child(cur_term, step)?;
                        }
                        full_below.extend(below);
                        cur_pin = inner;
                        if stored.bindings.terms.contains_key(&base_of(cur_term)?) {
                            return Ok((full_below, cur_pin));
                        }
                    }
                },
                |path| Ok(coordinates(path)?.2),
            )
        },
    )?;
    Ok((
        rack_replay.is_some_and(|replay| replay.proved_report_faces),
        ports_verified_modes,
    ))
}

pub(super) fn mode_targets(
    constraints: &ConstraintSet,
    mut resolve: impl FnMut(&str) -> Result<Resolved>,
    mut alias_rows: impl FnMut(TermKey) -> Result<Option<String>>,
    mut cables_for: impl FnMut(Resolved, LocalNet, u64) -> Result<BTreeSet<String>>,
) -> Result<CableTargets> {
    use crate::build::internal::LocalNet;
    let mut targets = BTreeMap::new();
    let mut aliases = BTreeMap::<TermKey, BTreeMap<String, (u32, u64)>>::new();
    for clause in constraints
        .obligations
        .iter()
        .filter(|clause| clause.kind == fabric_verilog::constraints::ObjectKind::Net)
    {
        if targets.contains_key(&clause.target) {
            continue;
        }
        let at = resolve(&clause.target)?;
        let binding = match aliases.entry(at.term) {
            std::collections::btree_map::Entry::Occupied(old) => old.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(serde_json::from_str(
                    &alias_rows(at.term)?.context("mode target has no saved wire bindings")?,
                )?)
            }
        };
        let &(class, offset) = binding
            .get(&at.rest)
            .context("mode target has no saved wire coordinate")?;
        targets.insert(
            clause.target.clone(),
            cables_for(at, LocalNet(class), offset)?,
        );
    }
    Ok(targets)
}
