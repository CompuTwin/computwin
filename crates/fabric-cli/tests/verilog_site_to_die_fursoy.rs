//! The site-to-die-fursoy variant (RT-ARCH-799): the site-to-die design with the Fursoy Slice-1
//! RISC-V CPU as the die.
//!
//! `examples/designs/site-to-die-fursoy/cases.json` lists one case per acceptance row; each is a
//! variant of the reference design with at most one fault (a find-and-replace on one file of a
//! scratch copy), the commands to run and the outcome to assert. The same file also guards the
//! vendored upstream RTL (sha256 list), the generated specifications and the agreement of the
//! authored chip top, the DRAM die and the package with upstream's SoC port list.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const IDS: [&str; 7] = ["F1", "F2", "F3", "F4", "F5", "F6", "F7"];
/// The die-to-die link width: the SoC's DRAM controller interface plus a forwarded clock and reset.
const LINK_BITS: usize = 1093;

fn designs() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs")
}

fn example() -> PathBuf {
    designs().join("site-to-die-fursoy")
}

fn vendor() -> PathBuf {
    example().join("vendor/fursoy-cpu")
}

fn manifest() -> Value {
    serde_json::from_slice(&fs::read(example().join("cases.json")).unwrap()).unwrap()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("{key} must be a string in {value}"))
}

fn strings(value: &Value, key: &str) -> Vec<String> {
    value[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} must be an array in {value}"))
        .iter()
        .map(|s| s.as_str().expect("string").to_string())
        .collect()
}

/// Copy `from` to `to` without the vendored upstream tree and the case and doc files.
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        let target = to.join(&name);
        if entry.file_type().unwrap().is_dir() {
            if name != "fursoy-cpu" {
                copy_tree(&entry.path(), &target);
            }
        } else if name != "cases.json" && name != "README.md" {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A scratch copy of the variant and of the site-to-die design it shares specifications with,
/// side by side as in the repository, with the case's edits applied. Returns the design manifest.
fn materialize(case: &Value, root: &Path) -> PathBuf {
    copy_tree(&designs().join("site-to-die"), &root.join("site-to-die"));
    let dir = root.join("site-to-die-fursoy");
    copy_tree(&example(), &dir);
    for edit in case["edits"].as_array().expect("edits") {
        let path = dir.join(text(edit, "file"));
        let source = fs::read_to_string(&path).unwrap();
        let find = text(edit, "find");
        assert_eq!(
            source.matches(find).count(),
            1,
            "{}: the edit anchor must occur exactly once in {}: {find:?}",
            text(case, "id"),
            text(edit, "file")
        );
        fs::write(&path, source.replacen(find, text(edit, "replace"), 1)).unwrap();
    }
    dir.join(case["design"].as_str().unwrap_or("design.json"))
}

struct Run {
    exit: i32,
    output: String,
}

fn run_commands(case: &Value, design: &Path, root: &Path) -> Vec<Run> {
    let graph = root.join("variant.graph");
    let mut runs = Vec::new();
    for command in case["commands"].as_array().expect("commands") {
        let args: Vec<String> = command
            .as_array()
            .expect("command is an argument list")
            .iter()
            .map(|a| {
                a.as_str()
                    .unwrap()
                    .replace("{design}", design.to_str().unwrap())
                    .replace("{graph}", graph.to_str().unwrap())
            })
            .collect();
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(&args)
            .output()
            .unwrap();
        let exit = output.status.code().expect("the CLI exited by signal");
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        let text = text.replace(root.to_str().unwrap(), "<dir>");
        runs.push(Run { exit, output: text });
        if exit != 0 {
            break;
        }
    }
    runs
}

fn assert_contains(id: &str, step: usize, run: &Run, needles: &[String]) {
    for needle in needles {
        assert!(
            run.output.contains(needle.as_str()),
            "{id}: step {step} output lacks {needle:?}; it was:\n{}",
            run.output
        );
    }
}

fn run_case(id: &str) {
    let manifest = manifest();
    let case = manifest["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| text(c, "id") == id)
        .unwrap_or_else(|| panic!("no case {id}"));
    let root = tempfile::tempdir().unwrap();
    let design = materialize(case, root.path());
    let runs = run_commands(case, &design, root.path());
    let expect = &case["expect"];
    let step = expect["step"].as_u64().unwrap() as usize;
    let exit = expect["exit"].as_i64().unwrap() as i32;
    assert_eq!(
        runs.len(),
        step + 1,
        "{id}: the run should end at step {step} but ended at step {}:\n{}",
        runs.len() - 1,
        runs.last().map_or("", |r| r.output.as_str())
    );
    for (index, run) in runs[..step].iter().enumerate() {
        assert_eq!(run.exit, 0, "{id}: step {index} failed:\n{}", run.output);
    }
    assert_eq!(
        runs[step].exit, exit,
        "{id}: step {step}:\n{}",
        runs[step].output
    );
    assert_contains(id, step, &runs[step], &strings(expect, "contains"));
    for check in case["checks"].as_array().into_iter().flatten() {
        let at = check["step"].as_u64().unwrap() as usize;
        assert_contains(id, at, &runs[at], &strings(check, "contains"));
    }
}

#[test]
fn manifest_has_every_case_and_every_case_has_its_test() {
    let manifest = manifest();
    assert_eq!(
        text(&manifest, "format"),
        "computwin.site-to-die-fursoy-cases/v1"
    );
    assert!(example().join(text(&manifest, "design")).is_file());
    let cases = manifest["cases"].as_array().unwrap();
    let ids: Vec<&str> = cases.iter().map(|c| text(c, "id")).collect();
    assert_eq!(ids, IDS);
    let this_file = include_str!("verilog_site_to_die_fursoy.rs");
    for case in cases {
        let id = text(case, "id");
        let test = text(case, "test");
        assert!(
            this_file.contains(&format!("fn {test}() {{\n    run_case(\"{id}\")")),
            "{id}: no test named {test} runs it"
        );
        assert!(!text(case, "summary").is_empty());
        let step = case["expect"]["step"].as_u64().unwrap() as usize;
        assert!(step < case["commands"].as_array().unwrap().len());
        assert!(!strings(&case["expect"], "contains").is_empty());
    }
}

#[test]
fn f1_reference_builds_and_traces_die_to_die_across_racks() {
    run_case("F1")
}

#[test]
fn saved_fursoy_crossbar_names_match_flat_after_source_removal() {
    let manifest = manifest();
    let f1 = manifest["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == "F1")
        .unwrap();
    let root = tempfile::tempdir().unwrap();
    let inputs = tempfile::tempdir().unwrap();
    let design = materialize(f1, inputs.path());
    let term = root.path().join("sealed.graph");
    let built = fabric_engine::model_store::physical::build_archive(
        &design,
        &term,
        Default::default(),
        false,
    )
    .unwrap();
    assert!(built.seal.graph.is_none());
    let (oracle, flat) = crate::common::graph_of_saved_model(&term);
    for rack in 0..2 {
        let crossbar = format!("SITE/hall/row/racks[{rack}]/rack/tor#crossbar");
        assert!(oracle.vertex_by_path(&crossbar).is_some(), "{crossbar}");
    }
    inputs.close().unwrap();
    let trace = |graph: &Path| {
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .arg("trace")
            .arg(graph)
            .args([
                "--verbose",
                "--from",
                "SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die/uart_tx",
                "--to",
                "SITE/hall/row/racks[1]/rack/nodes[0]/node/board/pkg/die/ext_irq",
            ])
            .env("COMPUTWIN_YOSYS", "/unavailable/authoring-runtime")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let crossbar_hops = |report: &str| {
        report
            .lines()
            .filter(|line| line.contains("/tor#crossbar") && line.contains(" -> "))
            .map(|line| {
                line.split("  relation=")
                    .next()
                    .unwrap()
                    .trim_start()
                    .to_owned()
            })
            .collect::<Vec<_>>()
    };
    let expected = crossbar_hops(&trace(flat.path()));
    assert_eq!(expected.len(), 4, "{expected:?}");
    let saved = trace(&term);
    assert_eq!(crossbar_hops(&saved), expected);
    assert!(!saved.contains("/tor/x"), "{saved}");
}

#[test]
fn f2_power_reaches_both_dies() {
    run_case("F2")
}

#[test]
fn f3_recovery_reaches_the_cpu_die_jtag() {
    run_case("F3")
}

#[test]
fn f4_chip_port_without_a_ball_fails_naming_the_port() {
    run_case("F4")
}

#[test]
fn f5_chip_port_direction_disagreement_fails_naming_the_port() {
    run_case("F5")
}

#[test]
fn f6_broken_die_to_die_bit_is_reported_against_the_package() {
    run_case("F6")
}

#[test]
fn f7_broken_die_to_die_bit_in_the_full_design_names_the_board_package() {
    run_case("F7")
}

// ---- the vendored upstream RTL ----

/// The recorded `sha256  path` lines of `PROVENANCE.txt`.
fn recorded_hashes(dir: &Path) -> BTreeMap<String, String> {
    let provenance = fs::read_to_string(dir.join("PROVENANCE.txt")).unwrap();
    provenance
        .lines()
        .filter_map(|line| {
            let (hash, path) = line.split_once("  ")?;
            (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| (path.to_string(), hash.to_string()))
        })
        .collect()
}

fn files_under(dir: &Path, base: &Path, out: &mut BTreeSet<String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_dir() {
            files_under(&path, base, out);
        } else if path.file_name().unwrap() != "PROVENANCE.txt" {
            out.insert(
                path.strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            );
        }
    }
}

/// Every file under `dir` hashes to what `PROVENANCE.txt` records, and no file is added or missing.
fn check_vendor(dir: &Path) -> Result<usize, String> {
    let recorded = recorded_hashes(dir);
    let mut present = BTreeSet::new();
    files_under(dir, dir, &mut present);
    let listed: BTreeSet<String> = recorded.keys().cloned().collect();
    if present != listed {
        return Err(format!(
            "files differ from the recorded list: unrecorded {:?}, missing {:?}",
            present.difference(&listed).collect::<Vec<_>>(),
            listed.difference(&present).collect::<Vec<_>>()
        ));
    }
    for (path, hash) in &recorded {
        let digest = Sha256::digest(fs::read(dir.join(path)).unwrap());
        let actual: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        if &actual != hash {
            return Err(format!("{path}: sha256 is {actual}, recorded {hash}"));
        }
    }
    Ok(recorded.len())
}

#[test]
fn vendored_upstream_files_match_their_recorded_sha256() {
    // 61 files in rtl/ and the LICENSE.
    assert_eq!(check_vendor(&vendor()), Ok(62));
    let provenance = fs::read_to_string(vendor().join("PROVENANCE.txt")).unwrap();
    assert!(provenance.contains("e0233f43dd5f44252859173e818066654d649c8f"));
    assert!(provenance.contains("Apache-2.0"));
}

#[test]
fn an_edited_added_or_missing_vendored_file_fails_the_hash_check() {
    let root = tempfile::tempdir().unwrap();
    let copy = root.path().join("fursoy-cpu");
    fn copy_all(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            if entry.path().is_dir() {
                copy_all(&entry.path(), &to.join(entry.file_name()));
            } else {
                fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
            }
        }
    }
    copy_all(&vendor(), &copy);
    assert_eq!(check_vendor(&copy), Ok(62));
    let soc = copy.join("rtl/platform/fursoy_s1_soc.sv");
    let original = fs::read(&soc).unwrap();
    let mut edited = original.clone();
    edited.extend_from_slice(b"\n");
    fs::write(&soc, &edited).unwrap();
    let error = check_vendor(&copy).unwrap_err();
    assert!(
        error.contains("rtl/platform/fursoy_s1_soc.sv: sha256 is"),
        "{error}"
    );
    fs::write(&soc, &original).unwrap();
    fs::write(copy.join("rtl/common/extra.sv"), "module x; endmodule\n").unwrap();
    assert!(check_vendor(&copy).unwrap_err().contains("unrecorded"));
    fs::remove_file(copy.join("rtl/common/extra.sv")).unwrap();
    fs::remove_file(&soc).unwrap();
    assert!(check_vendor(&copy).unwrap_err().contains("missing"));
}

// ---- generated specifications and agreement of the sources ----

#[test]
fn package_specification_equals_the_generator_output() {
    // -B: never write __pycache__ into the source tree (the gate's source recheck refuses it).
    let output = Command::new("python3")
        .args(["-I", "-B"])
        .arg(example().join("gen_specs.py"))
        .output()
        .expect("python3 runs the generator");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let checked_in = fs::read(example().join("fursoy-package.json")).unwrap();
    assert!(
        output.stdout == checked_in,
        "fursoy-package.json is not what gen_specs.py prints; run `python3 gen_specs.py --write`"
    );
}

/// The ports of a module header `module NAME ... );` as (direction, width, name), for
/// declarations of the forms `input  wire [N:0] name,` and `output logic name,`.
fn module_ports(source: &str, module: &str) -> Vec<(String, usize, String)> {
    let start = source
        .find(&format!("module {module}"))
        .unwrap_or_else(|| panic!("no module {module}"));
    let body = &source[start..];
    // `module m #(params) (ports);` has two lists; `module m (ports);` has one.
    let first = body.find('(').unwrap();
    let from = if body[..first].trim_end().ends_with('#') {
        first + body[first..].find(") (").unwrap() + 2
    } else {
        first
    };
    let header = &body[from..];
    let header = &header[..header.find(");").unwrap()];
    let mut ports = Vec::new();
    for line in header.lines() {
        let line = line
            .split("//")
            .next()
            .unwrap()
            .trim()
            .trim_end_matches(',');
        let Some((direction, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        if direction != "input" && direction != "output" {
            continue;
        }
        let mut rest = rest.trim();
        for kind in ["wire", "reg", "logic"] {
            if let Some(after) = rest.strip_prefix(kind) {
                rest = after.trim();
            }
        }
        let mut width = 0; // 0: not a plain numeric range
        if rest.starts_with('[') {
            let end = rest.find(']').unwrap();
            if let Some((high, low)) = rest[1..end].split_once(':') {
                if let (Ok(high), Ok(low)) =
                    (high.trim().parse::<usize>(), low.trim().parse::<usize>())
                {
                    width = high - low + 1;
                }
            }
            rest = rest[end + 1..].trim();
        } else {
            width = 1;
        }
        // `areg_t name [1:0]` is a typedef'd port: the name is the second word.
        let words: Vec<&str> = rest.split_whitespace().collect();
        let name = if words.len() >= 2 && !words[1].starts_with('[') {
            words[1]
        } else {
            words[0]
        };
        // An unpacked dimension (`name [1:0]`) is not a port width here.
        ports.push((direction.to_string(), width, name.to_string()));
    }
    ports
}

fn link_tables() -> (Vec<(String, usize)>, Vec<(String, usize)>) {
    // -B: never write __pycache__ into the source tree (the gate's source recheck refuses it).
    let output = Command::new("python3")
        .args(["-I", "-B"])
        .arg("-c")
        .arg(
            "import importlib.util,sys,json\n\
             spec=importlib.util.spec_from_file_location('g',sys.argv[1])\n\
             g=importlib.util.module_from_spec(spec); spec.loader.exec_module(g)\n\
             print(json.dumps([g.CHIP_TO_DRAM,g.DRAM_TO_CHIP]))",
        )
        .arg(example().join("gen_specs.py"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let tables: Vec<Vec<(String, usize)>> = serde_json::from_slice(&output.stdout).unwrap();
    (tables[0].clone(), tables[1].clone())
}

#[test]
fn die_to_die_link_agrees_with_the_chip_the_dram_die_the_package_and_upstream() {
    let (chip_to_dram, dram_to_chip) = link_tables();
    let total: usize = chip_to_dram
        .iter()
        .chain(&dram_to_chip)
        .map(|(_, w)| w)
        .sum();
    assert_eq!(total, LINK_BITS);

    let chip = fs::read_to_string(example().join("rtl/fs_chip.v")).unwrap();
    let dram = fs::read_to_string(example().join("rtl/fs_dram.v")).unwrap();
    let chip_ports = module_ports(&chip, "fs_chip");
    let dram_ports = module_ports(&dram, "fs_dram");
    let find = |ports: &[(String, usize, String)], name: &str| {
        ports
            .iter()
            .find(|(_, _, n)| n == name)
            .cloned()
            .unwrap_or_else(|| panic!("no port {name}"))
    };
    for (name, width) in &chip_to_dram {
        assert_eq!(
            find(&chip_ports, name),
            ("output".into(), *width, name.clone())
        );
        assert_eq!(
            find(&dram_ports, name),
            ("input".into(), *width, name.clone())
        );
    }
    for (name, width) in &dram_to_chip {
        assert_eq!(
            find(&chip_ports, name),
            ("input".into(), *width, name.clone())
        );
        assert_eq!(
            find(&dram_ports, name),
            ("output".into(), *width, name.clone())
        );
    }
    // Every chip port outside the link is a pin of the package; the DRAM die adds only vdd.
    let linked: BTreeSet<&str> = chip_to_dram
        .iter()
        .chain(&dram_to_chip)
        .map(|(n, _)| n.as_str())
        .collect();
    let pins: Vec<&str> = chip_ports
        .iter()
        .map(|(_, _, n)| n.as_str())
        .filter(|n| !linked.contains(n))
        .collect();
    assert_eq!(
        pins,
        ["clk", "rst_n", "ext_irq", "uart_tx", "tck", "tms", "tdi", "tdo", "vdd"]
    );
    assert_eq!(dram_ports.len(), linked.len() + 1);

    // The link is upstream's SoC interface with the suffix dropped: same names, same widths.
    let soc = fs::read_to_string(vendor().join("rtl/platform/fursoy_s1_soc.sv")).unwrap();
    let soc_ports = module_ports(&soc, "fursoy_s1_soc");
    let mut matched = 0;
    for (direction, width, name) in &soc_ports {
        let Some(base) = name.strip_suffix("_o").or_else(|| name.strip_suffix("_i")) else {
            continue;
        };
        if !base.starts_with("dram_") {
            continue;
        }
        assert_eq!(
            find(&chip_ports, base),
            (direction.clone(), *width, base.to_string())
        );
        matched += 1;
    }
    // 14 SoC ports carry the 1091 interface bits; the forwarded clock and reset are the glue's.
    assert_eq!(matched, 14);
    let soc_bits: usize = soc_ports
        .iter()
        .filter(|(_, _, n)| n.starts_with("dram_"))
        .map(|(_, w, _)| w)
        .sum();
    assert_eq!(soc_bits, LINK_BITS - 2);

    // Every input of the SoC is driven by the chip glue; outputs not used are left open.
    for (direction, _, name) in &soc_ports {
        if direction == "input" {
            assert!(
                chip.contains(&format!(".{name}")),
                "fs_chip.v does not connect the SoC input {name}"
            );
        }
    }

    // The package has one link per bit: scalar links plus the generate loops.
    let package = fs::read_to_string(example().join("package.v")).unwrap();
    let mut links = 0;
    for line in package.lines() {
        let line = line.trim();
        if line.starts_with("for (i = 0; i < ") {
            let bound = line["for (i = 0; i < ".len()..].split(';').next().unwrap();
            links += bound.parse::<usize>().unwrap();
        } else if line.starts_with("fs_d2d ") && line.contains("_link(") {
            links += 1;
        }
    }
    assert_eq!(links, LINK_BITS);
}

#[test]
fn nothing_outside_the_vendor_directory_reads_the_systemverilog() {
    // The frontend reads Verilog only: the manifests list no .sv file.
    for manifest in ["design.json", "die-rtl/design.json"] {
        let design: Value =
            serde_json::from_slice(&fs::read(example().join(manifest)).unwrap()).unwrap();
        for source in strings(&design, "sources") {
            assert!(source.ends_with(".v"), "{manifest} lists {source}");
        }
    }
}
