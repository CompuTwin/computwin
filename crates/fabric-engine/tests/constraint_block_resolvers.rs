#![cfg(feature = "verilog")]
//! RT-ARCH-814 step 4b.3a: the evaluator's walk over a term (`blk_find` in `constraints.tcl`) and
//! the build's `resolve` (`build::constraints`) are two implementations of one rule: match the
//! relative path against a term's cells at `/` boundaries, then enter the child term. On corpus
//! designs, every relative cell and pin path of every term resolves through both, to the object
//! the flat inventory holds at the placement, and perturbed paths resolve through neither.
#[allow(dead_code)]
#[path = "../../fabric-verilog/tests/corpus_checks/mod.rs"]
mod corpus_checks;
#[allow(dead_code)]
#[path = "support/root_queries_terms.rs"]
mod root_queries_terms;
#[allow(dead_code)]
#[path = "support/scoped_sets.rs"]
mod scoped_sets;

use corpus_checks::{resolved_choices, root};
use fabric_engine::build::{
    constraints::{render_chain, resolve},
    BuildCx,
};
use fabric_engine::verilog_constraints::{block_inventory, constraint_inventory};
use fabric_verilog::{
    constraints::{
        evaluate_inventory_with_blocks, ConstraintLimits, ConstraintProperty, ConstraintScript,
        ObjectKind,
    },
    elaborate::{ElaboratedDesign, Elaborator},
    project::Project,
};
use std::collections::BTreeSet;
use std::time::Duration;

fn join(placement: &str, relative: &str) -> String {
    if placement.is_empty() {
        relative.to_owned()
    } else {
        format!("{placement}/{relative}")
    }
}

/// Paths that are safe inside a braced Tcl word.
fn plain(path: &str) -> bool {
    !path.contains(['{', '}', '\\', '"', ' ', '$'])
}

fn agree(design: &str) {
    let path = root().join(design);
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &path,
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let stored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    let selected: std::collections::BTreeMap<String, fabric_verilog::project::ParameterValue> =
        serde_json::from_value(stored.producer["resolution"]["selected"].clone()).unwrap();
    let project = Project::load(&path).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let choices = resolved_choices(&project, &selected).unwrap();
    let mut elaborator = Elaborator::default();
    elaborator.limits.timeout = Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    let blocks = elaborator.elaborate_blocks(&project, &choices).unwrap();
    let flat = ElaboratedDesign {
        top: blocks.top.clone(),
        modules: blocks.modules.clone(),
        declarations: blocks.declarations.clone(),
        instances: blocks.tree.expand(10_000_000).unwrap(),
        evidence: blocks.evidence.clone(),
        terms: None,
    };
    let inventory = constraint_inventory(&flat).unwrap();
    let block_objects = block_inventory(&flat, &blocks.tree).unwrap();
    let flat_paths: BTreeSet<(ObjectKind, &str)> = (0..inventory.len())
        .map(|i| (inventory.kind(i), inventory.path(i)))
        .collect();
    let cx = BuildCx::new(&blocks, &registry).unwrap();

    let types: Vec<&String> = blocks.tree.types.keys().collect();
    let mut script = String::new();
    let mut modules: std::collections::BTreeMap<String, Vec<usize>> = Default::default();
    for (index, term) in block_objects.terms.iter().enumerate() {
        if !term.cells.is_empty() {
            modules.entry(term.module.clone()).or_default().push(index);
        }
    }
    let mut checked = 0usize;
    for (module, terms) in &modules {
        let mut data = String::new();
        for (slot, &term) in terms.iter().enumerate() {
            // One placement of the term, in flat instance order.
            let placement = if types[term].as_str() == blocks.top {
                String::new()
            } else {
                flat.instances
                    .iter()
                    .find(|i| i.module_type == *types[term])
                    .map(|i| i.path.canonical())
                    .unwrap_or_else(|| panic!("term {} is never placed", types[term]))
            };
            // Candidate relative cells and the pins of their ports, to depth 3.
            let mut cells = vec![(String::new(), term)];
            let (mut present_cells, mut present_pins) = (Vec::new(), Vec::new());
            let mut beyond_pins = Vec::new();
            let mut at = 0;
            while at < cells.len() && cells.len() < 160 {
                let (prefix, current) = cells[at].clone();
                at += 1;
                if prefix.matches('/').count() > 6 {
                    continue;
                }
                for (cell, child) in &block_objects.terms[current].cells {
                    let full = join(&prefix, cell);
                    let child = child.unwrap() as usize;
                    cells.push((full.clone(), child));
                    present_cells.push(full.clone());
                    let child_type = &types[child];
                    for (port, port_def) in &flat.modules[child_type.as_str()].ports {
                        present_pins
                            .push(format!("{full}/{}", fabric_verilog::identity::escape(port)));
                        if !port_def.bits.is_empty() {
                            // The first and the last bit of the range are pins; the index just
                            // below and just above it are not (a bus is one object, its bits are
                            // resolved by index).
                            let width = port_def.bits.len() as i64;
                            for (index, expected) in [
                                (port_def.offset, true),
                                (port_def.offset + width - 1, true),
                                (port_def.offset - 1, false),
                                (port_def.offset + width, false),
                            ] {
                                let path = format!(
                                    "{full}/{}[{index}]",
                                    fabric_verilog::identity::escape(port)
                                );
                                if expected {
                                    present_pins.push(path);
                                } else {
                                    beyond_pins.push(path);
                                }
                            }
                        }
                    }
                }
            }
            present_cells.retain(|p| plain(p));
            present_pins.retain(|p| plain(p));
            present_cells.truncate(120);
            present_pins.truncate(120);
            beyond_pins.retain(|p| plain(p));
            beyond_pins.truncate(60);
            let mut absent_cells: Vec<String> = present_cells
                .iter()
                .flat_map(|p| [format!("{p}x"), p.replacen('/', "_", 1)])
                .filter(|p| !present_cells.contains(p))
                .collect();
            absent_cells.truncate(120);
            let mut absent_pins: Vec<String> = present_pins
                .iter()
                .map(|p| format!("{p}x"))
                .take(60)
                .collect();
            absent_pins.extend(beyond_pins);
            // The flat inventory is the ground truth for both resolvers.
            for (kind, paths, expected) in [
                (ObjectKind::Cell, &present_cells, true),
                (ObjectKind::Cell, &absent_cells, false),
                (ObjectKind::Pin, &present_pins, true),
                (ObjectKind::Pin, &absent_pins, false),
            ] {
                for relative in paths {
                    let full = join(&placement, relative);
                    let exists = flat_paths.contains(&(kind, full.as_str()));
                    assert_eq!(exists, expected, "{design}: flat {kind:?} {full}");
                    let resolved = resolve(&cx, &full).unwrap();
                    let (names_cell, owner) = match &resolved {
                        Some(r) => (r.tail.is_empty(), render_chain(cx.ids(), &r.chain)),
                        None => (false, String::new()),
                    };
                    match kind {
                        ObjectKind::Cell => {
                            assert_eq!(names_cell, expected, "{design}: resolve {full}")
                        }
                        _ if expected => {
                            // A pin resolves to its owner cell and a port name.
                            let r = resolved.as_ref().expect("a pin below a cell");
                            assert_eq!(format!("{owner}/{}", r.tail), full, "{design}: pin {full}");
                        }
                        _ => {}
                    }
                    checked += 1;
                }
            }
            let list = |paths: &[String]| {
                paths
                    .iter()
                    .map(|p| format!("{{{p}}}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            data.push_str(&format!(
                "  {slot} {{{{{}}} {{{}}} {{{}}} {{{}}}}}\n",
                list(&present_cells),
                list(&absent_cells),
                list(&present_pins),
                list(&absent_pins)
            ));
        }
        script.push_str(&format!(
            "set counter_{n} 0\nset data_{n} {{\n{data}}}\ncurrent_block {module} {{\n    global counter_{n} data_{n}\n    lassign [dict get $data_{n} $counter_{n}] cells nocells pins nopins\n    incr counter_{n}\n    foreach path $cells {{ if {{[get_cells $path] eq {{}}}} {{ error \"missing cell $path\" }} }}\n    foreach path $nocells {{ if {{[get_cells $path] ne {{}}}} {{ error \"unexpected cell $path\" }} }}\n    foreach path $pins {{ if {{[get_pins $path] eq {{}}}} {{ error \"missing pin $path\" }} }}\n    foreach path $nopins {{ if {{[get_pins $path] ne {{}}}} {{ error \"unexpected pin $path\" }} }}\n}}\n",
            n = module.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect::<String>()
        ));
    }
    let limits = ConstraintLimits {
        enabled_properties: [ConstraintProperty::RackU].into_iter().collect(),
        command_limit: 50_000_000,
        ..ConstraintLimits::default()
    };
    let limits = ConstraintLimits {
        max_script_bytes: 16 * 1024 * 1024,
        ..limits
    };
    let evaluated = evaluate_inventory_with_blocks(
        &inventory,
        Some(&block_objects),
        &[ConstraintScript {
            path: "walk.tcl".into(),
            source: script,
        }],
        &limits,
    )
    .unwrap_or_else(|error| panic!("{design}: the Tcl walk disagrees: {error:#}"));
    assert_eq!(
        evaluated.bodies as usize,
        modules.values().map(Vec::len).sum::<usize>()
    );
    eprintln!(
        "{design}: {} terms, {checked} paths agree through the flat inventory, resolve and the Tcl walk",
        evaluated.bodies
    );
    assert!(checked > 100, "{design}: only {checked} paths checked");
}

#[test]
fn the_tcl_walk_and_the_rust_resolver_agree_on_three_corpus_designs() {
    for design in [
        "examples/designs/minimal-leaf-spine/design.v",
        "examples/designs/clos/design.v",
        "examples/designs/datacenter/design.v",
    ] {
        agree(design);
    }
}
