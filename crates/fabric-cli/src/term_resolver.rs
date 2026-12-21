//! The engine's answers for the reconciliation of a term model (RT-ARCH-1036): the desired
//! connections that end on a port, or run a cable, composed lazily down the cell chain with the
//! lane paths of `wiring`, and whether a port is a declared NVLink terminal. The workspace crate
//! asks through [`fabric_reconcile::term_plan::TermResolver`] and does not depend on the engine;
//! `main` registers [`resolver`] beside the reader of term models.
use anyhow::Result;
use fabric_engine::build::{
    ids::LocalCell,
    internal::{End, LocalNet, LocalPin, NetEnd},
    routes::{self, ModelSource},
    wiring::{self, Pinned, WireSource},
};
use fabric_model::normalized::{
    absolutize_str, relativize_str, CheckedRoutePoints, Model, RowKey, Table, TermKey,
};
use fabric_reconcile::desired_catalog::DesiredDevice;
use fabric_reconcile::term_plan::{DesiredConn, TermResolver, TermSession};
use fabric_reconcile::term_runs::PlacementIndex;
use fabric_reconcile::ObservedDeviceType;
use fabric_verilog::specification::ComponentKind;
use fabric_workspace::TermFacts;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// The factory `main` registers.
pub(crate) fn resolver(facts: &TermFacts) -> Result<Box<dyn TermResolver>> {
    Ok(Box::new(EngineResolver {
        model: facts.model.clone(),
        ranges: facts.ranges.clone(),
        points: facts.points.clone(),
    }))
}

/// Index the compact saved routes once, on the first row asked for.
pub(crate) fn route_readers(
    stored: std::sync::Arc<fabric_engine::model_store::StoredModel>,
) -> (fabric_workspace::RangesFn, fabric_workspace::RoutePointsFn) {
    use fabric_engine::term_graph::route_ranges::SavedRouteRanges;
    use std::sync::{Arc, OnceLock};

    struct Index {
        stored: Arc<fabric_engine::model_store::StoredModel>,
        saved: OnceLock<std::result::Result<SavedRouteRanges, String>>,
    }
    impl Index {
        fn get(&self) -> Result<&SavedRouteRanges> {
            self.saved
                .get_or_init(|| {
                    // SavedRouteRanges and its point projection require unbundled 1-axis/2-axis
                    // route families rather than N-axis graph-table bundles.
                    let mut unbundled = self.stored.as_ref().clone();
                    unbundled.from_physical_snapshot = false;
                    unbundled.graph = Default::default();
                    SavedRouteRanges::read(Arc::new(unbundled)).map_err(|e| format!("{e:#}"))
                })
                .as_ref()
                .map_err(|e| anyhow::anyhow!("{e}"))
        }
    }

    let index = Arc::new(Index {
        stored,
        saved: OnceLock::new(),
    });
    let point_index = index.clone();
    let ranges: fabric_workspace::RangesFn = Arc::new(move |term, row| {
        let Ok((ranges, rows, closed_in_owner)) = index.get()?.classify_with_locality(term, row)
        else {
            return Ok(None);
        };
        Ok(Some(fabric_workspace::RouteInfo {
            ranges: ranges
                .into_iter()
                .map(|r| (r.start, r.len, r.signature))
                .collect(),
            rows: rows.into_iter().collect(),
            closed_in_owner,
        }))
    });
    let points: fabric_workspace::RoutePointsFn =
        Arc::new(move |term, row| point_index.get()?.checked_points(term, row));
    (ranges, points)
}

/// The resolver of a stored model held by itself (`diff` reads designs, not workspace states).
#[cfg(test)]
pub(crate) fn resolver_of(
    stored: fabric_engine::model_store::StoredModel,
) -> Box<dyn TermResolver> {
    let stored = std::sync::Arc::new(stored);
    let model = fabric_workspace::SharedTermModel::new(stored.clone());
    let (ranges, points) = route_readers(stored);
    Box::new(EngineResolver {
        model,
        ranges,
        points,
    })
}

struct EngineResolver {
    model: fabric_workspace::SharedTermModel,
    ranges: fabric_workspace::RangesFn,
    points: fabric_workspace::RoutePointsFn,
}

impl TermResolver for EngineResolver {
    fn model(&self) -> &Model {
        &self.model
    }

    fn session(&self) -> Box<dyn TermSession + '_> {
        let model = self.model();
        Box::new(Session {
            model,
            source: ModelSource::new(model, model),
            index: PlacementIndex::new(model),
            ranges: self.ranges.clone(),
            points: self.points.clone(),
        })
    }
}

struct Session<'a> {
    model: &'a Model,
    source: ModelSource<'a>,
    index: PlacementIndex<'a>,
    ranges: fabric_workspace::RangesFn,
    points: fabric_workspace::RoutePointsFn,
}

fn conn(c: fabric_model::ConnectionDef) -> DesiredConn {
    let cable_id = c
        .cable_name
        .clone()
        .or_else(|| match c.segment_cable_ids.as_slice() {
            [only] => Some(only.clone()),
            _ => None,
        });
    DesiredConn {
        src_path: c.src_path,
        dst_path: c.dst_path,
        length: c.length_nm,
        positions: c.positions,
        medium: c.medium,
        cables: c.segment_cable_ids,
        cable_id,
    }
}

/// A row describing a device or one of its terminals can belong to any enclosing
/// placement. Search the actual placement variants, from the device to the root.
fn enclosing_terms<'a>(
    model: &'a Model,
    index: &'a PlacementIndex<'_>,
    path: &str,
) -> impl Iterator<Item = (TermKey, String)> + 'a {
    let chain = index.resolve(path).chain;
    (0..=chain.len()).rev().map(move |depth| {
        let owner = index.names_of(&chain[..depth]).join("/");
        let term = model
            .variant_term_at(&owner)
            .unwrap_or_else(|| index.term_of(&chain[..depth]));
        (term, owner)
    })
}

fn rows_with_prefix<'a>(
    model: &'a Model,
    term: TermKey,
    table: Table,
    prefix: String,
) -> impl Iterator<Item = (&'a RowKey<TermKey>, &'a Value)> {
    let first = RowKey {
        term,
        table,
        key: prefix.clone(),
    };
    model.rows.range(first..).take_while(move |(key, _)| {
        key.term == term && key.table == table && key.key.starts_with(&prefix)
    })
}

impl Session<'_> {
    /// Read one normalized row at the placement that owns it. Most rows are shared unchanged.
    fn value_at<'a>(
        &self,
        key: &RowKey<TermKey>,
        value: &'a Value,
        owner: &str,
    ) -> Result<std::borrow::Cow<'a, Value>> {
        let mut placed = std::borrow::Cow::Borrowed(value);
        let mut apply = |pointer: &str, replacement: &Value| -> Result<()> {
            let slot = placed.to_mut().pointer_mut(pointer).ok_or_else(|| {
                anyhow::anyhow!(
                    "invalid override {pointer} for {} row {} at {owner}",
                    key.table.name(),
                    key.key
                )
            })?;
            *slot = replacement.clone();
            Ok(())
        };
        for entry in &self.model.placement_overrides {
            if entry.placement == owner && entry.table == key.table && entry.key == key.key {
                apply(&entry.pointer, &entry.value)?;
            }
        }
        let mut overrides = self
            .model
            .context_overrides
            .iter()
            .filter(|entry| {
                entry.term == key.term && entry.table == key.table && entry.key == key.key
            })
            .peekable();
        if overrides.peek().is_some() {
            let chain = self
                .index
                .resolve(owner)
                .chain
                .into_iter()
                .map(u32::try_from)
                .collect::<Result<Vec<_>, _>>()?;
            let (_, context) = self
                .model
                .context_of_chain(&chain)
                .ok_or_else(|| anyhow::anyhow!("no saved context for {owner}"))?;
            for entry in overrides.filter(|entry| entry.context == context) {
                apply(&entry.pointer, &entry.value)?;
            }
        }
        Ok(placed)
    }

    /// Auxiliary kinds are keyed by the switch path, which may be held by an enclosing board.
    fn switch_has_nvlink_ports(&self, switch: &str) -> Result<bool> {
        for (term, scope) in enclosing_terms(self.model, &self.index, switch) {
            let local = relativize_str(switch, &scope);
            for path in local.as_deref().into_iter().chain(std::iter::once(switch)) {
                let key = RowKey {
                    term,
                    table: Table::AuxiliarySwitchKinds,
                    key: path.to_owned(),
                };
                if let Some(value) = self.model.rows.get(&key) {
                    return Ok(nvlink_switch(self.value_at(&key, value, &scope)?.as_ref()));
                }
            }
        }
        Ok(false)
    }

    /// The devices the rows of `term` hold, for the placement at `owner`: computes, switches and
    /// panels, with the paths made absolute.
    fn devices_of(&self, term: TermKey, owner: &str) -> Vec<DesiredDevice> {
        let paths = |row: &Value, fields: &[&str]| -> Vec<String> {
            let mut out = Vec::new();
            for field in fields {
                for port in row
                    .get(*field)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let text = port.get("path").unwrap_or(port);
                    if let Some(text) = text.as_str() {
                        out.push(absolutize_str(text, owner));
                    }
                }
            }
            out
        };
        let aux = |path: &str| {
            self.model
                .rows
                .iter()
                .filter(|(key, _)| key.term == term && key.table == Table::AuxiliarySwitchKinds)
                .find(|(key, _)| absolutize_str(&key.key, owner) == path)
                .and_then(|(_, value)| value.as_str())
                .map(str::to_ascii_lowercase)
        };
        let mut out = Vec::new();
        for (key, row) in self.model.rows.iter().filter(|(key, _)| key.term == term) {
            let text = |field: &str| {
                row.get(field)
                    .and_then(Value::as_str)
                    .map(|p| absolutize_str(p, owner))
            };
            match key.table {
                Table::Computes => {
                    if let Some(path) = text("path") {
                        out.push(DesiredDevice {
                            path,
                            device_type: ObservedDeviceType::Compute,
                            tier: Some("compute".to_owned()),
                            ports: paths(row, &["ports", "nvlink_ports"]),
                        });
                    }
                }
                Table::Switches => {
                    if let Some(path) = text("path") {
                        let device_type = match aux(&path).as_deref() {
                            Some("nvswitch" | "nv_switch") => ObservedDeviceType::NvSwitch,
                            Some("gpu") => ObservedDeviceType::Gpu,
                            _ => ObservedDeviceType::Switch,
                        };
                        out.push(DesiredDevice {
                            path,
                            device_type,
                            tier: row.get("tier").and_then(Value::as_str).map(str::to_owned),
                            ports: paths(row, &["ports"]),
                        });
                    }
                }
                Table::Panels => {
                    if let Some(path) = text("id") {
                        let ports = ["front_ports", "back_ports"]
                            .iter()
                            .flat_map(|f| {
                                row.get(*f).and_then(Value::as_array).into_iter().flatten()
                            })
                            .flat_map(|side| match side {
                                Value::Array(items) => items.iter().collect::<Vec<_>>(),
                                other => vec![other],
                            })
                            .filter_map(Value::as_str)
                            .map(|p| absolutize_str(p, owner))
                            .collect();
                        out.push(DesiredDevice {
                            path,
                            device_type: ObservedDeviceType::PatchPanel,
                            tier: None,
                            ports,
                        });
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// The term of the placement at `chain`: the variant the model lists for its path, or the
    /// term of the cell.
    fn term_at(&self, chain: &[usize]) -> TermKey {
        let path = self.index.names_of(chain).join("/");
        self.model
            .variant_term_at(&path)
            .unwrap_or_else(|| self.index.term_of(chain))
    }

    /// The terminal a port path names, when it names one.
    fn pinned(&self, port: &str) -> Result<Option<Pinned>> {
        let resolved = self.index.resolve(port);
        if resolved.chain.is_empty() || resolved.rest.is_empty() {
            return Ok(None);
        }
        let term = self.term_at(&resolved.chain);
        for pin in 0.. {
            let Ok(id) = self.source.terminal_id(term, LocalPin(pin)) else {
                break;
            };
            if fabric_verilog::identity::escape(&id) == resolved.rest {
                return Ok(Some(Pinned {
                    chain: resolved
                        .chain
                        .iter()
                        .map(|i| LocalCell(*i as u32))
                        .collect(),
                    pin: LocalPin(pin),
                }));
            }
        }
        Ok(None)
    }
}

/// Compare attachments by their physical path and affine offset. Splitting a
/// stored run does not change the attachment on the overlapping offsets.
fn changed_net_offsets(local: &[NetEnd], peer: &[NetEnd]) -> Vec<(u64, u64)> {
    let mut attachment_events = BTreeMap::<_, Vec<(u64, i64)>>::new();
    for (ends, sign) in [(local, 1), (peer, -1)] {
        for end in ends {
            let (cell, class, child_offset) = match end.end {
                End::Part { cell, pin } => (cell, None, u64::from(pin.0)),
                End::Stub {
                    cell,
                    class,
                    offset,
                } => (cell, Some(class), offset),
            };
            let offset = i128::from(child_offset) - i128::from(end.offset);
            attachment_events
                .entry((cell, class, offset))
                .or_default()
                .extend([(end.offset, sign), (end.offset + end.len, -sign)]);
        }
    }
    let mut changed = Vec::new();
    for mut events in attachment_events.into_values() {
        events.sort_unstable();
        let (mut first, mut difference) = (0, 0);
        for (at, delta) in events {
            if first < at && difference != 0 {
                changed.push((first, at));
            }
            (first, difference) = (at, difference + delta);
        }
    }
    changed.sort_unstable();

    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (first, end) in changed {
        if let Some(last) = merged.last_mut().filter(|last| first <= last.1) {
            last.1 = last.1.max(end);
        } else {
            merged.push((first, end));
        }
    }
    merged
}

impl TermSession for Session<'_> {
    fn route_rows(&self, term: TermKey, row: &str) -> Result<Option<Vec<(TermKey, String)>>> {
        Ok((self.ranges)(term, row)?.map(|info| info.rows))
    }
    fn checked_route_points(&self, term: TermKey, row: &str) -> Result<Option<CheckedRoutePoints>> {
        (self.points)(term, row)
    }
    fn routes_close_in_owner(&self, term: TermKey, row: &str) -> Result<bool> {
        Ok((self.ranges)(term, row)?.is_some_and(|info| info.closed_in_owner))
    }
    fn endpoint_parts_follow_hierarchy(&self) -> bool {
        // pinned() resolves a cell chain and requires the entire remainder
        // to equal a single escaped terminal identifier on its last part.
        true
    }
    fn excludes_endpoint_root_scopes(&self, scopes: &BTreeSet<&str>) -> bool {
        // The absolute terminal resolver starts with an actual root cell.
        // A generated path may occupy several slash-delimited components.
        self.model
            .cells_of(self.model.root)
            .iter()
            .all(|cell| !scopes.contains(cell.name.split('/').next().unwrap()))
    }
    fn has_route_endpoint_part(&self, port: &str) -> Result<bool> {
        Ok(port
            .rsplit_once('/')
            .is_none_or(|(part, _)| self.index.resolve(part).rest.is_empty()))
    }
    fn rewired_scope_owners(
        &self,
        term: TermKey,
        scope: &str,
        peer_nets: &Value,
    ) -> Result<Option<Vec<String>>> {
        let (_, peer, peer_exports) = routes::decode_nets(peer_nets)?;
        let local = self.source.pins(term)?;
        if !local.stubs.is_empty()
            || !self.source.exports(term)?.is_empty()
            || !peer.stubs.is_empty()
            || !peer_exports.is_empty()
        {
            return Ok(None);
        }
        let placement = self.index.resolve(scope);
        anyhow::ensure!(
            placement.rest.is_empty() && self.index.term_of(&placement.chain) == term,
            "the rewired scope {scope:?} does not name its term"
        );
        let prefix: Vec<_> = placement
            .chain
            .into_iter()
            .map(|cell| u32::try_from(cell).map(LocalCell))
            .collect::<Result<_, _>>()?;
        let peer_bundles: HashSet<_> = peer.nets.iter().map(|net| net.ends.as_slice()).collect();
        let mut cables = BTreeSet::new();
        for (class, net) in local.nets.iter().enumerate() {
            if peer_bundles.contains(net.ends.as_slice()) {
                continue;
            }
            let changed = peer
                .nets
                .get(class)
                .map(|peer| changed_net_offsets(&net.ends, &peer.ends));
            let occupied = &local.reach[class];
            let ranges = changed
                .as_deref()
                .unwrap_or(occupied)
                .iter()
                .flat_map(|&(first, end)| {
                    let begin = occupied.partition_point(|&(_, hi)| hi <= first);
                    occupied[begin..]
                        .iter()
                        .take_while(move |&&(lo, _)| lo < end)
                        .map(move |&(lo, hi)| (lo.max(first), hi.min(end)))
                });
            // A changed net can change a route only if it carries a cable end.
            let class = LocalNet(u32::try_from(class)?);
            for (first, end) in ranges {
                for offset in first..end {
                    for (path, _) in wiring::resolve_net_in(&self.source, term, class, offset)? {
                        let terms = wiring::terms_along(&self.source, term, &path);
                        let part = *terms.last().expect("the chain includes its root");
                        if self.source.kind(part)? == Some(ComponentKind::Cable) {
                            let mut chain = prefix.clone();
                            chain.extend(path);
                            cables.insert(chain);
                        }
                    }
                }
            }
        }
        let mut owners = BTreeSet::new();
        for cable in cables {
            for route in routes::cable_connections(&self.source, &cable)?
                .into_iter()
                .map(conn)
            {
                owners.extend(route.owner().map(str::to_owned));
            }
        }
        Ok(Some(owners.into_iter().collect()))
    }
    fn route_ranges(
        &self,
        term: TermKey,
        row: &str,
    ) -> Result<Option<Vec<fabric_reconcile::term_plan::RouteRange>>> {
        Ok((self.ranges)(term, row)?.map(|info| {
            info.ranges
                .into_iter()
                .map(
                    |(start, len, signature)| fabric_reconcile::term_plan::RouteRange {
                        start,
                        len,
                        signature: signature.to_string(),
                    },
                )
                .collect()
        }))
    }
    fn at_port(&self, port: &str) -> Result<Vec<DesiredConn>> {
        let Some(start) = self.pinned(port)? else {
            return Ok(Vec::new());
        };
        Ok(routes::terminal_connections(&self.source, &[start])?
            .into_iter()
            .map(conn)
            .collect())
    }

    fn of_cable(&self, cable: &str) -> Result<Vec<DesiredConn>> {
        let resolved = self.index.resolve(cable);
        if !resolved.rest.is_empty() || resolved.chain.is_empty() {
            return Ok(Vec::new());
        }
        let chain: Vec<LocalCell> = resolved
            .chain
            .iter()
            .map(|i| LocalCell(*i as u32))
            .collect();
        Ok(routes::cable_connections(&self.source, &chain)?
            .into_iter()
            .map(conn)
            .collect())
    }

    fn device(&self, path: &str) -> Result<Option<DesiredDevice>> {
        // A device row is owned by the term of some placement above the device (a panel of a
        // tray is a row of the tray's term): look at every placement on the way.
        for (term, owner) in enclosing_terms(self.model, &self.index, path) {
            if let Some(found) = self
                .devices_of(term, &owner)
                .into_iter()
                .find(|device| device.path == path)
            {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    fn port_owner(&self, port: &str) -> Result<Option<String>> {
        for (term, owner) in enclosing_terms(self.model, &self.index, port) {
            if let Some(found) = self
                .devices_of(term, &owner)
                .into_iter()
                .find(|device| device.ports.iter().any(|p| p == port))
            {
                return Ok(Some(found.path));
            }
        }
        Ok(None)
    }

    fn device_candidates(&self, name: &str) -> Result<Vec<String>> {
        Ok(fabric_reconcile::term_candidates::device_candidates(
            self.model, name,
        ))
    }

    fn faceplate_label(
        &self,
        device: &str,
        label: &str,
    ) -> std::result::Result<String, fabric_model::faceplate_numbering::FaceplateLabelError> {
        let mut labels = std::collections::BTreeMap::new();
        let ports = format!("{device}/");
        for (term, owner) in enclosing_terms(self.model, &self.index, device) {
            let prefix = if owner.is_empty() {
                ports.clone()
            } else {
                let Some(key) = relativize_str(&ports, &owner) else {
                    continue;
                };
                key
            };
            for (key, value) in
                rows_with_prefix(self.model, term, Table::PortFaceplateLabels, prefix)
            {
                if let Some(text) = value.as_str() {
                    labels
                        .entry(absolutize_str(&key.key, &owner))
                        .or_insert_with(|| text.to_owned());
                }
            }
        }
        fabric_model::faceplate_numbering::resolve_faceplate_label(&labels, device, label)
    }

    fn can_exclude_nvlink(&self) -> bool {
        self.model.rows.iter().any(|(key, value)| match key.table {
            Table::Computes => value["nvlink_ports"]
                .as_array()
                .is_some_and(|ports| !ports.is_empty()),
            Table::AuxiliarySwitchKinds => nvlink_switch(value),
            _ => false,
        }) || self
            .model
            .context_overrides
            .iter()
            .any(|row| nvlink_scope_table(row.table))
            || self
                .model
                .placement_overrides
                .iter()
                .any(|row| nvlink_scope_table(row.table))
    }

    /// A port of a compute's `nvlink_ports`, or of an NVSwitch or GPU auxiliary switch.
    fn is_nvlink(&self, port: &str) -> Result<bool> {
        for (term, owner) in enclosing_terms(self.model, &self.index, port) {
            for (table, bank) in [
                (Table::Computes, "nvlink_ports"),
                (Table::Switches, "ports"),
            ] {
                for (key, value) in rows_with_prefix(self.model, term, table, String::new()) {
                    let row = self.value_at(key, value, &owner)?;
                    let has_port = row[bank].as_array().is_some_and(|ports| {
                        ports.iter().any(|p| {
                            p["path"]
                                .as_str()
                                .is_some_and(|path| absolutize_str(path, &owner) == port)
                        })
                    });
                    if !has_port {
                        continue;
                    }
                    if table == Table::Computes {
                        return Ok(true);
                    }
                    let Some(path) = row["path"].as_str() else {
                        continue;
                    };
                    if self.switch_has_nvlink_ports(&absolutize_str(path, &owner))? {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }
}

fn nvlink_scope_table(table: Table) -> bool {
    matches!(
        table,
        Table::Computes | Table::Switches | Table::AuxiliarySwitchKinds
    )
}

fn nvlink_switch(value: &Value) -> bool {
    value.as_str().is_some_and(|kind| {
        ["nvswitch", "nv_switch", "gpu"]
            .into_iter()
            .any(|name| kind.eq_ignore_ascii_case(name))
    })
}

/// One exact device rule for each of `names` that is a compute or a switch of the model, found
/// down the cell chain: the classification of the observed devices of a cut sheet, which a flat
/// design gives by one rule per device (RT-ARCH-1036: only the observed devices are asked for).
pub(crate) fn device_rules(model: &Model, names: &[String]) -> Vec<fabric_model::DeviceRule> {
    let index = PlacementIndex::new(model);
    let mut rules = Vec::new();
    for name in names {
        let role = enclosing_terms(model, &index, name).find_map(|(term, owner)| {
            for table in [Table::Computes, Table::Switches] {
                for (_, row) in rows_with_prefix(model, term, table, String::new()) {
                    if row
                        .get("path")
                        .and_then(Value::as_str)
                        .is_some_and(|path| absolutize_str(path, &owner) == *name)
                    {
                        return Some(if table == Table::Computes {
                            fabric_model::DeviceRuleRole::Compute
                        } else {
                            fabric_model::DeviceRuleRole::Switch {
                                tier: row
                                    .get("tier")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_owned(),
                            }
                        });
                    }
                }
            }
            None
        });
        let Some(role) = role else { continue };
        let mut pattern = String::from("regex:^");
        for character in name.chars() {
            if matches!(
                character,
                '.' | '^' | '$' | '|' | '?' | '*' | '+' | '(' | ')' | '[' | ']' | '{' | '}' | '\\'
            ) {
                pattern.push('\\');
            }
            pattern.push(character);
        }
        pattern.push('$');
        rules.push(fabric_model::DeviceRule {
            pattern,
            role,
            rack: "exact-workspace-owner".into(),
            row: "exact-workspace-owner".into(),
        });
    }
    rules
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::normalized::{ChangeKind, PlacementOverride};
    use std::path::Path;

    #[test]
    fn diff_and_workspace_resolvers_share_the_original_normalized_terms() {
        crate::cmd::register();
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/direct/design.v");
        let owner = tempfile::tempdir().unwrap();
        let built = crate::snapshot_compiler::build_archive(
            &source,
            owner.path(),
            Default::default(),
            false,
        )
        .unwrap();
        let path = owner.path().join("model.sqlite");
        let stored = fabric_engine::model_store::read_sealed(&path, &built.seal).unwrap();
        let state = fabric_workspace::TermModel::read(
            &path,
            &built.seal.to_json().unwrap(),
            "shared model",
        )
        .unwrap();
        let term_label = |model: &Model| model.terms.values().next().unwrap().label.as_ptr();
        let original = term_label(&stored.model);
        let workspace = term_label(&state.facts().model);
        let direct = resolver_of(stored);
        let saved = state.resolver().unwrap();
        assert_eq!(
            (term_label(direct.model()), term_label(saved.model())),
            (original, workspace),
            "a resolver copied the normalized term storage"
        );
    }

    #[test]
    fn c04_external_scope_follows_each_terminal_and_its_exact_switch() {
        use fabric_engine::{model_store::physical, scoped_records::ScopedRecords};
        use fabric_model::{schema::NodeKind, ComputeDef, SwitchDef};

        let design = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/progression/C04/design.v");
        let scratch = tempfile::tempdir().unwrap();
        crate::snapshot_compiler::build_archive(&design, scratch.path(), Default::default(), false)
            .unwrap();
        let (_, db) = physical::open_archive(scratch.path()).unwrap();
        let mut stored = physical::load_for_graph(&db).unwrap();

        let records = ScopedRecords::new(std::sync::Arc::new(stored.clone())).unwrap();
        let index = PlacementIndex::new(records.model());
        let mut declared = BTreeSet::<String>::new();
        let mut endpoints = BTreeSet::<String>::new();
        let mut nvswitches = Vec::<SwitchDef>::new();

        crate::term_view::visit_owned_rows(&records, &index, Table::Computes, |row| {
            let compute: ComputeDef = serde_json::from_value(row)?;
            for port in &compute.ports {
                endpoints.insert(port.path.clone());
            }
            for port in &compute.nvlink_ports {
                declared.insert(port.path.clone());
                endpoints.insert(port.path.clone());
            }
            Ok(())
        })
        .unwrap();
        crate::term_view::visit_owned_rows(&records, &index, Table::Switches, |row| {
            let sw: SwitchDef = serde_json::from_value(row)?;
            let is_nv = matches!(
                records.auxiliary_switch_kind_at(&sw.path)?,
                Some(NodeKind::NvSwitch | NodeKind::Gpu)
            );
            for port in &sw.ports {
                endpoints.insert(port.path.clone());
                if is_nv {
                    declared.insert(port.path.clone());
                }
            }
            if records.auxiliary_switch_kind_at(&sw.path)? == Some(NodeKind::NvSwitch) {
                nvswitches.push(sw);
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(nvswitches.len(), 2);
        assert_eq!(declared.len(), 128);
        assert!(endpoints.len() > declared.len());

        let check = |stored, removed: &HashSet<&str>| {
            let resolver = resolver_of(stored);
            let session = resolver.session();
            for port in &endpoints {
                assert_eq!(
                    session.is_nvlink(port).unwrap(),
                    declared.contains(port.as_str()) && !removed.contains(port.as_str()),
                    "{port}"
                );
            }
        };
        check(stored.clone(), &HashSet::new());

        // Reclassify just one board's switch. An auxiliary kind on a different
        // path in the very same definition must not grant its ports membership.
        nvswitches.sort_by(|a, b| a.path.cmp(&b.path));
        let switch = &nvswitches[0];
        let (board, _) = switch.path.rsplit_once('/').unwrap();
        let (key, _) = stored
            .model
            .rows
            .iter()
            .find(|(key, value)| {
                key.table == Table::AuxiliarySwitchKinds
                    && nvlink_switch(value)
                    && absolutize_str(&key.key, board) == switch.path
            })
            .unwrap();
        let mut unrelated = key.clone();
        unrelated.key = format!("{}{}", fabric_model::normalized::REL, "/different_switch");
        stored.model.placement_overrides.push(PlacementOverride {
            placement: board.to_owned(),
            table: key.table,
            key: key.key.clone(),
            pointer: String::new(),
            kind: ChangeKind::Other,
            value: "switch".into(),
        });
        stored.model.rows.insert(unrelated, "gpu".into());
        let removed: HashSet<&str> = switch.ports.iter().map(|p| p.path.as_str()).collect();
        assert_eq!(removed.len(), 32);
        check(stored, &removed);
    }
}
