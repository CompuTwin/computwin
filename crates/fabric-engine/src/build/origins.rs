//! Fact `Origins`: the source string of each device cell of a block type, and the replay that turns
//! those strings into today's interned `source_origins.devices`.
//!
//! A cell's origin is a function of its type (`BlockCell.source`), so it is stored once per term.
//! What the flat model adds is the interning: documents and locations are numbered in the order
//! the devices are first seen, switches then computers, each depth first. [`replay`] redoes
//! exactly that over an expanded device order (the flat lowering's own `location` does the
//! interning, so the two cannot drift).
//!
//! [`replay_stored`] is the whole `source_origins` of the flat model from a stored model alone
//! (RT-ARCH-833 R1): devices, authored cables and internal components, in the order of
//! `verilog_origins::lower`, from the cells of the model and its stored sources. The model stores
//! no origins; this replay is the one way they exist.
use super::{BuildCx, Fact, LocalCell};
use crate::model_store::SourceArtifact;
use anyhow::{Context, Result};
use fabric_model::{
    normalized::{Cell, Model, TermKey},
    source_origins::{SourceDocument, SourceOrigins, SourceSpan},
    FabricDef,
};
use fabric_verilog::{identity::HierarchyPath, specification::ComponentKind};
use std::path::Path;

/// `Origins`: for each device cell (a computer or a switch) of a term, in cell order, its source.
pub struct Origins;

impl Fact for Origins {
    type Key = TermKey;
    type Value = Vec<(LocalCell, String)>;
    const NAME: &'static str = "Origins";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let ids = cx.ids();
        let mut devices = Vec::new();
        for (index, cell) in ids.block(term).cells.iter().enumerate() {
            let local = LocalCell(index as u32);
            let bound = cx.get::<super::parts::Bound>(ids.child(term, local))?;
            if super::parts::bound_of(&bound).is_some_and(|b| b.specification.kind.is_device()) {
                devices.push((local, cell.source.clone()));
            }
        }
        Ok(devices)
    }
}

/// A device of the expanded design: its path, and the cell that holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceAt {
    pub path: String,
    pub term: TermKey,
    pub cell: LocalCell,
}

/// The devices in the order the flat lowering lists them: every switch, then every computer, each
/// depth first. This walks the placements, so it is for checks and tests, never for a build.
pub fn device_order(cx: &BuildCx<'_>) -> Result<Vec<DeviceAt>> {
    let mut switches = Vec::new();
    let mut computers = Vec::new();
    walk(
        cx,
        cx.ids().root(),
        &HierarchyPath::default(),
        &mut switches,
        &mut computers,
    )?;
    switches.extend(computers);
    Ok(switches)
}

fn walk(
    cx: &BuildCx<'_>,
    term: TermKey,
    prefix: &HierarchyPath,
    switches: &mut Vec<DeviceAt>,
    computers: &mut Vec<DeviceAt>,
) -> Result<()> {
    let ids = cx.ids();
    for (index, cell) in ids.block(term).cells.iter().enumerate() {
        let local = LocalCell(index as u32);
        let child = ids.child(term, local);
        let path = prefix.joined(&cell.segments);
        let bound = cx.get::<super::parts::Bound>(child)?;
        if let Some(bound) = super::parts::bound_of(&bound) {
            let device = || DeviceAt {
                path: path.canonical(),
                term,
                cell: local,
            };
            match bound.specification.kind {
                ComponentKind::Switch => switches.push(device()),
                ComponentKind::Computer => computers.push(device()),
                _ => {}
            }
        }
        walk(cx, child, &path, switches, computers)?;
    }
    Ok(())
}

/// Intern the sources of `order` as the flat lowering does: first-seen documents and locations,
/// and the location of each device by path.
pub fn replay(cx: &BuildCx<'_>, root: &Path, order: &[DeviceAt]) -> Result<SourceOrigins> {
    let mut origins = SourceOrigins::default();
    for device in order {
        let devices = cx.get::<Origins>(device.term)?;
        let at = devices
            .binary_search_by_key(&device.cell, |(cell, _)| *cell)
            .ok()
            .with_context(|| format!("{} is not a device cell of its term", device.path))?;
        let source = &devices[at].1;
        if let Some(index) =
            crate::verilog_origins::location(&cx.design().evidence, root, source, &mut origins)?
        {
            origins.devices.insert(device.path.clone(), index);
        }
    }
    Ok(origins)
}

/// Every instance below the root of a stored model, depth first in cell order: its absolute path
/// and its cell. A variant term reads the cells of the term it is a variant of. Lists every
/// placement (and every leaf cell), so it is for the readers of a flat view, never for a build.
pub fn walk_cells<'m>(model: &'m Model, mut visit: impl FnMut(&str, &'m Cell<TermKey>)) {
    fn down<'m>(
        model: &'m Model,
        term: TermKey,
        path: &mut String,
        visit: &mut impl FnMut(&str, &'m Cell<TermKey>),
    ) {
        let keep = path.len();
        for cell in model.cells_of(term) {
            if keep > 0 {
                path.push('/');
            }
            path.push_str(&cell.name);
            visit(path, cell);
            down(model, cell.child, path, visit);
            path.truncate(keep);
        }
    }
    down(model, model.root, &mut String::new(), &mut visit);
}

fn stored_document(path: &str, sources: &[SourceArtifact]) -> Result<SourceDocument> {
    let source = sources
        .iter()
        .find(|source| source.path == path)
        .with_context(|| format!("source origin document is outside the stored sources: {path}"))?;
    Ok(SourceDocument {
        path: source.path.clone(),
        sha256: source.sha256.clone(),
    })
}

/// Decode one sealed cell's authoring location using the same logic as the flat origin replay.
pub(crate) fn stored_cell_origin(
    source: &str,
    sources: &[SourceArtifact],
) -> Result<Option<(SourceDocument, Option<SourceSpan>)>> {
    let mut origins = SourceOrigins::default();
    let Some(index) = crate::verilog_origins::location_in(source, &mut origins, |path| {
        stored_document(path, sources)
    })?
    else {
        return Ok(None);
    };
    origins.validate().map_err(anyhow::Error::msg)?;
    let location = &origins.locations[index as usize];
    let document = origins.documents[location.document as usize].clone();
    Ok(Some((document, location.span.clone())))
}

/// Source attribution is derived from the cell owning a placement. Validate each distinct
/// stored location against the sealed documents before serving an archived graph.
pub fn check_saved_locations(model: &Model, sources: &[SourceArtifact]) -> Result<()> {
    let mut checked = std::collections::HashSet::new();
    for cell in model.cells.values().flatten() {
        if !cell.source.is_empty() && checked.insert(cell.source.as_str()) {
            stored_cell_origin(&cell.source, sources)
                .with_context(|| format!("invalid source origin for cell '{}'", cell.name))?;
        }
    }
    Ok(())
}

/// The `source_origins` of the flat model of `model`, whose flat lists are `fabric`, from the
/// cells and the stored `sources` alone: the devices (switches, then computers, each depth first,
/// the groups' after), the authored cables, then the components of every internal topology, the
/// documents and locations interned in the first-seen order of the flat lowering
/// (`verilog_origins::lower`, whose `location` interning this shares).
///
/// The flat lowering finds an instance by its canonical path and, for a component, keeps it only
/// when its typed path runs below the owner's. A path names one instance of the stored model (the
/// cells of a term have distinct names), so the owner's instance is the ancestor of the
/// component's by construction: the guard is that the component's path is the owner's path and
/// the component id, the id is not empty, the path is strictly below the owner's (the reserved
/// root component "." of a bare board names the owner itself and is skipped, as the flat lowering
/// skips it), and the owner (the root when its path is empty) exists.
///
/// `None` when no instance has a source. Costs one walk of the cells and keeps only the sources
/// of the paths asked for; bounded by the flat view, never for a build.
pub fn replay_stored(
    model: &Model,
    sources: &[SourceArtifact],
    fabric: &FabricDef,
) -> Result<Option<SourceOrigins>> {
    let devices = || {
        fabric
            .switches
            .iter()
            .map(|d| &d.path)
            .chain(fabric.computes.iter().map(|d| &d.path))
            .chain(fabric.groups.iter().flat_map(|g| {
                g.switches
                    .iter()
                    .map(|d| &d.path)
                    .chain(g.computes.iter().map(|d| &d.path))
            }))
    };
    let cables = || fabric_model::source_origins::fabric_cable_paths(fabric);
    // The component paths, owned: the wanted set borrows them.
    let mut components: Vec<(&str, &str, String)> = Vec::new();
    if let Some(topology) = &fabric.internal_topology {
        for owner in &topology.instances {
            for component in &owner.topology.components {
                if component.id.is_empty() {
                    continue;
                }
                let full = if owner.owner_path.is_empty() {
                    component.id.clone()
                } else {
                    fabric_model::internal_graph::component_path(&owner.owner_path, &component.id)
                };
                // The reserved root component of a bare board (id ".") names the owner itself,
                // which is no instance below it: the flat lowering skips it.
                if full == owner.owner_path {
                    continue;
                }
                components.push((&owner.owner_path, &component.id, full));
            }
        }
    }
    let mut wanted: std::collections::HashMap<&str, Option<&str>> = devices()
        .map(String::as_str)
        .chain(cables().map(String::as_str))
        .chain(components.iter().map(|(_, _, full)| full.as_str()))
        .chain(components.iter().map(|(owner, _, _)| *owner))
        .map(|path| (path, None))
        .collect();
    walk_cells(model, |path, cell| {
        if let Some(slot) = wanted.get_mut(path) {
            *slot = Some(cell.source.as_str());
        }
    });
    let document = |path: &str| stored_document(path, sources);
    let mut origins = SourceOrigins::default();
    for path in devices() {
        if let Some(Some(source)) = wanted.get(path.as_str()) {
            if let Some(index) =
                crate::verilog_origins::location_in(source, &mut origins, document)?
            {
                origins.devices.insert(path.clone(), index);
            }
        }
    }
    for cable in cables() {
        if origins.cables.contains_key(cable) {
            continue;
        }
        if let Some(Some(source)) = wanted.get(cable.as_str()) {
            if let Some(index) =
                crate::verilog_origins::location_in(source, &mut origins, document)?
            {
                origins.cables.insert(cable.clone(), index);
            }
        }
    }
    for (owner, id, full) in &components {
        let exists = owner.is_empty() || matches!(wanted.get(owner), Some(Some(_)));
        if !exists {
            continue;
        }
        if let Some(Some(source)) = wanted.get(full.as_str()) {
            if let Some(index) =
                crate::verilog_origins::location_in(source, &mut origins, document)?
            {
                origins
                    .components
                    .entry((*owner).to_owned())
                    .or_default()
                    .insert((*id).to_owned(), index);
            }
        }
    }
    if origins.locations.is_empty() {
        return Ok(None);
    }
    origins
        .validate_fabric(fabric)
        .map_err(anyhow::Error::msg)?;
    Ok(Some(origins))
}
