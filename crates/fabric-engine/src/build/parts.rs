//! Facts `Bound` and `Parts`: the specification of a block type and the rows its placements own.
//!
//! Ownership follows `normalize.rs` (the specification of owner and key): a record belongs to the
//! deepest placement that is a prefix of every path it names. A device that has cells of its own is
//! a placement, so its row lives in its own term (its path is the relative root); any other part's
//! row lives in the term of the body that holds its cell. A hierarchy node belongs to the
//! placement of its parent node, which is the nearest physical ancestor: a body that is not
//! itself physical therefore *exposes* the nodes it holds with no physical ancestor inside it, and
//! the enclosing body takes them (one level deep: a cell and an index into that child's list).
use super::{BuildCx, Chain, Fact, LocalCell};
use crate::verilog::{
    auxiliary_switch_kind, compute_def, device_hardware_facts, hierarchy_node_kind,
    logical_plane_ordinal, parameters, port_banks, port_interfaces, rack_def, switch_def,
    unknown_specification_hint,
};
use anyhow::{bail, ensure, Context, Result};
use fabric_model::{
    normalized::{Table, TermKey, REL},
    schema::NodeKind,
    GraphHierarchyNodeDef,
};
use fabric_verilog::specification::{BoundSpecification, ComponentKind};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

fn first_instance_path(ids: &super::TermIds<'_>, target: TermKey) -> Option<String> {
    fn dfs(
        ids: &super::TermIds<'_>,
        cur: TermKey,
        target: TermKey,
        visited: &mut [bool],
        chain: &mut Chain,
    ) -> bool {
        if cur == target {
            return !chain.is_empty();
        }
        if visited[cur.0 as usize] {
            return false;
        }
        visited[cur.0 as usize] = true;
        for &cell in ids.first_child_cells(cur) {
            let child = ids.child(cur, cell);
            chain.push((cur, cell));
            if dfs(ids, child, target, visited, chain) {
                return true;
            }
            chain.pop();
        }
        false
    }
    let mut visited = vec![false; ids.len()];
    let mut chain = Vec::new();
    if dfs(ids, ids.root(), target, &mut visited, &mut chain) {
        let mut segments = Vec::new();
        for (term, cell) in chain {
            segments.extend(ids.paths(term).segments(cell).iter().cloned());
        }
        Some(fabric_verilog::identity::HierarchyPath(segments).canonical())
    } else {
        None
    }
}

/// `Bound`: the specification of a block type bound to its interface and parameters, or `None`
/// when the module carries no specification. Lane and breakout validation are `type_checks`.
pub struct Bound;

impl Fact for Bound {
    type Key = TermKey;
    type Value = Option<Arc<BoundSpecification>>;
    const NAME: &'static str = "Bound";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let name = cx.ids().name(term);
        let module = &cx.design().modules[name];
        let Some(id) = module.specification_id() else {
            return Ok(None);
        };
        let bound = cx
            .registry()
            .bind(id, &port_interfaces(module)?, &parameters(module, None)?)
            .map_err(|error| unknown_specification_hint(error.to_string(), id))
            .with_context(|| match first_instance_path(cx.ids(), term) {
                Some(path) => format!("bind physical specification at {path}"),
                None => format!("bind physical specification of module type {name}"),
            })?;
        let mut bound = bound;
        // A derived switch part (RT-ARCH-1017): the tier an `RT_SWITCH_TIER` clause gave it.
        if let Some(tier) = module
            .attributes
            .get(super::specialize::TIER_ATTRIBUTE)
            .and_then(serde_json::Value::as_str)
        {
            let parsed: fabric_verilog::specification::SwitchTier =
                serde_json::from_value(tier.into())?;
            if bound.specification.switch_tier != Some(parsed) {
                bound.specification.switch_tier = Some(parsed);
                bound.specification.tier_overridden = true;
            }
        }
        Ok(Some(Arc::new(bound)))
    }
}

/// The operating modes used by link decisions. Keep the complete vendor
/// specification in Bound for hardware disclosure and subsequent validation.
pub(super) fn operating_bound(
    cx: &BuildCx<'_>,
    term: TermKey,
) -> Result<Option<Arc<BoundSpecification>>> {
    let mut bound = cx.get::<Bound>(term)?.as_ref().clone();
    if let Some(selected) = cx.required_cable_mode(term) {
        select_cable_mode(
            bound
                .as_mut()
                .context("selected cable mode has no bound specification")?,
            selected,
        )?;
    }
    Ok(bound)
}

/// Restrict the operating copy of a cable to its selected mode, including both terminals.
pub(super) fn select_cable_mode(bound: &mut Arc<BoundSpecification>, selected: &str) -> Result<()> {
    ensure!(
        bound.modes.contains_key(selected),
        "selected mode {selected} is absent from its cable"
    );
    let configured = Arc::make_mut(bound);
    configured.modes.retain(|name, _| name == selected);
    for terminal in &mut configured.specification.terminals {
        terminal.modes.retain(|name| name == selected);
    }
    Ok(())
}

/// The bound specification inside a `Bound` value.
pub fn bound_of(value: &Arc<Option<Arc<BoundSpecification>>>) -> Option<&BoundSpecification> {
    (**value).as_deref()
}

/// One emitted row: the table, the local key and the payload (paths under the owner relative).
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub table: Table,
    pub key: String,
    pub value: Value,
}

/// A hierarchy node a body hands up: the cell below the body that leads to it and, when the node
/// is deeper, the index in that child's own exposed list. The kind and plane are copied up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exposed {
    pub cell: LocalCell,
    pub via: Option<u32>,
    pub kind: NodeKind,
    pub plane: Option<u32>,
}

/// What a term's placements own, and what the term hands to its parent.
#[derive(Debug, Clone, PartialEq)]
pub struct PartRows {
    pub rows: Vec<Row>,
    /// This physical owner derives its rack children from the structural cell tree.
    pub ranked_rack_children: bool,
    /// Hierarchy nodes with no physical ancestor inside this term, for the enclosing term.
    pub exposed: Vec<Exposed>,
    /// Racks with no typed Row ancestor inside this term, for the enclosing term.
    pub racks: Vec<ExposedRack>,
    /// Panels that are rack inventory with no rack above them inside this term, for the enclosing
    /// term (a panel row belongs to its rack's placement).
    pub panels: Vec<ExposedPanel>,
    /// Passive rack equipment and module trays with no rack above them inside this term, for the
    /// enclosing term (the row of a part belongs to its rack's placement, like a panel's).
    pub equipment: Vec<ExposedPanel>,
    /// The rack rows this term would own if no typed Row encloses it: a rack names its Row, so
    /// the grouping producer gives a rack under a Row to that Row's term. Whether a term sits
    /// under a Row is decided at assembly ([`super::term_lower`]), where these are kept or dropped.
    pub natural_racks: Vec<Row>,
    /// The cell chain below this term (empty for the term's own row) of every rack row in `rows`
    /// and `natural_racks`, by row key: how a constraint on a rack finds its row.
    pub rack_at: BTreeMap<String, Chain>,
}

/// A rack waiting for its Row: the cell below this term that leads to it, the index in that
/// child's list when it is deeper, and the term of the rack cell's type (for its specification).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExposedRack {
    pub cell: LocalCell,
    pub via: Option<u32>,
    pub spec_term: TermKey,
}

/// A panel waiting for its rack: the cell below this term that leads to it, the index in that
/// child's list when it is deeper, and the term of the panel cell's type (for its specification).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExposedPanel {
    pub cell: LocalCell,
    pub via: Option<u32>,
    pub spec_term: TermKey,
}

/// `Parts`: switches, computes, racks, hardware facts, stand-ins, omissions, auxiliary switch
/// kinds, topology scopes and hierarchy nodes, from the term's own cells, its `Bound` and the
/// `Parts` of the children that have cells.
pub struct Parts;

/// Path spelling inside an owner: the root owner keeps plain paths, any other owner writes
/// [`REL`] for itself and `REL/<local>` below.
struct Spelling {
    root: bool,
}

impl Spelling {
    fn own(&self) -> String {
        if self.root {
            String::new()
        } else {
            REL.to_string()
        }
    }
    fn below(&self, local: &str) -> String {
        if self.root {
            local.to_owned()
        } else {
            format!("{REL}/{local}")
        }
    }
}

#[derive(Default)]
struct Rows {
    rows: Vec<Row>,
    natural_racks: Vec<Row>,
    rack_at: BTreeMap<String, Chain>,
    next: BTreeMap<Table, u64>,
    substitutions: HashMap<String, Substitutions>,
}

type Substitutions = (
    Vec<fabric_model::StandInFact>,
    Vec<fabric_model::OmittedPart>,
);

impl Rows {
    fn seq(&mut self, table: Table, value: Value) -> String {
        let slot = self.next.entry(table).or_default();
        let key = crate::normalize::ordinal(*slot);
        *slot += 1;
        self.rows.push(Row {
            table,
            key: key.clone(),
            value,
        });
        key
    }
    /// Re-key the sequence tables in `tables` in the order the grouping producer lists them: by
    /// the identity string of the row (`normalize::sort_key`), then its serialized form.
    fn sort_by_identity(&mut self, tables: &[Table]) {
        for table in tables {
            let mut mine: Vec<Row> = Vec::new();
            let mut rest: Vec<Row> = Vec::new();
            for row in std::mem::take(&mut self.rows) {
                if row.table == *table {
                    mine.push(row);
                } else {
                    rest.push(row);
                }
            }
            mine.sort_by(|a, b| {
                crate::normalize::sort_key(*table, &a.value)
                    .cmp(&crate::normalize::sort_key(*table, &b.value))
                    .then_with(|| a.value.to_string().cmp(&b.value.to_string()))
            });
            for (n, row) in mine.iter_mut().enumerate() {
                row.key = crate::normalize::ordinal(n as u64);
            }
            self.rows = rest;
            self.rows.extend(mine);
        }
    }

    fn keyed(&mut self, table: Table, key: String, value: Value) {
        self.rows.push(Row { table, key, value });
    }

    /// A direct empty rack is a natural row until its enclosing Row claims it.
    /// Compact the retained natural rows before assigning the Row's ordinals.
    fn remove_claimed_natural_racks(&mut self, claimed: impl Fn(&[(TermKey, LocalCell)]) -> bool) {
        if self.natural_racks.is_empty() {
            return;
        }
        let mut previous = std::mem::take(&mut self.rack_at);
        let mut ordinal = 0;
        self.natural_racks.retain_mut(|row| {
            let at = previous
                .remove(&row.key)
                .expect("a natural rack has its placing chain");
            if claimed(&at) {
                return false;
            }
            row.key = crate::normalize::ordinal(ordinal);
            ordinal += 1;
            self.rack_at.insert(row.key.clone(), at);
            true
        });
        self.next.insert(Table::Racks, ordinal);
    }

    /// Every row one specified component at `path` contributes.
    fn component(
        &mut self,
        path: &str,
        at: Chain,
        bound: &BoundSpecification,
        catalog: &crate::verilog_harness::Catalog,
    ) -> Result<()> {
        let specification = &bound.specification;
        // The installed optics (the same pure pieces the flat lowering calls).
        specification.validate_transceivers()?;
        if !specification.transceivers.is_empty() {
            bound.validate_port_capacity_partitions()?;
            for optic in
                crate::verilog_transceivers::transceivers_of(path, bound, catalog.profiles())?
            {
                self.seq(Table::Transceivers, serde_json::to_value(optic)?);
            }
        }
        if !self.substitutions.contains_key(&specification.id) {
            let resolved = crate::verilog::specification_substitutions(specification)?;
            self.substitutions
                .insert(specification.id.clone(), resolved);
        }
        let (stand_ins, omissions) = &self.substitutions[&specification.id];
        let stand_ins = (!stand_ins.is_empty())
            .then(|| serde_json::to_value(stand_ins))
            .transpose()?;
        let omissions = (!omissions.is_empty())
            .then(|| serde_json::to_value(omissions))
            .transpose()?;
        if let Some(value) = stand_ins {
            self.keyed(Table::ComponentStandIns, path.to_owned(), value);
        }
        if let Some(value) = omissions {
            self.keyed(Table::ComponentOmissions, path.to_owned(), value);
        }
        if let Some(role) = specification.topology_scope {
            self.keyed(
                Table::TopologyScopes,
                path.to_owned(),
                serde_json::to_value(role)?,
            );
        }
        // The authored face offset and the vendor faceplate label of each port: functions of the
        // bound specification, keyed by the port path (RT-ARCH-807, RT-ARCH-813).
        for (terminal, face) in specification
            .port_faces_nm()
            .map_err(|error| anyhow::anyhow!("{path}: {error}"))?
        {
            self.keyed(
                Table::PortFaces,
                format!("{path}/{}", fabric_verilog::identity::escape(&terminal)),
                serde_json::to_value(face)?,
            );
        }
        for (terminal, label) in specification
            .faceplate_labels()
            .map_err(|error| anyhow::anyhow!("{path}: {error}"))?
        {
            self.keyed(
                Table::PortFaceplateLabels,
                format!("{path}/{}", fabric_verilog::identity::escape(&terminal)),
                serde_json::to_value(label)?,
            );
        }
        let (ports, nvlink_ports) = port_banks(path, bound)?;
        if let Some(facts) = device_hardware_facts(path, bound)? {
            self.keyed(
                Table::DeviceHardwareFacts,
                path.to_owned(),
                serde_json::to_value(facts)?,
            );
        }
        match specification.kind {
            ComponentKind::Computer => {
                let def = compute_def(path, "", bound, ports, nvlink_ports)?;
                self.seq(Table::Computes, device_row(&def)?);
            }
            ComponentKind::Switch => {
                if let Some(kind) = auxiliary_switch_kind(specification) {
                    self.keyed(
                        Table::AuxiliarySwitchKinds,
                        path.to_owned(),
                        serde_json::to_value(kind)?,
                    );
                }
                let def = switch_def(path, "", bound, ports)?;
                self.seq(Table::Switches, device_row(&def)?);
            }
            ComponentKind::Rack => {
                let mut def = rack_def(path.to_owned(), specification);
                def.envelope_mm = crate::verilog_placement::rack_envelope_of(path, bound)?;
                let slot = self.next.entry(Table::Racks).or_default();
                let key = crate::normalize::ordinal(*slot);
                *slot += 1;
                self.rack_at.insert(key.clone(), at);
                self.natural_racks.push(Row {
                    table: Table::Racks,
                    key,
                    value: serde_json::to_value(def)?,
                });
            }
            _ => {}
        }
        Ok(())
    }
}

/// A device row. The device `name` is its path below the enclosing placement, spelled with dots:
/// the grouping producer drops it and expansion recomputes it, so the term rows carry null.
fn device_row<T: serde::Serialize>(def: &T) -> Result<Value> {
    let mut value = serde_json::to_value(def)?;
    if let Value::Object(map) = &mut value {
        map.insert("name".into(), Value::Null);
    }
    Ok(value)
}

/// The path of an exposed node below `term` and its local id, rendered through the path tables of
/// the terms on the way down.
pub(super) fn render_exposed(
    cx: &BuildCx<'_>,
    term: TermKey,
    node: &Exposed,
) -> Result<(String, String)> {
    let ids = cx.ids();
    let paths = ids.paths(term);
    let head = paths.render(node.cell);
    match node.via {
        None => Ok((head, paths.cell(node.cell).local_name.clone())),
        Some(index) => {
            let child = ids.child(term, node.cell);
            let parts = cx.get::<Parts>(child)?;
            let below = parts
                .exposed
                .get(index as usize)
                .context("an exposed hierarchy node names a missing child entry")?;
            let (path, local_id) = render_exposed(cx, child, below)?;
            Ok((format!("{head}/{path}"), local_id))
        }
    }
}

/// The typed segments of an exposed hierarchy node below `term`: siblings are ordered by these.
fn exposed_segments(
    cx: &BuildCx<'_>,
    term: TermKey,
    node: &Exposed,
) -> Result<Vec<fabric_verilog::identity::PathSegment>> {
    let ids = cx.ids();
    let mut segments = ids.paths(term).segments(node.cell).to_vec();
    if let Some(index) = node.via {
        let child = ids.child(term, node.cell);
        let parts = cx.get::<Parts>(child)?;
        let below = parts
            .exposed
            .get(index as usize)
            .context("an exposed hierarchy node names a missing child entry")?;
        segments.extend(exposed_segments(cx, child, below)?);
    }
    Ok(segments)
}

/// The path of an exposed rack below `term` (the same walk as for a hierarchy node).
fn render_rack(cx: &BuildCx<'_>, term: TermKey, rack: &ExposedRack) -> Result<String> {
    let ids = cx.ids();
    let head = ids.paths(term).render(rack.cell);
    match rack.via {
        None => Ok(head),
        Some(index) => {
            let child = ids.child(term, rack.cell);
            let parts = cx.get::<Parts>(child)?;
            let below = parts
                .racks
                .get(index as usize)
                .context("an exposed rack names a missing child entry")?;
            Ok(format!("{head}/{}", render_rack(cx, child, below)?))
        }
    }
}

/// The path of an exposed panel below `term` (the same walk as for a rack).
fn render_panel(cx: &BuildCx<'_>, term: TermKey, panel: &ExposedPanel) -> Result<String> {
    let ids = cx.ids();
    let head = ids.paths(term).render(panel.cell);
    match panel.via {
        None => Ok(head),
        Some(index) => {
            let child = ids.child(term, panel.cell);
            let parts = cx.get::<Parts>(child)?;
            let below = parts
                .panels
                .get(index as usize)
                .context("an exposed panel names a missing child entry")?;
            Ok(format!("{head}/{}", render_panel(cx, child, below)?))
        }
    }
}

/// The path of an exposed piece of rack equipment below `term` (the same walk as for a panel).
fn render_equipment(cx: &BuildCx<'_>, term: TermKey, item: &ExposedPanel) -> Result<String> {
    let ids = cx.ids();
    let head = ids.paths(term).render(item.cell);
    match item.via {
        None => Ok(head),
        Some(index) => {
            let child = ids.child(term, item.cell);
            let parts = cx.get::<Parts>(child)?;
            let below = parts
                .equipment
                .get(index as usize)
                .context("an exposed piece of rack equipment names a missing child entry")?;
            Ok(format!("{head}/{}", render_equipment(cx, child, below)?))
        }
    }
}

/// The module tray that holds an exposed panel below `term`, if any: its path below `term`, the
/// term of its type and the panel's position among the tray's modules. The tray's own term lists
/// its modules in instance order, so a module's position is its index in that list (the same walk
/// as [`render_panel`], stopping at the first tray term on the way down).
fn module_tray_of(
    cx: &BuildCx<'_>,
    term: TermKey,
    panel: &ExposedPanel,
) -> Result<Option<(String, TermKey, u32)>> {
    let Some(index) = panel.via else {
        return Ok(None);
    };
    let ids = cx.ids();
    let head = ids.paths(term).render(panel.cell);
    let child = ids.child(term, panel.cell);
    let bound = cx.get::<Bound>(child)?;
    if bound_of(&bound).is_some_and(|b| crate::verilog_panels::is_module_tray(b)) {
        return Ok(Some((head, child, index)));
    }
    let parts = cx.get::<Parts>(child)?;
    let below = parts
        .panels
        .get(index as usize)
        .context("an exposed panel names a missing child entry")?;
    Ok(module_tray_of(cx, child, below)?
        .map(|(path, spec, position)| (format!("{head}/{path}"), spec, position)))
}

/// The cells below `term` that lead to an exposed rack (the same walk as [`render_rack`]).
fn chain_rack(cx: &BuildCx<'_>, term: TermKey, rack: &ExposedRack) -> Result<Chain> {
    let mut chain = vec![(term, rack.cell)];
    if let Some(index) = rack.via {
        let child = cx.ids().child(term, rack.cell);
        let parts = cx.get::<Parts>(child)?;
        let below = parts
            .racks
            .get(index as usize)
            .context("an exposed rack names a missing child entry")?;
        chain.extend(chain_rack(cx, child, below)?);
    }
    Ok(chain)
}

impl Fact for Parts {
    type Key = TermKey;
    type Value = PartRows;
    const NAME: &'static str = "Parts";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let ids = cx.ids();
        let block = ids.block(term);
        let paths = ids.paths(term);
        let own_fact = cx.get::<Bound>(term)?;
        let own = bound_of(&own_fact);
        let root = term == ids.root();
        let spelling = Spelling { root };
        let mut out = Rows::default();
        let mut exposed = Vec::new();
        let mut racks = Vec::new();
        let mut panels: Vec<ExposedPanel> = Vec::new();
        let mut equipment: Vec<ExposedPanel> = Vec::new();
        let catalog = cx.catalog()?;
        let own_is_row = own.is_some_and(|b| b.specification.kind == ComponentKind::Row);
        let ranked_rack_children = ((root && own.is_none())
            || own.is_some_and(|b| b.specification.kind == ComponentKind::Datacenter))
            && super::rack_hierarchy::source_owns_frontier(cx, term)?;
        // The placement's own row: a device with cells of its own is owned by its own term.
        if !block.cells.is_empty() {
            if let Some(bound) = own {
                out.component(&spelling.own(), Vec::new(), bound, &catalog)?;
            }
        }
        let module = &cx.design().modules[ids.name(term)];
        for (index, cell) in block.cells.iter().enumerate() {
            let local = LocalCell(index as u32);
            let child = ids.child(term, local);
            let bound_fact = cx.get::<Bound>(child)?;
            let bound = bound_of(&bound_fact);
            let has_cells = !ids.block(child).cells.is_empty();
            if let Some(bound) = bound {
                ensure!(
                    module.cells[&cell.local_name].parameters.is_empty(),
                    "elaborator left unspecialized cell parameters at {}",
                    spelling.below(&paths.render(local))
                );
                if !has_cells {
                    out.component(
                        &spelling.below(&paths.render(local)),
                        vec![(term, local)],
                        bound,
                        &catalog,
                    )?;
                }
            }
            let is_row = bound.is_some_and(|b| b.specification.kind == ComponentKind::Row);
            if bound.is_some_and(|b| b.specification.kind == ComponentKind::Rack) {
                racks.push(ExposedRack {
                    cell: local,
                    via: None,
                    spec_term: child,
                });
            }
            match bound.map(|b| b.specification.kind) {
                Some(ComponentKind::Panel) => panels.push(ExposedPanel {
                    cell: local,
                    via: None,
                    spec_term: child,
                }),
                // A panel inside a computer or a switch is a part of that device, not rack
                // inventory (RT-ARCH-799); a rack takes its panels in its own term.
                Some(ComponentKind::Computer | ComponentKind::Switch | ComponentKind::Rack) => {}
                _ if has_cells => {
                    let below = cx.get::<Parts>(child)?;
                    panels.extend(below.panels.iter().enumerate().map(|(i, p)| ExposedPanel {
                        cell: local,
                        via: Some(i as u32),
                        spec_term: p.spec_term,
                    }));
                }
                _ => {}
            }
            // Passive rack equipment goes up to the nearest rack above it, through everything.
            if bound.is_some_and(crate::verilog_rack_equipment::is_equipment) {
                equipment.push(ExposedPanel {
                    cell: local,
                    via: None,
                    spec_term: child,
                });
            }
            if has_cells {
                let below = cx.get::<Parts>(child)?;
                equipment.extend(
                    below
                        .equipment
                        .iter()
                        .enumerate()
                        .map(|(i, e)| ExposedPanel {
                            cell: local,
                            via: Some(i as u32),
                            spec_term: e.spec_term,
                        }),
                );
            }
            if has_cells && !is_row && !ranked_rack_children {
                let below = cx.get::<Parts>(child)?;
                racks.extend(below.racks.iter().enumerate().map(|(i, r)| ExposedRack {
                    cell: local,
                    via: Some(i as u32),
                    spec_term: r.spec_term,
                }));
            }
            match bound.and_then(|b| hierarchy_node_kind(&b.specification).map(|kind| (b, kind))) {
                Some((bound, kind)) => exposed.push(Exposed {
                    cell: local,
                    via: None,
                    kind,
                    plane: logical_plane_ordinal(bound)?,
                }),
                None if has_cells && !ranked_rack_children => {
                    let below = cx.get::<Parts>(child)?;
                    // An ordinary scope whose racks select it with RT_ROW is a Row node of this
                    // term; what it does not take for itself it hands up as before.
                    if !cx
                        .get::<super::constraints::RowSelection>(child)?
                        .is_empty()
                    {
                        exposed.push(Exposed {
                            cell: local,
                            via: None,
                            kind: NodeKind::Row,
                            plane: None,
                        });
                    }
                    exposed.extend(below.exposed.iter().enumerate().map(|(i, e)| Exposed {
                        cell: local,
                        via: Some(i as u32),
                        kind: e.kind.clone(),
                        plane: e.plane,
                    }));
                }
                None => {}
            }
        }
        // The panels of this rack are its own rows; a device encloses its panels; at the top a
        // panel with no rack is an error.
        let own_kind = own.map(|b| b.specification.kind);
        if !block.cells.is_empty() {
            match own_kind {
                Some(ComponentKind::Rack) => {
                    for panel in std::mem::take(&mut panels) {
                        let path = spelling.below(&render_panel(cx, term, &panel)?);
                        let spec_bound = cx.get::<Bound>(panel.spec_term)?;
                        let bound =
                            bound_of(&spec_bound).context("a panel cell has no specification")?;
                        let tray_bound;
                        let tray = match module_tray_of(cx, term, &panel)? {
                            Some((tray_path, tray_term, position)) => {
                                tray_bound = cx.get::<Bound>(tray_term)?;
                                Some(crate::verilog_panels::TrayModule {
                                    path: spelling.below(&tray_path),
                                    bound: bound_of(&tray_bound)
                                        .context("a module tray has no specification")?,
                                    position,
                                })
                            }
                            None => None,
                        };
                        let def = crate::verilog_panels::panel_def(
                            &catalog,
                            &path,
                            spelling.own(),
                            tray,
                            bound,
                        )
                        .map_err(|error| {
                            if root {
                                return error;
                            }
                            let at = cx
                                .get::<super::constraints::FirstPlacement>(term)
                                .map(|chain| super::constraints::render_chain(cx.ids(), &chain))
                                .unwrap_or_default();
                            if at.is_empty() {
                                error
                            } else {
                                let rel_prefix = format!("{}/", fabric_model::normalized::REL);
                                anyhow::anyhow!(
                                    format!("{error:#}").replace(&rel_prefix, &format!("{at}/"))
                                )
                            }
                        })?;
                        out.seq(Table::Panels, serde_json::to_value(def)?);
                    }
                    for item in std::mem::take(&mut equipment) {
                        let path = spelling.below(&render_equipment(cx, term, &item)?);
                        let spec_bound = cx.get::<Bound>(item.spec_term)?;
                        let bound = bound_of(&spec_bound)
                            .context("a piece of rack equipment has no specification")?;
                        let def = crate::verilog_rack_equipment::equipment_def(
                            &path,
                            || Ok(spelling.own()),
                            bound,
                        )?;
                        out.seq(Table::RackEquipment, serde_json::to_value(def)?);
                    }
                }
                Some(ComponentKind::Computer | ComponentKind::Switch) => panels.clear(),
                _ => {}
            }
            if root {
                if let Some(panel) = panels.first() {
                    let path = render_panel(cx, term, panel)?;
                    bail!("panel {path} requires an explicit containing rack");
                }
            }
        }
        // Equipment with no rack above it, at the top: the flat lowering's refusal.
        if root {
            if let Some(item) = equipment.first() {
                let bound_fact = cx.get::<Bound>(item.spec_term)?;
                let bound = bound_of(&bound_fact)
                    .context("a piece of rack equipment has no specification")?;
                crate::verilog_rack_equipment::equipment_def(
                    &render_equipment(cx, term, item)?,
                    || bail!("passive equipment requires an explicit rack ancestor"),
                    bound,
                )?;
            }
        }
        out.sort_by_identity(&[Table::Panels, Table::Transceivers, Table::RackEquipment]);
        // A physical body (or the top) owns the nodes below it; any other body hands them up.
        let physical = own.is_some_and(|b| hierarchy_node_kind(&b.specification).is_some());
        // The cells of an ordinary scope whose racks select it with RT_ROW (none for a Row).
        let selection = if own_is_row {
            Vec::new()
        } else {
            (*cx.get::<super::constraints::RowSelection>(term)?).clone()
        };
        if (own_is_row || !selection.is_empty()) && !block.cells.is_empty() {
            let claims_chain =
                |at: &[(TermKey, LocalCell)]| own_is_row || selection.iter().any(|c| c == at);
            let mut mine = Vec::new();
            let mut rest = Vec::new();
            for rack in racks.drain(..) {
                let at = chain_rack(cx, term, &rack)?;
                if claims_chain(&at) {
                    mine.push(rack);
                } else {
                    rest.push(rack);
                }
            }
            racks = rest;
            out.remove_claimed_natural_racks(claims_chain);
            for rack in mine {
                let path = spelling.below(&render_rack(cx, term, &rack)?);
                let spec_term_bound = cx.get::<Bound>(rack.spec_term)?;
                let bound =
                    bound_of(&spec_term_bound).context("a rack cell has no specification")?;
                let mut def = rack_def(path.clone(), &bound.specification);
                def.envelope_mm = crate::verilog_placement::rack_envelope_of(&path, bound)?;
                def.row = Some(spelling.own());
                let at = chain_rack(cx, term, &rack)?;
                let key = out.seq(Table::Racks, serde_json::to_value(def)?);
                out.rack_at.insert(key, at);
                // The authored U frame and facing of a rack that names its Row (RT-ARCH-807): the
                // rack specification's U pitch and U1 origin, and the facing the Row authors. The
                // row holds the Row's own facing; the quarter turns of the frames above the rack
                // turn it at expansion (`normalize::turn_facing`), as they derive its position.
                if let Some(facing) = own.and_then(|b| b.specification.rack_facing) {
                    if let Some((pitch, origin)) = bound
                        .specification
                        .rack_u_frame_nm()
                        .map_err(|error| anyhow::anyhow!("rack {path}: {error}"))?
                    {
                        out.keyed(
                            Table::RackFaceGeometry,
                            path.clone(),
                            serde_json::to_value(fabric_model::face_geometry::RackFaceGeometry {
                                facing,
                                u_pitch_nm: pitch,
                                u_origin_nm: origin,
                            })?,
                        );
                    }
                }
            }
        }
        // A physical body (or the top) owns every node below it. An ordinary scope selected as a
        // Row owns the nodes below its selecting racks (the parent of any other node skips it).
        let emit_all = root || physical;
        let taken: Vec<Exposed> = if emit_all {
            std::mem::take(&mut exposed)
        } else if !selection.is_empty() {
            let (taken, kept) = std::mem::take(&mut exposed)
                .into_iter()
                .partition(|node| selection.iter().any(|chain| chain[0].1 == node.cell));
            exposed = kept;
            taken
        } else {
            Vec::new()
        };
        if (emit_all || !taken.is_empty()) && !block.cells.is_empty() {
            // Siblings under one parent are ordered by their typed paths (no sibling pins yet).
            // The NVLink chips of the device join them: the projection adds one node per owner
            // component, and the placement pass orders every child by its cell's typed path.
            let chips = if emit_all {
                cx.get::<super::internal::NvlinkPorts>(cx.internal_class(term))?
                    .chips
                    .clone()
            } else {
                Vec::new()
            };
            enum Node<'a> {
                Exposed(&'a Exposed),
                Chip(&'a super::internal::ChipNode),
            }
            let mut ordered = Vec::with_capacity(taken.len() + chips.len());
            for node in &taken {
                ordered.push((exposed_segments(cx, term, node)?, Node::Exposed(node)));
            }
            for chip in &chips {
                ordered.push((chip.segments.clone(), Node::Chip(chip)));
            }
            ordered.sort_by(|a, b| a.0.cmp(&b.0));
            for (_, node) in ordered {
                let (local_id, path, kind, plane) = match node {
                    Node::Exposed(node) => {
                        let (path, local_id) = render_exposed(cx, term, node)?;
                        (local_id, path, node.kind.clone(), node.plane)
                    }
                    Node::Chip(chip) => (
                        chip.local_id.clone(),
                        chip.path.clone(),
                        chip.kind.clone(),
                        None,
                    ),
                };
                if !root
                    && matches!(
                        kind,
                        NodeKind::Datacenter
                            | NodeKind::Floor
                            | NodeKind::Hall
                            | NodeKind::Row
                            | NodeKind::Plane
                            | NodeKind::Tray
                            | NodeKind::TopologyScope
                    )
                {
                    let parent_kind = own
                        .and_then(|b| hierarchy_node_kind(&b.specification))
                        .unwrap_or(NodeKind::Row);
                    let allowed = match kind {
                        NodeKind::Datacenter => false,
                        NodeKind::Tray => parent_kind == NodeKind::Rack,
                        NodeKind::TopologyScope => matches!(
                            parent_kind,
                            NodeKind::Datacenter
                                | NodeKind::Floor
                                | NodeKind::Hall
                                | NodeKind::Row
                                | NodeKind::Plane
                                | NodeKind::TopologyScope
                        ),
                        NodeKind::Floor => parent_kind == NodeKind::Datacenter,
                        NodeKind::Hall => {
                            matches!(parent_kind, NodeKind::Datacenter | NodeKind::Floor)
                        }
                        NodeKind::Row => matches!(
                            parent_kind,
                            NodeKind::Datacenter | NodeKind::Hall | NodeKind::Plane
                        ),
                        NodeKind::Plane => matches!(
                            parent_kind,
                            NodeKind::Datacenter | NodeKind::Hall | NodeKind::Row
                        ),
                        _ => false,
                    };
                    if !allowed {
                        let parent =
                            super::power::first_path(cx, term).unwrap_or_else(|| spelling.own());
                        bail!("facility scope {parent}/{path} has incompatible parent {parent}");
                    }
                }
                let def = GraphHierarchyNodeDef {
                    local_id,
                    path: spelling.below(&path),
                    parent_path: (!root).then(|| spelling.own()),
                    kind,
                    logical_plane_ordinal: plane,
                    sibling_order: 0,
                    traversal_order: 0,
                };
                let mut value = serde_json::to_value(def)?;
                if let Value::Object(map) = &mut value {
                    // Flat counters are dropped and recomputed at expansion.
                    map.insert("sibling_order".into(), Value::Null);
                    map.insert("traversal_order".into(), Value::Null);
                }
                out.seq(Table::GraphHierarchy, value);
            }
        }
        Ok(PartRows {
            rows: out.rows,
            ranked_rack_children,
            exposed,
            racks,
            panels,
            equipment,
            natural_racks: out.natural_racks,
            rack_at: out.rack_at,
        })
    }
}
