//! RT-ARCH-814 step 2: the native structural front end equals the Yosys path.
//!
//! For a design elaborated under the pinned Yosys (the oracle) and with the native reader the check
//! requires the same module types, cells, ports, attributes and netnames (bit numbers compared by
//! net partition, see `native::canonical_bits`), the same declarations, the same expanded instances
//! including `src`, the same block tree and net classes, and, for designs that fail to elaborate,
//! the same error text. A design outside the native subset takes the Yosys path as a whole; the
//! `FALLBACK` list names each such design and the construct, and a design that no longer falls back
//! (or a new one that does) fails.
use super::{build_tree, elaborate_yosys, elaborator, first_choices, root};
use fabric_verilog::{
    block_tree::BlockTree,
    elaborate::{Bit, Bits, ElaboratedDesign, Frontend, Module, YosysFailure},
    native::{canonical_bits, canonical_bits_per_bit},
    net_classes::NetClasses,
    project::Project,
};
use serde_json::Value;

/// Designs that cannot be compared in this plain run (first domain value for every parameter
/// domain), with the reason. A listed design must keep failing to compare and an unlisted one must
/// compare, so neither a regression nor a quiet fix goes unnoticed.
pub const EXCLUDED: &[(&str, &str)] = &[];

/// Designs the native reader hands to Yosys as a whole, with the construct that puts them outside
/// the subset. The two RISC-V designs instantiate `rt_riscv_bank bank` beside a wire `bank`:
/// Yosys reads the cell name in the connection `bank[...]` as an interface instance and rewires
/// the cell to a one-bit `$dummywireforinterface` wire, which the reader does not reproduce.
/// The two site-to-die designs carry a real RTL die whose chip top declares `output reg` ports
/// (`st_core`: `tx`, `tdo`; `fs_chip`: `uart_tx`, `tdo`); the reader refuses a `reg` port.
pub const FALLBACK: &[(&str, &str)] = &[
    (
        "examples/designs/riscv-datacenter/design.v",
        "is named like a visible wire",
    ),
    (
        "examples/designs/riscv-hall/design.v",
        "is named like a visible wire",
    ),
    ("examples/designs/site-to-die-fursoy/design.v", "`reg` port"),
    ("examples/designs/site-to-die/design.v", "`reg` port"),
];

/// What an error compares by: the first line and, for a Yosys failure, the parsed missing module.
pub fn error_key(error: &anyhow::Error) -> String {
    match error.downcast_ref::<YosysFailure>() {
        Some(failure) => {
            let text = failure.to_string();
            let first = text.lines().next().unwrap_or("").to_owned();
            let missing = failure.missing_module();
            // The friendly form (a plain missing module) is the whole text; the `rt_error_`
            // guard keeps the log, whose AST dump the reader synthesizes for the lines it uses.
            if missing
                .as_ref()
                .is_some_and(|m| !m.module.starts_with("rt_error_"))
            {
                format!("{text}\n{missing:?}")
            } else {
                format!("{first}\n{missing:?}")
            }
        }
        None => format!("{error:#}"),
    }
}

/// The law of the run form (RT-ARCH-814 step 4b.3d), on the modules one front end produced: every
/// vector is in normal form, is the same bits as its per-bit form, serializes as the same flat
/// array (byte for byte) and reads back to itself, and the run-based `canonical_bits` equals the
/// per-bit algorithm.
pub fn check_run_form(
    side: &str,
    modules: &std::collections::BTreeMap<String, Module>,
) -> Result<(), String> {
    let vector = |what: &str, bits: &Bits| -> Result<(), String> {
        let flat: Vec<Bit> = bits.iter().collect();
        if flat.len() != bits.len() {
            return Err(format!(
                "{side} {what}: length {} against {}",
                bits.len(),
                flat.len()
            ));
        }
        if Bits::from_bits(flat.clone()) != *bits {
            return Err(format!("{side} {what}: runs are not in normal form"));
        }
        for (i, bit) in flat.iter().enumerate().take(64) {
            if bits.get(i).as_ref() != Some(bit) {
                return Err(format!("{side} {what}: get({i}) differs from iter"));
            }
        }
        let (runs, per_bit) = (
            serde_json::to_string(bits).map_err(|e| e.to_string())?,
            serde_json::to_string(&flat).map_err(|e| e.to_string())?,
        );
        if runs != per_bit {
            return Err(format!(
                "{side} {what}: serialization differs from the per-bit array"
            ));
        }
        let back: Bits = serde_json::from_str(&per_bit).map_err(|e| e.to_string())?;
        if back != *bits {
            return Err(format!("{side} {what}: does not read back to itself"));
        }
        Ok(())
    };
    for (name, module) in modules {
        for (port, p) in &module.ports {
            vector(&format!("{name}/{port}"), &p.bits)?;
        }
        for (net, n) in &module.netnames {
            vector(&format!("{name}/{net}"), &n.bits)?;
        }
        for (cell, c) in &module.cells {
            for (port, bits) in &c.connections {
                vector(&format!("{name}/{cell}/{port}"), bits)?;
            }
        }
    }
    let (mut by_runs, mut by_bits) = (modules.clone(), modules.clone());
    canonical_bits(&mut by_runs);
    canonical_bits_per_bit(&mut by_bits);
    for (name, module) in &by_runs {
        let oracle = &by_bits[name];
        let same = |a: &Bits, b: &Bits| a == b;
        let ok = module
            .ports
            .iter()
            .all(|(k, p)| same(&p.bits, &oracle.ports[k].bits))
            && module
                .netnames
                .iter()
                .all(|(k, n)| same(&n.bits, &oracle.netnames[k].bits))
            && module.cells.iter().all(|(k, c)| {
                c.connections
                    .iter()
                    .all(|(port, bits)| same(bits, &oracle.cells[k].connections[port]))
            });
        if !ok {
            return Err(format!(
                "{side} {name}: run-based canonical_bits differs from the per-bit oracle"
            ));
        }
    }
    Ok(())
}

pub fn canonical(design: &ElaboratedDesign) -> Value {
    let mut modules = design.modules.clone();
    canonical_bits(&mut modules);
    serde_json::json!({
        "top": design.top,
        "modules": modules,
        "declarations": design.declarations,
        "instances": design.instances,
        "parameters": design.evidence.parameters,
        // The dependency receipt: the same files read (path and digest) on both paths.
        "inputs": design.evidence.inputs,
    })
}

pub fn describe_difference(a: &Value, b: &Value) -> String {
    fn walk(path: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
        if out.len() >= 6 {
            return;
        }
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => {
                for key in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                    match (x.get(key), y.get(key)) {
                        (Some(p), Some(q)) => walk(&format!("{path}/{key}"), p, q, out),
                        (Some(_), None) => out.push(format!("{path}/{key}: only in Yosys")),
                        (None, Some(_)) => out.push(format!("{path}/{key}: only native")),
                        _ => {}
                    }
                }
            }
            (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
                for (i, (p, q)) in x.iter().zip(y).enumerate() {
                    walk(&format!("{path}[{i}]"), p, q, out);
                }
            }
            _ if a != b => {
                let cut = |v: &Value| v.to_string().chars().take(120).collect::<String>();
                out.push(format!("{path}: Yosys {} native {}", cut(a), cut(b)));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk("", a, b, &mut out);
    out.join("; ")
}

/// How one design compared.
#[derive(Debug)]
pub enum Compared {
    Equal {
        types: usize,
        instances: usize,
        nets: u128,
    },
    Fallback(String),
}

/// The native elaboration of a design: its error, the reason it hands the design to Yosys, or the
/// elaborated design.
pub type Native = anyhow::Result<std::result::Result<ElaboratedDesign, String>>;

/// The native elaboration with the first choices of every domain.
pub fn elaborate_native(project: &Project) -> Native {
    elaborator(project, Frontend::Native).elaborate_native_only(project, &first_choices(project))
}

/// The law of the lean shape (RT-ARCH-814 step 4b.3e). `Elaborator::omit_index_copies` leaves out
/// the copies of a generate index and nothing else: on `full`, the native design equal to Yosys's,
/// the lean design has the same canonical form once the nets it omits are taken out of `full`;
/// each omitted net is a `localparam`-marked constant; and the block tree and the net classes built
/// from the lean modules equal those of the full ones (so equality with Yosys carries over). The
/// lean design is returned with the number of nets it omits, to show the check saw some.
pub fn check_lean_shape(
    project: &Project,
    limits: &fabric_verilog::elaborate::Limits,
    full: &ElaboratedDesign,
    full_tree: &BlockTree,
) -> Result<usize, String> {
    let mut lean_elaborator = elaborator(project, Frontend::Native);
    lean_elaborator.omit_index_copies = true;
    let lean = lean_elaborator
        .elaborate_native_only(project, &first_choices(project))
        .map_err(|e| format!("lean shape: {e:#}"))?
        .map_err(|reason| format!("lean shape falls back ({reason}) where the full one did not"))?;
    check_run_form("lean", &lean.modules)?;
    let (mut expected, actual) = (canonical(full), canonical(&lean));
    let mut omitted = 0;
    let lean_nets: std::collections::BTreeMap<&String, &fabric_verilog::elaborate::Module> =
        lean.modules.iter().collect();
    for (name, module) in &full.modules {
        let Some(kept) = lean_nets.get(name) else {
            return Err(format!("lean shape lacks module {name}"));
        };
        let nets = expected["modules"][name]["netnames"]
            .as_object_mut()
            .expect("netnames");
        for (net, n) in &module.netnames {
            if kept.netnames.contains_key(net) {
                continue;
            }
            let constant = n
                .bits
                .runs()
                .iter()
                .all(|r| matches!(r, fabric_verilog::elaborate::Run::Constant { .. }));
            if !constant || !n.attributes.contains_key("localparam") || !net.contains("].") {
                return Err(format!(
                    "lean shape omits {name}/{net}, which is not a generate-index copy"
                ));
            }
            nets.remove(net);
            omitted += 1;
        }
    }
    if expected != actual {
        return Err(format!(
            "lean shape differs beyond the omitted nets: {}",
            describe_difference(&expected, &actual)
        ));
    }
    let lean_tree = build_tree(limits, &lean)?;
    if &lean_tree != full_tree {
        return Err("lean shape: block trees differ".into());
    }
    let (mut fm, mut lm) = (full.modules.clone(), lean.modules.clone());
    canonical_bits(&mut fm);
    canonical_bits(&mut lm);
    let (cf, cl) = (
        NetClasses::build(&full.top, &fm).map_err(|e| format!("{e:#}"))?,
        NetClasses::build(&lean.top, &lm).map_err(|e| format!("{e:#}"))?,
    );
    if cf != cl {
        return Err("lean shape: net classes differ".into());
    }
    Ok(omitted)
}

/// Compare the two elaborations of one design. Errors must be equal too. The block trees are the
/// ones built from `y` and `n` (`None` when that side did not elaborate).
pub fn compare(
    y: &anyhow::Result<ElaboratedDesign>,
    n: &Native,
    ty: Option<&Result<BlockTree, String>>,
    tn: Option<&Result<BlockTree, String>>,
) -> Result<Compared, String> {
    match (y, n) {
        (Ok(y), Ok(Ok(n))) => {
            check_run_form("Yosys", &y.modules)?;
            check_run_form("native", &n.modules)?;
            let (a, b) = (canonical(y), canonical(n));
            if a != b {
                return Err(format!("designs differ: {}", describe_difference(&a, &b)));
            }
            let (mut ym, mut nm) = (y.modules.clone(), n.modules.clone());
            canonical_bits(&mut ym);
            canonical_bits(&mut nm);
            let ty = ty
                .expect("the Yosys block tree is built when Yosys elaborates")
                .as_ref()
                .map_err(Clone::clone)?;
            let tn = tn
                .expect("the native block tree is built when the reader elaborates")
                .as_ref()
                .map_err(Clone::clone)?;
            if ty != tn {
                return Err("block trees differ".into());
            }
            let (cy, cn) = (
                NetClasses::build(&y.top, &ym).map_err(|e| format!("{e:#}"))?,
                NetClasses::build(&n.top, &nm).map_err(|e| format!("{e:#}"))?,
            );
            if cy != cn {
                return Err("net classes differ".into());
            }
            Ok(Compared::Equal {
                types: ty.types.len(),
                instances: y.instances.len(),
                nets: cy.summary().flat_nets,
            })
        }
        (Ok(_), Ok(Err(reason))) => Ok(Compared::Fallback(reason.clone())),
        // The reader hands the design to Yosys, whose error is then the one reported.
        (Err(y), Ok(Err(reason))) => Ok(Compared::Fallback(format!(
            "both fail (fallback: {reason}): {}",
            error_key(y)
        ))),
        (Err(y), Err(n)) => {
            if error_key(y) == error_key(n) {
                Ok(Compared::Fallback(format!("both fail: {}", error_key(y))))
            } else {
                Err(format!(
                    "errors differ:\n  Yosys:  {}\n  native: {}",
                    error_key(y),
                    error_key(n)
                ))
            }
        }
        (Ok(_), Err(n)) => Err(format!("only the native front end fails: {n:#}")),
        (Err(y), Ok(Ok(_))) => Err(format!("only Yosys fails: {y:#}")),
    }
}

/// Elaborate one project both ways, build what the comparison needs and compare.
pub fn compare_project(project: &Project) -> Result<Compared, String> {
    let (y, limits) = elaborate_yosys(project, &first_choices(project));
    let n = elaborate_native(project);
    let ty = y.as_ref().ok().map(|d| build_tree(&limits, d));
    let tn = match &n {
        Ok(Ok(d)) => Some(build_tree(&limits, d)),
        _ => None,
    };
    let compared = compare(&y, &n, ty.as_ref(), tn.as_ref())?;
    if let (Compared::Equal { .. }, Ok(Ok(full)), Some(Ok(tree))) = (&compared, &n, &tn) {
        check_lean_shape(project, &limits, full, tree)?;
    }
    Ok(compared)
}

/// Apply the `FALLBACK` list to a comparison: a fallback must be listed, for the listed construct,
/// and a listed one must still fall back. `Ok` carries the line to report.
pub fn verdict(design: &str, compared: Result<Compared, String>) -> Result<String, String> {
    let fallback = FALLBACK.iter().find(|(name, _)| *name == design);
    match (compared?, fallback) {
        (
            Compared::Equal {
                types,
                instances,
                nets,
            },
            None,
        ) => Ok(format!(
            "equal types={types} instances={instances} nets={nets}"
        )),
        (Compared::Fallback(reason), Some((_, construct))) => {
            if reason.contains(construct) {
                Ok(format!("fallback: {reason}"))
            } else {
                Err(format!("falls back for `{reason}`, not for `{construct}`"))
            }
        }
        (Compared::Fallback(reason), None) => {
            Err(format!("falls back ({reason}) but is not listed"))
        }
        (Compared::Equal { .. }, Some((_, construct))) => Err(format!(
            "is listed as a fallback ({construct}) but compares natively"
        )),
    }
}

/// One design on its own.
pub fn run(design: &str) -> Result<String, String> {
    let input = super::minimal::design_path(design);
    let project = Project::load(&input.design).map_err(|e| format!("load: {e:#}"))?;
    verdict(design, compare_project(&project))
}
