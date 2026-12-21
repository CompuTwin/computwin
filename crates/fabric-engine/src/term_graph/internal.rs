//! The vertices of an internal topology (boards, packages, dice, nets), per owner, for the term
//! graph (RT-ARCH-1008 and RT-ARCH-1023).
//!
//! The flat lowering takes them from `FabricDef::internal_graph` (`fabric-model`
//! `internal_graph.rs`): a terminal that a link ends, that a binding ties, or that a fabric
//! connection ends on is a vertex; a terminal bound to a fabric port is that port's existing
//! vertex, and a terminal of a device that is a device port is that port's vertex too; any other
//! terminal is a new vertex at `{owner}/{component id}/{port}`; a net (a link or a bus, or a part
//! that forwards) whose terminals number two or more adds one hub `{component path}#net`.
//!
//! [`instance_vertices`] is that rule over one [`InternalTopologyInstance`], with the owner path
//! given: the term graph stores the vertices of each owner once, relative to the owner (the
//! owner is the empty prefix), and a reader re-roots the names with the placement path. The kind
//! stored is `terminal` for every new terminal: whether it is a reachability endpoint is a
//! membership of `tg_domain`, never a kind the store holds.
use anyhow::{anyhow, Context, Result};
use fabric_model::identifier_escape::escape;
use fabric_model::internal_graph::{component_path, NET_SUFFIX};
use fabric_model::internal_topology::{
    InternalTopologyInstance, TopologyComponent, TopologyEndpoint,
};
use std::collections::{BTreeMap, HashMap, HashSet};

/// One vertex an instance adds to the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InternalVertex {
    /// The vertex path, below the instance's owner path as the instance spells it.
    pub path: String,
    /// The component whose terminal or hub this is.
    pub(crate) component: String,
    /// The hub of a net (`#net`), not a terminal.
    pub hub: bool,
}

/// The new vertices of `instance`, in the order the flat lowering adds them. `is_device_port`
/// says, for a terminal `port` of a device component at `path`, whether it is a port of the computer
/// or switch of the design (such a terminal is the device's existing vertex).
/// [`is_listed_device_port`] is the rule from the topology alone.
pub fn instance_vertices(
    instance: &InternalTopologyInstance,
    is_device_port: &dyn Fn(&TopologyComponent, &str, &str) -> bool,
) -> Result<Vec<InternalVertex>> {
    let owner = instance.owner_path.as_str();
    let topology = &*instance.topology;
    let by_id: HashMap<&str, &TopologyComponent> = topology
        .components
        .iter()
        .map(|component| (component.id.as_str(), component))
        .collect();
    let bound: HashMap<(&str, &str), &str> = instance
        .bindings
        .iter()
        .filter_map(|binding| {
            Some((
                (
                    binding.endpoint.component.as_str(),
                    binding.endpoint.port.as_deref()?,
                ),
                binding.fabric_port_path.as_str(),
            ))
        })
        .collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<InternalVertex> = Vec::new();
    let mut net_terminals: HashMap<&str, Vec<String>> = HashMap::new();
    let mut vertex_of =
        |endpoint: &TopologyEndpoint, out: &mut Vec<InternalVertex>| -> Result<()> {
            let port = endpoint.port.as_deref().ok_or_else(|| {
                anyhow!(
                    "internal topology link end '{}' names no terminal",
                    endpoint.component
                )
            })?;
            let component = by_id.get(endpoint.component.as_str()).ok_or_else(|| {
                anyhow!(
                    "internal topology unknown component '{}'",
                    endpoint.component
                )
            })?;
            let path = if let Some(fabric_port) = bound.get(&(endpoint.component.as_str(), port)) {
                (*fabric_port).to_string()
            } else {
                let path = format!(
                    "{}/{}",
                    component_path(owner, &endpoint.component),
                    escape(port)
                );
                if !(component.kind.is_device() && is_device_port(component, port, &path))
                    && seen.insert(path.clone())
                {
                    out.push(InternalVertex {
                        path: path.clone(),
                        component: component.id.clone(),
                        hub: false,
                    });
                }
                path
            };
            if component.joins_terminals() {
                let terminals = net_terminals.entry(component.id.as_str()).or_default();
                if !terminals.contains(&path) {
                    terminals.push(path);
                }
            }
            Ok(())
        };
    for link in &topology.links {
        vertex_of(&link.from, &mut out)?;
        vertex_of(&link.to, &mut out)?;
    }
    for binding in &instance.bindings {
        vertex_of(&binding.endpoint, &mut out)?;
    }
    for endpoint in &instance.fabric_terminals {
        vertex_of(endpoint, &mut out)?;
    }
    for component in &topology.components {
        let Some(terminals) = net_terminals.remove(component.id.as_str()) else {
            continue;
        };
        if terminals.len() < 2 {
            continue;
        }
        out.push(InternalVertex {
            path: format!("{}{NET_SUFFIX}", component_path(owner, &component.id)),
            component: component.id.clone(),
            hub: true,
        });
    }
    Ok(out)
}

/// The columns of `tg_internal_link`: the internal links and conductors of one owner, as runs.
/// `what` is `link` (a link of the topology: its identity is `{owner}/{id}`), `net` (the link that
/// joins a merged terminal to the hub of a forwarding component, `{owner}/{comp}/net/{port}`),
/// `spoke` (an unmerged terminal's edge to that hub) or `conductor` (the medium and length of a
/// link or bus component).
/// Item `k` of a row has the name `id` with each number whose bit is set in `id_mask` (the first
/// number is bit 0) increased by `k * id_step`, and the same for the ends `a` and `b` (mask 0: no
/// number moves).
pub const LINK_COLS: &[&str] = &[
    "term",
    "owner",
    "what",
    "id",
    "n",
    "id_mask",
    "id_step",
    "a",
    "a_mask",
    "a_step",
    "b",
    "b_mask",
    "b_step",
    "medium",
    "length_nm",
    "length_unknown",
];

/// One link or conductor of an owner's topology, names relative to the owner.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct LinkFact {
    pub what: &'static str,
    pub id: String,
    pub a: String,
    pub b: String,
    pub medium: String,
    pub length_nm: Option<u64>,
    pub length_unknown: Option<String>,
}

/// The links and conductors of `instance` in the order the flat lowering reads them
/// (`FabricDef::internal_graph`): the topology's links, then the links that join a merged terminal
/// to its component's hub, then the conductors. Names are relative to the owner. A name that is a
/// fabric port is its own path below the owner root `root`.
pub fn instance_links(
    instance: &InternalTopologyInstance,
    root: &str,
    is_device_port: &dyn Fn(&TopologyComponent, &str, &str) -> bool,
) -> Result<Vec<LinkFact>> {
    let owner = instance.owner_path.as_str();
    let topology = &*instance.topology;
    let by_id: HashMap<&str, &TopologyComponent> = topology
        .components
        .iter()
        .map(|component| (component.id.as_str(), component))
        .collect();
    let bound: HashMap<(&str, &str), &str> = instance
        .bindings
        .iter()
        .filter_map(|binding| {
            Some((
                (
                    binding.endpoint.component.as_str(),
                    binding.endpoint.port.as_deref()?,
                ),
                binding.fabric_port_path.as_str(),
            ))
        })
        .collect();
    let rel = |path: &str| -> String {
        path.strip_prefix(root)
            .map(|rest| rest.strip_prefix('/').unwrap_or(rest))
            .unwrap_or(path)
            .to_owned()
    };
    // (path, merged: the terminal is an existing vertex of the owner or of a device port).
    let vertex = |endpoint: &TopologyEndpoint| -> Result<(String, bool)> {
        let port = endpoint.port.as_deref().ok_or_else(|| {
            anyhow!(
                "internal topology link end '{}' names no terminal",
                endpoint.component
            )
        })?;
        let component = by_id.get(endpoint.component.as_str()).ok_or_else(|| {
            anyhow!(
                "internal topology unknown component '{}'",
                endpoint.component
            )
        })?;
        Ok(
            if let Some(fabric_port) = bound.get(&(endpoint.component.as_str(), port)) {
                ((*fabric_port).to_owned(), true)
            } else {
                let path = format!(
                    "{}/{}",
                    component_path(owner, &endpoint.component),
                    escape(port)
                );
                let merged = component.kind.is_device() && is_device_port(component, port, &path);
                (path, merged)
            },
        )
    };
    let mut out: Vec<LinkFact> = Vec::new();
    let mut net_terminals: HashMap<&str, Vec<(String, String, bool)>> = HashMap::new();
    let mut join = |endpoint: &TopologyEndpoint| -> Result<String> {
        let (path, merged) = vertex(endpoint)?;
        let component = by_id[endpoint.component.as_str()];
        if component.joins_terminals() {
            let terminals = net_terminals.entry(component.id.as_str()).or_default();
            if !terminals.iter().any(|(existing, _, _)| *existing == path) {
                terminals.push((
                    path.clone(),
                    endpoint.port.clone().unwrap_or_default(),
                    merged,
                ));
            }
        }
        Ok(path)
    };
    for link in &topology.links {
        let a = join(&link.from)?;
        let b = join(&link.to)?;
        out.push(LinkFact {
            what: "link",
            id: link.id.clone(),
            a: rel(&a),
            b: rel(&b),
            medium: link.medium.clone(),
            length_nm: None,
            length_unknown: None,
        });
    }
    for binding in &instance.bindings {
        join(&binding.endpoint)?;
    }
    for endpoint in &instance.fabric_terminals {
        join(endpoint)?;
    }
    for component in &topology.components {
        let Some(terminals) = net_terminals.remove(component.id.as_str()) else {
            continue;
        };
        if terminals.len() < 2 {
            continue;
        }
        let hub = format!("{}{NET_SUFFIX}", component_path(owner, &component.id));
        for (terminal, port, merged) in terminals {
            out.push(LinkFact {
                what: if merged { "net" } else { "spoke" },
                id: format!("{}/net/{}", component.id, escape(&port)),
                a: rel(&terminal),
                b: rel(&hub),
                medium: String::new(),
                length_nm: None,
                length_unknown: None,
            });
        }
    }
    for component in &topology.components {
        if component.is_conductor() {
            out.push(LinkFact {
                what: "conductor",
                id: component.id.clone(),
                a: String::new(),
                b: String::new(),
                medium: component.medium().unwrap_or_default().to_owned(),
                length_nm: component.length_nm.map(|length| length.nm()),
                length_unknown: component.length_unknown.clone(),
            });
        }
    }
    Ok(out)
}

/// A string as its text around the numbers in it: the skeleton (the pieces between the digit
/// runs) and the numbers. A digit run with a leading zero stays in the skeleton.
fn tokens(s: &str) -> (Vec<String>, Vec<u64>) {
    let mut skeleton = vec![String::new()];
    let mut nums = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let run = &s[start..i];
            match run.parse::<u64>() {
                Ok(n) if run == "0" || !run.starts_with('0') => {
                    nums.push(n);
                    skeleton.push(String::new());
                }
                _ => skeleton.last_mut().expect("a skeleton").push_str(run),
            }
        } else {
            let ch = s[i..].chars().next().expect("a char");
            skeleton.last_mut().expect("a skeleton").push(ch);
            i += ch.len_utf8();
        }
    }
    (skeleton, nums)
}

/// How `next` follows `base` in one name: the set of numbers that move (a bit mask over the
/// numbers of the name) and the one step they all move by; `None` when the two have no common
/// shape or their numbers move by different steps; `(0, 0)` when they are equal.
fn slot_step(base: &str, next: &str) -> Option<(i64, i64)> {
    let (sb, nb) = tokens(base);
    let (sn, nn) = tokens(next);
    if sb != sn || nb.len() != nn.len() || nb.len() > 62 {
        return None;
    }
    let mut mask = 0i64;
    let mut step: Option<i64> = None;
    for i in 0..nb.len() {
        if nb[i] == nn[i] {
            continue;
        }
        let delta = nn[i] as i64 - nb[i] as i64;
        if step.is_some_and(|s| s != delta) {
            return None;
        }
        step = Some(delta);
        mask |= 1 << i;
    }
    Some((mask, step.unwrap_or(0)))
}

/// The name `k` steps after `base`: each number in `mask` moved by `k * step`.
fn step_name(base: &str, mask: i64, step: i64, k: i64) -> Result<String> {
    if mask == 0 {
        return Ok(base.to_owned());
    }
    let (skeleton, mut nums) = tokens(base);
    for (slot, num) in nums.iter_mut().enumerate() {
        if mask >> slot & 1 == 1 {
            let moved = i64::try_from(*num)? + step * k;
            *num = u64::try_from(moved).map_err(|_| anyhow!("a run steps below zero in {base}"))?;
        }
    }
    let mut out = skeleton[0].clone();
    for (n, piece) in nums.iter().zip(&skeleton[1..]) {
        out.push_str(&n.to_string());
        out.push_str(piece);
    }
    Ok(out)
}

/// Pack facts, in order, into rows of `tg_internal_link` for `term` and `owner`: a run extends
/// while the next fact has the same kind and facts, and each of its names (identity and the two
/// ends) is the name of the run `k` steps on in its one moving number.
pub fn pack_links(term: i64, owner: &str, facts: &[LinkFact]) -> Vec<Vec<super::Val>> {
    use super::Val;
    struct Run {
        base: usize,
        n: i64,
        steps: Option<[(i64, i64); 3]>,
    }
    let names = |f: &LinkFact| [f.id.clone(), f.a.clone(), f.b.clone()];
    let same = |x: &LinkFact, y: &LinkFact| {
        x.what == y.what
            && x.medium == y.medium
            && x.length_nm == y.length_nm
            && x.length_unknown == y.length_unknown
    };
    let mut runs: Vec<Run> = Vec::new();
    for (i, fact) in facts.iter().enumerate() {
        if let Some(run) = runs.last_mut() {
            let base = &facts[run.base];
            if same(base, fact) {
                let next = names(fact);
                let first = names(base);
                match run.steps {
                    None => {
                        let found: Vec<Option<(i64, i64)>> =
                            (0..3).map(|j| slot_step(&first[j], &next[j])).collect();
                        if found.iter().all(Option::is_some) {
                            let mut steps = [(0, 0); 3];
                            for (j, s) in found.into_iter().enumerate() {
                                steps[j] = s.expect("a step");
                            }
                            run.steps = Some(steps);
                            run.n = 2;
                            continue;
                        }
                    }
                    Some(steps) => {
                        let k = run.n;
                        let ok = (0..3).all(|j| {
                            step_name(&first[j], steps[j].0, steps[j].1, k)
                                .is_ok_and(|want| want == next[j])
                        });
                        if ok {
                            run.n += 1;
                            continue;
                        }
                    }
                }
            }
        }
        runs.push(Run {
            base: i,
            n: 1,
            steps: None,
        });
    }
    runs.into_iter()
        .map(|run| {
            let f = &facts[run.base];
            let steps = run.steps.unwrap_or([(0, 0); 3]);
            vec![
                Val::Int(term),
                Val::text(owner),
                Val::text(f.what),
                Val::text(f.id.clone()),
                Val::Int(run.n),
                Val::Int(steps[0].0),
                Val::Int(steps[0].1),
                Val::text(f.a.clone()),
                Val::Int(steps[1].0),
                Val::Int(steps[1].1),
                Val::text(f.b.clone()),
                Val::Int(steps[2].0),
                Val::Int(steps[2].1),
                Val::text(f.medium.clone()),
                f.length_nm.map_or(Val::Null, |n| Val::Int(n as i64)),
                f.length_unknown.clone().map_or(Val::Null, Val::Text),
            ]
        })
        .collect()
}

/// The facts of a `tg_internal_link` row, in order.
pub fn unpack_links(row: &[super::Val]) -> Result<Vec<LinkFact>> {
    use super::Val;
    let text = |v: &Val| match v {
        Val::Text(s) => Ok(s.clone()),
        other => Err(anyhow!("{other:?} is no text")),
    };
    let int = |v: &Val| match v {
        Val::Int(n) => Ok(*n),
        other => Err(anyhow!("{other:?} is no integer")),
    };
    let what = match text(&row[2])?.as_str() {
        "link" => "link",
        "net" => "net",
        "spoke" => "spoke",
        "conductor" => "conductor",
        other => return Err(anyhow!("an internal link of kind {other}")),
    };
    let n = int(&row[4])?;
    let (id, a, b) = (text(&row[3])?, text(&row[7])?, text(&row[10])?);
    let (ip, is) = (int(&row[5])?, int(&row[6])?);
    let (ap, asx) = (int(&row[8])?, int(&row[9])?);
    let (bp, bs) = (int(&row[11])?, int(&row[12])?);
    let medium = text(&row[13])?;
    let length_nm = match &row[14] {
        Val::Null => None,
        v => Some(int(v)? as u64),
    };
    let length_unknown = match &row[15] {
        Val::Null => None,
        v => Some(text(v)?),
    };
    (0..n)
        .map(|k| {
            Ok(LinkFact {
                what,
                id: step_name(&id, ip, is, k)?,
                a: step_name(&a, ap, asx, k)?,
                b: step_name(&b, bp, bs, k)?,
                medium: medium.clone(),
                length_nm,
                length_unknown: length_unknown.clone(),
            })
        })
        .collect()
}

/// The rule of a device port from the topology alone: a terminal a device component (a computer or
/// a switch the owner carries) lists among its own ports is that device's fabric port.
pub fn is_listed_device_port(component: &TopologyComponent, port: &str, _path: &str) -> bool {
    component.ports.iter().any(|listed| listed == port)
}

/// Resolve a name along authored cell paths, longest match at each term.
pub(crate) fn step_named<'a>(names: &[String], rest: &'a str) -> Option<(usize, &'a str)> {
    super::local_graph::step_named(names, rest)
}

/// Model-backed fabric port lookup against `Table::Faces` (`fabric_port == true`), resolving
/// direct, leaf-owned, and nested bare-wrapper paths from `physical_term_structure`.
pub(crate) struct ModelDevicePorts<'a> {
    model: &'a fabric_model::normalized::Model,
    structure: BTreeMap<i64, (Vec<String>, Vec<i64>)>,
}

impl<'a> ModelDevicePorts<'a> {
    pub(crate) fn new(model: &'a fabric_model::normalized::Model) -> Result<Self> {
        let structure = super::local_graph::physical_term_structure(model)?
            .into_iter()
            .map(|(term, cells)| {
                let (names, types) = cells.into_iter().unzip::<_, _, Vec<_>, Vec<_>>();
                (term, (names, types))
            })
            .collect();
        Ok(Self { model, structure })
    }

    pub(crate) fn is_device_port(
        &self,
        term: fabric_model::normalized::TermKey,
        base_prefix: &str,
        owner_path: &str,
        component: &TopologyComponent,
        port: &str,
    ) -> bool {
        use fabric_model::normalized::{Table, TermKey};
        let path = component_path(owner_path, &component.id);
        let mut address = path
            .strip_prefix(base_prefix)
            .map(|rest| rest.strip_prefix('/').unwrap_or(rest))
            .unwrap_or(&path);
        let mut part = i64::from(term.0);
        while !address.is_empty() {
            let Some((names, types)) = self.structure.get(&part) else {
                return false;
            };
            let Some((cell, rest)) = super::local_graph::step_named(names, address) else {
                return false;
            };
            part = types[cell];
            address = rest;
        }
        let Ok(part_u32) = u32::try_from(part) else {
            return false;
        };
        let part_key = TermKey(part_u32);
        let source = if self.model.rows_of(part_key, Table::Faces).next().is_some() {
            part_key
        } else {
            self.model
                .terms
                .get(&part_key)
                .and_then(|t| t.variant_of)
                .unwrap_or(part_key)
        };
        self.model
            .rows_of(source, Table::Faces)
            .filter(|(id, _)| crate::build::domains::terminal_id_matches(port, id))
            .any(|(_, row)| row["fabric_port"].as_bool() == Some(true))
    }
}

#[cfg(feature = "verilog")]
fn visit_instances(
    cx: &crate::build::BuildCx<'_>,
    model: &fabric_model::normalized::Model,
    mut visit: impl FnMut(fabric_model::normalized::TermKey, InternalTopologyInstance) -> Result<()>,
) -> Result<()> {
    use crate::build::internal::{contextual_owner_topologies, topology_for_owners};
    use crate::build::terminal_ends::{
        context_of_model_term, has_end_contexts, terminal_end_contexts,
    };
    let ends = terminal_end_contexts(cx)?;
    let variable = ends.as_ref().filter(|ends| ends.needs_variants());
    for (&term, definition) in &model.terms {
        let base = definition.variant_of.unwrap_or(term);
        if base != term && !has_end_contexts(model, base) {
            continue;
        }
        let contextual;
        let shared;
        let topology = if variable.and_then(|ends| ends.contexts(base)).is_some() {
            contextual = contextual_owner_topologies(cx, base)?;
            let ordinal = context_of_model_term(cx, model, term, base)?;
            &contextual[ordinal]
        } else {
            let Some(material) = topology_for_owners(cx, cx.internal_class(base))? else {
                continue;
            };
            shared = material;
            shared.as_ref()
        };
        for owned in &topology.owned {
            // A child owner's path is already present in the term-relative payload.
            let instance = owned.located(TERM_ROOT).map_err(|e| {
                anyhow!("a topology instance of term {} does not read: {e}", term.0)
            })?;
            visit(term, instance)?;
        }
    }
    Ok(())
}

/// The links and conductors of the internal topologies a term holds, as rows of
/// `tg_internal_link` (RT-ARCH-1003): per owner the term holds, from the fact of its class and
/// relative to the owner, one set of runs per term, never per placement.
#[cfg(feature = "verilog")]
pub fn add_internal_links(
    cx: &crate::build::BuildCx<'_>,
    model: &fabric_model::normalized::Model,
    graph: &mut super::TermGraphs,
) -> Result<()> {
    let device_ports = ModelDevicePorts::new(model)?;
    visit_instances(cx, model, |term, instance| {
        push_instance_links(graph, &device_ports, term, &instance.owner_path, &instance)
    })
}

fn relative_to_term(path: &str) -> &str {
    path.strip_prefix(TERM_ROOT)
        .map(|rest| rest.strip_prefix('/').unwrap_or(rest))
        .unwrap_or(path)
}

fn push_instance_links(
    graph: &mut super::TermGraphs,
    device_ports: &ModelDevicePorts<'_>,
    term: fabric_model::normalized::TermKey,
    owner: &str,
    instance: &InternalTopologyInstance,
) -> Result<()> {
    let facts = instance_links(instance, TERM_ROOT, &|component, port, _| {
        device_ports.is_device_port(term, TERM_ROOT, &instance.owner_path, component, port)
    })?;
    for row in pack_links(i64::from(term.0), relative_to_term(owner), &facts) {
        graph.push("tg_internal_link", row);
    }
    Ok(())
}

/// The owner path the walk is run under: any marker that no name of the design uses; the names
/// stored are relative to the term, so the marker and its slash are stripped.
const TERM_ROOT: &str = "RT_TERM";

/// The vertices of the internal topologies a term holds, as rows of the term graph: for each
/// owner the term holds (itself, or a direct cell of it) the new vertices of its topology
/// instance, relative to the term. `tg_vertex` kind `internal` (the hub of a net also has the
/// `HUB` flag; the kind stored is always `terminal`-like: whether it is a reachability endpoint
/// is a membership of `tg_domain`), idx after the term's own rows; `tg_name` kind `vertex`
/// names it. One set of rows per term from the fact of its class, never per placement.
#[cfg(feature = "verilog")]
pub fn add_internal_vertices(
    cx: &crate::build::BuildCx<'_>,
    model: &fabric_model::normalized::Model,
    graph: &mut super::TermGraphs,
) -> Result<()> {
    let device_ports = ModelDevicePorts::new(model)?;
    let mut next = vertex_cursors(graph);
    visit_instances(cx, model, |term, instance| {
        push_instance_vertices(graph, &device_ports, &mut next, term, &instance)
    })
}

pub(super) fn vertex_cursors(graph: &super::TermGraphs) -> std::collections::BTreeMap<i64, i64> {
    use super::Val;
    let mut next = std::collections::BTreeMap::<i64, i64>::new();
    for row in graph.rows("tg_vertex") {
        if let (Val::Int(term), Val::Int(idx)) = (&row[0], &row[1]) {
            let n = next.entry(*term).or_default();
            *n = (*n).max(idx + 1);
        }
    }
    next
}

fn push_instance_vertices(
    graph: &mut super::TermGraphs,
    device_ports: &ModelDevicePorts<'_>,
    next: &mut std::collections::BTreeMap<i64, i64>,
    term: fabric_model::normalized::TermKey,
    instance: &InternalTopologyInstance,
) -> Result<()> {
    use super::{runs, Val};
    let term_id = i64::from(term.0);
    for vertex in instance_vertices(instance, &|component, port, _| {
        device_ports.is_device_port(term, TERM_ROOT, &instance.owner_path, component, port)
    })? {
        let name = relative_to_term(&vertex.path);
        let idx = next.entry(term_id).or_default();
        graph.push(
            "tg_vertex",
            vec![
                Val::Int(term_id),
                Val::Int(*idx),
                Val::text("internal"),
                Val::Int(0),
                Val::Null,
                Val::text(""),
                Val::Int(if vertex.hub { super::derive::HUB } else { 0 }),
            ],
        );
        graph.push("tg_name", runs::name_row(term_id, name, "vertex", *idx));
        *idx += 1;
    }
    Ok(())
}

/// Reconstruct the held internal topology links and compare them with the sealed graph rows.
/// An absent or incomplete projection cannot establish physical reachability.
pub fn saved_internal_links_match(stored: &crate::model_store::StoredModel) -> Result<bool> {
    use fabric_model::normalized::TermKey;
    let device_ports = ModelDevicePorts::new(&stored.model)?;
    let mut expected = BTreeMap::<_, Vec<LinkFact>>::new();
    for (term, instance) in saved_instances(&stored.model)? {
        let term_key = TermKey(u32::try_from(term)?);
        let links = instance_links(&instance, TERM_ROOT, &|component, port, _| {
            device_ports.is_device_port(term_key, TERM_ROOT, &instance.owner_path, component, port)
        })?;
        if !links.is_empty() {
            expected
                .entry((term, relative_to_term(&instance.owner_path).to_owned()))
                .or_default()
                .extend(links);
        }
    }

    let mut actual = BTreeMap::<_, Vec<LinkFact>>::new();
    for row in stored.graph.packed("tg_internal_link").iter() {
        actual
            .entry((row.int("term")?, row.text("owner")?.to_owned()))
            .or_default()
            .extend(row.internal_link_items()?);
    }
    for links in actual.values_mut().chain(expected.values_mut()) {
        links.sort_unstable();
    }
    Ok(actual == expected)
}

fn saved_instances(
    model: &fabric_model::normalized::Model,
) -> Result<Vec<(i64, InternalTopologyInstance)>> {
    use fabric_model::normalized::{absolutize, Table};

    let mut instances = Vec::new();
    for (&term, definition) in &model.terms {
        if definition
            .variant_of
            .is_some_and(|base| !crate::build::terminal_ends::has_end_contexts(model, base))
        {
            continue;
        }
        for (_, row) in model.rows_of(term, Table::TopoInstances) {
            let mut instance: InternalTopologyInstance =
                serde_json::from_value(absolutize(row.clone(), TERM_ROOT))?;
            if term == model.root {
                // Root-scoped primary rows carry absolute model paths with no relative marker.
                instance.owner_path = if instance.owner_path.is_empty() {
                    TERM_ROOT.to_owned()
                } else {
                    format!("{TERM_ROOT}/{}", instance.owner_path)
                };
                for binding in &mut instance.bindings {
                    binding.fabric_port_path = if binding.fabric_port_path.is_empty() {
                        TERM_ROOT.to_owned()
                    } else {
                        format!("{TERM_ROOT}/{}", binding.fabric_port_path)
                    };
                }
            }
            instances.push((i64::from(term.0), instance));
        }
    }
    Ok(instances)
}

/// Replay the sealed physical topology rows from the normalized primary model:
/// typed owners, component ports, forwarding links, and their terminal ends.
pub(super) fn rederive_physical_topology(
    stored: &crate::model_store::StoredModel,
    graph: &mut super::TermGraphs,
) -> Result<()> {
    use fabric_model::normalized::{Table, TermKey};
    use std::collections::BTreeSet;

    let model = &stored.model;
    let instances = saved_instances(model)?;
    let device_ports = ModelDevicePorts::new(model)?;
    let structure = &device_ports.structure;
    let mut ends = BTreeSet::new();
    for (term, instance) in &instances {
        for endpoint in &instance.fabric_terminals {
            let port = endpoint
                .port
                .as_deref()
                .context("a stored fabric terminal names no port")?;
            let path = component_path(&instance.owner_path, &endpoint.component);
            let mut address = relative_to_term(&path);
            let mut part = *term;
            while !address.is_empty() {
                let (names, types) = &structure[&part];
                let (cell, rest) =
                    super::local_graph::step_named(names, address).with_context(|| {
                        format!("a topology terminal {path}/{port} names no cell in term {part}")
                    })?;
                part = types[cell];
                address = rest;
            }
            let part_key = TermKey(u32::try_from(part)?);
            let base = model.terms[&part_key].variant_of.unwrap_or(part_key);
            let mut pin = model
                .rows_of(base, Table::Faces)
                .filter(|(id, _)| crate::build::domains::terminal_id_matches(port, id));
            let (_, face) = pin
                .next()
                .with_context(|| format!("terminal {path}/{port} names no face in term {part}"))?;
            let pin = u32::try_from(
                face["pin"]
                    .as_u64()
                    .context("a terminal face has no pin number")?,
            )?;
            ends.insert((part, port.to_owned(), pin));
        }
    }

    let mut next = vertex_cursors(graph);
    for (term, port, pin) in ends {
        super::folds::push_terminal_end(graph, &mut next, term, &port, pin);
    }
    super::classes::add_stored_vertex_classes(stored, graph)?;
    for (term, instance) in &instances {
        let term_key = TermKey(u32::try_from(*term)?);
        push_instance_vertices(graph, &device_ports, &mut next, term_key, instance)?;
        push_instance_links(
            graph,
            &device_ports,
            term_key,
            &instance.owner_path,
            instance,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod link_run_tests {
    use super::*;

    fn fact(i: usize) -> LinkFact {
        LinkFact {
            what: "net",
            id: format!("chip{i}/net/p{i}"),
            a: format!("chip{i}/p{i}"),
            b: format!("chip{i}#net"),
            medium: String::new(),
            length_nm: None,
            length_unknown: None,
        }
    }

    #[test]
    fn a_striped_pattern_of_links_is_one_run_at_any_size() {
        for n in [2usize, 3, 64, 5000] {
            let facts: Vec<LinkFact> = (0..n).map(fact).collect();
            let rows = pack_links(7, "", &facts);
            assert_eq!(rows.len(), 1, "{n} links");
            assert_eq!(unpack_links(&rows[0]).unwrap(), facts, "{n} links");
        }
    }

    #[test]
    fn a_broken_progression_and_other_facts_split_the_runs_and_unpack_in_order() {
        let mut facts: Vec<LinkFact> = (0..4).map(fact).collect();
        facts.push(fact(9));
        facts.push(fact(10));
        let mut conductor = fact(0);
        conductor.what = "conductor";
        conductor.length_nm = Some(40);
        facts.push(conductor);
        let rows = pack_links(1, "board", &facts);
        assert_eq!(rows.len(), 3, "{rows:?}");
        let back: Vec<LinkFact> = rows
            .iter()
            .flat_map(|row| unpack_links(row).unwrap())
            .collect();
        assert_eq!(back, facts);
    }
}
