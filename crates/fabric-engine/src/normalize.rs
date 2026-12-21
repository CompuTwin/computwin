//! RT-ARCH-814 step 4a: the grouping producer, the expansion and the equality check between them.
//!
//! [`normalize`] regroups today's flat `FabricDef` by block term (see `fabric_model::normalized`);
//! [`expand`] and [`expand_stream`] turn the rows back into the flat model, recomputing absolute
//! paths, `sibling_order`, `traversal_order` and the flat order of every list. Nothing in the
//! build reads this yet: it is the oracle that the rows are lossless, and the measurement of how
//! local the model is.
//!
//! Ownership. Every flat record is owned by the deepest placement that is a prefix of every
//! hierarchy path it names (a record naming a cable's authored path and both its ends is owned by
//! the placement holding all three, so a cross-block cable lands at the owning ancestor). Hierarchy
//! nodes are owned by their parent. Strings under the owner are stored relative to it.
use crate::placement_frame::{Axes, Frame};
use crate::verilog_placement::Placed;
use anyhow::{bail, ensure, Context, Result};
use fabric_model::normalized::*;
use fabric_model::FabricDef;
use fabric_verilog::{block_tree::BlockTree, constraints::ConstraintSet, identity::HierarchyPath};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

// ---------------------------------------------------------------------------------------------
// The locality report

/// A count with one example.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KindStat {
    pub count: u64,
    pub example: String,
}

impl KindStat {
    fn bump(&mut self, example: impl FnOnce() -> String) {
        if self.count == 0 {
            self.example = example();
        }
        self.count += 1;
    }
}

/// A placement that could not share its term's rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantNote {
    pub term: String,
    pub placement: String,
    pub reason: String,
}

/// How local the flat model is: what differs between placements of one term, by kind.
#[derive(Debug, Clone, Default)]
pub struct LocalityReport {
    /// Records of the flat model (list elements, map entries, root entries).
    pub flat_records: u64,
    /// Placement-dependent content by kind: leaf differences stored as overrides (position, rack
    /// U, scope name, cable id), and rows whose flat counters were dropped.
    pub kinds: BTreeMap<ChangeKind, KindStat>,
    /// Field-level differences that are none of the kinds, by `table:pointer`. A test failure.
    pub other_fields: BTreeMap<String, KindStat>,
    /// Placements that became variant terms because their rows differ structurally or in an
    /// unclassified field.
    pub variants: Vec<VariantNote>,
    /// Tables whose flat order the rows cannot reproduce (each row stores its rank).
    pub stored_orders: Vec<Table>,
    /// Cable ids that differ between placements and are therefore not path-derived.
    pub unrecomputable_cable_ids: u64,
    /// `PlacementFrames` rows: one per `RT_POSITION_MM` clause, once per authoring term.
    pub frame_rows: u64,
    /// Rack rows whose `position_3d` a frame derives (the field is stored as null).
    pub frame_covered_racks: u64,
    /// The `Position` overrides of rack `position_3d` the frames replaced: what the model held
    /// before 4b.3b for the same design (racks of a term that differ from its base placement).
    pub position_overrides_replaced: u64,
}

impl LocalityReport {
    /// Print one `stage_timing` mark per fact (silent unless `COMPUTWIN_STAGE_TIMING` is set).
    pub fn print(&self, label: &str, stats: &ModelStats) {
        let mark = fabric_model::stage_timing::mark;
        mark(&format!(
            "normalize {label} flat_records={} terms={} variant_terms={} placements={} overrides={} rows={} root_entries={}",
            self.flat_records, stats.terms, stats.variant_terms, stats.placements, stats.overrides,
            stats.rows, stats.root_entries
        ));
        mark(&format!(
            "normalize_frames {label} frame_rows={} covered_racks={} position_overrides_replaced={}",
            self.frame_rows, self.frame_covered_racks, self.position_overrides_replaced
        ));
        for (kind, stat) in &self.kinds {
            mark(&format!(
                "normalize_locality {label} kind={} count={} example={}",
                kind.label(),
                stat.count,
                stat.example
            ));
        }
        for (field, stat) in &self.other_fields {
            mark(&format!(
                "normalize_locality {label} kind=other field={field} count={} example={}",
                stat.count, stat.example
            ));
        }
        for table in &self.stored_orders {
            mark(&format!(
                "normalize_locality {label} kind=stored_order table={}",
                table.name()
            ));
        }
        for variant in self.variants.iter().take(20) {
            mark(&format!(
                "normalize_locality {label} variant term={} placement={} reason={}",
                variant.term, variant.placement, variant.reason
            ));
        }
        for (table, count) in &stats.rows_by_table {
            mark(&format!(
                "normalize_rows {label} table={table} rows={count}"
            ));
        }
    }

    /// The report as lines, for a test or a ticket.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for (kind, stat) in &self.kinds {
            lines.push(format!(
                "{} count={} example={}",
                kind.label(),
                stat.count,
                stat.example
            ));
        }
        for (field, stat) in &self.other_fields {
            lines.push(format!(
                "other {field} count={} example={}",
                stat.count, stat.example
            ));
        }
        for table in &self.stored_orders {
            lines.push(format!("stored_order {}", table.name()));
        }
        lines.push(format!(
            "frames rows={} covered_racks={} position_overrides_replaced={}",
            self.frame_rows, self.frame_covered_racks, self.position_overrides_replaced
        ));
        lines.push(format!("variants={}", self.variants.len()));
        lines
    }
}

// ---------------------------------------------------------------------------------------------
// Placements

struct Placements {
    abs: Vec<String>,
    local: Vec<String>,
    ty: Vec<String>,
    parent: Vec<Option<usize>>,
    depth: Vec<u32>,
    index: HashMap<String, usize>,
    firsts: HashSet<String>,
    /// First path segments of the top module's own cells: a path with one and no placement prefix
    /// names a device at the root, which makes the root the owner of any record naming it.
    root_firsts: HashSet<String>,
}

impl Placements {
    fn build(tree: &BlockTree) -> Result<Self> {
        let mut p = Placements {
            abs: vec![String::new()],
            local: vec![String::new()],
            ty: vec![tree.top.clone()],
            parent: vec![None],
            depth: vec![0],
            index: HashMap::new(),
            firsts: HashSet::new(),
            root_firsts: tree.types[&tree.top]
                .cells
                .iter()
                .filter_map(|cell| {
                    HierarchyPath(cell.segments.clone())
                        .canonical()
                        .split('/')
                        .next()
                        .map(str::to_owned)
                })
                .collect(),
        };
        p.walk(tree, &tree.top, &HierarchyPath::default(), 0)?;
        Ok(p)
    }

    fn walk(
        &mut self,
        tree: &BlockTree,
        ty: &str,
        path: &HierarchyPath,
        parent: usize,
    ) -> Result<()> {
        for cell in &tree.types[ty].cells {
            let child = &tree.types[&cell.module_type];
            if child.cells.is_empty() {
                continue;
            }
            let child_path = path.joined(&cell.segments);
            let abs = child_path.canonical();
            let local = HierarchyPath(cell.segments.clone()).canonical();
            ensure!(
                abs == join(&self.abs[parent], &local),
                "placement path {abs} is not its parent's path joined with {local}"
            );
            let index = self.abs.len();
            self.firsts
                .insert(abs.split('/').next().unwrap_or_default().to_owned());
            ensure!(
                self.index.insert(abs.clone(), index).is_none(),
                "two placements share the path {abs}"
            );
            self.abs.push(abs);
            self.local.push(local);
            self.ty.push(cell.module_type.clone());
            self.parent.push(Some(parent));
            self.depth.push(self.depth[parent] + 1);
            self.walk(tree, &cell.module_type, &child_path, index)?;
        }
        Ok(())
    }

    /// The deepest non-root placement that is `s` or a `/`-prefix of it.
    fn deepest(&self, s: &str) -> Option<usize> {
        let first = s.split('/').next()?;
        if !self.firsts.contains(first) {
            return None;
        }
        if let Some(&i) = self.index.get(s) {
            return Some(i);
        }
        let mut end = s.len();
        while let Some(at) = s[..end].rfind('/') {
            if let Some(&i) = self.index.get(&s[..at]) {
                return Some(i);
            }
            end = at;
        }
        None
    }

    fn lca(&self, mut a: usize, mut b: usize) -> usize {
        while self.depth[a] > self.depth[b] {
            a = self.parent[a].unwrap();
        }
        while self.depth[b] > self.depth[a] {
            b = self.parent[b].unwrap();
        }
        while a != b {
            a = self.parent[a].unwrap();
            b = self.parent[b].unwrap();
        }
        a
    }

    fn fold(&self, acc: &mut Option<usize>, s: &str) {
        match self.deepest(s) {
            Some(i) => {
                *acc = Some(match *acc {
                    None => i,
                    Some(a) => self.lca(a, i),
                });
            }
            None => {
                if s.split('/')
                    .next()
                    .is_some_and(|f| self.root_firsts.contains(f))
                {
                    *acc = Some(0);
                }
            }
        }
    }

    fn scan(&self, v: &Value, acc: &mut Option<usize>) {
        if *acc == Some(0) {
            return;
        }
        match v {
            Value::String(s) => self.fold(acc, s),
            Value::Array(items) => items.iter().for_each(|x| self.scan(x, acc)),
            Value::Object(map) => {
                for (k, x) in map {
                    self.fold(acc, k);
                    self.scan(x, acc);
                }
            }
            _ => {}
        }
    }

    /// Rebuild the path index from a model's placements.
    fn from_model(model: &Model<TermKey>) -> Self {
        let abs = model.placement_paths();
        let mut p = Placements {
            local: model.placements.iter().map(|x| x.local.clone()).collect(),
            ty: Vec::new(),
            parent: model.placements.iter().map(|x| x.parent).collect(),
            depth: Vec::with_capacity(abs.len()),
            index: HashMap::new(),
            firsts: HashSet::new(),
            root_firsts: HashSet::new(),
            abs,
        };
        for i in 0..p.abs.len() {
            let depth = p.parent[i].map_or(0, |parent| p.depth[parent] + 1);
            p.depth.push(depth);
            if i > 0 {
                p.index.insert(p.abs[i].clone(), i);
                p.firsts
                    .insert(p.abs[i].split('/').next().unwrap_or_default().to_owned());
            }
        }
        p
    }

    /// A device's `name`: its path below the nearest strictly enclosing placement, `/` as `.`.
    fn derive_name(&self, path: &str) -> String {
        let enclosing = match self.deepest(path) {
            None => 0,
            Some(i) if self.abs[i] == path => self.parent[i].unwrap_or(0),
            Some(i) => i,
        };
        let prefix = &self.abs[enclosing];
        let tail = if prefix.is_empty() {
            path
        } else {
            path.strip_prefix(prefix.as_str())
                .and_then(|t| t.strip_prefix('/'))
                .unwrap_or(path)
        };
        tail.replace('/', ".")
    }

    /// The owning placement of a record.
    fn owner(&self, table: Table, key: Option<&str>, value: &Value) -> usize {
        if table.is_hierarchy() {
            // A node belongs to its parent; its own path is the node it declares.
            return match value.get("parent_path").and_then(Value::as_str) {
                Some(parent) => self.deepest(parent).unwrap_or(0),
                None => 0,
            };
        }
        let mut acc = None;
        if let Some(key) = key {
            self.fold(&mut acc, key);
        }
        self.scan(value, &mut acc);
        acc.unwrap_or(0)
    }
}

// ---------------------------------------------------------------------------------------------
// Flat records of a FabricDef

type Rows<'a> = Box<dyn Iterator<Item = Result<(Option<String>, Value)>> + 'a>;

fn to_value<T: Serialize + ?Sized>(x: &T) -> Result<Value> {
    serde_json::to_value(x).context("serialize a flat record")
}

fn seq<'a, T: Serialize + 'a>(it: impl Iterator<Item = &'a T> + 'a) -> Rows<'a> {
    Box::new(it.map(|x| Ok((None, to_value(x)?))))
}

fn keyed<'a, T: Serialize>(map: &'a BTreeMap<String, T>) -> Rows<'a> {
    Box::new(map.iter().map(|(k, v)| Ok((Some(k.clone()), to_value(v)?))))
}

/// The records of `table` in `flat`, or `None` when the flat model serializes no such field.
fn flat_rows(flat: &FabricDef, table: Table) -> Option<Rows<'_>> {
    use Table::*;
    let top = flat.internal_topology.as_ref();
    let nonempty = |n: usize| (n > 0).then_some(());
    Some(match table {
        // Derived from the constraints, not a field of the flat model.
        PlacementFrames => return None,
        // The route tables as segments exist on the term track only (4b.5b-1): `normalize` keeps
        // the flat route rows above and never produces these.
        CableTypes | Cables | PassiveMaps | Faces | Nets | PowerParts | DomainDecls
        | ReferenceDesignators => return None,
        Switches => seq(flat.switches.iter()),
        Computes => seq(flat.computes.iter()),
        Racks => seq(flat.racks.iter()),
        Panels => seq(flat.panels.iter()),
        Transceivers => seq(flat.transceivers.iter()),
        Connections => seq(flat.connections.iter()),
        Bundles => seq(flat.bundles.iter()),
        Connectors => seq(flat.connectors.iter()),
        RackEquipment => {
            nonempty(flat.rack_equipment.len())?;
            seq(flat.rack_equipment.iter())
        }
        EndFaces => {
            nonempty(flat.end_faces.len())?;
            seq(flat.end_faces.iter())
        }
        CableAssemblies => {
            nonempty(flat.cable_assemblies.len())?;
            seq(flat.cable_assemblies.iter())
        }
        GraphHierarchy => {
            nonempty(flat.graph_hierarchy.len())?;
            seq(flat.graph_hierarchy.iter())
        }
        DeviceHardwareFacts => {
            nonempty(flat.device_hardware_facts.len())?;
            keyed(&flat.device_hardware_facts)
        }
        ComponentStandIns => {
            nonempty(flat.component_stand_ins.len())?;
            keyed(&flat.component_stand_ins)
        }
        ComponentOmissions => {
            nonempty(flat.component_omissions.len())?;
            keyed(&flat.component_omissions)
        }
        DeviceGeometry => {
            nonempty(flat.device_geometry.len())?;
            keyed(&flat.device_geometry)
        }
        PortFaces => {
            nonempty(flat.port_faces.len())?;
            keyed(&flat.port_faces)
        }
        PortFaceplateLabels => {
            nonempty(flat.port_faceplate_labels.len())?;
            keyed(&flat.port_faceplate_labels)
        }
        RackFaceGeometry => {
            nonempty(flat.rack_face_geometry.len())?;
            keyed(&flat.rack_face_geometry)
        }
        AuxiliarySwitchKinds => {
            nonempty(flat.auxiliary_switch_kinds.len())?;
            keyed(&flat.auxiliary_switch_kinds)
        }
        HierarchyNodeKinds => {
            nonempty(flat.hierarchy_node_kinds.len())?;
            keyed(&flat.hierarchy_node_kinds)
        }
        DeviceRackPlacements => {
            nonempty(flat.device_rack_placements.len())?;
            keyed(&flat.device_rack_placements)
        }
        RackElevationAbsences => {
            nonempty(flat.rack_elevation_absences.len())?;
            keyed(&flat.rack_elevation_absences)
        }
        PowerNetwork => {
            nonempty(flat.power_network.parts.len())?;
            keyed(&flat.power_network.parts)
        }
        TopologyScopes => {
            nonempty(flat.topology_scopes.len())?;
            keyed(&flat.topology_scopes)
        }
        DedicatedLeafRowOrdinals => {
            nonempty(flat.dedicated_leaf_row_ordinals.len())?;
            keyed(&flat.dedicated_leaf_row_ordinals)
        }
        BinaryCablePositionMaps => {
            nonempty(flat.binary_cable_position_maps.len())?;
            keyed(&flat.binary_cable_position_maps)
        }
        RequiredReachabilityDomains => {
            nonempty(flat.required_reachability_domains.len())?;
            Box::new(
                flat.required_reachability_domains
                    .iter()
                    .map(|(name, members)| {
                        Ok((None, json!({"name": name, "members": to_value(members)?})))
                    }),
            )
        }
        TopoDeviceForwarding => {
            let top = top?;
            nonempty(top.device_forwarding.len())?;
            seq(top.device_forwarding.iter())
        }
        TopoLogicalLinks => {
            let top = top?;
            nonempty(top.logical_links.len())?;
            Box::new(
                top.logical_links
                    .iter()
                    .map(|link| Ok((None, to_value(&link)?))),
            )
        }
        TopoRequiredNvlinkPorts => {
            let top = top?;
            nonempty(top.required_nvlink_ports.len())?;
            seq(top.required_nvlink_ports.iter())
        }
        TopoInstances => seq(top?.instances.iter()),
        TopoFabricLinks => seq(top?.fabric_links.iter()),
        TopoFabricServiceLinks => seq(top?.fabric.links.iter()),
        TopoFabricServiceResources => seq(top?.fabric.resources.iter()),
        TopoFabricServiceTransits => seq(top?.fabric.transits.iter()),
        TopoHierarchy => seq(top?.hierarchy.iter()),
    })
}

/// How many entries the flat list or map of `table` has in `flat`: 0 for a table the flat model
/// does not serialize or does not have (the tables of the term track alone).
pub fn flat_table_len(flat: &FabricDef, table: Table) -> usize {
    flat_rows(flat, table).map_or(0, Iterator::count)
}

/// The fields of the flat model kept verbatim at the root, as serialized, by field name. A field
/// the serializer would skip is absent.
pub(crate) fn flat_root_facts(flat: &FabricDef) -> Result<BTreeMap<String, Value>> {
    let mut facts = BTreeMap::new();
    let mut add = |name: &str, value: Value, always: bool| {
        let empty = matches!(&value, Value::Null)
            || matches!(&value, Value::Array(a) if a.is_empty())
            || matches!(&value, Value::Object(o) if o.is_empty());
        if always || !empty {
            facts.insert(name.to_owned(), value);
        }
    };
    add("format", to_value(&flat.format)?, true);
    add("name", to_value(&flat.name)?, true);
    add("groups", to_value(&flat.groups)?, true);
    add("switch_tiers", to_value(&flat.switch_tiers)?, false);
    add(
        "domain_terminal_protocols",
        to_value(&flat.domain_terminal_protocols)?,
        false,
    );
    add("facility", to_value(&flat.facility)?, false);
    add("pathways", to_value(&flat.pathways)?, false);
    add("power_domains", to_value(&flat.power_domains)?, false);
    add("route_policies", to_value(&flat.route_policies)?, false);
    add(
        "cable_route_assignments",
        to_value(&flat.cable_route_assignments)?,
        false,
    );
    add("cable_classes", to_value(&flat.cable_classes)?, false);
    add("cable_overrides", to_value(&flat.cable_overrides)?, false);
    add("trunk_overrides", to_value(&flat.trunk_overrides)?, false);
    add(
        "authored_connectors",
        to_value(&flat.authored_connectors)?,
        false,
    );
    Ok(facts)
}

// ---------------------------------------------------------------------------------------------
// Ordering

/// The identity a list is ordered by. Most lists are sorted by the first of a fixed list of string
/// fields. Connections list the named cables by name, then the unnamed ones by their ends; fabric
/// links list named cables by id, then auto-named ones by their ends. A list the key does not
/// order keeps each row's flat rank instead ([`Order::Stored`]).
pub fn sort_key(table: Table, row: &Value) -> Vec<String> {
    let text = |field: &str| {
        row.get(field)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    match (table, row) {
        (Table::Connections, Value::Object(map)) => vec![
            if map.get("cable_name").is_some_and(Value::is_null) {
                "1"
            } else {
                "0"
            }
            .into(),
            text("cable_name"),
            text("src_path"),
            text("dst_path"),
        ],
        (Table::TopoFabricLinks, Value::Object(_)) => {
            let id = text("id");
            if id.starts_with("computwin.auto-cable.v1|") {
                vec!["1".into(), text("from_port"), text("to_port")]
            } else {
                vec!["0".into(), id]
            }
        }
        (_, Value::String(s)) => vec![s.clone()],
        (_, Value::Object(map)) => vec![["id", "path", "cable_name", "name", "owner_path"]
            .iter()
            .find_map(|f| map.get(*f).and_then(Value::as_str))
            .unwrap_or_default()
            .to_owned()],
        _ => Vec::new(),
    }
}

fn cmp_rows(ka: &[String], a: &Value, kb: &[String], b: &Value) -> Ordering {
    ka.cmp(kb).then_with(|| a.to_string().cmp(&b.to_string()))
}

pub fn ordinal(n: u64) -> String {
    format!("{n:010}")
}

// ---------------------------------------------------------------------------------------------
// Masked comparison: placement-dependent fields are compared as present, not by value

fn is_masked(table: Table, field: &str) -> bool {
    ChangeKind::of_field(table, field).is_some()
}

pub(crate) fn eq_masked(table: Table, a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter().all(|(k, xv)| match y.get(k) {
                    None => false,
                    Some(yv) => is_masked(table, k) || eq_masked(table, xv, yv),
                })
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(xv, yv)| eq_masked(table, xv, yv))
        }
        _ => a == b,
    }
}

fn escape_pointer(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// The masked leaves of `other` that differ from `base`, as (pointer, kind, value).
pub(crate) fn masked_diffs(
    table: Table,
    base: &Value,
    other: &Value,
    pointer: &mut String,
    out: &mut Vec<(String, ChangeKind, Value)>,
) {
    match (base, other) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, xv) in x {
                let Some(yv) = y.get(k) else { continue };
                let at = pointer.len();
                pointer.push('/');
                pointer.push_str(&escape_pointer(k));
                match ChangeKind::of_field(table, k) {
                    Some(kind) => {
                        if xv != yv {
                            out.push((pointer.clone(), kind, yv.clone()));
                        }
                    }
                    None => masked_diffs(table, xv, yv, pointer, out),
                }
                pointer.truncate(at);
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            for (i, (xv, yv)) in x.iter().zip(y).enumerate() {
                let at = pointer.len();
                pointer.push_str(&format!("/{i}"));
                masked_diffs(table, xv, yv, pointer, out);
                pointer.truncate(at);
            }
        }
        _ => {}
    }
}

/// The first unmasked difference between two values, as a pointer.
fn first_unmasked_difference(
    table: Table,
    a: &Value,
    b: &Value,
    pointer: &mut String,
) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, xv) in x {
                let at = pointer.len();
                pointer.push('/');
                pointer.push_str(&escape_pointer(k));
                let found = match y.get(k) {
                    None => Some(pointer.clone()),
                    Some(yv) if is_masked(table, k) => {
                        let _ = yv;
                        None
                    }
                    Some(yv) => first_unmasked_difference(table, xv, yv, pointer),
                };
                pointer.truncate(at);
                if found.is_some() {
                    return found;
                }
            }
            y.keys()
                .find(|k| !x.contains_key(*k))
                .map(|k| format!("{pointer}/{}", escape_pointer(k)))
        }
        (Value::Array(x), Value::Array(y)) => {
            for (i, (xv, yv)) in x.iter().zip(y).enumerate() {
                let at = pointer.len();
                pointer.push_str(&format!("/{i}"));
                let found = first_unmasked_difference(table, xv, yv, pointer);
                pointer.truncate(at);
                if found.is_some() {
                    return found;
                }
            }
            (x.len() != y.len()).then(|| format!("{pointer}/len"))
        }
        _ => (a != b).then(|| pointer.clone()),
    }
}

// ---------------------------------------------------------------------------------------------
// The producer

/// One record under an owner: the table, its local key and its relative payload.
struct Entry {
    table: Table,
    key: String,
    value: Value,
    rank: u64,
    /// The `position_3d` a frame replaced in a rack row, to count the overrides it saved.
    replaced_position: Option<Value>,
}

fn rows_equal(a: &[Entry], b: &[Entry]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.table == y.table && x.key == y.key && eq_masked(x.table, &x.value, &y.value)
        })
}

/// Why group `b` differs from `a`: a structural difference, or the first unmasked field.
fn difference(a: &[Entry], b: &[Entry]) -> (bool, String) {
    let view = |e: &[Entry]| -> Vec<(Table, String, Value)> {
        e.iter()
            .map(|x| (x.table, x.key.clone(), x.value.clone()))
            .collect()
    };
    difference_of(&view(a), &view(b))
}

/// Why the rows `b` of one placement differ from the rows `a` of the first: both are sorted by
/// (table, key). Walked as a merge, so the first row present on one side only, or the first
/// unmasked field of a row present on both, is named whatever the other tables hold.
pub(crate) fn difference_of(
    a: &[(Table, String, Value)],
    b: &[(Table, String, Value)],
) -> (bool, String) {
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        let order = match (a.get(i), b.get(j)) {
            (Some(x), Some(y)) => (x.0, &x.1).cmp(&(y.0, &y.1)),
            (Some(_), None) => Ordering::Less,
            _ => Ordering::Greater,
        };
        match order {
            Ordering::Less => {
                return (
                    true,
                    format!(
                        "row set differs: {}[{}] is in the first placement and not in this one",
                        a[i].0.name(),
                        a[i].1
                    ),
                );
            }
            Ordering::Greater => {
                return (
                    true,
                    format!(
                        "row set differs: {}[{}] is in this placement and not in the first",
                        b[j].0.name(),
                        b[j].1
                    ),
                );
            }
            Ordering::Equal => {
                if let Some(pointer) =
                    first_unmasked_difference(a[i].0, &a[i].2, &b[j].2, &mut String::new())
                {
                    return (false, format!("{}:{pointer}", a[i].0.name()));
                }
                i += 1;
                j += 1;
            }
        }
    }
    (
        true,
        format!("row count differs: {} against {}", a.len(), b.len()),
    )
}

/// The frame of one `RT_POSITION_MM` clause: the placement that authored it and its key in that
/// placement's term (the target relative to it; a root frame keeps the absolute path).
fn frame_of(placements: &Placements, target: &str, scope: Option<&str>) -> Result<(usize, String)> {
    let Some(scope) = scope.filter(|s| !s.is_empty()) else {
        return Ok((0, target.to_owned()));
    };
    let owner = *placements.index.get(scope).with_context(|| {
        format!("RT_POSITION_MM on {target}: its block {scope} is no placement")
    })?;
    let rest = target
        .strip_prefix(scope)
        .and_then(|rest| rest.strip_prefix('/'))
        .with_context(|| {
            format!("RT_POSITION_MM on {target}: scope {scope} is not an ancestor of the target")
        })?;
    Ok((owner, format!("{REL}/{rest}")))
}

/// The row payload of a frame: `{"offset_mm": [x, y, z]}`, and `"rotation_udeg"` (an integer
/// number of micro-degrees as authored) only when the frame turns about the vertical axis. A frame
/// that turns in three dimensions (RT-ARCH-820 stage a) holds what was authored, exactly, instead
/// of `rotation_udeg`: `"axes": {"x": [c, c, c], "y": [c, c, c]}` with each component `c` an
/// integer `n` or a pair `[a, b]` meaning `a + b * phi`. Never the matrix.
pub fn frame_value(frame: Frame) -> Value {
    let mut value = json!({ "offset_mm": frame.offset_mm });
    if frame.rotation_udeg != 0 {
        value["rotation_udeg"] = json!(frame.rotation_udeg);
    }
    if let Some(axes) = frame.axes {
        let vector = |components: &[[i64; 2]; 3]| -> Value {
            Value::Array(
                components
                    .iter()
                    .map(|[a, b]| if *b == 0 { json!(a) } else { json!([a, b]) })
                    .collect(),
            )
        };
        value["axes"] = json!({ "x": vector(&axes.x), "y": vector(&axes.y) });
    }
    value
}

/// The frame a frame row holds.
pub fn frame_of_value(value: &Value) -> Result<Frame> {
    let rotation_udeg = match value.get("rotation_udeg") {
        None => 0,
        Some(turn) => turn
            .as_i64()
            .context("a placement frame rotation_udeg is not an integer")?,
    };
    let axes = match value.get("axes") {
        None => None,
        Some(axes) => {
            ensure!(
                rotation_udeg == 0 && value.get("rotation_udeg").is_none(),
                "a placement frame holds both rotation_udeg and axes"
            );
            let vector = |name: &str| -> Result<[[i64; 2]; 3]> {
                let list = axes
                    .get(name)
                    .and_then(Value::as_array)
                    .filter(|list| list.len() == 3)
                    .with_context(|| {
                        format!("a placement frame axis {name} is not three components")
                    })?;
                let mut out = [[0i64; 2]; 3];
                for (slot, component) in out.iter_mut().zip(list) {
                    *slot = match component {
                        Value::Array(pair) if pair.len() == 2 => [
                            pair[0]
                                .as_i64()
                                .context("an axis component is not an integer")?,
                            pair[1]
                                .as_i64()
                                .context("an axis component is not an integer")?,
                        ],
                        other => [
                            other
                                .as_i64()
                                .context("an axis component is neither an integer nor a pair")?,
                            0,
                        ],
                    };
                }
                Ok(out)
            };
            let parsed = Axes {
                x: vector("x")?,
                y: vector("y")?,
            };
            parsed
                .check()
                .context("a placement frame holds invalid axes")?;
            Some(parsed)
        }
    };
    Ok(Frame {
        offset_mm: frame_offset(value)?,
        rotation_udeg,
        axes,
    })
}

/// The offset a frame row holds.
fn frame_offset(value: &Value) -> Result<[i64; 3]> {
    let list = value
        .get("offset_mm")
        .and_then(Value::as_array)
        .filter(|list| list.len() == 3)
        .context("a placement frame holds no offset_mm of three numbers")?;
    let mut out = [0i64; 3];
    for (slot, item) in out.iter_mut().zip(list) {
        *slot = item
            .as_i64()
            .context("a placement frame offset is not an integer")?;
    }
    Ok(out)
}

/// Regroup the flat model by block term. The `RT_POSITION_MM` clauses of `constraints` become
/// `PlacementFrames` rows of the term of the block that authored them (the root term for a clause
/// outside any block), and a rack row they cover keeps no `position_3d`: expansion derives it.
pub fn normalize(
    flat: &FabricDef,
    tree: &BlockTree,
    constraints: &ConstraintSet,
) -> Result<(Model<TermKey>, LocalityReport)> {
    normalize_with(flat, tree, constraints, None)
}

/// One cell on the way from the top module to a part, with what the designator rows need of it.
struct ChainCell {
    /// The absolute path of the cell.
    abs: String,
    specification: Option<String>,
    /// The cell's type has cells of its own (a placement).
    placement: bool,
}

/// The cells from the top module down to the part at `target`, `None` when the path names no cell.
fn chain_to(tree: &BlockTree, target: &str) -> Option<Vec<ChainCell>> {
    let mut ty = tree.top.as_str();
    let mut rest = target;
    let mut abs = String::new();
    let mut out = Vec::new();
    while !rest.is_empty() {
        let (cell, name) = tree.types.get(ty)?.cells.iter().find_map(|cell| {
            let name = HierarchyPath(cell.segments.clone()).canonical();
            (rest == name
                || rest
                    .strip_prefix(name.as_str())
                    .is_some_and(|after| after.starts_with('/')))
            .then_some((cell, name))
        })?;
        abs = join(&abs, &name);
        out.push(ChainCell {
            abs: abs.clone(),
            specification: cell.specification.clone(),
            placement: !tree.types[&cell.module_type].cells.is_empty(),
        });
        rest = rest[name.len()..].trim_start_matches('/');
        ty = cell.module_type.as_str();
    }
    Some(out)
}

/// The `ReferenceDesignators` row of a flat `RT_REFERENCE_DESIGNATOR` clause, as the term track
/// consumes it: the owner placement (the nearest physical part above the target, else the
/// outermost specified part, else the placements the path names), the target's path below it, and
/// the designator with its board (the nearest ancestor below the owner whose kind scopes
/// designators, `""` for the owner itself, null when none).
fn designator_entry(
    registry: &fabric_verilog::specification::SpecificationRegistry,
    placements: &Placements,
    tree: &BlockTree,
    target: &str,
    designator: &str,
) -> Result<Option<(usize, Entry)>> {
    let Some(chain) = chain_to(tree, target) else {
        return Ok(None);
    };
    let kind = |cell: &ChainCell| {
        cell.specification
            .as_deref()
            .and_then(|id| registry.components.get(id))
            .map(|spec| spec.kind)
    };
    let own = match chain.last() {
        Some(last) if !last.placement => chain.len() - 1,
        _ => chain.len(),
    };
    let physical =
        |cell: &ChainCell| kind(cell).is_some_and(|k| crate::verilog::physical_kind(k).is_some());
    let len = chain.len();
    let owner_len = (0..len.saturating_sub(1))
        .rev()
        .find(|&i| physical(&chain[i]))
        .map(|i| own.min(i + 1))
        .or_else(|| {
            (0..len)
                .find(|&i| chain[i].specification.is_some())
                .map(|i| own.min(i + 1))
        })
        .unwrap_or(own);
    let owner = match owner_len {
        0 => 0,
        n => *placements
            .index
            .get(&chain[n - 1].abs)
            .with_context(|| format!("designator owner {} is no placement", chain[n - 1].abs))?,
    };
    let below = &chain[owner_len..];
    let key = |upto: usize| -> String {
        let prefix = if owner_len == 0 {
            String::new()
        } else {
            chain[owner_len - 1].abs.clone()
        };
        let full = &chain[owner_len + upto - 1].abs;
        full.strip_prefix(&prefix)
            .map(|rest| rest.trim_start_matches('/').to_owned())
            .unwrap_or_else(|| full.clone())
    };
    let scopes = |cell: &ChainCell| kind(cell).is_some_and(|k| k.scopes_designators());
    let mut board: Option<String> = None;
    for upto in (1..below.len()).rev() {
        if scopes(&chain[owner_len + upto - 1]) {
            board = Some(key(upto));
            break;
        }
    }
    if board.is_none() && !below.is_empty() && owner_len > 0 && scopes(&chain[owner_len - 1]) {
        board = Some(String::new());
    }
    Ok(Some((
        owner,
        Entry {
            table: Table::ReferenceDesignators,
            key: key(below.len()),
            value: json!({"designator": designator, "board": board}),
            rank: 0,
            replaced_position: None,
        },
    )))
}

/// [`normalize`], with the specification registry that gives the kinds the reference designator
/// rows need (RT-ARCH-1019): without it the flat producer has no designator rows.
pub fn normalize_with(
    flat: &FabricDef,
    tree: &BlockTree,
    constraints: &ConstraintSet,
    registry: Option<&fabric_verilog::specification::SpecificationRegistry>,
) -> Result<(Model<TermKey>, LocalityReport)> {
    let placements = Placements::build(tree)?;
    let absolute = crate::verilog_placement::absolute_frames(constraints)?;
    let n = placements.abs.len();
    let mut report = LocalityReport::default();

    // 1. Terms: one per block type, ids by sorted type name.
    let mut term_of_type: BTreeMap<&str, TermKey> = BTreeMap::new();
    let mut terms: BTreeMap<TermKey, Term<TermKey>> = BTreeMap::new();
    for (i, name) in tree.types.keys().enumerate() {
        let key = TermKey(i as u32);
        term_of_type.insert(name, key);
        terms.insert(
            key,
            Term {
                label: name.clone(),
                variant_of: None,
                reason: None,
            },
        );
    }
    let mut next_term = tree.types.len() as u32;

    // 2. Records to owners, relative.
    let mut per_owner: Vec<Vec<Entry>> = (0..n).map(|_| Vec::new()).collect();
    let mut present = std::collections::BTreeSet::new();
    let mut orders: BTreeMap<Table, Order> = BTreeMap::new();
    let mut flat_paths: BTreeMap<Table, Vec<String>> = BTreeMap::new();
    let mut counters_example = None;
    for &table in Table::ALL {
        let Some(rows) = flat_rows(flat, table) else {
            continue;
        };
        present.insert(table);
        let mut ordinals: HashMap<usize, u64> = HashMap::new();
        let mut previous: Option<(Vec<String>, Value)> = None;
        let mut sorted = true;
        let mut rank = 0u64;
        for row in rows {
            let (key, mut value) = row?;
            report.flat_records += 1;
            if table.shape() == Shape::Seq && !table.is_hierarchy() && sorted {
                let k = sort_key(table, &value);
                if let Some((pk, pv)) = &previous {
                    if cmp_rows(pk, pv, &k, &value) == Ordering::Greater {
                        sorted = false;
                    }
                }
                previous = Some((k, value.clone()));
            }
            if matches!(table, Table::Switches | Table::Computes) {
                if let Value::Object(map) = &mut value {
                    let derived = match (map.get("path"), map.get("name")) {
                        (Some(Value::String(path)), Some(Value::String(name)))
                            if placements.derive_name(path) == *name =>
                        {
                            Some(path.clone())
                        }
                        _ => None,
                    };
                    if let Some(path) = derived {
                        map.insert("name".into(), Value::Null);
                        report
                            .kinds
                            .entry(ChangeKind::LocalName)
                            .or_default()
                            .bump(|| format!("{} name of {path}", table.name()));
                    }
                }
            }
            if table.is_hierarchy() {
                flat_paths
                    .entry(table)
                    .or_default()
                    .push(value["path"].as_str().unwrap_or_default().to_owned());
                if let Value::Object(map) = &mut value {
                    for field in ["sibling_order", "traversal_order"] {
                        if map.contains_key(field) {
                            map.insert(field.into(), Value::Null);
                        }
                    }
                }
                let kind = report.kinds.entry(ChangeKind::FlatCounter).or_default();
                if kind.count == 0 {
                    counters_example = Some(format!(
                        "{} sibling_order/traversal_order of {}",
                        table.name(),
                        flat_paths[&table][0]
                    ));
                }
                kind.count += 1;
                if let Some(example) = &counters_example {
                    kind.example.clone_from(example);
                }
            }
            let mut replaced_position = None;
            if table == Table::Racks && !absolute.is_empty() {
                if let Some(position) = value
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(|id| absolute.get(id).map(|p| (id.to_owned(), p.clone())))
                {
                    let (id, placed) = position;
                    let want = crate::verilog_placement::position_of_mm(&placed.position_mm)?;
                    // The turn is derived too: a row holds none, the frames give it.
                    let have_turn = value
                        .as_object_mut()
                        .and_then(|map| map.remove("rotation_udeg"))
                        .map(|turn| turn.as_i64());
                    ensure!(
                        have_turn.unwrap_or(Some(0)).unwrap_or(-1) == placed.rotation_udeg,
                        "rack {id} holds a rotation the frames do not derive"
                    );
                    let have_orientation = value
                        .as_object_mut()
                        .and_then(|map| map.remove("orientation"));
                    let want_orientation = placed.orientation.as_ref().map(|entries| {
                        json!(crate::verilog_placement::orientation_strings(entries))
                    });
                    ensure!(
                        have_orientation == want_orientation,
                        "rack {id} holds an orientation the frames do not derive"
                    );
                    let have: Option<fabric_model::PositionDef> = serde_json::from_value(
                        value.get("position_3d").cloned().unwrap_or(Value::Null),
                    )?;
                    ensure!(
                        have.as_ref()
                            .map(fabric_model::PositionDef::exact_finite_key)
                            == Some(want.exact_finite_key()),
                        "rack {id} holds a position the frames do not derive"
                    );
                    replaced_position = value
                        .as_object_mut()
                        .and_then(|map| map.insert("position_3d".into(), Value::Null));
                    report.frame_covered_racks += 1;
                }
            }
            if table == Table::RackFaceGeometry {
                // The facing of a turned rack is the facing of its row, turned by its frames.
                if let Some(placed) = key.as_deref().and_then(|id| absolute.get(id)) {
                    turn_facing(&mut value, placed, -1)?;
                }
            }
            let owner = placements.owner(table, key.as_deref(), &value);
            let owner_path = &placements.abs[owner];
            let key = match (table.shape(), key) {
                (Shape::Keyed, Some(k)) => {
                    let mut kv =
                        relativize(Value::String(k), owner_path).map_err(anyhow::Error::msg)?;
                    match kv.take() {
                        Value::String(s) => s,
                        _ => unreachable!(),
                    }
                }
                _ => {
                    let slot = ordinals.entry(owner).or_default();
                    let key = ordinal(*slot);
                    *slot += 1;
                    key
                }
            };
            let value = relativize(value, owner_path).map_err(anyhow::Error::msg)?;
            per_owner[owner].push(Entry {
                table,
                key,
                value,
                rank,
                replaced_position,
            });
            rank += 1;
        }
        fabric_model::stage_timing::mark(&format!(
            "normalize step 2 table {} done (flat_records so far {})",
            table.name(),
            report.flat_records
        ));
        if table.shape() != Shape::Seq {
            orders.insert(table, Order::Sorted);
        } else if table.is_hierarchy() {
            orders.insert(table, Order::Traversal);
        } else {
            orders.insert(table, if sorted { Order::Sorted } else { Order::Stored });
        }
    }
    let root_facts = flat_root_facts(flat)?;
    fabric_model::stage_timing::mark("normalize step 2 root facts done");
    report.flat_records += root_facts.values().map(entries).sum::<usize>() as u64;
    for (target, (frame, scope)) in crate::verilog_placement::frame_clauses(constraints)? {
        let (owner, key) = frame_of(&placements, &target, scope.as_deref())?;
        per_owner[owner].push(Entry {
            table: Table::PlacementFrames,
            key,
            value: frame_value(frame),
            rank: 0,
            replaced_position: None,
        });
        report.frame_rows += 1;
        present.insert(Table::PlacementFrames);
        orders.insert(Table::PlacementFrames, Order::Sorted);
    }
    if let Some(registry) = registry {
        for obligation in &constraints.obligations {
            if obligation.property
                != fabric_verilog::constraints::ConstraintProperty::ReferenceDesignator
            {
                continue;
            }
            let fabric_verilog::constraints::ConstraintValue::Text(designator) = &obligation.value
            else {
                continue;
            };
            if let Some((owner, entry)) =
                designator_entry(registry, &placements, tree, &obligation.target, designator)?
            {
                per_owner[owner].push(entry);
                present.insert(Table::ReferenceDesignators);
                orders.insert(Table::ReferenceDesignators, Order::Sorted);
            }
        }
    }
    for entries in &mut per_owner {
        entries.sort_by(|a, b| (a.table, &a.key).cmp(&(b.table, &b.key)));
    }

    fabric_model::stage_timing::mark("normalize step 2 done");
    // 3. Per term: group placements by masked rows; variants for groups after the first.
    let mut by_term: BTreeMap<TermKey, Vec<usize>> = BTreeMap::new();
    for (p, ty) in placements.ty.iter().enumerate() {
        by_term
            .entry(term_of_type[ty.as_str()])
            .or_default()
            .push(p);
    }
    let mut model_placements: Vec<Placement<TermKey>> = (0..n)
        .map(|p| Placement {
            parent: placements.parent[p],
            local: placements.local[p].clone(),
            term: term_of_type[placements.ty[p].as_str()],
        })
        .collect();
    let mut rows: BTreeMap<RowKey<TermKey>, Value> = BTreeMap::new();
    let mut overrides: Vec<PlacementOverride> = Vec::new();
    let mut base_of_placement: Vec<usize> = vec![0; n];
    for (term, members) in &by_term {
        // Every placement of a term holds the frames its block authored once.
        let frames_of = |p: usize| -> Vec<(&str, &Value)> {
            per_owner[p]
                .iter()
                .filter(|e| e.table == Table::PlacementFrames)
                .map(|e| (e.key.as_str(), &e.value))
                .collect()
        };
        if let Some(&first) = members.first() {
            let base = frames_of(first);
            if let Some(&other) = members.iter().find(|&&p| frames_of(p) != base) {
                bail!(
                    "the placements {} and {} of block {} author different RT_POSITION_MM frames; \
                     a block body runs once per term, so its frames are the same in every placement",
                    placements.abs[first],
                    placements.abs[other],
                    terms[term].label
                );
            }
        }
        // Groups of placements with equal masked rows, in placement order.
        let mut groups: Vec<(usize, Vec<usize>)> = Vec::new();
        for &p in members {
            let found = groups
                .iter_mut()
                .find(|(base, _)| rows_equal(&per_owner[*base], &per_owner[p]));
            match found {
                Some((_, list)) => list.push(p),
                None => groups.push((p, vec![p])),
            }
        }
        for (g, (base, list)) in groups.iter().enumerate() {
            let tk = if g == 0 {
                *term
            } else {
                let key = TermKey(next_term);
                next_term += 1;
                let (structural, reason) = difference(&per_owner[groups[0].0], &per_owner[*base]);
                let label = terms[term].label.clone();
                if !structural {
                    let field = reason.clone();
                    report
                        .other_fields
                        .entry(field)
                        .or_default()
                        .bump(|| placements.abs[*base].clone());
                }
                report.variants.push(VariantNote {
                    term: label.clone(),
                    placement: placements.abs[*base].clone(),
                    reason: reason.clone(),
                });
                terms.insert(
                    key,
                    Term {
                        label,
                        variant_of: Some(*term),
                        reason: Some(reason),
                    },
                );
                key
            };
            for &p in list {
                model_placements[p].term = tk;
                base_of_placement[p] = *base;
            }
            for entry in &per_owner[*base] {
                rows.insert(
                    RowKey {
                        term: tk,
                        table: entry.table,
                        key: entry.key.clone(),
                    },
                    entry.value.clone(),
                );
            }
            for &p in list.iter().filter(|&&p| p != *base) {
                for (a, b) in per_owner[*base].iter().zip(&per_owner[p]) {
                    if a.replaced_position != b.replaced_position {
                        report.position_overrides_replaced += 1;
                    }
                    let mut found = Vec::new();
                    masked_diffs(a.table, &a.value, &b.value, &mut String::new(), &mut found);
                    for (pointer, kind, value) in found {
                        report.kinds.entry(kind).or_default().bump(|| {
                            format!(
                                "{} {}{pointer} at {}",
                                a.table.name(),
                                a.key,
                                placements.abs[p]
                            )
                        });
                        if kind == ChangeKind::CableId {
                            report.unrecomputable_cable_ids += 1;
                        }
                        overrides.push(PlacementOverride {
                            placement: placements.abs[p].clone(),
                            table: a.table,
                            key: a.key.clone(),
                            pointer,
                            kind,
                            value,
                        });
                    }
                }
            }
        }
    }

    fabric_model::stage_timing::mark("normalize step 3 done");
    // 4. Stored ranks for tables the rows cannot order; check the traversal tables.
    let mut ranks: BTreeMap<Table, Vec<(usize, String, u64)>> = BTreeMap::new();
    let mut model = Model {
        terms,
        placements: model_placements,
        placement_counts: BTreeMap::new(),
        variant_contexts: BTreeMap::new(),
        contexts: Default::default(),
        context_overrides: Vec::new(),
        rows,
        cells: BTreeMap::new(),
        placement_overrides: overrides,
        root: TermKey(term_of_type[tree.top.as_str()].0),
        root_facts,
        present,
        orders,
        components_indexed: !flat.components.is_empty(),
        ranks: BTreeMap::new(),
    };
    for &table in Table::ALL {
        if table.is_hierarchy() && model.present.contains(&table) {
            let matches = match table_items(&model, table) {
                Ok(ordered) => {
                    let want = &flat_paths[&table];
                    ordered.len() == want.len()
                        && ordered
                            .iter()
                            .zip(want)
                            .all(|(item, w)| item.value["path"].as_str() == Some(w.as_str()))
                }
                Err(_) => false,
            };
            if !matches {
                model.orders.insert(table, Order::Stored);
            }
        }
    }
    for (&table, &order) in &model.orders {
        if order != Order::Stored {
            continue;
        }
        report.stored_orders.push(table);
        let list = ranks.entry(table).or_default();
        for (p, entries) in per_owner.iter().enumerate() {
            for e in entries.iter().filter(|e| e.table == table) {
                list.push((p, e.key.clone(), e.rank));
            }
        }
    }
    model.ranks = ranks;
    // Overrides are keyed by hierarchy path; record the root-relative base of each placement is
    // not needed beyond the rows above.
    let _ = base_of_placement;
    fabric_model::stage_timing::mark("normalize step 4 done");
    Ok((model, report))
}

// ---------------------------------------------------------------------------------------------
// Expansion

/// One record on its way out: its absolute key (keyed tables) and absolute payload.
struct Item {
    owner: usize,
    local: String,
    key: Option<String>,
    value: Value,
}

fn set_pointer(value: &mut Value, pointer: &str, new: Value) -> Result<()> {
    *value
        .pointer_mut(pointer)
        .with_context(|| format!("override pointer {pointer} is not in the row"))? = new;
    Ok(())
}

/// The records of one table of the model as the flat model lists them: the absolute key of a keyed
/// table and the absolute payload, overrides applied. Materializes the one table.
pub fn table_rows(model: &Model<TermKey>, table: Table) -> Result<Vec<(Option<String>, Value)>> {
    Ok(table_items(model, table)?
        .into_iter()
        .map(|item| (item.key, item.value))
        .collect())
}

/// Read the physical hierarchy in its declared order and assign its two public counters.
pub(crate) fn ordered_hierarchy_rows(
    model: &Model,
    table: Table,
) -> Result<Vec<fabric_model::GraphHierarchyNodeDef>> {
    let mut rows = table_items(model, table)?;
    recompute_counters(&mut rows);
    rows.into_iter()
        .map(|row| Ok(serde_json::from_value(row.value)?))
        .collect()
}

/// The records of one table, absolute and with overrides applied, ordered as the flat model was.
fn table_items(model: &Model<TermKey>, table: Table) -> Result<Vec<Item>> {
    let paths = model.placement_paths();
    let rack_hierarchy = if table.is_hierarchy() {
        crate::build::rack_hierarchy::RackHierarchy::from_model(model)?
    } else {
        None
    };
    let listed = model.listed_overrides()?;
    let mut by_placement: HashMap<(&str, &str), Vec<&PlacementOverride>> = HashMap::new();
    for o in listed.iter().filter(|o| o.table == table) {
        by_placement
            .entry((o.placement.as_str(), o.key.as_str()))
            .or_default()
            .push(o);
    }
    let names =
        matches!(table, Table::Switches | Table::Computes).then(|| Placements::from_model(model));
    let mut items = Vec::new();
    for (p, placement) in model.placements.iter().enumerate() {
        if let Some(racks) = rack_hierarchy
            .as_ref()
            .filter(|racks| racks.owner() == placement.term)
        {
            for rank in 0..racks.len() {
                items.push(Item {
                    owner: p,
                    local: ordinal(rank as u64),
                    key: None,
                    value: racks.absolute(racks.at(rank)?),
                });
            }
        }
        let start = RowKey {
            term: placement.term,
            table,
            key: String::new(),
        };
        for (row, value) in model
            .rows
            .range(start..)
            .take_while(|(k, _)| k.term == placement.term && k.table == table)
        {
            let mut value = value.clone();
            if let Some(list) = by_placement.get(&(paths[p].as_str(), row.key.as_str())) {
                for o in list {
                    set_pointer(&mut value, &o.pointer, o.value.clone())?;
                }
            }
            let owner_path = &paths[p];
            let (key, value) = if owner_path.is_empty() {
                (
                    (table.shape() == Shape::Keyed).then(|| row.key.clone()),
                    value,
                )
            } else {
                (
                    (table.shape() == Shape::Keyed).then(|| absolutize_str(&row.key, owner_path)),
                    absolutize(value, owner_path),
                )
            };
            let mut value = value;
            if let (Some(index), Value::Object(map)) = (&names, &mut value) {
                if map.get("name").is_some_and(Value::is_null) {
                    if let Some(Value::String(path)) = map.get("path") {
                        let name = index.derive_name(path);
                        map.insert("name".into(), Value::String(name));
                    }
                }
            }
            items.push(Item {
                owner: p,
                local: row.key.clone(),
                key,
                value,
            });
        }
    }
    order_items(model, table, &paths, items)
}

fn order_items(
    model: &Model<TermKey>,
    table: Table,
    paths: &[String],
    mut items: Vec<Item>,
) -> Result<Vec<Item>> {
    if table.shape() != Shape::Seq {
        return Ok(items);
    }
    match model.orders.get(&table).copied().unwrap_or(Order::Sorted) {
        Order::Sorted => {
            let mut keyed: Vec<(Vec<String>, Item)> = items
                .into_iter()
                .map(|i| (sort_key(table, &i.value), i))
                .collect();
            keyed.sort_by(|(ka, a), (kb, b)| cmp_rows(ka, &a.value, kb, &b.value));
            Ok(keyed.into_iter().map(|(_, i)| i).collect())
        }
        Order::Stored => {
            let ranks = model
                .ranks
                .get(&table)
                .context("stored order without ranks")?;
            let lookup: HashMap<(usize, &str), u64> = ranks
                .iter()
                .map(|(p, k, r)| ((*p, k.as_str()), *r))
                .collect();
            let mut keyed = Vec::with_capacity(items.len());
            for item in items {
                let rank = *lookup
                    .get(&(item.owner, item.local.as_str()))
                    .context("row without a stored rank")?;
                keyed.push((rank, item));
            }
            keyed.sort_by_key(|(r, _)| *r);
            Ok(keyed.into_iter().map(|(_, i)| i).collect())
        }
        Order::Construction => bail!(
            "{} is ordered by construction: `build::routes::expand_routes` derives it, `expand` does not",
            table.name()
        ),
        Order::Traversal => {
            let order = traversal_order(
                model,
                table,
                paths,
                items.len(),
                items.iter().map(|item| item.owner),
                |i| items[i].value["path"].as_str().unwrap_or_default(),
            )?;
            let mut slots: Vec<Option<Item>> = items.drain(..).map(Some).collect();
            Ok(order
                .into_iter()
                .map(|i| slots[i].take().unwrap())
                .collect())
        }
    }
}
fn traversal_order<'a>(
    model: &Model<TermKey>,
    table: Table,
    paths: &[String],
    rows: usize,
    owners: impl Iterator<Item = usize>,
    path_of: impl Fn(usize) -> &'a str,
) -> Result<Vec<usize>> {
    let child_of: HashMap<&str, usize> = paths
        .iter()
        .enumerate()
        .skip(1)
        .map(|(i, p)| (p.as_str(), i))
        .collect();
    let mut by_owner: Vec<Vec<usize>> = vec![Vec::new(); paths.len()];
    for (i, owner) in owners.enumerate() {
        by_owner[owner].push(i);
    }
    if table.is_hierarchy()
        && model
            .root_facts
            .contains_key(crate::build::hierarchy_order::FACT)
    {
        let pins = crate::build::hierarchy_order::at_groups(model, paths)?;
        for (path, group) in paths.iter().zip(&mut by_owner) {
            if let Some(pins) = pins.get(path) {
                crate::build::hierarchy_order::rank(group, pins, |i| path_of(i))?;
            }
        }
    }
    let mut order = Vec::with_capacity(rows);
    // The child placements of each placement, listed on the first use (most walks never
    // ask: every placement a row names owns rows).
    let mut children: Option<Vec<Vec<usize>>> = None;
    // Iterative depth-first: a row, then the subtree of the placement it names.
    let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
    while let Some((owner, at)) = stack.pop() {
        let Some(&i) = by_owner[owner].get(at) else {
            // A placement that owns no row of the table hands the walk to its child
            // placements, in order (the unit of `build::unit` starts below a root that
            // owns none).
            if at == 0 && by_owner[owner].is_empty() {
                let children = children.get_or_insert_with(|| {
                    let mut children = vec![Vec::new(); paths.len()];
                    for (child, placement) in model.placements.iter().enumerate() {
                        if let Some(parent) = placement.parent {
                            children[parent].push(child);
                        }
                    }
                    children
                });
                stack.extend(children[owner].iter().rev().map(|&child| (child, 0)));
            }
            continue;
        };
        stack.push((owner, at + 1));
        order.push(i);
        let path = path_of(i);
        if let Some(&child) = child_of.get(path) {
            stack.push((child, 0));
        }
    }
    ensure!(
        order.len() == rows,
        "traversal reached {} of {} {} rows",
        order.len(),
        rows,
        table.name()
    );
    Ok(order)
}

/// Fill `sibling_order` and `traversal_order` of hierarchy rows from their position.
fn recompute_counters(items: &mut [Item]) {
    let mut siblings: HashMap<Option<String>, u32> = HashMap::new();
    for (index, item) in items.iter_mut().enumerate() {
        let parent = item.value["parent_path"].as_str().map(str::to_owned);
        let slot = siblings.entry(parent).or_default();
        if let Value::Object(map) = &mut item.value {
            map.insert("sibling_order".into(), json!(*slot));
            map.insert("traversal_order".into(), json!(index as u32));
        }
        *slot += 1;
    }
}

/// Typed hierarchy rows already decoded at their exact saved owners. One
/// reader holds the cache for one immutable source. Only owners in its current
/// placement slice survive, so a repeated design does not grow the cache.
#[derive(Default)]
pub(crate) struct ScopedHierarchy {
    chunks: HashMap<(TermKey, String), [Vec<fabric_model::GraphHierarchyNodeDef>; 2]>,
}

impl ScopedHierarchy {
    pub(crate) fn for_source(model: &Model<TermKey>) -> Option<Self> {
        if model
            .root_facts
            .contains_key(crate::build::rack_hierarchy::FACT)
        {
            return None;
        }
        let tables = [Table::GraphHierarchy, Table::TopoHierarchy];
        // Either table can have its own ordering, authority and context.
        tables
            .iter()
            .any(|table| model.present.contains(table))
            .then_some(())?;
        if tables.iter().any(|table| {
            model.present.contains(table) && model.orders.get(table) != Some(&Order::Traversal)
        }) || model
            .root_facts
            .contains_key(crate::build::hierarchy_order::FACT)
            || model
                .placement_overrides
                .iter()
                .any(|entry| entry.table.is_hierarchy())
            || model
                .context_overrides
                .iter()
                .any(|entry| entry.table.is_hierarchy())
        {
            return None;
        }
        Some(Self::default())
    }

    pub(crate) fn expand(
        &mut self,
        source: &Model<TermKey>,
        slice: &Model<TermKey>,
        address: &str,
    ) -> Result<FabricDef> {
        use fabric_model::GraphHierarchyNodeDef;

        let paths = slice.placement_paths();
        let owners: Vec<_> = slice
            .placements
            .iter()
            .zip(&paths)
            .map(|(placement, path)| (placement.term, path.clone()))
            .collect();
        let active: HashSet<_> = owners.iter().collect();
        self.chunks.retain(|key, _| active.contains(key));
        let tables = [Table::GraphHierarchy, Table::TopoHierarchy];
        for (term, path) in &owners {
            use std::collections::hash_map::Entry;
            let Entry::Vacant(slot) = self.chunks.entry((*term, path.clone())) else {
                continue;
            };
            let mut chunk = [Vec::new(), Vec::new()];
            for (table, nodes) in tables.into_iter().zip(&mut chunk) {
                if !source.present.contains(&table) {
                    continue;
                }
                let start = RowKey {
                    term: *term,
                    table,
                    key: String::new(),
                };
                for (_, value) in source
                    .rows
                    .range(start..)
                    .take_while(|(row, _)| row.term == *term && row.table == table)
                {
                    let mut value = if path.is_empty() {
                        value.clone()
                    } else {
                        absolutize(value.clone(), path)
                    };
                    let map = value
                        .as_object_mut()
                        .context("a hierarchy row is not an object")?;
                    map.insert("sibling_order".into(), json!(0));
                    map.insert("traversal_order".into(), json!(0));
                    nodes.push(serde_json::from_value::<GraphHierarchyNodeDef>(value)?);
                }
            }
            slot.insert(chunk);
        }

        let mut fabric = expand_scope_local(slice, address)?;
        for (column, table) in tables.into_iter().enumerate() {
            if !source.present.contains(&table) {
                continue;
            }
            let rows: Vec<(usize, &GraphHierarchyNodeDef)> = owners
                .iter()
                .enumerate()
                .flat_map(|(owner, key)| {
                    self.chunks[key][column].iter().map(move |row| (owner, row))
                })
                .collect();
            let order = traversal_order(
                slice,
                table,
                &paths,
                rows.len(),
                rows.iter().map(|(owner, _)| *owner),
                |index| rows[index].1.path.as_str(),
            )?;
            let mut siblings = HashMap::<Option<&str>, u32>::new();
            let ordered = order
                .into_iter()
                .enumerate()
                .map(|(index, row)| {
                    let node = rows[row].1;
                    let slot = siblings.entry(node.parent_path.as_deref()).or_default();
                    let mut node = node.clone();
                    node.sibling_order = *slot;
                    node.traversal_order = index as u32;
                    *slot += 1;
                    node
                })
                .collect();
            match table {
                Table::GraphHierarchy => fabric.graph_hierarchy = ordered,
                Table::TopoHierarchy => {
                    fabric
                        .internal_topology
                        .as_mut()
                        .context("missing saved topology")?
                        .hierarchy = ordered;
                }
                _ => unreachable!("hierarchy tables"),
            }
        }
        Ok(fabric)
    }
}

/// What [`expand_stream`] hands the visitor.
#[derive(Debug)]
pub enum Emitted {
    /// One record of a table, in flat order. `key` is the absolute key of a keyed table.
    Row {
        table: Table,
        key: Option<String>,
        value: Value,
    },
    /// A root fact, by field name.
    Root { field: String, value: Value },
}

/// Visit every record of the model in today's flat order, table by table. Each table is
/// materialized alone, never the whole flat model.
pub fn expand_stream(model: &Model<TermKey>, visit: &mut dyn FnMut(Emitted)) -> Result<()> {
    expand_stream_in_scope(model, None, visit)
}

fn expand_stream_in_scope(
    model: &Model<TermKey>,
    local_scope: Option<&str>,
    visit: &mut dyn FnMut(Emitted),
) -> Result<()> {
    for (field, value) in &model.root_facts {
        // The term route findings and captured pin classes belong to the stored model.
        if matches!(
            field.as_str(),
            crate::build::fixed_routes_terms::STORED_FACT
                | crate::build::fixed_routes_terms::pin_classes::FACT
                | crate::build::fixed_routes_terms::assignment_classes::FACT
                | crate::build::hierarchy_order::FACT
                | crate::build::rack_hierarchy::FACT
        ) {
            continue;
        }
        visit(Emitted::Root {
            field: field.clone(),
            value: value.clone(),
        });
    }
    let positions = frame_placements_in_scope(model, local_scope)?;
    for &table in Table::ALL {
        // The frames are not a field of the flat model: they derive the rack positions below.
        if !model.present.contains(&table) || table.is_term_only() {
            continue;
        }
        let mut items = table_items(model, table)?;
        if table == Table::Racks && !positions.is_empty() {
            for item in &mut items {
                let Some(id) = item.value.get("id").and_then(Value::as_str) else {
                    continue;
                };
                if let Some(placed) = positions.get(id) {
                    let position = crate::verilog_placement::position_of_mm(&placed.position_mm)?;
                    item.value["position_3d"] = serde_json::to_value(position)?;
                    if placed.rotation_udeg != 0 {
                        item.value["rotation_udeg"] = json!(placed.rotation_udeg);
                    }
                    if let Some(entries) = &placed.orientation {
                        item.value["orientation"] =
                            json!(crate::verilog_placement::orientation_strings(entries));
                    }
                }
            }
        }
        if table == Table::RackFaceGeometry && !positions.is_empty() {
            for item in &mut items {
                if let Some(placed) = item.key.as_deref().and_then(|id| positions.get(id)) {
                    turn_facing(&mut item.value, placed, 1)?;
                }
            }
        }
        if table.is_hierarchy() {
            recompute_counters(&mut items);
        }
        for item in items {
            visit(Emitted::Row {
                table,
                key: item.key,
                value: item.value,
            });
        }
    }
    Ok(())
}

/// The absolute placement (position and turn) of every cell a frame of the model places: the
/// frames of each placement of each term, read as clauses scoped to the placement (the root
/// term's as unscoped clauses) and solved by the one rule of
/// [`crate::verilog_placement::absolute_frames_of`].
pub fn frame_placements(model: &Model<TermKey>) -> Result<BTreeMap<String, Placed>> {
    frame_placements_in_scope(model, None)
}

fn frame_placements_in_scope(
    model: &Model<TermKey>,
    local_scope: Option<&str>,
) -> Result<BTreeMap<String, Placed>> {
    if !model.present.contains(&Table::PlacementFrames) {
        return Ok(BTreeMap::new());
    }
    let paths = model.placement_paths();
    let mut clauses: Vec<(String, Frame, Option<String>)> = Vec::new();
    for (p, placement) in model.placements.iter().enumerate() {
        let start = RowKey {
            term: placement.term,
            table: Table::PlacementFrames,
            key: String::new(),
        };
        for (row, value) in model
            .rows
            .range(start..)
            .take_while(|(k, _)| k.term == placement.term && k.table == Table::PlacementFrames)
        {
            let target = if paths[p].is_empty() {
                row.key.clone()
            } else {
                absolutize_str(&row.key, &paths[p])
            };
            let scope = (p != 0).then(|| paths[p].clone());
            clauses.push((target, frame_of_value(value)?, scope));
        }
    }
    crate::verilog_placement::frames_in_scope(
        clauses
            .iter()
            .map(|(target, value, scope)| (target.as_str(), *value, scope.as_deref())),
        local_scope,
    )
}

/// Turn the `facing` of a rack face geometry row by the quarter turns of `rotation_udeg`, forward
/// (`direction` 1, expansion) or back (`-1`, normalization). Any other angle has no facing to
/// turn: the build refuses a facing under one.
fn turn_facing(value: &mut Value, placed: &Placed, direction: i64) -> Result<()> {
    ensure!(
        placed.orientation.is_none(),
        "a rack face geometry sits in a frame that turns in three dimensions (RT_ORIENTATION_AXES, \
         frame {}): face geometry outside a building is RT-ARCH-820 stage b",
        placed.general_frame.as_deref().unwrap_or("of the rack")
    );
    let rotation_udeg = placed.rotation_udeg;
    if rotation_udeg == 0 {
        return Ok(());
    }
    ensure!(
        crate::placement_frame::is_quarter_turn(rotation_udeg),
        "a rack face geometry sits in a frame turned by {rotation_udeg} micro-degrees: only \
         quarter turns are supported above authored face geometry"
    );
    let facing = value
        .get("facing")
        .and_then(Value::as_str)
        .and_then(fabric_model::face_geometry::RackFacing::parse)
        .context("a rack face geometry holds no facing")?;
    let turned = facing.turned(direction * crate::placement_frame::quarter_turns(rotation_udeg));
    value["facing"] = json!(turned.as_str());
    Ok(())
}

/// The flat model the rows stand for.
pub fn expand(model: &Model<TermKey>) -> Result<FabricDef> {
    expand_where(model, &|_, _, _| true)
}

/// [`expand`], keeping of the records only those `keep` accepts (the table, the absolute key of a
/// keyed table, the absolute record). The flat counters and the derived fields of a record are
/// those of the whole expansion: a record is dropped after they are set. The unit of
/// `build::unit` keeps the records at or under one placement.
pub fn expand_where(
    model: &Model<TermKey>,
    keep: &dyn Fn(Table, Option<&str>, &Value) -> bool,
) -> Result<FabricDef> {
    expand_where_in_scope(model, None, keep)
}

/// Expand the records of a placement slice in the placement's frame.
pub(crate) fn expand_scope_local(model: &Model<TermKey>, address: &str) -> Result<FabricDef> {
    expand_where_in_scope(model, Some(address), &|_, _, _| true)
}

fn expand_where_in_scope(
    model: &Model<TermKey>,
    local_scope: Option<&str>,
    keep: &dyn Fn(Table, Option<&str>, &Value) -> bool,
) -> Result<FabricDef> {
    let mut top = Map::new();
    let mut topology = Map::new();
    let mut services = Map::new();
    let mut node_kinds: BTreeMap<String, Value> = BTreeMap::new();
    let mut tables: BTreeMap<Table, (Vec<Value>, Map<String, Value>)> = BTreeMap::new();
    for &table in model.present.iter().filter(|t| !t.is_term_only()) {
        tables.insert(table, (Vec::new(), Map::new()));
    }
    expand_stream_in_scope(model, local_scope, &mut |emitted| match emitted {
        Emitted::Root { field, value } => {
            top.insert(field, value);
        }
        Emitted::Row { table, key, value } => {
            if !keep(table, key.as_deref(), &value) {
                return;
            }
            let slot = tables.get_mut(&table).expect("present table");
            match table.shape() {
                Shape::Seq => slot.0.push(value),
                Shape::Keyed => {
                    slot.1.insert(key.expect("keyed row has a key"), value);
                }
                Shape::Named => {
                    let name = value["name"].as_str().unwrap_or_default().to_owned();
                    slot.1.insert(name, value["members"].clone());
                }
            }
        }
    })?;
    for (table, (list, map)) in tables {
        let name = table.name();
        let value = match table.shape() {
            Shape::Seq => Value::Array(list),
            _ => Value::Object(map),
        };
        if table == Table::HierarchyNodeKinds {
            if let Value::Object(map) = value {
                node_kinds.extend(map);
            }
        } else if let Some(sub) = name.strip_prefix("internal_topology.fabric.") {
            services.insert(sub.to_owned(), value);
        } else if let Some(sub) = name.strip_prefix("internal_topology.") {
            topology.insert(sub.to_owned(), value);
        } else {
            top.insert(name.to_owned(), value);
        }
    }
    // The route collections of a term-track model are derived from its rows, not rows
    // (`build::routes::expand_routes`): the flat model has them empty until its caller fills them.
    for field in [
        "connections",
        "bundles",
        "connectors",
        "switches",
        "computes",
        "racks",
        "panels",
    ] {
        top.entry(field).or_insert_with(|| Value::Array(Vec::new()));
    }
    if model
        .present
        .iter()
        .any(|t| t.name().starts_with("internal_topology."))
    {
        topology
            .entry("fabric_links")
            .or_insert_with(|| Value::Array(Vec::new()));
        topology.insert("fabric".into(), Value::Object(services));
        top.insert("internal_topology".into(), Value::Object(topology));
    }
    let mut flat: FabricDef =
        serde_json::from_value(Value::Object(top)).context("rebuild the flat model")?;
    for (path, kind) in node_kinds {
        flat.hierarchy_node_kinds.insert(
            path,
            serde_json::from_value(kind).context("rebuild a hierarchy node kind")?,
        );
    }
    if model.components_indexed {
        flat.rebuild_components();
    }
    Ok(flat)
}

/// `Ok` when two flat models are structurally equal, the first differing field otherwise: every
/// serialized field, the runtime node kinds and the component index. The source origins are not
/// compared here: they are neither rows nor a root fact of the model, so a model expanded from
/// rows holds none; they are replayed from the cells and the stored sources
/// (`build::origins::replay_stored`) and held to the flat origins by the stored-fabric law, which
/// runs on every corpus design and has no exclusion.
pub fn same(a: &FabricDef, b: &FabricDef) -> Result<(), String> {
    use rayon::prelude::*;
    // The two serializations, and the comparisons below, are independent of each other: they run
    // side by side. Every comparison still happens, and an error names what the one-after-the-other
    // order named (the serialization of `a`, then of `b`, then the first differing field).
    let (ra, rb) = rayon::join(|| serde_json::to_value(a), || serde_json::to_value(b));
    let (mut va, mut vb) = (
        ra.map_err(|e| e.to_string())?,
        rb.map_err(|e| e.to_string())?,
    );
    for value in [&mut va, &mut vb] {
        if let Value::Object(fields) = value {
            fields.remove("source_origins");
        }
    }
    let sorted = |f: &FabricDef| {
        let mut v: Vec<String> = f
            .components
            .par_iter()
            .map(|(k, c)| format!("{k}={c:?}"))
            .collect();
        v.par_sort();
        v
    };
    let (values_equal, (kinds_equal, components_equal)) = rayon::join(
        || values_equal(&va, &vb),
        || {
            rayon::join(
                || a.hierarchy_node_kinds == b.hierarchy_node_kinds,
                || sorted(a) == sorted(b),
            )
        },
    );
    if !values_equal {
        let (Value::Object(x), Value::Object(y)) = (&va, &vb) else {
            return Err("not objects".into());
        };
        for key in x.keys().chain(y.keys()) {
            if x.get(key) != y.get(key) {
                return Err(format!("field {key} differs"));
            }
        }
        return Err("values differ".into());
    }
    if !kinds_equal {
        return Err("field hierarchy_node_kinds differs".into());
    }
    if !components_equal {
        return Err("field components differs".into());
    }
    Ok(())
}

/// `a == b` for two JSON values, the lists and the objects compared piece by piece side by side
/// (every element and every field is still compared; the answer is the one `==` gives).
fn values_equal(a: &Value, b: &Value) -> bool {
    use rayon::prelude::*;
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len()
                && x.par_chunks(4096)
                    .zip(y.par_chunks(4096))
                    .all(|(p, q)| p == q)
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .collect::<Vec<_>>()
                    .par_iter()
                    .all(|(key, value)| y.get(key.as_str()).is_some_and(|w| values_equal(value, w)))
        }
        _ => a == b,
    }
}

/// Fail naming the fields when the report holds an unclassified difference.
pub fn ensure_classified(report: &LocalityReport) -> Result<()> {
    if report.other_fields.is_empty() {
        return Ok(());
    }
    let names: Vec<String> = report
        .other_fields
        .iter()
        .map(|(f, s)| format!("{f} (count {}, e.g. {})", s.count, s.example))
        .collect();
    bail!(
        "unclassified placement-dependent fields: {}",
        names.join("; ")
    )
}

#[cfg(test)]
mod same_tests {
    use super::*;

    /// The piece by piece comparison answers what `==` answers, on lists longer than a chunk and
    /// on a difference in the first, a middle and the last element, in a field and a length.
    #[test]
    fn values_equal_answers_what_equality_answers() {
        let list =
            |n: usize| Value::Array((0..n).map(|i| json!({"i": i, "t": [i, i + 1]})).collect());
        let object = |n: usize| {
            Value::Object(
                (0..n)
                    .map(|i| (format!("k{i}"), list(i * 1500 % 9000)))
                    .collect(),
            )
        };
        let base = object(40);
        assert!(values_equal(&base, &base.clone()));
        for at in [0usize, 4095, 4096, 8191, 8999] {
            let mut other = list(9000);
            other[at]["i"] = json!(-1);
            assert!(!values_equal(&list(9000), &other), "element {at}");
            assert_eq!(values_equal(&list(9000), &other), list(9000) == other);
        }
        assert!(!values_equal(&list(9000), &list(8999)));
        let mut other = base.clone();
        other["k39"][8999 % 5000] = json!(null);
        assert_eq!(values_equal(&base, &other), base == other);
        let mut fewer = base.clone();
        fewer.as_object_mut().unwrap().remove("k3");
        assert!(!values_equal(&base, &fewer) && !values_equal(&fewer, &base));
        assert!(!values_equal(&json!(1), &json!(1.5)) && values_equal(&json!("a"), &json!("a")));
    }

    /// `same` on two equal flat models, and the field it names on a difference.
    #[test]
    fn same_names_the_first_differing_field() {
        let a = FabricDef::new("x");
        let mut b = FabricDef::new("x");
        assert!(same(&a, &b).is_ok());
        b.name = "y".into();
        assert_eq!(same(&a, &b), Err("field name differs".to_owned()));
    }
}

#[cfg(test)]
mod frame_tests {
    use super::*;

    /// A deterministic generator (no dependency): the numbers of one seed.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self, below: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) % below
        }
    }

    fn walk(
        at: usize,
        path: &str,
        ty: usize,
        cells: &[Vec<(String, usize)>],
        out: &mut Vec<Placement<TermKey>>,
        paths: &mut Vec<String>,
    ) {
        for (name, child) in &cells[ty] {
            let child_path = join(path, name);
            out.push(Placement {
                parent: Some(at),
                local: name.clone(),
                term: TermKey(*child as u32),
            });
            paths.push(child_path.clone());
            let index = out.len() - 1;
            walk(index, &child_path, *child, cells, out, paths);
        }
    }

    /// The frames law: for a random tree of block types whose blocks each author positions of
    /// their own cells (and of cells one level deeper), the positions `expand` recomputes from the
    /// `PlacementFrames` rows equal `absolute_frames` of the obligations a flat expansion of
    /// the same blocks writes (each repeated over its placements, scoped to the placement).
    #[test]
    fn frames_expand_to_the_positions_of_the_flat_obligations() {
        let mut agreed = 0;
        for seed in 0..300u64 {
            let mut rng = Lcg(seed);
            // Types 0..types; a type only has cells of higher types, so the tree is finite.
            let types = 2 + rng.next(4) as usize;
            let mut cells: Vec<Vec<(String, usize)>> = vec![Vec::new(); types];
            for (t, list) in cells.iter_mut().enumerate().take(types - 1) {
                for c in 0..rng.next(3) + 1 {
                    let child = t + 1 + rng.next((types - 1 - t) as u64) as usize;
                    list.push((format!("c{c}"), child));
                }
            }
            // Per type, the frames its block authors: (relative path, offset and turn). A third of
            // the frames do not turn, a third turn by quarters, a third by any micro-degrees.
            let mut frames: Vec<Vec<(String, Frame)>> = vec![Vec::new(); types];
            let turn = |rng: &mut Lcg| -> i64 {
                match rng.next(3) {
                    0 => 0,
                    1 => rng.next(9) as i64 * 90_000_000 - 360_000_000,
                    _ => (rng.next(721) as i64 - 360) * 1_000_000 + rng.next(1000) as i64 * 1_000,
                }
            };
            for t in 0..types {
                for (name, child) in cells[t].clone() {
                    if rng.next(3) > 0 {
                        let at = [
                            rng.next(2000) as i64 - 500,
                            rng.next(300) as i64,
                            rng.next(9000) as i64,
                        ];
                        let rotation_udeg = turn(&mut rng);
                        frames[t].push((
                            name.clone(),
                            Frame {
                                offset_mm: at,
                                rotation_udeg,
                                axes: None,
                            },
                        ));
                    }
                    if !cells[child].is_empty() && rng.next(4) == 0 {
                        let (inner, _) = cells[child][0].clone();
                        let at = [rng.next(50) as i64, 7, rng.next(50) as i64];
                        let rotation_udeg = turn(&mut rng);
                        frames[t].push((
                            format!("{name}/{inner}"),
                            Frame {
                                offset_mm: at,
                                rotation_udeg,
                                axes: None,
                            },
                        ));
                    }
                }
            }
            // The placements, depth first, and the flat clauses of every placement.
            let mut placements: Vec<Placement<TermKey>> = vec![Placement {
                parent: None,
                local: String::new(),
                term: TermKey(0),
            }];
            let mut paths = vec![String::new()];
            walk(0, "", 0, &cells, &mut placements, &mut paths);
            let mut clauses: Vec<(String, Frame, Option<String>)> = Vec::new();
            let mut rows = BTreeMap::new();
            for (p, placement) in placements.iter().enumerate() {
                let t = placement.term.0 as usize;
                for (relative, offset) in &frames[t] {
                    let root = paths[p].is_empty();
                    let target = join(&paths[p], relative);
                    clauses.push((target, *offset, (!root).then(|| paths[p].clone())));
                    let key = if root {
                        relative.clone()
                    } else {
                        format!("{REL}/{relative}")
                    };
                    rows.insert(
                        RowKey {
                            term: placement.term,
                            table: Table::PlacementFrames,
                            key,
                        },
                        frame_value(*offset),
                    );
                }
            }
            let model = Model {
                terms: (0..types)
                    .map(|t| {
                        (
                            TermKey(t as u32),
                            Term {
                                label: format!("t{t}"),
                                variant_of: None,
                                reason: None,
                            },
                        )
                    })
                    .collect(),
                placements,
                placement_counts: BTreeMap::new(),
                variant_contexts: BTreeMap::new(),
                contexts: Default::default(),
                context_overrides: Vec::new(),
                rows,
                cells: BTreeMap::new(),
                placement_overrides: Vec::new(),
                root: TermKey(0),
                root_facts: BTreeMap::new(),
                present: [Table::PlacementFrames].into_iter().collect(),
                orders: BTreeMap::new(),
                components_indexed: false,
                ranks: BTreeMap::new(),
            };
            let flat = crate::verilog_placement::absolute_frames_of(
                clauses
                    .iter()
                    .map(|(target, value, scope)| (target.as_str(), *value, scope.as_deref())),
            );
            let expanded = frame_placements(&model);
            match (flat, expanded) {
                (Ok(flat), Ok(expanded)) => {
                    assert_eq!(flat, expanded, "seed {seed}");
                    agreed += 1;
                }
                // Two blocks positioning one cell is the conflict both sides report.
                (Err(_), Err(_)) => {}
                (flat, expanded) => panic!("seed {seed}: {flat:?} against {expanded:?}"),
            }
        }
        assert!(
            agreed > 50,
            "the generator makes mostly valid trees: {agreed}"
        );
    }

    #[test]
    fn frames_that_turn_in_three_dimensions_expand_to_the_positions_and_orientations_of_the_flat_rule(
    ) {
        let mut agreed = 0;
        let mut turned = 0;
        for seed in 0..300u64 {
            let mut rng = Lcg(seed);
            // Types 0..types; a type only has cells of higher types, so the tree is finite.
            let types = 2 + rng.next(4) as usize;
            let mut cells: Vec<Vec<(String, usize)>> = vec![Vec::new(); types];
            for (t, list) in cells.iter_mut().enumerate().take(types - 1) {
                for c in 0..rng.next(3) + 1 {
                    let child = t + 1 + rng.next((types - 1 - t) as u64) as usize;
                    list.push((format!("c{c}"), child));
                }
            }
            // Per type, the frames its block authors: (relative path, offset and turn). Half of the
            // frames that turn author orientation axes (RT-ARCH-820 stage a) instead of a yaw.
            let general = |rng: &mut Lcg, at: [i64; 3], rotation_udeg: i64| -> Frame {
                if rotation_udeg != 0 && rng.next(2) == 0 {
                    let axes = match rng.next(4) {
                        0 => ([[0, 0], [0, 0], [1, 0]], [[1, 0], [0, 0], [0, 0]]),
                        1 => ([[-1, 1], [0, 1], [-1, 0]], [[0, -1], [1, 0], [-1, 1]]),
                        2 => ([[1, 0], [2, 0], [2, 0]], [[2, 0], [1, 0], [-2, 0]]),
                        _ => ([[0, 0], [0, 1], [1, 0]], [[0, 0], [1, 0], [0, -1]]),
                    };
                    Frame {
                        offset_mm: at,
                        rotation_udeg: 0,
                        axes: Some(crate::placement_frame::Axes {
                            x: axes.0,
                            y: axes.1,
                        }),
                    }
                } else {
                    Frame {
                        offset_mm: at,
                        rotation_udeg,
                        axes: None,
                    }
                }
            };
            let mut frames: Vec<Vec<(String, Frame)>> = vec![Vec::new(); types];
            let turn = |rng: &mut Lcg| -> i64 {
                match rng.next(3) {
                    0 => 0,
                    1 => rng.next(9) as i64 * 90_000_000 - 360_000_000,
                    _ => (rng.next(721) as i64 - 360) * 1_000_000 + rng.next(1000) as i64 * 1_000,
                }
            };
            for t in 0..types {
                for (name, child) in cells[t].clone() {
                    if rng.next(3) > 0 {
                        let at = [
                            rng.next(2000) as i64 - 500,
                            rng.next(300) as i64,
                            rng.next(9000) as i64,
                        ];
                        let rotation_udeg = turn(&mut rng);
                        frames[t].push((name.clone(), general(&mut rng, at, rotation_udeg)));
                    }
                    if !cells[child].is_empty() && rng.next(4) == 0 {
                        let (inner, _) = cells[child][0].clone();
                        let at = [rng.next(50) as i64, 7, rng.next(50) as i64];
                        let rotation_udeg = turn(&mut rng);
                        frames[t].push((
                            format!("{name}/{inner}"),
                            general(&mut rng, at, rotation_udeg),
                        ));
                    }
                }
            }
            // The placements, depth first, and the flat clauses of every placement.
            let mut placements: Vec<Placement<TermKey>> = vec![Placement {
                parent: None,
                local: String::new(),
                term: TermKey(0),
            }];
            let mut paths = vec![String::new()];
            walk(0, "", 0, &cells, &mut placements, &mut paths);
            let mut clauses: Vec<(String, Frame, Option<String>)> = Vec::new();
            let mut rows = BTreeMap::new();
            for (p, placement) in placements.iter().enumerate() {
                let t = placement.term.0 as usize;
                for (relative, offset) in &frames[t] {
                    let root = paths[p].is_empty();
                    let target = join(&paths[p], relative);
                    clauses.push((target, *offset, (!root).then(|| paths[p].clone())));
                    let key = if root {
                        relative.clone()
                    } else {
                        format!("{REL}/{relative}")
                    };
                    rows.insert(
                        RowKey {
                            term: placement.term,
                            table: Table::PlacementFrames,
                            key,
                        },
                        frame_value(*offset),
                    );
                }
            }
            let model = Model {
                terms: (0..types)
                    .map(|t| {
                        (
                            TermKey(t as u32),
                            Term {
                                label: format!("t{t}"),
                                variant_of: None,
                                reason: None,
                            },
                        )
                    })
                    .collect(),
                placements,
                placement_counts: BTreeMap::new(),
                variant_contexts: BTreeMap::new(),
                contexts: Default::default(),
                context_overrides: Vec::new(),
                rows,
                cells: BTreeMap::new(),
                placement_overrides: Vec::new(),
                root: TermKey(0),
                root_facts: BTreeMap::new(),
                present: [Table::PlacementFrames].into_iter().collect(),
                orders: BTreeMap::new(),
                components_indexed: false,
                ranks: BTreeMap::new(),
            };
            let flat = crate::verilog_placement::absolute_frames_of(
                clauses
                    .iter()
                    .map(|(target, value, scope)| (target.as_str(), *value, scope.as_deref())),
            );
            let expanded = frame_placements(&model);
            match (flat, expanded) {
                (Ok(flat), Ok(expanded)) => {
                    // Positions, yaws, matrices and the frames that turn: all of `Placed`.
                    assert_eq!(flat, expanded, "seed {seed}");
                    turned += flat.values().filter(|p| p.orientation.is_some()).count();
                    agreed += 1;
                }
                // Two blocks positioning one cell is the conflict both sides report.
                (Err(_), Err(_)) => {}
                (flat, expanded) => panic!("seed {seed}: {flat:?} against {expanded:?}"),
            }
        }
        assert!(
            agreed > 50,
            "the generator makes mostly valid trees: {agreed}"
        );
        assert!(
            turned > 20,
            "the trees hold frames that turn in three dimensions: {turned}"
        );
    }
}
