use super::*;

/// How many ports a not-found error lists before it points at `computwin ports`.
const PORTS_LISTED: usize = 8;

/// The message for a port path that does not exist when its part does: the part's ports, each
/// with the source port or export it comes from, bounded (RT-ARCH-808). `None` when the part
/// above the path has no ports.
pub(crate) fn port_not_found_hint(
    graph: &fabric_graph::GraphColumns,
    graph_dir: &Path,
    endpoint: &str,
    verified: Option<&crate::ports::term::TermModel>,
) -> Option<String> {
    let (part, _) = endpoint.rsplit_once('/')?;
    let mut held = crate::ports::ports_of(graph, graph_dir, part);
    // A bounded saved model can use its companion graph for alias lookup. Its
    // verified term specification still supplies the provenance of those ports.
    let reopened;
    let model = match verified {
        Some(model) => Some(model),
        None if crate::term_graph::is_sealed_term_model(graph_dir) => {
            reopened = crate::ports::term::TermModel::open(graph_dir).ok();
            reopened.as_ref()
        }
        None => None,
    };
    if let Some(saved) = model.and_then(|model| model.ports_of(part).ok()) {
        for port in held.ports.iter_mut().take(PORTS_LISTED) {
            if let Some(annotated) = saved.ports.iter().find(|row| row.path == port.path) {
                port.source.clone_from(&annotated.source);
                port.modes.clone_from(&annotated.modes);
            }
        }
    }
    missing_port_hint(&held, graph_dir, endpoint, part)
}

pub(super) fn missing_port_hint(
    held: &crate::ports::PartPorts,
    graph_dir: &Path,
    endpoint: &str,
    part: &str,
) -> Option<String> {
    if held.ports.is_empty() {
        return None;
    }
    let listed: Vec<String> = held
        .ports
        .iter()
        .take(PORTS_LISTED)
        .map(|port| format!("  {}", crate::ports::port_line(port)))
        .collect();
    let more = held.ports.len().saturating_sub(PORTS_LISTED);
    Some(format!(
        "trace endpoint not found: '{endpoint}' is not a port of '{part}'; its ports are:\n{}{}\nlist them all with: computwin ports {} {part}",
        listed.join("\n"),
        if more > 0 {
            format!("\n  ... and {more} more")
        } else {
            String::new()
        },
        graph_dir.display()
    ))
}
