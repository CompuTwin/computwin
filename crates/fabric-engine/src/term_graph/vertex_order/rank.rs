//! Recover GraphIR's dense internal vertex ranks from placed term templates.

use crate::term_graph::internal::instance_vertices;
use fabric_model::internal_graph::component_path;
use fabric_model::internal_topology::{InternalTopologyInstance, PortForwarding};
use fabric_model::normalized::{Model, Table, TermKey, REL};
use fabric_model::nvlink_projection::bound_nvlink_chip_kind;
use fabric_model::schema::NodeKind;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Vertex {
    Device,
    Internal(u64),
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
struct Counts {
    device: u64,
    internal: u64,
}

#[derive(Default, PartialEq, Eq)]
struct Part<'a> {
    children: BTreeMap<&'a str, TermKey>,
    vertices: BTreeMap<String, Vertex>,
    switches: BTreeMap<String, bool>,
    composite: bool,
    count: Counts,
}

type PrimaryRows<'a> = BTreeMap<(Table, &'a str), &'a Value>;
type Parts<'a> = BTreeMap<TermKey, Part<'a>>;

pub(super) fn vertex_index(model: &Model, owner: &str, name: &str) -> Option<u32> {
    let rows = primary_rows(model)?;
    let mut parts = Parts::new();
    for (&term, definition) in &model.terms {
        if definition.variant_of.is_none() {
            let part = Part::new(model, term, rows.get(&term))?;
            parts.insert(term, part);
        }
    }

    check_variant_templates(model, &rows, &parts)?;
    disjoint(&parts)?;
    let mut totals = BTreeMap::new();
    let total = subtree(&parts, model.root, &mut totals, &mut BTreeSet::new())?;
    let mut term = model.root;
    for cell in model.chain_of_path(owner)? {
        term = model.cells_of(term).get(cell as usize)?.child;
    }
    let Vertex::Internal(local) = parts.get(&term)?.vertices.get(name.strip_prefix(owner)?)? else {
        return None;
    };
    let previous = before(&parts, &totals, model.root, "", owner)?;
    u32::try_from(total.device.checked_add(previous)?.checked_add(*local)?).ok()
}

// GraphIR's topology walk deduplicates vertex identities across owners and
// can merge physical device ports. Disjoint paths prove that the template
// sizes and relative ranks are invariant on placement.
fn disjoint(parts: &Parts<'_>) -> Option<()> {
    for part in parts.values() {
        for path in part.vertices.keys() {
            if descendant_has(parts, part, path, |child, path| {
                child.vertices.contains_key(path)
            })? {
                return None;
            }
        }
        for path in part.switches.keys() {
            if descendant_has(parts, part, path, |child, path| {
                child.switches.contains_key(path)
            })? {
                return None;
            }
        }
    }
    Some(())
}

fn primary_rows(model: &Model) -> Option<BTreeMap<TermKey, PrimaryRows<'_>>> {
    let mut rows = BTreeMap::<TermKey, PrimaryRows<'_>>::new();
    for (key, row) in &model.rows {
        match key.table {
            Table::TopoDeviceForwarding => return None,
            Table::Switches
            | Table::Computes
            | Table::TopoInstances
            | Table::AuxiliarySwitchKinds => {
                rows.entry(key.term)
                    .or_default()
                    .insert((key.table, &key.key), row);
            }
            _ => {}
        }
    }
    if model
        .context_overrides
        .iter()
        .any(|entry| entry.table == Table::AuxiliarySwitchKinds)
        || model
            .placement_overrides
            .iter()
            .any(|entry| entry.table == Table::AuxiliarySwitchKinds)
    {
        return None;
    }
    Some(rows)
}

fn check_variant_templates(
    model: &Model,
    rows: &BTreeMap<TermKey, PrimaryRows<'_>>,
    parts: &Parts<'_>,
) -> Option<()> {
    for (&term, definition) in &model.terms {
        let Some(base) = definition.variant_of else {
            continue;
        };
        if model
            .cells
            .get(&term)
            .is_some_and(|cells| !cells.is_empty())
        {
            return None;
        }
        let (original, alternate) = (rows.get(&base), rows.get(&term));
        if original == alternate {
            continue;
        }
        let (original, alternate) = (original?, alternate?);
        if original.len() != alternate.len()
            || !original.iter().all(|(&(table, key), value)| {
                alternate
                    .get(&(table, key))
                    .is_some_and(|other| table == Table::TopoInstances || other == value)
            })
        {
            return None;
        }
        // A placed topology can have different links while emitting exactly
        // the same ordered vertices. Equality includes each internal ordinal,
        // the projected device paths and the inherited child inventory.
        if Part::new(model, term, Some(alternate))? != *parts.get(&base)? {
            return None;
        }
    }
    Some(())
}

impl<'a> Part<'a> {
    fn new(model: &'a Model, term: TermKey, rows: Option<&PrimaryRows<'_>>) -> Option<Self> {
        let mut part = Self::default();
        for cell in model.cells_of(term) {
            if cell.name.is_empty()
                || cell.name.starts_with('/')
                || cell.name.contains(['#', REL])
                || part.children.insert(&cell.name, cell.child).is_some()
            {
                return None;
            }
        }
        // A named child can span multiple generate path segments. Two
        // physical child placements must still have disjoint path subtrees.
        for name in part.children.keys() {
            if name
                .match_indices('/')
                .any(|(i, _)| part.children.contains_key(&name[..i]))
            {
                return None;
            }
        }
        let at_root = term == model.root;
        let mut nv_switches = BTreeSet::new();
        for (&(table, key), row) in rows.into_iter().flatten() {
            if table == Table::AuxiliarySwitchKinds {
                let kind: NodeKind = serde_json::from_value((*row).clone()).ok()?;
                if kind != NodeKind::NvSwitch || !nv_switches.insert(relative_path(key, at_root)?) {
                    return None;
                }
            }
        }
        let mut topology = None;
        let mut projected_ports = BTreeSet::new();
        for (&(table, _), row) in rows.into_iter().flatten() {
            match table {
                Table::Computes | Table::Switches => {
                    part.add_device(table, row, at_root, &mut nv_switches, &mut projected_ports)?;
                }
                Table::TopoInstances if topology.is_none() && !at_root => {
                    topology = Some(serde_json::from_value((*row).clone()).ok()?);
                }
                Table::AuxiliarySwitchKinds => {}
                _ => return None,
            }
        }
        if !nv_switches.is_empty() {
            return None;
        }
        if let Some(topology) = &topology {
            part.add_topology(topology)?;
        }
        if !projected_ports.is_empty() {
            part.add_projected_crossbars(topology.as_ref()?, &projected_ports)?;
        }
        // The flat projection omits a composite switch's envelope crossbar
        // when its topology and its ordinary switch name the same owner.
        // The proof requires both primary rows on the owning term.
        if part.composite && !part.switches.contains_key("") {
            return None;
        }
        for (owner, &has_crossbar) in &part.switches {
            if has_crossbar && !(part.composite && owner.is_empty()) {
                if part
                    .vertices
                    .insert(format!("{owner}#crossbar"), Vertex::Device)
                    .is_some()
                {
                    return None;
                }
                part.count.device = part.count.device.checked_add(1)?;
            }
        }
        Some(part)
    }

    fn add_device(
        &mut self,
        table: Table,
        row: &Value,
        at_root: bool,
        nv_switches: &mut BTreeSet<String>,
        projected: &mut BTreeSet<String>,
    ) -> Option<()> {
        let owner = relative_path(row.get("path")?.as_str()?, at_root)?;
        let ports = row.get("ports")?.as_array()?;
        let mut switch_envelope = false;
        let nvlink_ports = if table == Table::Computes {
            let nvlink_ports = match row.get("nvlink_ports") {
                Some(ports) => ports.as_array()?.as_slice(),
                None => &[],
            };
            if u64::try_from(nvlink_ports.len()).ok()? != row.get("num_nvlink_ports")?.as_u64()? {
                return None;
            }
            nvlink_ports
        } else {
            switch_envelope = nv_switches.remove(&owner);
            if (row["tier"] == "nvlink" && !switch_envelope)
                || self
                    .switches
                    .insert(owner.clone(), !switch_envelope && ports.len() >= 2)
                    .is_some()
            {
                return None;
            }
            &[]
        };
        // The scope proof supports an envelope whose exact typed bindings
        // belong to the same term as its device ports.
        if (switch_envelope || !nvlink_ports.is_empty()) && (at_root || !owner.is_empty()) {
            return None;
        }
        for (port, projected_port) in ports
            .iter()
            .map(|port| (port, switch_envelope))
            .chain(nvlink_ports.iter().map(|port| (port, true)))
        {
            let name = relative_path(port.get("path")?.as_str()?, at_root)?;
            if projected_port && !projected.insert(name.clone()) {
                return None;
            }
            self.insert(name, Vertex::Device)?;
            self.count.device = self.count.device.checked_add(1)?;
        }
        Some(())
    }

    fn add_projected_crossbars(
        &mut self,
        instance: &InternalTopologyInstance,
        projected: &BTreeSet<String>,
    ) -> Option<()> {
        let components = instance
            .topology
            .components
            .iter()
            .map(|component| (component.id.as_str(), component))
            .collect::<BTreeMap<_, _>>();
        if components.len() != instance.topology.components.len() {
            return None;
        }
        let mut covered = BTreeSet::new();
        let mut terminals = BTreeSet::new();
        let mut forwarding = BTreeMap::<&str, usize>::new();
        for binding in &instance.bindings {
            let path = relative_path(&binding.fabric_port_path, false)?;
            let Some(port) = projected.get(&path) else {
                continue;
            };
            let component = components.get(binding.endpoint.component.as_str())?;
            let terminal = binding.endpoint.port.as_deref()?;
            bound_nvlink_chip_kind(component, Some(terminal)).ok()?;
            if !component.ports.iter().any(|port| port == terminal)
                || !covered.insert(port)
                || !terminals.insert((component.id.as_str(), terminal))
            {
                return None;
            }
            if component.forwarding == Some(PortForwarding::AllPorts) {
                *forwarding.entry(&component.id).or_default() += 1;
            }
        }
        if covered.len() != projected.len() {
            return None;
        }
        for component in forwarding
            .into_iter()
            .filter_map(|(id, count)| (count >= 2).then_some(id))
        {
            let path = format!(
                "{}#crossbar",
                component_path(&instance.owner_path, component)
            );
            self.insert(relative_path(&path, false)?, Vertex::Device)?;
            self.count.device = self.count.device.checked_add(1)?;
        }
        Some(())
    }

    fn add_topology(&mut self, instance: &InternalTopologyInstance) -> Option<()> {
        if instance.owner_path != REL.to_string()
            || instance
                .bindings
                .iter()
                .any(|binding| relative_path(&binding.fabric_port_path, false).is_none())
        {
            return None;
        }
        self.composite = instance.has_composite_chips();
        // The disjointness proof below also checks device vertices against
        // these prospective internal paths. There are no still-unbound
        // topology terminals that can be merged into an ordinary device port.
        for vertex in instance_vertices(instance, &|_, _, _| false).ok()? {
            let path = relative_path(&vertex.path, false)?;
            self.insert(path, Vertex::Internal(self.count.internal))?;
            self.count.internal = self.count.internal.checked_add(1)?;
        }
        Some(())
    }

    fn insert(&mut self, path: String, vertex: Vertex) -> Option<()> {
        if path.len() < 2 || !path.starts_with(['/', '#']) {
            return None;
        }
        self.vertices.insert(path, vertex).is_none().then_some(())
    }
}

fn relative_path(path: &str, at_root: bool) -> Option<String> {
    if let Some(relative) = path.strip_prefix(REL) {
        if !relative.contains(REL) && (relative.is_empty() || relative.starts_with(['/', '#'])) {
            return Some(relative.to_owned());
        }
    } else if at_root && !path.is_empty() && !path.starts_with('/') && !path.contains(REL) {
        return Some(format!("/{path}"));
    }
    None
}

fn descendant_has<'a>(
    parts: &'a Parts<'a>,
    mut part: &'a Part<'a>,
    mut path: &str,
    matches: fn(&Part<'_>, &str) -> bool,
) -> Option<bool> {
    while let Some(inside) = path.strip_prefix('/') {
        let offsets = inside.match_indices(['/', '#']).map(|(i, _)| i);
        let Some((child, suffix)) = offsets
            .chain(std::iter::once(inside.len()))
            .find_map(|at| Some((*part.children.get(&inside[..at])?, &inside[at..])))
        else {
            break;
        };
        part = parts.get(&child)?;
        path = suffix;
        if matches(part, path) {
            return Some(true);
        }
    }
    Some(false)
}

fn subtree(
    parts: &Parts<'_>,
    term: TermKey,
    totals: &mut BTreeMap<TermKey, Counts>,
    walking: &mut BTreeSet<TermKey>,
) -> Option<Counts> {
    if let Some(count) = totals.get(&term) {
        return Some(*count);
    }
    if !walking.insert(term) {
        return None;
    }
    let part = parts.get(&term)?;
    let mut total = part.count;
    for &child in part.children.values() {
        let count = subtree(parts, child, totals, walking)?;
        total.device = total.device.checked_add(count.device)?;
        total.internal = total.internal.checked_add(count.internal)?;
    }
    walking.remove(&term);
    totals.insert(term, total);
    Some(total)
}

/// Lexical comparison with a placement prefix either settles the whole child
/// subtree or follows a prefix of the requested owner. The ordinary natural
/// path comparator would put generate index 2 ahead of 10.
fn before(
    parts: &Parts<'_>,
    totals: &BTreeMap<TermKey, Counts>,
    term: TermKey,
    scope: &str,
    target: &str,
) -> Option<u64> {
    if scope >= target {
        return Some(0);
    }
    let part = parts.get(&term)?;
    let mut count = part.count.internal;
    for (&name, &child) in &part.children {
        let path = if scope.is_empty() {
            name.to_owned()
        } else {
            format!("{scope}/{name}")
        };
        if path.as_str() >= target {
            continue;
        }
        let prefix = if target.starts_with(&path) {
            before(parts, totals, child, &path, target)?
        } else {
            totals.get(&child)?.internal
        };
        count = count.checked_add(prefix)?;
    }
    Some(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disjointness_declines_a_descendant_device_merge_or_double_emission() {
        let root = TermKey(0);
        let child = TermKey(1);
        for vertex in [Vertex::Device, Vertex::Internal(0)] {
            let mut parts = Parts::from([
                (
                    root,
                    Part {
                        children: BTreeMap::from([("blocks[0]/child", child)]),
                        vertices: BTreeMap::from([(
                            "/blocks[0]/child/p1".into(),
                            Vertex::Internal(0),
                        )]),
                        ..Part::default()
                    },
                ),
                (
                    child,
                    Part {
                        vertices: BTreeMap::from([("/p0".into(), vertex)]),
                        ..Part::default()
                    },
                ),
            ]);
            assert!(disjoint(&parts).is_some());
            parts
                .get_mut(&root)
                .unwrap()
                .vertices
                .insert("/blocks[0]/child/p0".into(), Vertex::Internal(1));
            assert!(disjoint(&parts).is_none());
        }
    }

    #[test]
    fn a_composite_owner_cannot_also_have_an_ancestor_switch_row() {
        let root = TermKey(0);
        let child = TermKey(1);
        let mut parts = Parts::from([
            (
                root,
                Part {
                    children: BTreeMap::from([("blocks[0]/child", child)]),
                    switches: BTreeMap::from([("/blocks[0]/child-other".into(), true)]),
                    ..Part::default()
                },
            ),
            (
                child,
                Part {
                    composite: true,
                    switches: BTreeMap::from([(String::new(), true)]),
                    ..Part::default()
                },
            ),
        ]);
        assert!(disjoint(&parts).is_some());
        parts
            .get_mut(&root)
            .unwrap()
            .switches
            .insert("/blocks[0]/child".into(), true);
        assert!(disjoint(&parts).is_none());
    }
}
