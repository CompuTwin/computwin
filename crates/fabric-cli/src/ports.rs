//! `computwin ports`: the ports of one part of a built model, each with the port of the source
//! or the export it comes from (RT-ARCH-808).
//!
//! A part is any component of the model: a device, a board, a package, a die. Its ports are the
//! graph vertices directly under its path. The source of a port is read from the part's
//! specification in the sealed system model beside the graph: the interface (the Verilog port)
//! that binds it, or the export of an inner part that it re-exports.

pub(crate) mod term;

use std::path::Path;

use anyhow::Result;
#[cfg(test)]
use fabric_graph::FabricGraph;
use fabric_graph::{GraphColumns, NodeType};
use serde_json::Value;

/// One port of a part.
pub(crate) struct PortRow {
    pub path: String,
    /// The source port and export, as `port uplink`, `port p[3]` or `port p12v, export buck/vin`.
    pub source: Option<String>,
    pub modes: Vec<String>,
}

/// What a part holds: its ports, and when it has none of its own, the parts directly inside.
pub(crate) struct PartPorts {
    pub ports: Vec<PortRow>,
    pub children: Vec<String>,
    /// The model lists the part, whether or not it has ports or parts inside it.
    pub listed: bool,
}

/// The sealed model's metadata tables, when the model beside the graph is readable.
struct Tables {
    components: serde_json::Map<String, Value>,
    bindings: serde_json::Map<String, Value>,
    specifications: serde_json::Map<String, Value>,
}

impl Tables {
    fn specification(&self, component: &str) -> Option<&Value> {
        let hash = self.components.get(component)?.as_str()?;
        let id = self.bindings.get(hash)?.get("specification_id")?.as_str()?;
        self.specifications.get(id)
    }
}

/// The sources of `terminal` on a part with `specification`: the interface (Verilog port) that
/// binds it and the export of an inner part that it re-exports, whichever the specification
/// states. `None` when it states neither.
fn source_of(specification: &Value, terminal: &str) -> Option<String> {
    let declared = specification
        .get("terminals")?
        .as_array()?
        .iter()
        .find(|declared| declared.get("id").and_then(Value::as_str) == Some(terminal))?;
    let mut sources = Vec::new();
    let interface = specification
        .get("interfaces")
        .and_then(Value::as_object)
        .and_then(|interfaces| {
            interfaces.iter().find_map(|(name, interface)| {
                let terminals = interface.get("binding")?.get("terminals")?.as_array()?;
                terminals
                    .iter()
                    .any(|id| id.as_str() == Some(terminal))
                    .then_some((name, terminals))
            })
        });
    if let Some((interface, bound)) = interface {
        sources.push(match bound.len() {
            1 => format!("port {interface}"),
            _ => {
                let bit = bound
                    .iter()
                    .position(|id| id.as_str() == Some(terminal))
                    .unwrap_or(0);
                format!("port {interface}[{bit}]")
            }
        });
    }
    if let Some(export) = declared.get("export").filter(|export| export.is_object()) {
        let instance: Vec<&str> = export
            .get("instance")
            .and_then(Value::as_array)
            .map(|parts| parts.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if let Some(interface) = export.get("interface").and_then(Value::as_str) {
            let bit = export.get("bit").and_then(Value::as_u64).unwrap_or(0);
            let name = if instance.is_empty() {
                interface.to_owned()
            } else {
                format!("{}/{interface}", instance.join("/"))
            };
            sources.push(match bit {
                0 => format!("export {name}"),
                bit => format!("export {name}[{bit}]"),
            });
        }
    }
    (!sources.is_empty()).then(|| sources.join(", "))
}

fn modes_of(specification: &Value, terminal: &str) -> Vec<String> {
    specification
        .get("terminals")
        .and_then(Value::as_array)
        .and_then(|terminals| {
            terminals
                .iter()
                .find(|declared| declared.get("id").and_then(Value::as_str) == Some(terminal))
        })
        .and_then(|declared| declared.get("modes"))
        .and_then(Value::as_array)
        .map(|modes| {
            modes
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// The ports of `part`, sorted by path, and the parts directly inside it.
fn ports_with(graph: &GraphColumns, tables: Option<&Tables>, part: &str) -> PartPorts {
    let part = part.trim_end_matches('/');
    let prefix = format!("{part}/");
    let vertices: Vec<String> = graph
        .vertices()
        .filter(|vertex| vertex.node_type() != NodeType::CrossbarPort)
        .filter_map(|vertex| {
            let terminal = vertex.path().strip_prefix(&prefix)?;
            (!terminal.is_empty() && !terminal.contains('/')).then(|| vertex.path().to_owned())
        })
        .collect();
    let children: Vec<String> = tables
        .into_iter()
        .flat_map(|tables| tables.components.keys())
        .filter(|path| {
            path.strip_prefix(&prefix)
                .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
        })
        .cloned()
        .collect();
    assemble(tables, part, vertices, children)
}

/// The held ports of `part` from the vertex paths directly under it and the components directly
/// inside it: the flat reader's rows and order, whichever way the two lists were found.
fn assemble(
    tables: Option<&Tables>,
    part: &str,
    vertices: Vec<String>,
    mut children: Vec<String>,
) -> PartPorts {
    let specification = tables.and_then(|tables| tables.specification(part));
    let prefix = format!("{part}/");
    let mut ports: Vec<PortRow> = vertices
        .into_iter()
        .map(|path| {
            let terminal = path[prefix.len()..].to_owned();
            PortRow {
                source: specification.and_then(|spec| source_of(spec, &terminal)),
                modes: specification
                    .map(|spec| modes_of(spec, &terminal))
                    .unwrap_or_default(),
                path,
            }
        })
        .collect();
    ports.sort_by(|a, b| fabric_model::path_order::compare_paths(&a.path, &b.path));
    children.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
    let listed = tables.is_some_and(|tables| tables.components.contains_key(part));
    PartPorts {
        ports,
        children,
        listed,
    }
}

/// The ports of `part`, sorted by path, and the parts directly inside it.
pub(crate) fn ports_of(graph: &GraphColumns, _graph_dir: &Path, part: &str) -> PartPorts {
    ports_with(graph, None, part)
}

/// How many candidate parts a part-not-found error lists.
pub(crate) const CANDIDATES_LISTED: usize = 8;

/// The parts of the model, by path: every component the sealed model lists and every path
/// directly above a port vertex.
fn parts_with(
    graph: &GraphColumns,
    tables: Option<&Tables>,
    matches: impl Fn(&str) -> bool,
) -> std::collections::BTreeSet<String> {
    let parts = tables
        .into_iter()
        .flat_map(|tables| tables.components.keys().map(String::as_str));
    let owners = graph
        .vertices()
        .filter(|vertex| vertex.node_type() != NodeType::CrossbarPort)
        .filter_map(|vertex| vertex.path().rsplit_once('/').map(|(part, _)| part));
    parts
        .chain(owners)
        .filter(|part| matches(part))
        .map(str::to_owned)
        .collect()
}

/// The flat project's reader with its tables and its parts decoded once: what the law of
/// RT-ARCH-1033 holds the term reader to, for every part.
#[cfg(test)]
pub(crate) struct FlatReader<'g> {
    graph: &'g FabricGraph,
    tables: Option<Tables>,
    parts: std::cell::OnceCell<Vec<String>>,
    /// The vertex paths and the components by the part directly above them.
    vertices_by_part: std::collections::HashMap<String, Vec<String>>,
    components_by_part: std::collections::HashMap<String, Vec<String>>,
}

#[cfg(test)]
impl<'g> FlatReader<'g> {
    #[cfg(test)]
    pub(crate) fn from_stored(
        graph: &'g FabricGraph,
        stored: &fabric_engine::model_store::StoredModel,
    ) -> Self {
        let index = fabric_reconcile::term_runs::PlacementIndex::new(&stored.model);
        let mut components = serde_json::Map::new();
        for (&term, def) in &stored.model.terms {
            if term == stored.model.root {
                continue;
            }
            let base = def.variant_of.unwrap_or(term);
            let Some(binding_id) = stored.bindings.terms.get(&base) else {
                continue;
            };
            let total = index.total(term);
            for n in 0..total {
                let chain = index.unrank(n, term).unwrap();
                let path = index.names_of(&chain).join("/");
                components.insert(path, Value::String(binding_id.clone()));
            }
        }
        let bindings = stored
            .bindings
            .bindings
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let specifications = stored
            .bindings
            .specifications
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        Self::from_tables(
            graph,
            Some(Tables {
                components,
                bindings,
                specifications,
            }),
        )
    }

    fn from_tables(graph: &'g FabricGraph, tables: Option<Tables>) -> Self {
        let mut vertices_by_part: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for vertex in graph.vertices() {
            if vertex.node_type() != NodeType::CrossbarPort {
                if let Some((part, terminal)) = vertex.path().rsplit_once('/') {
                    if !terminal.is_empty() {
                        vertices_by_part
                            .entry(part.to_owned())
                            .or_default()
                            .push(vertex.path().to_owned());
                    }
                }
            }
        }
        let mut components_by_part: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for path in tables.iter().flat_map(|tables| tables.components.keys()) {
            if let Some((part, rest)) = path.rsplit_once('/') {
                if !rest.is_empty() {
                    components_by_part
                        .entry(part.to_owned())
                        .or_default()
                        .push(path.clone());
                }
            }
        }
        Self {
            graph,
            tables,
            parts: std::cell::OnceCell::new(),
            vertices_by_part,
            components_by_part,
        }
    }

    pub(crate) fn component_paths(&self) -> Vec<String> {
        self.tables
            .iter()
            .flat_map(|tables| tables.components.keys().cloned())
            .collect()
    }

    pub(crate) fn ports_of(&self, part: &str) -> PartPorts {
        let part = part.trim_end_matches('/');
        assemble(
            self.tables.as_ref(),
            part,
            self.vertices_by_part.get(part).cloned().unwrap_or_default(),
            self.components_by_part
                .get(part)
                .cloned()
                .unwrap_or_default(),
        )
    }

    pub(crate) fn candidate_hint(&self, typed: &str) -> String {
        let trimmed = typed.trim_matches('/');
        if trimmed.is_empty() {
            return String::new();
        }
        let parts = self.parts.get_or_init(|| {
            let mut ordered: Vec<String> = parts_with(self.graph, self.tables.as_ref(), |_| true)
                .into_iter()
                .collect();
            ordered.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
            ordered
        });
        let (first, total) =
            fabric_analysis::rank_candidate_parts_first(parts, trimmed, CANDIDATES_LISTED);
        hint_lines(typed, &first, total as u128)
    }
}

/// The parts whose path ends with or contains what was typed, those that end with it first,
/// each group in path order (RT-ARCH-808 finding 20). When nothing matches the whole text, the
/// last segment of it is tried alone, so a wrong prefix still finds the part.
pub(crate) fn candidate_parts(graph: &GraphColumns, _graph_dir: &Path, typed: &str) -> Vec<String> {
    let typed = typed.trim_matches('/');
    if typed.is_empty() {
        return Vec::new();
    }
    let matching = |needle: &str| parts_with(graph, None, |part| part.contains(needle));
    let mut parts = matching(typed);
    if parts.is_empty() {
        if let Some((_, last)) = typed.rsplit_once('/') {
            if !last.is_empty() {
                parts = matching(last);
            }
        }
    }
    fabric_analysis::rank_candidate_parts(&parts, typed)
}

/// The bounded suggestion list for a part in a flat project's graph.
pub(crate) fn candidate_hint(graph: &GraphColumns, graph_dir: &Path, typed: &str) -> String {
    let found = candidate_parts(graph, graph_dir, typed);
    hint_lines(typed, &found, found.len() as u128)
}

/// The not-found hint of `typed` from an open term model.
pub(crate) fn term_hint_of(model: &term::TermModel, typed: &str) -> String {
    match model.candidates(typed, CANDIDATES_LISTED) {
        Ok(found) => hint_lines(typed, &found.first, found.total),
        Err(_) => String::new(),
    }
}

/// The hint text for `shown` candidates of `total` matches.
fn hint_lines(typed: &str, found: &[String], total: u128) -> String {
    if total == 0 {
        return String::new();
    }
    let mut hint = format!("\nparts whose path ends with or contains '{typed}':");
    for part in found.iter().take(CANDIDATES_LISTED) {
        hint.push_str(&format!("\n  {part}"));
    }
    if total > CANDIDATES_LISTED as u128 {
        hint.push_str(&format!(
            "\n  ... and {} more; type more of the path to narrow them",
            total - CANDIDATES_LISTED as u128
        ));
    }
    hint
}

/// One port as a line of `computwin ports` and of the not-found hint.
pub(crate) fn port_line(port: &PortRow) -> String {
    let mut line = port.path.clone();
    if let Some(source) = &port.source {
        line.push_str(&format!("  from {source}"));
    }
    if !port.modes.is_empty() {
        line.push_str(&format!("  modes {}", port.modes.join(",")));
    }
    line
}

/// `computwin ports GRAPH PART`.
pub(crate) fn cmd_ports(graph_dir: &Path, part: &str, limit: usize) -> Result<()> {
    let part = part.trim_end_matches('/');
    if let Some(dir) = crate::cmd::term_model_input_dir(graph_dir)? {
        let model = term::TermModel::open(dir)?;
        return print_ports(dir, part, limit, model.ports_of(part)?, || {
            term_hint_of(&model, part)
        });
    }
    let graph = crate::cmd::open_graph(graph_dir)?;
    print_ports(
        graph_dir,
        part,
        limit,
        ports_of(&graph, graph_dir, part),
        || candidate_hint(&graph, graph_dir, part),
    )
}

fn print_ports(
    graph_dir: &Path,
    part: &str,
    limit: usize,
    held: PartPorts,
    missing_part_hint: impl FnOnce() -> String,
) -> Result<()> {
    if held.ports.is_empty() && held.children.is_empty() && held.listed {
        println!("{part} has no ports of its own and no parts inside it");
        return Ok(());
    }
    if held.ports.is_empty() && held.children.is_empty() {
        anyhow::bail!(
            "no part '{part}' with ports in {}; a part is a device, board, package or die path as \
             trace prints it, for example the path above a port path{}",
            graph_dir.display(),
            missing_part_hint()
        );
    }
    if held.ports.is_empty() {
        println!("{part} has no ports of its own; the parts inside it:");
        for child in held.children.iter().take(limit) {
            println!("  {child}");
        }
        if held.children.len() > limit {
            println!(
                "  ... and {} more (--limit N shows more)",
                held.children.len() - limit
            );
        }
        return Ok(());
    }
    println!("Ports of {part}: {}", held.ports.len());
    for port in held.ports.iter().take(limit) {
        println!("  {}", port_line(port));
    }
    if held.ports.len() > limit {
        println!(
            "  ... and {} more (--limit N shows more)",
            held.ports.len() - limit
        );
    }
    Ok(())
}
