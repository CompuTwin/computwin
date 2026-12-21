//! `computwin library list|show`: the bundled library modules, read from the bundled tree itself
//! (RT-ARCH-808 finding 21). Nothing here is a hand-written table: every module, parameter and
//! port comes from the Verilog sources below `libraries/devices` and `libraries/topologies`.

use anyhow::{bail, Result};
use clap::Subcommand;
use std::path::{Path, PathBuf};

/// The library directories a design names with `library_dirs`.
const DIRECTORIES: [&str; 2] = ["devices", "topologies"];

#[derive(Subcommand)]
pub enum LibraryAction {
    /// List the bundled library modules with their parameters and ports, one line each
    #[command(
        after_help = "Examples:\n  computwin library list\n  computwin library list fiber\n  computwin library list devices/fabric.v\n\nFILTER keeps the modules whose name or file contains it (case-insensitive). Each line is `module #(parameters) (ports)`, under its source file. A parameter with default 0 must be supplied. Name the module's directory in design.json, for example \"library_dirs\": [\"bundled:libraries/devices\", \"bundled:libraries/topologies\"], and instantiate the module in design.v. `computwin library show MODULE` gives one module's role, an instantiation to copy and its specification."
    )]
    List {
        /// Show only modules whose name or file contains this text
        filter: Option<String>,
    },
    /// Show one bundled library module: role, parameters, ports, an instantiation and its specification
    #[command(
        after_help = "Example:\n  computwin library show rt_fiber\n\nMODULE is an exact module name from `computwin library list`."
    )]
    Show {
        /// Exact module name
        module: String,
    },
}

/// One module of a bundled library source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    pub name: String,
    pub parameters: Vec<String>,
    pub ports: Vec<String>,
    /// `(* blackbox *)`: a physical leaf with no body.
    pub leaf: bool,
    /// The `rt_spec` attribute: the specification the leaf's physical facts come from.
    pub spec: Option<String>,
    /// The contiguous `//` comment above the module.
    pub comment: String,
    /// The source file below `libraries/`, such as `devices/fabric.v`.
    pub file: String,
}

pub fn run(action: LibraryAction) -> Result<()> {
    let (root, source) = fabric_verilog::project::bundled_root_with_source()?;
    let modules = read_modules(&root)?;
    match action {
        LibraryAction::List { filter } => {
            print!("Bundled tree: {} ({}). ", root.display(), source.describe());
            print!("{}", render_list(&root, &modules, filter.as_deref()))
        }
        LibraryAction::Show { module } => print!("{}", render_show(&root, &modules, &module)?),
    }
    Ok(())
}

/// Every module of the bundled `libraries/devices` and `libraries/topologies`, in file order.
pub fn read_modules(root: &Path) -> Result<Vec<Module>> {
    let mut modules = Vec::new();
    for directory in DIRECTORIES {
        let dir = root.join("libraries").join(directory);
        let mut files = std::fs::read_dir(&dir)
            .map_err(|error| anyhow::anyhow!("cannot read {}: {error}", dir.display()))?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().is_some_and(|ext| ext == "v"))
            .collect::<Vec<PathBuf>>();
        files.sort();
        for file in files {
            let text = std::fs::read_to_string(&file)?;
            let name = format!(
                "{directory}/{}",
                file.file_name().unwrap().to_string_lossy()
            );
            modules.extend(parse_modules(&text, &name));
        }
    }
    Ok(modules)
}

fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

/// Replace each `/* ... */` comment with its newlines so line numbers stay.
fn strip_block_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start..].find("*/") {
            Some(end) => {
                let comment = &rest[start..start + end + 2];
                out.extend(comment.chars().filter(|c| *c == '\n'));
                rest = &rest[start + end + 2..];
            }
            None => rest = "",
        }
    }
    out.push_str(rest);
    out
}

/// The contents of the parenthesised group opening at `start`, and the index after it.
fn balanced(text: &str, start: usize) -> Option<(&str, usize)> {
    let mut depth = 0usize;
    for (offset, byte) in text.as_bytes()[start..].iter().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&text[start + 1..start + offset], start + offset + 1));
                }
            }
            _ => {}
        }
    }
    None
}

/// Split on commas outside brackets, braces and parentheses; whitespace collapses.
fn split_top(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let (mut depth, mut current) = (0i32, String::new());
    for ch in text.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        if ch == ',' && depth == 0 {
            parts.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    parts.push(current);
    parts
        .iter()
        .map(|part| part.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|part| !part.is_empty())
        .collect()
}

fn parameters(text: &str) -> Vec<String> {
    split_top(text)
        .into_iter()
        .map(|item| {
            let mut item = item.as_str();
            for keyword in [
                "parameter ",
                "localparam ",
                "integer ",
                "signed ",
                "real ",
                "string ",
            ] {
                item = item.strip_prefix(keyword).unwrap_or(item);
            }
            item.replace(" = ", "=")
                .replace("= ", "=")
                .replace(" =", "=")
        })
        .collect()
}

fn ports(text: &str) -> Vec<String> {
    let mut direction = String::new();
    split_top(text)
        .into_iter()
        .map(|item| {
            let mut rest = item.clone();
            for keyword in ["inout ", "input ", "output "] {
                if let Some(after) = item.strip_prefix(keyword) {
                    direction = keyword.trim().to_string();
                    rest = after.strip_prefix("wire ").unwrap_or(after).to_string();
                }
            }
            format!("{direction} {rest}").trim().to_string()
        })
        .collect()
}

/// The modules of one source, with the `//` comment above each.
pub fn parse_modules(source: &str, file: &str) -> Vec<Module> {
    let text = strip_block_comments(source);
    let lines = text.lines().collect::<Vec<_>>();
    let bytes = text.as_bytes();
    let skip_space = |mut cursor: usize| {
        while bytes
            .get(cursor)
            .is_some_and(|byte| byte.is_ascii_whitespace())
        {
            cursor += 1;
        }
        cursor
    };
    let mut modules = Vec::new();
    let mut from = 0;
    while let Some(found) = text[from..].find("module") {
        let start = from + found;
        from = start + "module".len();
        let before_ok = start == 0 || !is_ident(bytes[start - 1]);
        let after_ok = bytes
            .get(from)
            .is_some_and(|byte| byte.is_ascii_whitespace());
        let line_start = text[..start].rfind('\n').map_or(0, |index| index + 1);
        if !(before_ok && after_ok) || text[line_start..start].contains("//") {
            continue;
        }
        let name_start = skip_space(from);
        let mut cursor = name_start;
        while bytes.get(cursor).is_some_and(|byte| is_ident(*byte)) {
            cursor += 1;
        }
        if cursor == name_start {
            continue;
        }
        let mut module = Module {
            name: text[name_start..cursor].to_string(),
            parameters: Vec::new(),
            ports: Vec::new(),
            leaf: false,
            spec: None,
            comment: String::new(),
            file: file.to_string(),
        };
        cursor = skip_space(cursor);
        if bytes.get(cursor) == Some(&b'#') {
            if let Some(open) = text[cursor..].find('(') {
                if let Some((body, next)) = balanced(&text, cursor + open) {
                    module.parameters = parameters(body);
                    cursor = next;
                }
            }
            cursor = skip_space(cursor);
        }
        if bytes.get(cursor) == Some(&b'(') {
            if let Some((body, _)) = balanced(&text, cursor) {
                module.ports = ports(body);
            }
        }
        // An attribute `(* ... *)` directly above, then the `//` lines above that.
        let head = text[..start].trim_end();
        let mut first_line = text[..start].matches('\n').count();
        if head.ends_with("*)") {
            if let Some(open) = head.rfind("(*") {
                let attribute = &head[open..];
                module.leaf = attribute.contains("blackbox");
                module.spec = attribute.split_once("rt_spec").and_then(|(_, rest)| {
                    let rest = rest.split_once('"')?.1;
                    Some(rest.split_once('"')?.0.to_string())
                });
                first_line = text[..open].matches('\n').count();
            }
        }
        let mut comment = Vec::new();
        let mut index = first_line;
        while index > 0 {
            index -= 1;
            let line = lines.get(index).map_or("", |line| line.trim_start());
            match line.strip_prefix("//") {
                Some(rest) => comment.push(rest.trim().to_string()),
                None => break,
            }
        }
        comment.reverse();
        module.comment = comment.join(" ");
        modules.push(module);
    }
    modules
}

fn signature(module: &Module) -> String {
    let mut text = module.name.clone();
    if !module.parameters.is_empty() {
        text.push_str(&format!(" #({})", module.parameters.join(", ")));
    }
    text.push_str(&format!(" ({})", module.ports.join(", ")));
    text
}

pub fn render_list(root: &Path, modules: &[Module], filter: Option<&str>) -> String {
    let needle = filter.map(str::to_ascii_lowercase);
    let shown = modules
        .iter()
        .filter(|module| {
            needle.as_ref().is_none_or(|needle| {
                module.name.to_ascii_lowercase().contains(needle)
                    || module.file.to_ascii_lowercase().contains(needle)
            })
        })
        .collect::<Vec<_>>();
    let mut out = format!(
        "{} of {} bundled library modules ({}). Filter with `computwin library list FILTER` (matches module or file names; e.g. `computwin library list fiber`). Declare \"library_dirs\": [\"bundled:libraries/devices\", \"bundled:libraries/topologies\"] in design.json; `computwin library show MODULE` gives details.\nBy purpose (filter words): server and leaf/spine/tor (devices), fiber (cables), rack (racks: rt_computer_rack, rt_powered_rack), links (modules that cable whole groups of ports, such as rt_leaf_spine_links, which joins racks to spines), power (feed, PDU, PSU and power-in loads; see `computwin validate --help`).\n",
        shown.len(),
        modules.len(),
        root.join("libraries").display()
    );
    let mut file = "";
    for module in shown {
        if module.file != file {
            file = &module.file;
            out.push_str(&format!("\n{file}\n"));
        }
        out.push_str(&format!("  {}\n", signature(module)));
    }
    out
}

pub fn render_show(root: &Path, modules: &[Module], name: &str) -> Result<String> {
    let Some(module) = modules.iter().find(|module| module.name == name) else {
        let near = modules
            .iter()
            .filter(|module| module.name.contains(name) || name.contains(&module.name))
            .map(|module| module.name.as_str())
            .take(10)
            .collect::<Vec<_>>();
        bail!(
            "no bundled library module named {name}{}; `computwin library list FILTER` lists the modules whose name or file contains FILTER",
            if near.is_empty() {
                String::new()
            } else {
                format!(" (similar: {})", near.join(", "))
            }
        );
    };
    let directory = module.file.split('/').next().unwrap_or("devices");
    let mut out = format!("module {}\n", module.name);
    out.push_str(&format!(
        "file: libraries/{} (declare \"bundled:libraries/{directory}\" in library_dirs)\n",
        module.file
    ));
    out.push_str(&format!(
        "role: {}\n",
        match (module.leaf, &module.spec) {
            (true, Some(spec)) =>
                format!("black-box physical leaf; its facts come from specification {spec}"),
            (true, None) => "black-box physical leaf".to_string(),
            (false, Some(spec)) => format!("composition bound to specification {spec}"),
            (false, None) => "composition (structural Verilog)".to_string(),
        }
    ));
    if let Some(spec) = &module.spec {
        let files = fabric_verilog::project::bundled_specification_files(root, spec);
        if !files.is_empty() {
            out.push_str(&format!(
                "specification file: {}\n",
                files
                    .iter()
                    .map(|file| format!("bundled:specifications/{file}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    out.push_str("parameters (a default of 0 must be supplied):\n");
    let groups = module
        .spec
        .as_deref()
        .and_then(|spec| spec_component(root, spec))
        .map(|component| port_groups(&component))
        .unwrap_or_default();
    if module.parameters.is_empty() {
        out.push_str("  none\n");
    }
    for parameter in &module.parameters {
        out.push_str(&format!("  {parameter}\n"));
    }
    out.push_str("ports:\n");
    if module.ports.is_empty() {
        out.push_str("  none\n");
    }
    for port in &module.ports {
        out.push_str(&format!("  {port}\n"));
    }
    if !groups.is_empty() {
        out.push_str(
            "port bits and terminals (from the specification; `-> X` is what the bit connects to inside the module):\n",
        );
        for group in &groups {
            out.push_str(&format!("  {group}\n"));
        }
    }
    if !module.comment.is_empty() {
        out.push_str(&format!("comment: {}\n", module.comment));
    }
    if binds_a_rack(root, module) {
        out.push_str(
            "joining racks: cable this rack's uplink ports to another tier with one rt_fiber per cable or a link module that cables whole groups, such as rt_leaf_spine_links (`computwin library show rt_leaf_spine_links`; `computwin library list links` lists the others)\n",
        );
    }
    out.push_str(&format!("instantiate: {}\n", instantiation(module)));
    Ok(out)
}

/// The component of the specification `spec`, read from the bundled specification files.
/// Whether the module is bound to a specification of kind `rack`: the kind says it, never a
/// substring of the module's name (RT-ARCH-799, one-scale review).
fn binds_a_rack(root: &Path, module: &Module) -> bool {
    module
        .spec
        .as_deref()
        .and_then(|spec| spec_component(root, spec))
        .is_some_and(|component| component["kind"] == "rack")
}

fn spec_component(root: &Path, spec: &str) -> Option<serde_json::Value> {
    for file in fabric_verilog::project::bundled_specification_files(root, spec) {
        let text = std::fs::read_to_string(root.join("specifications").join(file)).ok()?;
        let document: serde_json::Value = serde_json::from_str(&text).ok()?;
        let found = document["components"]
            .as_array()?
            .iter()
            .find(|component| component["id"] == spec)
            .cloned();
        if found.is_some() {
            return found;
        }
    }
    None
}

/// One line per run of port bits that share a connection inside the module, read from the
/// specification's interfaces and terminal exports: `uplinks[3:0]  uplink0..uplink3  ethernet
/// 100 Gb/s  -> tor_a_switch.p[11:8]`.
fn port_groups(component: &serde_json::Value) -> Vec<String> {
    let terminals = component["terminals"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let terminal = |id: &str| terminals.iter().find(|terminal| terminal["id"] == id);
    let modes = component["modes"].as_array().cloned().unwrap_or_default();
    let mode_text = |terminal: &serde_json::Value, direction: &str| -> String {
        let id = terminal["modes"][0].as_str().unwrap_or("");
        let Some(mode) = modes.iter().find(|mode| mode["id"] == id) else {
            return String::new();
        };
        match mode["protocol"].as_str().unwrap_or("") {
            "power" => {
                let volts = |key: &str| mode[key].as_f64().map(|mv| mv / 1000.0);
                let range = match (volts("voltage_min_mv"), volts("voltage_max_mv")) {
                    (Some(low), Some(high)) => format!("{low}-{high} V"),
                    _ => String::new(),
                };
                let limit = mode["current_limit_ma"]
                    .as_f64()
                    .map(|ma| format!(", current limit {} A", ma / 1000.0))
                    .unwrap_or_default();
                format!(
                    "power {} {range}{limit}",
                    if direction == "output" {
                        "out"
                    } else if direction == "input" {
                        "in"
                    } else {
                        "conductor"
                    }
                )
            }
            protocol => match mode["rate_bps"]["literal"].as_f64() {
                Some(rate) => format!("{protocol} {} Gb/s", rate / 1e9),
                None => protocol.to_string(),
            },
        }
    };
    let range = |name: &str, low: usize, high: usize, scalar: bool| {
        if scalar {
            name.to_string()
        } else if low == high {
            format!("{name}[{low}]")
        } else {
            format!("{name}[{high}:{low}]")
        }
    };
    let mut lines = Vec::new();
    let Some(interfaces) = component["interfaces"].as_object() else {
        return lines;
    };
    for (name, interface) in interfaces {
        let direction = interface["direction"].as_str().unwrap_or("inout");
        let ids = interface["binding"]["terminals"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let scalar = ids.len() == 1;
        // Runs of bits with the same target: (first bit, last bit, target text, next target bit).
        struct Run {
            first: usize,
            last: usize,
            target: Option<(String, usize)>,
        }
        let mut runs: Vec<Run> = Vec::new();
        for (bit, id) in ids.iter().enumerate() {
            let export = id
                .as_str()
                .and_then(terminal)
                .and_then(|terminal| terminal.get("export"))
                .map(|export| {
                    let instance = export["instance"]
                        .as_array()
                        .map(|path| {
                            path.iter()
                                .filter_map(|part| part.as_str())
                                .collect::<Vec<_>>()
                                .join("/")
                        })
                        .unwrap_or_default();
                    let port = export["interface"].as_str().unwrap_or("");
                    (
                        format!("{instance}.{port}"),
                        export["bit"].as_u64().unwrap_or(0) as usize,
                    )
                });
            match (runs.last_mut(), export) {
                (Some(run), Some((target, target_bit)))
                    if run.target.as_ref().is_some_and(|(text, previous)| {
                        *text == target && previous + 1 == target_bit
                    }) =>
                {
                    run.last = bit;
                    run.target = Some((target, target_bit));
                }
                (_, export) => runs.push(Run {
                    first: bit,
                    last: bit,
                    target: export,
                }),
            }
        }
        // A run of bits with no connection inside the module is split no further than the
        // interface: consecutive unexported bits are one run.
        let mut merged: Vec<Run> = Vec::new();
        for run in runs {
            match merged.last_mut() {
                Some(previous) if previous.target.is_none() && run.target.is_none() => {
                    previous.last = run.last;
                }
                _ => merged.push(run),
            }
        }
        for run in merged {
            let first_id = ids[run.first].as_str().unwrap_or("");
            let last_id = ids[run.last].as_str().unwrap_or("");
            let terminals_text = if run.first == run.last {
                first_id.to_string()
            } else {
                format!("{first_id}..{last_id}")
            };
            let facts = terminal(first_id)
                .map(|terminal| mode_text(terminal, direction))
                .unwrap_or_default();
            let target = run
                .target
                .as_ref()
                .map(|(text, last_bit)| {
                    let width = run.last - run.first;
                    let first_bit = last_bit - width;
                    let (instance, port) = text.rsplit_once('.').unwrap_or((text, ""));
                    format!(
                        "  -> {instance}.{}",
                        range(port, first_bit, *last_bit, false)
                    )
                })
                .unwrap_or_default();
            lines.push(format!(
                "{}  {terminals_text}  {facts}{target}",
                range(name, run.first, run.last, scalar)
            ));
        }
    }
    lines
}

/// `rt_fiber #(.LENGTH_MM(0)) instance_name(.a(a), .b(b));`
fn instantiation(module: &Module) -> String {
    let last_word = |item: &str| {
        let head = item.split('=').next().unwrap_or(item);
        let word = head.split_whitespace().last().unwrap_or("");
        word.split('[').next().unwrap_or(word).to_string()
    };
    let mut text = module.name.clone();
    if !module.parameters.is_empty() {
        let bound = module
            .parameters
            .iter()
            .map(|item| {
                format!(
                    ".{}({})",
                    last_word(item),
                    item.split_once('=').map_or("", |(_, value)| value)
                )
            })
            .collect::<Vec<_>>();
        text.push_str(&format!(" #({})", bound.join(", ")));
    }
    let bound = module
        .ports
        .iter()
        .map(|port| {
            let name = last_word(port);
            format!(".{name}({name})")
        })
        .collect::<Vec<_>>();
    text.push_str(&format!(" instance_name({});", bound.join(", ")));
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_module_header_gives_its_parameters_ports_and_attributes() {
        let source = "// Leaf cell.\n// Ports: a.\n(* blackbox, rt_spec = \"x.fiber.v1\" *)\nmodule rt_fiber #(parameter LENGTH_MM = 0)(inout wire a, b); endmodule\n\
// not a module: module fake(input x);\nmodule plain #(parameter A = 1, B = 2)(input [3:0] p, output q);\nendmodule\n";
        let modules = parse_modules(source, "devices/x.v");
        assert_eq!(modules.len(), 2, "{modules:?}");
        assert_eq!(modules[0].name, "rt_fiber");
        assert_eq!(modules[0].parameters, ["LENGTH_MM=0"]);
        assert_eq!(modules[0].ports, ["inout a", "inout b"]);
        assert!(modules[0].leaf);
        assert_eq!(modules[0].spec.as_deref(), Some("x.fiber.v1"));
        assert_eq!(modules[0].comment, "Leaf cell. Ports: a.");
        assert_eq!(modules[1].parameters, ["A=1", "B=2"]);
        assert_eq!(modules[1].ports, ["input [3:0] p", "output q"]);
        assert!(!modules[1].leaf);
    }

    #[test]
    fn the_rack_hint_follows_the_specification_kind_not_the_module_name() {
        let (root, _) = fabric_verilog::project::bundled_root_with_source().unwrap();
        let source = "(* rt_spec = \"illustrative.rack42.v1\" *)\nmodule rt_enclosure(inout wire a);\nendmodule\n\
module rt_bracket_rack_named(inout wire a);\nendmodule\n";
        let modules = parse_modules(source, "topologies/x.v");
        let bound = render_show(&root, &modules, "rt_enclosure").unwrap();
        assert!(bound.contains("joining racks:"), "{bound}");
        let named = render_show(&root, &modules, "rt_bracket_rack_named").unwrap();
        assert!(!named.contains("joining racks:"), "{named}");
    }
}
