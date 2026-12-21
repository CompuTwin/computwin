//! `derive`: the graph tables a stored model's rows determine (RT-ARCH-1008), computed from the
//! stored model alone: the rows, the cells and the faces. No build context, no flat entry point
//! (`flat_view`, `expand_stored`, the elaborator's `expand`) and no listing of placements: one
//! pass over the terms, each term once, counts composed over cells.
//!
//! What is derived here, per term:
//!
//! - `tg_vertex` and `tg_edge` (forwarding) of a part type (a device term): the port vertices by
//!   pin, and the `#crossbar` with one forwarding edge per port when the device has one (the rule
//!   of `graph_lowering.rs`: a switch of two or more ports, a computer with NVLink ports).
//! - `tg_device`: one row per cell of a term whose child is a part, with the child's port count.
//! - `tg_edge` (cable): one row per lane of each cable cell of a term, its two ends as `(cell
//!   path, pin)` of the leaf terminal the net meets, or `^<port>` and a bit when the lane leaves
//!   the term through a port (a parent resolves it through its own cables).
//! - `tg_name`: the name index: a cell name to its index, a face id of a part type to its pin.
//! - `tg_count`: per term, what one placement of the term and all it holds counts by kind:
//!   `vertex.port`, `vertex.forwarding`, `edge.forwarding`, `edge.internal_link` (the logical
//!   links of an internal topology), `device.<kind>`, `cable:<type>` (cable
//!   cells of a cable type) and `cable.lanes:<type>` (their lanes), composed over cells by
//!   addition (a cell is one placement of its child).
//!
//! Not derived here: the hub quotient (`tg_class`, `tg_group`, `tg_site`) and the parts
//! (`tg_part`, slice C2a), which come from folds that need the build's specifications; the build
//! stores them and `validate --sources` holds them to a rebuild.
use super::chains::{
    closed_families_compact_from_runs, closed_families_from_runs, CablePaths, ClosedFamilies,
};
use super::runs::{name_row, Edge, EdgePacker, EdgeRun, End, Link};
use super::{TermGraphs, Val};
use crate::build::internal::{LocalNet, LocalPin};
use crate::build::routes::{CableRow, CableTypeRow, FaceRow, ModelSource};
use crate::build::wiring::{
    attached, canonical, is_end, resolve_net_in, terms_along, Pinned, WireSource,
};
use crate::build::LocalCell;
use crate::model_store::StoredModel;
use anyhow::{bail, Context, Result};
use fabric_model::normalized::{Model, Table, TermKey};
use fabric_verilog::specification::ComponentKind;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The flag of a port vertex of a device with no `#crossbar`.
pub const TERMINAL: i64 = 1;
/// The flag of a `#crossbar` of three or more ports.
pub const HUB: i64 = 2;
/// The flag of a vertex of a switch (a port or the `#crossbar`): the part type is a switch.
pub const SWITCHING: i64 = 4;
/// The flag of a port vertex in the NVLink bank of a computer (`NodeType::GenericPort`).
pub const NVLINK_PORT: i64 = 2048;
/// The flag of a port vertex of an NVLink switch (`NodeType::NvSwitchPort`).
pub const NVSWITCH_PORT: i64 = 4096;

/// What a part type is, from its `nets` and `faces` rows.
#[derive(Debug, Clone, Default)]
struct PartInfo {
    kind: String,
    /// Fabric ports in pin order: (face id, pin).
    ports: Vec<(String, u32)>,
    crossbar: bool,
    /// An NVLink envelope: its ports are owned by the NVLink chips inside it (an NVLink switch,
    /// or a computer with NVLink ports in a design with an internal topology view).
    envelope: bool,
    /// A forwarding NVLink chip: one `#crossbar` of its own, joined to the envelope ports it owns.
    chip: bool,
    /// The pins of the NVLink bank of a computer (`verilog::port_banks`): their vertices are
    /// `GenericPort`s of the lowered graph.
    nvlink_pins: BTreeSet<u32>,
    /// An NVLink switch: every port is an `NvSwitchPort`.
    nvswitch: bool,
}

impl PartInfo {
    fn is_device(&self) -> bool {
        self.kind == "computer" || self.kind == "switch"
    }
}

fn part_info(stored: &StoredModel, term: TermKey, view: bool) -> Result<PartInfo> {
    let model = &stored.model;
    // A terminal-end variant changes vertices on a placement of the same hardware.
    let source = model.terms[&term]
        .variant_of
        .filter(|base| crate::build::terminal_ends::has_end_contexts(model, *base))
        .unwrap_or(term);
    let kind = model
        .rows_of(source, Table::Nets)
        .next()
        .and_then(|(_, row)| row.get("kind").and_then(Value::as_str))
        .unwrap_or("")
        .to_owned();
    let mut ports = Vec::new();
    let mut pin_of: BTreeMap<String, u32> = BTreeMap::new();
    for (id, row) in model.rows_of(source, Table::Faces) {
        let face: FaceRow = serde_json::from_value(row.clone())
            .with_context(|| format!("a face row of term {}", term.0))?;
        pin_of.insert(id.to_owned(), face.pin);
        if face.fabric_port {
            ports.push((id.to_owned(), face.pin));
        }
    }
    ports.sort_by_key(|(_, pin)| *pin);
    // The rule of the flat lowering, one function (`DeviceInfo::has_crossbar`), from the stored
    // specification of the type. A composite switch (RT-ARCH-1003) is not known to the term
    // entry yet: `composite` is false until that slice lands and derive reads the real flag.
    let (mut crossbar, mut envelope, mut chip) = (false, false, false);
    let mut nvlink_pins: BTreeSet<u32> = BTreeSet::new();
    let mut nvswitch = false;
    if let Some(id) = stored.bindings.terms.get(&source) {
        let bound = crate::verilog_persistence::bound_from_tables(
            &stored.bindings.specifications,
            &stored.bindings.bindings,
            id,
        )?;
        if let Some(info) = crate::build::flat_order::device_info_of(&bound)? {
            // A composite switch (RT-ARCH-1003): the switch's own topology instance holds two
            // or more forwarding switch chips (`InternalTopologyInstance::has_composite_chips`),
            // the answer of `flat_order::is_composite` read from the stored instance rows.
            let composite = info.seq == crate::build::flat_order::Seq::Switch
                && !info.nvswitch
                && has_composite_instance(model, term)?;
            crossbar = info.has_crossbar(view, composite);
            envelope = info.is_envelope(view);
            nvswitch = info.nvswitch;
            // The NVLink bank of the device: its terminals' pins (a face is named by the
            // escaped terminal id, as the flat lowering spells the port).
            let (_, nvlink) = crate::verilog::port_banks("", &bound)?;
            for port in nvlink {
                if let Some(pin) = pin_of.get(port.path.trim_start_matches('/')) {
                    nvlink_pins.insert(*pin);
                }
            }
        }
        chip = crate::build::flat_order::is_nvlink_chip(&bound);
    }
    Ok(PartInfo {
        kind,
        ports,
        crossbar,
        envelope,
        chip,
        nvlink_pins,
        nvswitch,
    })
}

/// Whether the switch type `term` owns a topology instance with a composite switch's chips: its
/// own `TopoInstances` row (owner path `REL` alone) says `has_composite_chips`.
fn has_composite_instance(model: &Model, term: TermKey) -> Result<bool> {
    let own = fabric_model::normalized::REL.to_string();
    for (_, row) in model.rows_of(term, Table::TopoInstances) {
        let instance: fabric_model::internal_topology::InternalTopologyInstance =
            serde_json::from_value(row.clone()).context("a topology instance row of the model")?;
        if instance.owner_path == own && instance.has_composite_chips() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn end_of(end: &crate::build::routes::EndRow) -> End {
    match (&end.terminal, end.exits.first()) {
        (Some((chain, pin)), _) => End::at(chain, i64::from(*pin)),
        (None, Some((port, bit))) => End::new(&format!("^{port}"), *bit as i64),
        (None, None) => End::null(),
    }
}

/// The `cable` edges of one term, from its cable rows sorted by cell (so that the lanes of a line
/// of cells are consecutive), given to `push` in order: one edge per lane of a plain cable (lane =
/// its index), one per leg of a harness (lane = the leg's index in the type, from the lane of the
/// common face to the lane of the branch it reaches; a leg with a dark end is no connection, as in
/// the flat lowering), and for any other cable one edge per lane end with no other end.
/// A plain cable's lane map determines the opposite end while the lane index still names
/// its first end.
fn cable_edges<'a>(
    cables: &[CableRow],
    cable_type: &dyn Fn(u32) -> Option<&'a CableTypeRow>,
    push: &mut dyn FnMut(Edge),
) -> Result<()> {
    for row in cables {
        let link = Link::Int(i64::from(row.cell));
        let cable_type = cable_type(row.cell);
        if row.ends.len() == 2 && row.ends[0].len() == row.ends[1].len() {
            let lane_map = cable_type
                .filter(|cable| cable.harness.is_none())
                .map(|cable| cable.lane_map.as_slice());
            for (lane, a) in row.ends[0].iter().enumerate() {
                let to = match lane_map {
                    Some(map) => *map.get(lane).context("cable lane has no mapped position")?,
                    None => lane,
                };
                let b = row.ends[1]
                    .get(to)
                    .context("mapped cable lane is outside its face")?;
                let mut e = Edge::new("cable", link.clone(), end_of(a), end_of(b));
                e.lane = lane as i64;
                push(e);
            }
        } else if let Some(harness) = cable_type.and_then(|cable| cable.harness.as_ref()) {
            for (k, leg) in harness.legs.iter().enumerate() {
                let common = row.ends.first().and_then(|lanes| lanes.get(leg.from_pair));
                let branch = harness
                    .branches
                    .iter()
                    .position(|branch| branch.id == leg.to_terminal)
                    .and_then(|i| row.ends.get(i + 1))
                    .and_then(|lanes| lanes.get(leg.to_pair));
                let (Some(a), Some(b)) = (common, branch) else {
                    continue;
                };
                if mated(a) && mated(b) {
                    let mut edge = Edge::new("cable", link.clone(), end_of(a), end_of(b));
                    edge.lane = k as i64;
                    push(edge);
                }
            }
        } else {
            for end in row.ends.iter().flatten() {
                push(Edge::new("cable", link.clone(), end_of(end), End::null()));
            }
        }
    }
    Ok(())
}

/// Whether a lane end meets a terminal or leaves its term through a port (a dark lane does neither).
fn mated(end: &crate::build::routes::EndRow) -> bool {
    end.terminal.is_some() || !end.exits.is_empty()
}

type Counts = BTreeMap<String, u128>;

/// The tables the rows of `stored` determine (see the module words).
pub fn derive(stored: &StoredModel) -> Result<TermGraphs> {
    derive_topology(stored, Derivation::Graph)
}

/// Typed device and domain rows before external cables attach.
pub(super) fn device_rows(stored: &StoredModel) -> Result<Vec<super::local_graph::TermRows>> {
    let graph = derive_topology(stored, Derivation::Devices)?;
    super::local_graph::rows_with_logical_incidence(&stored.model, &graph)
}

/// Device forwarding and internal logical adjacency before external cables attach.
pub(super) fn device_graph(stored: &StoredModel) -> Result<super::local_graph::LocalGraphs> {
    device_graph_from_rows(device_rows(stored)?, stored.model.root)
}

pub(super) fn device_graph_from_rows(
    mut rows: Vec<super::local_graph::TermRows>,
    root: TermKey,
) -> Result<super::local_graph::LocalGraphs> {
    // Membership is already checked against physical terminals. It contributes no
    // adjacency or degree. Importing it here would expose every member as a child port.
    for term in &mut rows {
        term.domains.clear();
    }
    super::local_graph::LocalGraphs::from_owned_rows(rows, i64::from(root.0))
}

fn derive_topology(stored: &StoredModel, mode: Derivation<'_>) -> Result<TermGraphs> {
    let mut derived = derive_parts(stored, mode)?.graph;
    if stored
        .producer
        .contains_key(crate::model_store::ELABORATION_FACT)
    {
        super::internal::rederive_physical_topology(stored, &mut derived)?;
    }
    Ok(derived)
}

/// Produce the graph and the cable paths the specification folds will use.
#[cfg(all(test, feature = "verilog"))]
pub(crate) fn derive_build_graph(
    stored: &StoredModel,
    local_modes: Option<super::folds::LocalCableModePlan>,
) -> Result<(TermGraphs, CablePaths)> {
    let empty = BTreeSet::new();
    let types = local_modes.as_ref().map_or(&empty, |plan| &plan.types);
    let parts = derive_parts(stored, Derivation::Build(types))?;
    let mut paths = parts.cable_paths.context("build cable paths")?;
    paths.local_modes = local_modes;
    Ok((parts.graph, paths))
}

fn packed_edge_rows(term: TermKey, runs: &[EdgeRun]) -> impl Iterator<Item = Vec<Val>> + '_ {
    runs.iter().scan(0, move |id, run| {
        let row = run.row(i64::from(term.0), *id);
        *id += run.n as i64 * run.outer as i64;
        Some(row)
    })
}

/// [`derive`]: the closed links (`tg_chain` and the `link` rows of `tg_name`, `chains.rs`) are
/// part of every derivation, composed as runs of families.
pub fn derive_with_chains(stored: &StoredModel) -> Result<TermGraphs> {
    derive(stored)
}

/// The closed links of every term on their proved placement axes, with unit
/// keys and lane elections from the original ordered cable contacts.
pub fn closed_families_of(
    stored: &StoredModel,
) -> Result<BTreeMap<TermKey, Vec<super::chains::NativeClosedFamily>>> {
    use super::chains::native_families::NativeFamilies;
    Ok(ordered_closed_families_of(stored)?
        .into_iter()
        .map(|(term, rows)| (term, NativeFamilies::take(&stored.model, term, rows)))
        .collect())
}

/// The original affine projections in cable contact and writer order. Use
/// these where the order of visits is part of the result.
pub fn ordered_closed_families_of(
    stored: &StoredModel,
) -> Result<BTreeMap<TermKey, Vec<super::chains::ClosedFamily>>> {
    let edges = derive_parts(stored, Derivation::Edges)?.edges;
    Ok(closed_families_from_runs(&stored.model, &edges)?.0)
}

pub(super) fn compact_closed_families_of(
    stored: &StoredModel,
) -> Result<BTreeMap<TermKey, ClosedFamilies>> {
    let edges = derive_parts(stored, Derivation::Edges)?.edges;
    Ok(
        closed_families_compact_from_runs(&stored.model, &edges, stored.bundles_derived_routes())?
            .0,
    )
}

enum Derivation<'a> {
    Devices,
    Edges,
    Graph,
    #[cfg(all(test, feature = "verilog"))]
    Build(&'a BTreeSet<TermKey>),
    #[cfg(not(all(test, feature = "verilog")))]
    #[allow(dead_code)]
    _Phantom(std::marker::PhantomData<&'a ()>),
}

struct DerivedParts {
    graph: TermGraphs,
    edges: BTreeMap<TermKey, Vec<EdgeRun>>,
    #[cfg(all(test, feature = "verilog"))]
    cable_paths: Option<CablePaths>,
}

fn derive_parts(stored: &StoredModel, derivation: Derivation<'_>) -> Result<DerivedParts> {
    let model = &stored.model;
    let clock = std::time::Instant::now();
    let lap = |what: &str, _edges: usize| {
        super::stage_mark(&format!("derive {what}"), clock);
    };
    let mut out = TermGraphs::default();
    let sibling_layout = crate::model_store::SIBLING_CHAIN_LAYOUT;
    let root = i64::from(model.root.0);
    let pack_siblings = stored.packs_sibling_chains();
    if pack_siblings {
        out.set_term_fact(root, sibling_layout, "true".into());
    }
    // Whether the design has an internal topology view (some term holds a row of its tables):
    // it decides which devices are NVLink envelopes.
    let view = model
        .rows
        .keys()
        .any(|k| k.table.name().starts_with("internal_topology."));
    let mut info: BTreeMap<TermKey, PartInfo> = BTreeMap::new();
    for term in model.terms.keys() {
        info.insert(*term, part_info(stored, *term, view)?);
    }
    lap("part info", 0);
    let src = ModelSource::new(model, model);
    let mut cable_types = BTreeMap::<_, CableTypeRow>::new();
    for &term in model.terms.keys() {
        if let Some((_, row)) = model.rows_of(term, Table::CableTypes).next() {
            let row = serde_json::from_value(row.clone())
                .with_context(|| format!("the cable type row of term {}", term.0))?;
            cable_types.insert(term, row);
        }
    }
    // The edges each term holds, in emission order: forwarding, cables, exits. They are stored
    // as runs.
    let mut edges = Edges::default();
    let mut own: BTreeMap<TermKey, Counts> = BTreeMap::new();
    for (term, part) in &info {
        let t = Val::Int(i64::from(term.0));
        let mut counts = Counts::new();
        for (id, pin) in &part.ports {
            out.push(
                "tg_name",
                name_row(i64::from(term.0), id, "pin", i64::from(*pin)),
            );
        }
        if part.is_device() {
            let n = part.ports.len() as i64;
            for (idx, (_, pin)) in part.ports.iter().enumerate() {
                out.push(
                    "tg_vertex",
                    vec![
                        t.clone(),
                        Val::Int(idx as i64),
                        Val::text("port"),
                        Val::Int(0),
                        Val::Int(i64::from(*pin)),
                        Val::text(""),
                        Val::Int(
                            (if part.crossbar { 0 } else { TERMINAL })
                                | if part.kind == "switch" { SWITCHING } else { 0 }
                                | if part.nvlink_pins.contains(pin) {
                                    NVLINK_PORT
                                } else {
                                    0
                                }
                                | if part.nvswitch { NVSWITCH_PORT } else { 0 },
                        ),
                    ],
                );
                if part.crossbar {
                    edges.list(*term).push(Edge::new(
                        "forwarding",
                        Link::None,
                        End::new("", idx as i64),
                        End::new("", n),
                    ));
                }
            }
            if part.crossbar {
                out.push(
                    "tg_vertex",
                    vec![
                        t.clone(),
                        Val::Int(n),
                        Val::text("forwarding"),
                        Val::Int(0),
                        Val::Null,
                        Val::text(""),
                        Val::Int(
                            (if n >= 3 { HUB } else { 0 })
                                | if part.kind == "switch" { SWITCHING } else { 0 },
                        ),
                    ],
                );
            }
            counts.insert("vertex.port".to_owned(), n as u128);
            if part.crossbar {
                counts.insert("vertex.forwarding".to_owned(), 1);
                counts.insert("edge.forwarding".to_owned(), n as u128);
            }
            counts.insert(format!("device.{}", part.kind), 1);
            if part.envelope && !part.crossbar {
                // The ports an NVLink chip inside the envelope owns (the export chain of the
                // port ends at the chip) join that chip's `#crossbar`.
                let exports = src.exports(*term)?;
                let mut edge = 0i64;
                for (idx, (_, pin)) in part.ports.iter().enumerate() {
                    if !exports.contains_key(pin) {
                        continue;
                    }
                    let leaf = canonical(
                        &src,
                        *term,
                        &Pinned {
                            chain: Vec::new(),
                            pin: LocalPin(*pin),
                        },
                    )?;
                    let at = *terms_along(&src, *term, &leaf.chain)
                        .last()
                        .expect("a part");
                    if !info.get(&at).is_some_and(|p| p.chip) {
                        continue;
                    }
                    let chain: Vec<u32> = leaf.chain.iter().map(|c| c.0).collect();
                    edges.list(*term).push(Edge::new(
                        "forwarding",
                        Link::None,
                        End::new("", idx as i64),
                        End::at(&chain, 0),
                    ));
                    edge += 1;
                }
                if edge > 0 {
                    *counts.entry("edge.forwarding".to_owned()).or_default() += edge as u128;
                }
            }
        }
        if part.chip {
            out.push(
                "tg_vertex",
                vec![
                    t.clone(),
                    Val::Int(0),
                    Val::text("forwarding"),
                    Val::Int(0),
                    Val::Null,
                    Val::text(""),
                    Val::Int(HUB),
                ],
            );
            counts.insert("vertex.forwarding".to_owned(), 1);
        }
        if part.kind == "cable" && !matches!(derivation, Derivation::Devices) {
            let label = &model.terms[term].label;
            let lanes = match model.rows_of(*term, Table::CableTypes).next() {
                Some((_, row)) => {
                    let row: CableTypeRow = serde_json::from_value(row.clone())
                        .with_context(|| format!("the cable type row of {label}"))?;
                    row.ends.first().map_or(0, |end| end.pins.len())
                }
                None => 0,
            };
            counts.insert(format!("cable:{label}"), 1);
            counts.insert(format!("cable.lanes:{label}"), lanes as u128);
        }
        // The links of an internal topology a term authors: one edge each (the rows are the
        // term's, one set per placement).
        let links = model.rows_of(*term, Table::TopoLogicalLinks).count();
        if links > 0 {
            counts.insert("edge.internal_link".to_owned(), links as u128);
        }
        own.insert(*term, counts);
    }

    // The cells and the cable cells of each term.
    for term in model.terms.keys() {
        let t = Val::Int(i64::from(term.0));
        type DeviceKey = (String, String, i64, &'static str);
        let mut devices: Vec<(i64, i64, DeviceKey)> = Vec::new();
        for (idx, cell) in model.cells_of(*term).iter().enumerate() {
            // The cell names are the cells table's: no `cell` rows of `tg_name` (they would
            // mirror it one to one).
            let child = info.get(&cell.child).with_context(|| {
                format!(
                    "cell {} places term {}, which is not a term",
                    cell.name, cell.child.0
                )
            })?;
            if !child.kind.is_empty() {
                // Cells in a row with the same part kind, specification, port count and shape
                // are one row (the run of a line or an array of identical devices).
                let key = (
                    child.kind.clone(),
                    cell.specification.clone().unwrap_or_default(),
                    child.ports.len() as i64,
                    if child.crossbar { "forwarding" } else { "none" },
                );
                match devices.last_mut() {
                    Some((first, n, last_key)) if *last_key == key && *first + *n == idx as i64 => {
                        *n += 1;
                    }
                    _ => devices.push((idx as i64, 1, key)),
                }
            }
        }
        for (first, n, (kind, spec, ports, shape)) in devices {
            out.push(
                "tg_device",
                vec![
                    t.clone(),
                    Val::Int(first),
                    Val::Int(n),
                    Val::text(kind),
                    Val::text(spec),
                    Val::Int(ports),
                    Val::text(shape),
                ],
            );
        }
        if matches!(derivation, Derivation::Devices) {
            continue;
        }
        // The cable cells in cell order, so that the lanes of a line of cells are consecutive.
        let mut cables: Vec<(u32, &str, CableRow)> = Vec::new();
        for (key, row) in model.rows_of(*term, Table::Cables) {
            let row: CableRow = serde_json::from_value(row.clone())
                .with_context(|| format!("cable row {key} of term {}", term.0))?;
            cables.push((row.cell, key, row));
        }
        cables.sort_by(|x, y| (x.0, x.1).cmp(&(y.0, y.1)));
        let rows: Vec<CableRow> = cables.into_iter().map(|(_, _, row)| row).collect();
        let list = edges.list(*term);
        cable_edges(
            &rows,
            &|cell| {
                model
                    .cells_of(*term)
                    .get(cell as usize)
                    .and_then(|cell| cable_types.get(&cell.child))
            },
            &mut |edge| list.push(edge),
        )?;
    }

    lap("cells and cables", 0);
    if !matches!(derivation, Derivation::Devices) {
        exit_rows(model, &mut edges)?;
    }
    lap("exit rows", 0);
    let edges = edges.finish();
    #[cfg(all(test, feature = "verilog"))]
    let mut cable_paths = None;
    let build_graph = match derivation {
        Derivation::Graph => true,
        #[cfg(all(test, feature = "verilog"))]
        Derivation::Build(_) => true,
        _ => false,
    };
    if build_graph {
        let (families, _) =
            closed_families_compact_from_runs(model, &edges, stored.bundles_derived_routes())?;
        lap("closed cable families", 0);
        let paths = match derivation {
            #[cfg(all(test, feature = "verilog"))]
            Derivation::Build(local_types) => CablePaths::with_local_modes(
                families,
                local_types,
                stored.uses_packed_cable_names(),
            )?,
            _ => CablePaths::new(families)?,
        };
        lap("cable cell runs", 0);
        match derivation {
            #[cfg(all(test, feature = "verilog"))]
            Derivation::Build(_) => {
                cable_paths = Some(paths.append_build_chain_rows(
                    model,
                    stored.uses_authored_chain_coordinates(),
                    stored.uses_packed_cable_names(),
                    pack_siblings,
                    &mut out,
                )?);
            }
            _ => {
                paths
                    .chain_rows(
                        model,
                        stored.uses_authored_chain_coordinates(),
                        stored.uses_packed_cable_names(),
                        pack_siblings,
                    )?
                    .append_to(&mut out);
            }
        }
        lap("chains", 0);
        lap("chain rows", 0);
    }
    if !matches!(derivation, Derivation::Edges) {
        for (&term, runs) in &edges {
            for row in packed_edge_rows(term, runs) {
                out.push("tg_edge", row);
            }
        }
    }

    lap("edge rows", 0);
    // Counts below one placement, composed over cells.
    let mut memo: BTreeMap<TermKey, Counts> = BTreeMap::new();
    for term in model.terms.keys() {
        let total = total(model, &own, *term, &mut memo, 0)?;
        for (what, n) in total {
            if n > 0 {
                out.push(
                    "tg_count",
                    vec![
                        Val::Int(i64::from(term.0)),
                        Val::text(what),
                        Val::text(""),
                        Val::Int(i64::try_from(n).context("a count over 2^63")?),
                    ],
                );
            }
        }
    }
    lap("counts", 0);
    push_domain_rows(model, &mut out)?;
    lap("domain rows", 0);
    Ok(DerivedParts {
        graph: out,
        edges,
        #[cfg(all(test, feature = "verilog"))]
        cable_paths,
    })
}

/// The `tg_domain` rows: the boxes of member terminals of every reachability domain class
/// (`domains::domain_table`), each with the face pin of its terminal on the part it ends on.
fn push_domain_rows(model: &Model, out: &mut TermGraphs) -> Result<()> {
    use crate::build::wiring::Structure;
    let table = crate::build::domains::domain_pin_table(model, model)?;
    let mut ord: BTreeMap<(TermKey, usize), i64> = BTreeMap::new();
    for row in table {
        let end = row.levels.last().map_or(row.term, |hop| {
            model.child(hop.parent, crate::build::LocalCell(hop.run.start))
        });
        // A domain can name terminals outside the device's fabric ports. Use the part's face
        // rows, whose pins are the indices carried by both port and terminal vertices.
        let pin = model
            .rows_of(end, Table::Faces)
            .find(|(id, _)| crate::build::domains::terminal_id_matches(id, &row.tail))
            .and_then(|(_, face)| face["pin"].as_i64())
            .with_context(|| {
                format!(
                    "domain {} member {} has no face pin in term {}",
                    row.domain, row.tail, end.0
                )
            })?;
        let join = |f: &dyn Fn(&crate::build::placement_runs::Hop) -> u32| {
            row.levels
                .iter()
                .map(|hop| f(hop).to_string())
                .collect::<Vec<_>>()
                .join("/")
        };
        let at = ord.entry((row.term, row.domain)).or_insert(0);
        out.push(
            "tg_domain",
            vec![
                Val::Int(i64::from(row.term.0)),
                Val::Int(i64::try_from(row.domain)?),
                Val::Int(*at),
                Val::Int(0),
                Val::Int(i64::try_from(row.domain)?),
                Val::text(join(&|hop| hop.run.start)),
                Val::text(join(&|hop| hop.run.end - 1)),
                Val::Int(pin),
                Val::Int(pin),
                Val::Int(1),
                Val::text(""),
            ],
        );
        *at += 1;
    }
    Ok(())
}

/// Sorted disjoint `[lo, hi)` bit intervals per port name.
#[derive(Default)]
struct PortBitRanges(BTreeMap<String, Vec<std::ops::Range<u64>>>);

impl PortBitRanges {
    fn insert(&mut self, port: &str, mut span: std::ops::Range<u64>) {
        if span.start >= span.end {
            return;
        }
        let ranges = if let Some(ranges) = self.0.get_mut(port) {
            ranges
        } else {
            self.0.insert(port.to_owned(), vec![span]);
            return;
        };
        let first = ranges.partition_point(|old| old.end < span.start);
        let last = ranges.partition_point(|old| old.start <= span.end);
        if first < last {
            span.start = span.start.min(ranges[first].start);
            span.end = span.end.max(ranges[last - 1].end);
        }
        ranges.splice(first..last, std::iter::once(span));
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Piecewise-linear `bit -> (LocalNet, net_offset)` segments for one port of a child term,
/// preserving the first-matching-stub semantics of `PinsOf.stubs`.
struct StubPiece {
    bits: std::ops::Range<u64>,
    net: LocalNet,
    net_offset: u64,
}

fn child_port_pieces(pins: &crate::build::internal::PinsOf, port: &str) -> Vec<StubPiece> {
    let stubs: Vec<_> = pins
        .stubs
        .iter()
        .filter(|s| s.port == port && s.len > 0)
        .collect();
    if stubs.is_empty() {
        return Vec::new();
    }
    if stubs.len() == 1 {
        let s = stubs[0];
        return vec![StubPiece {
            bits: s.offset..s.offset + s.len,
            net: s.net,
            net_offset: s.net_offset,
        }];
    }
    let mut cuts = Vec::with_capacity(2 * stubs.len());
    for s in &stubs {
        cuts.push(s.offset);
        cuts.push(s.offset + s.len);
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut pieces: Vec<StubPiece> = Vec::new();
    for pair in cuts.windows(2) {
        let (lo, hi) = (pair[0], pair[1]);
        if lo >= hi {
            continue;
        }
        let Some(s) = stubs
            .iter()
            .copied()
            .find(|s| s.offset <= lo && lo < s.offset + s.len)
        else {
            continue;
        };
        let net_offset = s.net_offset + (lo - s.offset);
        if let Some(prev) = pieces.last_mut().filter(|prev| {
            prev.bits.end == lo
                && prev.net == s.net
                && prev.net_offset + (prev.bits.end - prev.bits.start) == net_offset
        }) {
            prev.bits.end = hi;
        } else {
            pieces.push(StubPiece {
                bits: lo..hi,
                net: s.net,
                net_offset,
            });
        }
    }
    pieces
}

/// `tg_edge` rows of kind `exit`: for a term `P` and each of its cells `c` (of term `T`), each
/// port bit of `T` that a cable lane inside `T` leaves through (or that an exit row of `T`'s own
/// cells leaves `T` through), where the net of `P` that bit continues in leads: the terminals
/// below `P` on that net (`a_path` = `c`, `a_vertex` = the bit, `link` = the port, `b` = the
/// terminal as `(cell path below P, pin)`), and the ports of `P` the net leaves it through as
/// `^port` and a bit, which `P`'s own parent resolves in turn. Resolved across maximal contiguous
/// wire-run sections so whole multi-lane ports and trunks resolve in O(runs) instead of per bit.
fn exit_rows(model: &Model, edges: &mut Edges) -> Result<()> {
    let src = ModelSource::new(model, model);
    let mut sections = crate::build::wiring::NetSections::uncounted();
    let mut needs: BTreeMap<TermKey, PortBitRanges> = BTreeMap::new();
    let mut child_stubs: HashMap<(TermKey, String), Vec<StubPiece>> = HashMap::new();
    for term in terms_bottom_up(model) {
        let mut wanted = PortBitRanges::default();
        for (key, row) in model.rows_of(term, Table::Cables) {
            let row: CableRow = serde_json::from_value(row.clone())
                .with_context(|| format!("cable row {key} of term {}", term.0))?;
            for end in row.ends.iter().flatten() {
                if end.terminal.is_none() {
                    if let Some((port, bit)) = end.exits.first() {
                        wanted.insert(port, *bit..*bit + 1);
                    }
                }
            }
        }
        let list = edges.list(term);
        let pins = src.pins(term)?;
        let mut parent_stubs_by_net: HashMap<
            LocalNet,
            (Vec<u64>, Vec<&crate::build::internal::Stub>),
        > = HashMap::new();
        for stub in pins.stubs.iter().filter(|s| s.len > 0) {
            let entry = parent_stubs_by_net.entry(stub.net).or_default();
            entry.0.push(stub.net_offset);
            entry.0.push(stub.net_offset + stub.len);
            entry.1.push(stub);
        }
        for (cuts, _) in parent_stubs_by_net.values_mut() {
            cuts.sort_unstable();
            cuts.dedup();
        }
        for (c, cell) in model.cells_of(term).iter().enumerate() {
            let Some(port_ranges) = needs.get(&cell.child) else {
                continue;
            };
            let cell_id = LocalCell(c as u32);
            let cell_text = c.to_string();
            for (port, ranges) in &port_ranges.0 {
                let key = (cell.child, port.clone());
                if !child_stubs.contains_key(&key) {
                    let inner = src.pins(cell.child)?;
                    let pieces = child_port_pieces(&inner, port);
                    child_stubs.insert(key.clone(), pieces);
                }
                let pieces = &child_stubs[&key];
                if pieces.is_empty() {
                    continue;
                }
                let link_val = Link::Text(port.clone());
                for range in ranges {
                    let first_piece = pieces.partition_point(|p| p.bits.end <= range.start);
                    for piece in &pieces[first_piece..] {
                        if piece.bits.start >= range.end {
                            break;
                        }
                        let mut bit = range.start.max(piece.bits.start);
                        let limit = range.end.min(piece.bits.end);
                        while bit < limit {
                            let rem = limit - bit;
                            let inner_net = piece.net;
                            let inner_offset = piece.net_offset + (bit - piece.bits.start);
                            let at = pins.up_runs.partition_point(|r| {
                                (r.cell, r.class, r.lo) <= (cell_id, inner_net, inner_offset)
                            });
                            let covering_up = at
                                .checked_sub(1)
                                .and_then(|i| pins.up_runs.get(i))
                                .filter(|r| {
                                    r.cell == cell_id
                                        && r.class == inner_net
                                        && inner_offset < r.lo + r.len
                                });
                            let Some(up) = covering_up else {
                                let skip = pins
                                    .up_runs
                                    .get(at)
                                    .filter(|r| r.cell == cell_id && r.class == inner_net)
                                    .map_or(rem, |r| (r.lo - inner_offset).min(rem));
                                bit += skip.max(1);
                                continue;
                            };
                            let parent_net = up.net;
                            let parent_offset = up.offset + (inner_offset - up.lo);
                            let up_avail = (up.lo + up.len - inner_offset).min(rem);
                            let (stub_avail, covering_parent_stubs) =
                                if let Some((cuts, net_stubs)) =
                                    parent_stubs_by_net.get(&parent_net)
                                {
                                    let idx = cuts.partition_point(|&x| x <= parent_offset);
                                    let avail = cuts.get(idx).map_or(up_avail, |&next| {
                                        (next - parent_offset).min(up_avail)
                                    });
                                    (avail, net_stubs.as_slice())
                                } else {
                                    (up_avail, &[][..])
                                };

                            let section_hit = sections
                                .terminals_with_bounds(&src, term, &[], parent_net, parent_offset)
                                .and_then(|(bounds, raw_ends)| {
                                    let width = stub_avail.min(bounds.end - parent_offset);
                                    let export_free = raw_ends.iter().all(|end| {
                                        u64::from(end.pin.0)
                                            .checked_add(width)
                                            .is_some_and(|hi| hi <= u64::from(u32::MAX))
                                            && src
                                                .exports(crate::build::wiring::Structure::term_at(
                                                    &src, term, &end.chain,
                                                ))
                                                .is_ok_and(|e| e.is_empty())
                                    });
                                    export_free.then_some((width, raw_ends))
                                });

                            if let Some((width, raw_ends)) = section_hit {
                                let mut found: BTreeSet<Resolved> = BTreeSet::new();
                                for end in attached(&src, term, raw_ends)? {
                                    if !is_end(end.kind) || end.kind == ComponentKind::Cable {
                                        continue;
                                    }
                                    if let Some(outer) = end.outer {
                                        found.insert(Resolved::Terminal(outer.chain, outer.pin));
                                    }
                                }
                                for stub in covering_parent_stubs {
                                    if stub.net_offset <= parent_offset
                                        && parent_offset < stub.net_offset + stub.len
                                    {
                                        found.insert(Resolved::Exit(
                                            stub.port.clone(),
                                            stub.offset + (parent_offset - stub.net_offset),
                                        ));
                                    }
                                }
                                for end in &found {
                                    if let Resolved::Exit(out_port, out_bit) = end {
                                        wanted.insert(out_port, *out_bit..*out_bit + width);
                                    }
                                }
                                if found.len() == 1 {
                                    let end = found.into_iter().next().unwrap();
                                    let b = match &end {
                                        Resolved::Terminal(chain, pin) => {
                                            let chain: Vec<u32> =
                                                chain.iter().map(|c| c.0).collect();
                                            End::at(&chain, i64::from(pin.0))
                                        }
                                        Resolved::Exit(out_port, out_bit) => {
                                            End::new(&format!("^{out_port}"), *out_bit as i64)
                                        }
                                    };
                                    let lb = b.comps.len();
                                    let first_edge = Edge::new(
                                        "exit",
                                        link_val.clone(),
                                        End::new(&cell_text, bit as i64),
                                        b,
                                    );
                                    // fields: [a.comps(1), a.vertex, b.comps(lb), b.vertex, link, lane]
                                    let mut step = vec![0i64; 1 + 1 + lb + 1 + 2];
                                    step[1] = 1;
                                    step[2 + lb] = 1;
                                    list.push_linear(first_edge, width, &step);
                                } else if !found.is_empty() {
                                    for delta in 0..width {
                                        for end in &found {
                                            let b = match end {
                                                Resolved::Terminal(chain, pin) => {
                                                    let chain: Vec<u32> =
                                                        chain.iter().map(|c| c.0).collect();
                                                    End::at(&chain, i64::from(pin.0) + delta as i64)
                                                }
                                                Resolved::Exit(out_port, out_bit) => End::new(
                                                    &format!("^{out_port}"),
                                                    (*out_bit + delta) as i64,
                                                ),
                                            };
                                            list.push(Edge::new(
                                                "exit",
                                                link_val.clone(),
                                                End::new(&cell_text, (bit + delta) as i64),
                                                b,
                                            ));
                                        }
                                    }
                                }
                                bit += width;
                            } else {
                                let ends =
                                    resolve_exit(&src, term, &pins, cell_id, (inner_net, inner_offset))
                                        .with_context(|| {
                                            format!(
                                                "port {port} bit {bit} of cell {} of term {} reaches no net",
                                                cell.name, term.0
                                            )
                                        })?;
                                for end in ends {
                                    let b = match &end {
                                        Resolved::Terminal(chain, pin) => {
                                            let chain: Vec<u32> =
                                                chain.iter().map(|c| c.0).collect();
                                            End::at(&chain, i64::from(pin.0))
                                        }
                                        Resolved::Exit(out_port, out_bit) => {
                                            wanted.insert(out_port, *out_bit..*out_bit + 1);
                                            End::new(&format!("^{out_port}"), *out_bit as i64)
                                        }
                                    };
                                    list.push(Edge::new(
                                        "exit",
                                        link_val.clone(),
                                        End::new(&cell_text, bit as i64),
                                        b,
                                    ));
                                }
                                bit += 1;
                            }
                        }
                    }
                }
            }
        }
        if !wanted.is_empty() {
            needs.insert(term, wanted);
        }
    }
    Ok(())
}

/// The edges of each term in emission order, packed while the emitter still holds each edge.
#[derive(Default)]
struct Edges(BTreeMap<TermKey, EdgePacker>);

impl Edges {
    fn list(&mut self, term: TermKey) -> &mut EdgePacker {
        self.0
            .entry(term)
            .or_insert_with(|| EdgePacker::new(i64::from(term.0)))
    }

    fn finish(self) -> BTreeMap<TermKey, Vec<EdgeRun>> {
        self.0
            .into_iter()
            .map(|(term, edges)| (term, edges.finish_runs()))
            .collect()
    }
}

/// The terms in post-order: a term after every term its cells place.
pub(super) fn terms_bottom_up(model: &Model) -> Vec<TermKey> {
    let mut order: Vec<TermKey> = Vec::with_capacity(model.terms.len());
    let mut seen: BTreeSet<TermKey> = BTreeSet::new();
    let mut stack: Vec<(TermKey, bool)> = model.terms.keys().rev().map(|t| (*t, false)).collect();
    while let Some((term, expanded)) = stack.pop() {
        if expanded {
            order.push(term);
            continue;
        }
        if !seen.insert(term) {
            continue;
        }
        stack.push((term, true));
        for cell in model.cells_of(term) {
            if !seen.contains(&cell.child) {
                stack.push((cell.child, false));
            }
        }
    }
    order
}

/// What a port bit of a cell resolves to in its parent.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Resolved {
    /// A terminal below the parent: the cells down to the part and its pin.
    Terminal(Vec<LocalCell>, LocalPin),
    /// A port bit of the parent itself.
    Exit(String, u64),
}

/// Bit `bit` of port `port` of the child `child` at cell `cell` of `parent`: the net of `parent`
/// it continues in, the terminals behind that net below `parent` (the cables on the net are not
/// ends) and the ports of `parent` it leaves through. Empty when the port bit is not on a net of
/// `parent` or of `child`.
fn resolve_exit(
    src: &ModelSource<'_>,
    parent: TermKey,
    pins: &crate::build::internal::PinsOf,
    cell: LocalCell,
    inner: (LocalNet, u64),
) -> Result<Vec<Resolved>> {
    let (net, offset) = inner;
    let Some((net, offset)) = pins.net_above(cell, net, offset) else {
        return Ok(Vec::new());
    };
    let all = resolve_net_in(src, parent, net, offset)?
        .into_iter()
        .map(|(chain, pin)| crate::build::wiring::Pinned { chain, pin })
        .collect();
    let mut found: BTreeSet<Resolved> = BTreeSet::new();
    for end in attached(src, parent, all)? {
        if !is_end(end.kind) || end.kind == ComponentKind::Cable {
            continue;
        }
        if let Some(outer) = end.outer {
            found.insert(Resolved::Terminal(outer.chain, outer.pin));
        }
    }
    for stub in &pins.stubs {
        if stub.net == net && stub.net_offset <= offset && offset < stub.net_offset + stub.len {
            found.insert(Resolved::Exit(
                stub.port.clone(),
                stub.offset + (offset - stub.net_offset),
            ));
        }
    }
    Ok(found.into_iter().collect())
}

fn total(
    model: &Model,
    own: &BTreeMap<TermKey, Counts>,
    term: TermKey,
    memo: &mut BTreeMap<TermKey, Counts>,
    depth: usize,
) -> Result<Counts> {
    if let Some(done) = memo.get(&term) {
        return Ok(done.clone());
    }
    if depth > 10_000 {
        bail!("the cells of term {} are cyclic", term.0);
    }
    let mut counts = own.get(&term).cloned().unwrap_or_default();
    for cell in model.cells_of(term) {
        for (what, n) in total(model, own, cell.child, memo, depth + 1)? {
            *counts.entry(what).or_default() += n;
        }
    }
    memo.insert(term, counts.clone());
    Ok(counts)
}

/// Hold `stored.graph` to the derivation: the derived tables (`tg_vertex`, `tg_edge`, `tg_device`,
/// `tg_name`, `tg_chain`, `tg_count`, `tg_domain`, and `tg_internal_link`) must equal the stored
/// ones, row for row. `Err` names the first table that differs.
pub fn hold_to_derivation(stored: &StoredModel) -> Result<()> {
    let derived = derive(stored)?;
    for name in [
        "tg_vertex",
        "tg_edge",
        "tg_device",
        "tg_name",
        "tg_chain",
        "tg_count",
        "tg_domain",
        "tg_internal_link",
    ] {
        let mut have: Vec<&Vec<Val>> = stored.graph.raw(name).iter().collect();
        let mut want: Vec<&Vec<Val>> = derived.raw(name).iter().collect();
        have.sort();
        want.sort();
        if have != want {
            bail!(
                "the stored graph table {name} differs from the derivation from the rows \
                 ({} stored, {} derived)",
                have.len(),
                want.len()
            );
        }
    }
    Ok(())
}
