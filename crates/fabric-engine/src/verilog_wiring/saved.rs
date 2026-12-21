//! Check the authored wiring rules against the selected HDL ranges and saved physical routes.
use super::{accept_rules, judge, Evaluator, Port, WiringHopCapture, HOP_CAPTURE_FACT};
use crate::build::{
    flat_order::device_info_of,
    internal::LocalPin,
    routes::ModelSource,
    scoped::{evaluation_capture::Capture, fixed_port_aliases},
    wiring::{lane_path, render_terminal, Pinned},
    LocalCell,
};
use crate::{model_store::StoredModel, verilog_hops::TerminalBindingEvidence};
use anyhow::{ensure, Context, Result};
use fabric_model::{
    isolation::IsolationFinding,
    normalized::{Model, TermKey},
};
use fabric_verilog::{
    constraints::{BlockBus, BlockInventory, BlockTermObjects, ConstraintSet, ObjectKind},
    constraints_paths::{Kind, PathSets},
    identity::{cell_segments, escape, HierarchyPath},
    specification::TerminalBinding,
};
use std::collections::{btree_map::Entry, BTreeMap, BTreeSet};

pub(crate) fn replay(
    stored: &StoredModel,
    declarations: &ConstraintSet,
) -> Result<Option<Vec<IsolationFinding>>> {
    if declarations.wiring_rules.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let model = &stored.model;
    let root = i64::from(model.root.0);
    if stored
        .graph
        .term_fact(root, fixed_port_aliases::WIRING_LAYOUT)
        != Some("true")
    {
        return Ok(None);
    }
    let Some(authoring) = Capture::read(stored)? else {
        return Ok(None);
    };
    let saved: WiringHopCapture = serde_json::from_str(
        stored
            .graph
            .term_fact(root, HOP_CAPTURE_FACT)
            .context("saved wiring rules lack their pin capture")?,
    )?;
    ensure!(
        saved.rules == declarations.wiring_rules,
        "saved wiring rule declarations differ from authorship"
    );

    let mut ranges = BTreeMap::new();
    let mut selected = BTreeMap::<TermKey, fixed_port_aliases::Ranges>::new();
    let mut bounds = BTreeMap::new();
    let mut ports = BTreeMap::new();
    for (pin, recorded) in &saved.pins {
        let (owner, reference) = pin
            .rsplit_once('/')
            .context("saved wiring pin has no owner")?;
        let (name, index) = fixed_port_aliases::indexed_interface(reference)?;
        let chain = model
            .chain_of_path(owner)
            .context("saved wiring pin owner is absent")?;
        let mut term = model.root;
        let mut typed = HierarchyPath::default();
        for &ordinal in &chain {
            let cell = &model.cells_of(term)[ordinal as usize];
            typed.0.extend(cell_segments(&cell.name)?);
            term = cell.child;
        }
        ensure!(
            typed.canonical() == owner,
            "saved wiring pin binding has an invalid owner: {pin}"
        );
        if let Entry::Vacant(slot) = bounds.entry(term) {
            let id = stored
                .bindings
                .terms
                .get(&term)
                .context("saved wiring pin owner has no binding")?;
            let bound = crate::verilog_persistence::bound_from_tables(
                &stored.bindings.specifications,
                &stored.bindings.bindings,
                id,
            )?;
            let device = device_info_of(&bound)?.context("saved wiring pin has no device")?;
            slot.insert((bound, device));
        }
        let (bound, device) = &bounds[&term];
        let (interface, spec) = bound
            .specification
            .interfaces
            .iter()
            .find(|(interface, _)| escape(interface) == name)
            .with_context(|| format!("saved wiring pin lacks an interface: {pin}"))?;
        let TerminalBinding::Fixed { terminals } = &spec.binding else {
            return Ok(None);
        };
        if let Entry::Vacant(slot) = ranges.entry(term) {
            slot.insert(fixed_port_aliases::ranges_of(&stored.graph, term)?);
        }
        let range = ranges[&term]
            .get(interface)
            .with_context(|| format!("saved wiring pin lacks its HDL range: {pin}"))?;
        selected
            .entry(term)
            .or_default()
            .insert(interface.clone(), *range);
        let position = match index {
            Some(index) => range.position(index, terminals.len())?,
            None => {
                ensure!(
                    terminals.len() == 1 && range.width == 1,
                    "saved wiring pin requires an indexed HDL interface"
                );
                0
            }
        };
        let terminal = &terminals[position];
        let proof = TerminalBindingEvidence {
            owner: typed,
            interface: interface.clone(),
            position,
            hdl_index: index,
            terminal: terminal.clone(),
        };
        ensure!(
            &proof == recorded,
            "saved wiring pin binding differs: {pin}"
        );
        let terminal_name = escape(terminal);
        ensure!(
            device
                .slots
                .get(&terminal_name)
                .is_some_and(|&slot| slot < device.ports),
            "saved wiring pin is not an external device port: {pin}"
        );
        let offset = bound
            .specification
            .terminals
            .iter()
            .position(|part| part.id == *terminal)
            .with_context(|| format!("saved wiring pin names an absent terminal: {pin}"))?;
        let address = Pinned {
            chain: chain.into_iter().map(LocalCell).collect(),
            pin: LocalPin(u32::try_from(offset)?),
        };
        ports.insert(
            pin.as_str(),
            (format!("{owner}/{terminal_name}"), owner, address),
        );
    }

    // Keep only independently bound interface declarations in the inventory.
    // A selector over that subset must rebuild its original membership digest.
    let inventory = inventory(model, &selected)?;
    let Some(rules) = authoring.replay_wiring(model, |set| {
        ensure!(
            set.kind == ObjectKind::Pin && set.scope == model.root.0,
            "saved wiring selector has another scope"
        );
        let mut paths = PathSets::of_kind_at(
            &inventory,
            set.scope,
            set.compile()?,
            Kind::Pin,
            u64::from(u32::MAX),
        )?;
        ensure!(
            paths.digest() == set.digest,
            "saved wiring selector differs from its captured membership"
        );
        let mut pins = Vec::new();
        if let Some(root) = paths.root() {
            paths.render_all(root, "", &mut pins);
        }
        Ok(pins)
    })?
    else {
        return Ok(None);
    };
    let clauses = super::recorded_clauses(&rules)?;
    ensure!(
        clauses == saved.clauses,
        "saved wiring clauses differ from authorship"
    );
    let by_path: BTreeMap<_, _> = ports
        .values()
        .map(|(path, _, address)| (path.as_str(), address))
        .collect();
    let mut checked = BTreeSet::new();
    let src = ModelSource::new(model, model);
    let outcomes = judge(
        &rules,
        |pin| {
            let (path, device, _) = ports
                .get_key_value(pin)
                .map(|(name, info)| {
                    checked.insert(*name);
                    info
                })
                .with_context(|| format!("saved wiring pin lacks a binding: {pin}"))?;
            Ok(Port {
                path: path.clone(),
                device: (*device).to_owned(),
            })
        },
        |port| {
            let address = by_path[port.path.as_str()];
            Ok(lane_path(&src, address)?
                .map(|lane| render_terminal(&src, model.root, &lane.end))
                .transpose()?
                .into_iter()
                .collect())
        },
        Evaluator::Exact,
    )?;
    ensure!(
        checked.len() == ports.len(),
        "saved wiring capture includes unexpected pins"
    );
    Ok(Some(accept_rules(outcomes, &rules)?))
}

fn inventory(
    model: &Model,
    ranges: &BTreeMap<TermKey, fixed_port_aliases::Ranges>,
) -> Result<BlockInventory> {
    let mut inventory = BlockInventory {
        top: model.root.0,
        ..Default::default()
    };
    for (&term, definition) in &model.terms {
        ensure!(
            term.0 as usize == inventory.terms.len(),
            "missing definition in saved wiring pin hierarchy"
        );
        let mut objects = BlockTermObjects {
            label: definition.label.clone(),
            module: definition.label.clone(),
            cells: Vec::new(),
            ports: Vec::new(),
            nets: Vec::new(),
            pins: Vec::new(),
        };
        let mut cells: Vec<_> = model.cells_of(term).iter().collect();
        cells.sort_by_key(|cell| &cell.name);
        for cell in cells {
            objects.cells.push((cell.name.clone(), Some(cell.child.0)));
            for (interface, range) in ranges.get(&cell.child).into_iter().flatten() {
                let width = u32::try_from(range.width)?;
                ensure!(
                    width > 0 && range.offset.checked_add(i64::from(width - 1)).is_some(),
                    "invalid saved wiring HDL range for {interface}"
                );
                objects.pins.push(BlockBus {
                    path: format!("{}/{}", cell.name, escape(interface)),
                    width,
                    offset: range.offset,
                    upto: range.ascending,
                });
            }
        }
        inventory.terms.push(objects);
    }
    Ok(inventory)
}
