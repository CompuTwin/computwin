//! RT-ARCH-814 step 2: the native structural front end equals the Yosys path on the native corpus.
//!
//! The comparison is `corpus_checks::native_frontend`, shared with the whole-corpus sweep
//! (`fabric-engine/tests/corpus_sweep.rs`, XL lane): same module types, cells, ports, attributes
//! and netnames (bit numbers compared by net partition), declarations, expanded instances, block
//! tree and net classes, and the same error text for designs that fail to elaborate. This file runs
//! it on a representative subset and holds the negative cases.
use crate::corpus_checks::{
    build_tree, elaborator,
    native_frontend::{
        canonical, check_run_form, compare_project, describe_difference, error_key, run, Compared,
        EXCLUDED,
    },
    representative, sweep_subset,
};
use fabric_verilog::{
    block_tree::BlockTree,
    elaborate::Frontend,
    native::canonical_bits,
    net_classes::NetClasses,
    project::{ParameterValue, Project},
};
use std::{collections::BTreeMap, path::PathBuf};

/// A representative subset: small designs of several topology families, plus the two fallbacks.
#[test]
fn native_front_end_equals_yosys_on_representative_designs() {
    let subset = representative(&[
        "minimal-leaf-spine",
        "clos",
        "dragonfly",
        "torus",
        "datacenter",
        "dual-rail-clos",
        "board-pads",
        "cm2-hypercube",
        "gb200-single-hall-leaf",
        "hyperscale-200mw-structure",
        "riscv-hall",
    ]);
    let failures = sweep_subset("native_frontend_differential", &subset, EXCLUDED, run);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Yosys is the independent oracle of the 2GW on reduced builds only: it does not elaborate the
/// full size within its budgets (the native reader does), so the equality below is the evidence
/// that the native reading is the same elaboration.
///
/// RT-ARCH-814 step 4b.3d: a reduced 2GW elaborates to the same canonical modules (cell
/// attributes included), declarations and instances under the pinned Yosys and under the
/// run-based native reader, with the same block tree and net classes, and both front ends
/// satisfy the law of the run form.
fn reduced_2gw_equals_yosys(parameters: &str) {
    let source = crate::corpus_checks::root().join("tests/fixtures/verilog/hyperscale-2gw");
    let dir = tempfile::tempdir().unwrap();
    for name in ["design.v", "components.v"] {
        std::fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    std::fs::write(
        dir.path().join("design.json"),
        format!(
            r#"{{"format":"computwin.design.v1","top":"design","sources":["design.v","components.v"],
        "parameters":{parameters}}}"#
        ),
    )
    .unwrap();
    let project = Project::load(dir.path().join("design.v")).unwrap();
    let (y, limits) = crate::corpus_checks::elaborate_yosys(
        &project,
        &crate::corpus_checks::first_choices(&project),
    );
    let y = y.unwrap();
    let n = crate::corpus_checks::native_frontend::elaborate_native(&project)
        .unwrap()
        .expect("the reduced 2GW is inside the native subset");
    check_run_form("Yosys", &y.modules).unwrap();
    check_run_form("native", &n.modules).unwrap();
    let (a, b) = (canonical(&y), canonical(&n));
    assert!(a == b, "designs differ: {}", describe_difference(&a, &b));
    let (ty, tn) = (
        build_tree(&limits, &y).unwrap(),
        build_tree(&limits, &n).unwrap(),
    );
    assert_eq!(ty, tn, "block trees differ");
    assert!(ty.types.len() > 5);
    let (mut ym, mut nm) = (y.modules.clone(), n.modules.clone());
    canonical_bits(&mut ym);
    canonical_bits(&mut nm);
    assert!(
        NetClasses::build(&y.top, &ym).unwrap() == NetClasses::build(&n.top, &nm).unwrap(),
        "net classes differ"
    );
    // The lean shape the term track reads is the full one without the generate-index copies.
    let omitted =
        crate::corpus_checks::native_frontend::check_lean_shape(&project, &limits, &n, &tn)
            .unwrap();
    assert!(omitted > 0, "the reduced 2GW has generate loops");
}

#[test]
fn reduced_2gw_native_equals_yosys_in_the_run_form() {
    reduced_2gw_equals_yosys(
        r#"{"HALLS":2,"FLOORS":2,"SPINE_HALLS":2,"ROWS_PER_HALL":2,"RACKS_PER_ROW":2}"#,
    );
}

/// The same with a floor scope over one floor (the `multi_floor` form).
#[test]
fn reduced_2gw_with_a_floor_scope_native_equals_yosys() {
    reduced_2gw_equals_yosys(
        r#"{"HALLS":2,"FLOORS":1,"SPINE_HALLS":1,"ROWS_PER_HALL":2,"RACKS_PER_ROW":2,"FLOOR_SCOPE":1}"#,
    );
}

/// The cell attribute `module_not_derived` follows Yosys's `hierarchy`: a parameterised reference
/// met after its plain module exists (`panel #(.P(144))` in a rack read after `crack`, whose plain
/// `panel` was made first, in the order the identifiers were first made) is derived from the
/// existing plain module and carries no `module_not_derived`; every other cell carries it.
#[test]
fn a_parameterised_reference_after_its_plain_module_has_no_module_not_derived() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("design.v"),
        "module panel #(parameter P=72)(inout wire [P-1:0] a); endmodule
module crack(inout wire [71:0] x);
  panel p(.a(x));
endmodule
module lrack #(parameter Q=1)(inout wire [143:0] x);
  panel #(.P(144)) p(.a(x));
endmodule
module row;
  wire [71:0] a; wire [143:0] b;
  lrack #(.Q(1)) lr(.x(b));
  crack cr(.x(a));
endmodule
module top;
  row r();
endmodule
",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("design.json"),
        r#"{"format":"computwin.design.v1","top":"top","sources":["design.v"]}"#,
    )
    .unwrap();
    let project = Project::load(dir.path().join("design.v")).unwrap();
    let (y, _) = crate::corpus_checks::elaborate_yosys(
        &project,
        &crate::corpus_checks::first_choices(&project),
    );
    let y = y.unwrap();
    let n = crate::corpus_checks::native_frontend::elaborate_native(&project)
        .unwrap()
        .expect("inside the native subset");
    let has = |d: &fabric_verilog::elaborate::ElaboratedDesign, module: &str, cell: &str| {
        d.modules[module].cells[cell]
            .attributes
            .contains_key("module_not_derived")
    };
    let lrack = "$paramod\\lrack\\Q=s32'00000000000000000000000000000001";
    for (name, design) in [("Yosys", &y), ("native", &n)] {
        assert!(
            !has(design, lrack, "p"),
            "{name}: derived from the plain panel"
        );
        assert!(has(design, "crack", "p"), "{name}");
        assert!(has(design, "row", "lr"), "{name}");
        assert!(has(design, "row", "cr"), "{name}");
    }
    let (a, b) = (canonical(&y), canonical(&n));
    assert!(a == b, "designs differ: {}", describe_difference(&a, &b));
    // The earlier reference: the plain module is not yet made when the derived one is met.
    let source = std::fs::read_to_string(dir.path().join("design.v")).unwrap();
    std::fs::write(
        dir.path().join("design.v"),
        source.replace(
            "  lrack #(.Q(1)) lr(.x(b));\n  crack cr(.x(a));",
            "  crack cr(.x(a));\n  lrack #(.Q(1)) lr(.x(b));",
        ),
    )
    .unwrap();
    let project = Project::load(dir.path().join("design.v")).unwrap();
    let (y, _) = crate::corpus_checks::elaborate_yosys(
        &project,
        &crate::corpus_checks::first_choices(&project),
    );
    let n = crate::corpus_checks::native_frontend::elaborate_native(&project)
        .unwrap()
        .expect("inside the native subset");
    let (a, b) = (canonical(&y.unwrap()), canonical(&n));
    assert!(a == b, "designs differ: {}", describe_difference(&a, &b));
}

/// The reduced 2GW at the given dimensions, read natively: its modules and net classes.
fn reduced_nets(
    halls: u64,
    floors: u64,
    spine_halls: u64,
    rows: u64,
    racks: u64,
    spine_faces: u64,
) -> (
    NetClasses,
    BTreeMap<String, fabric_verilog::elaborate::Module>,
) {
    let source = crate::corpus_checks::root().join("tests/fixtures/verilog/hyperscale-2gw");
    let dir = tempfile::tempdir().unwrap();
    for name in ["design.v", "components.v"] {
        std::fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    std::fs::write(
        dir.path().join("design.json"),
        format!(
            r#"{{"format":"computwin.design.v1","top":"design","sources":["design.v","components.v"],
        "parameters":{{"HALLS":{halls},"FLOORS":{floors},"SPINE_HALLS":{spine_halls},"ROWS_PER_HALL":{rows},"RACKS_PER_ROW":{racks},"SPINE_FACES":{spine_faces}}}}}"#
        ),
    )
    .unwrap();
    let project = Project::load(dir.path().join("design.v")).unwrap();
    let n = crate::corpus_checks::native_frontend::elaborate_native(&project)
        .unwrap()
        .expect("the reduced 2GW is inside the native subset");
    (NetClasses::build(&n.top, &n.modules).unwrap(), n.modules)
}

/// RT-ARCH-814 step 4b.3d (net classes over ranges), re-derived for the striped row (step 4b.3i):
/// the bundles of the structure types of the reduced 2GW equal their formulas. With D = 9 RACKS / 2
/// faces of a leaf each way, HP = ROWS / 2 row pairs of a hall, TR = 2 D trunks per row pair and
/// plane, PAIRS = HALLS HP row pairs of a plane, PL = 8 planes per row-end rack (4 above 48 up
/// faces), CH the classes of a spine hall (TR / N, one more for the first TR mod N), a trunk end
/// being one 4-lane face, so 4 bits, and 32 planes:
///
/// | type | atoms | bundles | bits |
/// |---|---|---|---|
/// | datacenter | 1 (every trunk of every hall, the joins being runs) | 1 | 32 PAIRS TR 4 |
/// | floor | 1 | 1 | HALLS_PER_FLOOR 32 HP TR 4 |
/// | spine hall | 1 | 1 | 32 CH PAIRS 4 |
/// | hall | 2 (its trunks, and the leaf ports the rows' uplinks alias) | 2 | 32 HP TR 4 + ROWS 32 D 4 |
/// | row | 2 (its uplinks, and the trunk ends of its racks) | 2 | 32 D 4 + 8 RACKS 72 |
/// | row-end rack | 2 (its leaf side and its far side) | 2 | 2 PL D 4 + 8 PL D |
/// | spine rack | 2 | 2 | SPINES (4 F + 4 F + 8 PORTS): per spine its frame front (aliasing the trunk), frame back and spine ports |
///
/// A floor and the datacenter join whole runs of a hall's trunks to the spine halls' inputs, so a
/// vector of millions of bits is one atom; what stays per bit is in the leaves of the tree, bounded
/// per term. Every one of these also satisfies the law.
#[test]
fn net_class_bundles_of_the_reduced_2gw_equal_their_formulas() {
    // (halls, floors, spine halls, rows, racks, spine faces)
    for (halls, floors, spine_halls, rows, racks, spine_faces) in [
        (2u64, 2u64, 2u64, 2u64, 2u64, 128u64),
        (4, 2, 2, 2, 2, 128),
        (2, 2, 2, 4, 2, 128),
        (2, 2, 2, 2, 4, 128),
        (4, 4, 4, 2, 2, 128),
        (2, 1, 1, 2, 2, 128),
        (1, 1, 1, 2, 2, 128),
        (8, 2, 2, 2, 2, 4),
    ] {
        let (nets, modules) = reduced_nets(halls, floors, spine_halls, rows, racks, spine_faces);
        let at = format!("{halls}x{floors}x{spine_halls}x{rows}x{racks}x{spine_faces}");
        let d = 9 * racks / 2;
        let hp = rows / 2;
        let tr = 2 * d;
        let pairs = halls * hp;
        let pl = if d <= 48 { 8 } else { 4 };
        let ch = |h: u64| tr / spine_halls + u64::from(h < tr % spine_halls);
        let cell = spine_faces / 2;
        let faces = if pairs > 2 * cell { 2 * cell } else { pairs };
        let frame = [2u64, 4, 8, 16, 32, 64, 128]
            .into_iter()
            .find(|f| *f >= faces)
            .unwrap();
        let ports = faces.div_ceil(2);
        let spr = 48 / (2 + frame.div_ceil(24));
        // The bits of every type whose name contains `needle`, sorted, against the expectation.
        let expect = |needle: &str, atoms: usize, bundles: u32, bits: Vec<u64>| {
            let mut found: Vec<u64> = Vec::new();
            for (name, t) in nets.types.iter().filter(|(name, _)| name.contains(needle)) {
                assert_eq!(
                    (t.atoms.len(), t.classes),
                    (atoms, bundles),
                    "{name} at {at}"
                );
                found.push(t.bits());
            }
            found.sort();
            let mut want = bits;
            want.sort();
            assert_eq!(found, want, "{needle} at {at}");
        };
        expect("hs_datacenter", 1, 1, vec![32 * pairs * tr * 4]);
        expect(
            "hs_floor",
            1,
            1,
            if floors > 1 {
                vec![halls / floors * 32 * hp * tr * 4]
            } else {
                vec![]
            },
        );
        // One type per distinct class count.
        let classes: std::collections::BTreeSet<u64> = (0..spine_halls).map(ch).collect();
        expect(
            "hs_spine_hall",
            1,
            1,
            classes.iter().map(|ch| 32 * ch * pairs * 4).collect(),
        );
        expect(
            "\\hs_hall",
            2,
            2,
            vec![32 * hp * tr * 4 + rows * 32 * d * 4],
        );
        expect("\\hs_row\\", 2, 2, vec![32 * d * 4 + 8 * racks * 72]);
        expect("hs_eor_rack", 2, 2, vec![2 * pl * d * 4 + 8 * pl * d]);
        // One spine rack type per distinct spine count of a rack: full racks, and the remainder of
        // each spine hall.
        let m = if pairs > 2 * cell {
            pairs / cell / 2
        } else {
            1
        };
        let per_rack: std::collections::BTreeSet<u64> = classes
            .iter()
            .flat_map(|ch| {
                let spines = 32 * ch * m;
                (0..spines.div_ceil(spr)).map(move |x| (spines - spr * x).min(spr))
            })
            .collect();
        expect(
            "hs_spine_rack",
            2,
            2,
            per_rack
                .iter()
                .map(|s| s * (8 * frame + 8 * ports))
                .collect(),
        );
        let summary = nets.summary();
        // the whole design in a handful of bundles, against the per-bit classes it stands for
        assert!(summary.bundles * 100 < summary.net_classes, "{summary:?}");
        // and the law on the whole design
        assert_eq!(
            nets.expand(),
            NetClasses::build_per_bit("design", &modules).unwrap(),
            "{at}"
        );
    }
}

// ---- the default front end (RT-ARCH-814 decision 10) ---------------------------------------------

mod default_front_end {
    use super::*;
    use crate::corpus_checks::first_choices;
    use fabric_verilog::elaborate::{Elaborator, NATIVE_TOOL_VERSION, YOSYS_VERSION};
    use std::time::Duration;

    fn load(design: &str) -> Project {
        Project::load(crate::corpus_checks::root().join(design)).unwrap()
    }

    /// `COMPUTWIN_FRONTEND` is read once, at construction; this process never sets it.
    #[test]
    fn the_default_is_native() {
        assert_eq!(Frontend::from_env(), Frontend::Native);
        assert_eq!(Elaborator::default().frontend, Frontend::Native);
        let project = load("examples/designs/minimal-leaf-spine/design.v");
        let (design, report) = Elaborator::default()
            .elaborate_reporting(&project, &BTreeMap::new())
            .unwrap();
        assert_eq!(report.used, Frontend::Native);
        assert_eq!(report.fallback, None);
        assert_eq!(design.evidence.tool_version, NATIVE_TOOL_VERSION);
    }

    #[test]
    fn a_design_outside_the_subset_reports_yosys_and_the_reason() {
        let project = load("examples/designs/riscv-hall/design.v");
        let mut elaborator = Elaborator::default();
        elaborator.limits.timeout = Duration::from_secs(900);
        let (design, report) = elaborator
            .elaborate_reporting(&project, &first_choices(&project))
            .unwrap();
        assert_eq!(report.used, Frontend::Yosys);
        let reason = report.fallback.expect("a fallback names its reason");
        assert!(reason.contains("is named like a visible wire"), "{reason}");
        assert!(
            reason.starts_with("module "),
            "the module is named: {reason}"
        );
        // The recorded elaborator is the one that produced the result.
        assert!(
            design.evidence.tool_version.starts_with(YOSYS_VERSION),
            "{}",
            design.evidence.tool_version
        );
    }

    #[test]
    fn forcing_yosys_records_yosys_without_a_fallback_reason() {
        let project = load("examples/designs/minimal-leaf-spine/design.v");
        let mut elaborator = Elaborator::default();
        elaborator.frontend = Frontend::Yosys;
        let (design, report) = elaborator
            .elaborate_reporting(&project, &BTreeMap::new())
            .unwrap();
        assert_eq!(report.used, Frontend::Yosys);
        assert_eq!(report.fallback, None);
        assert!(design.evidence.tool_version.starts_with(YOSYS_VERSION));
    }
}

// ---- negative cases: the error semantics, same text at the same place ----------------------------

mod negative {
    use super::*;

    const LEAF: &str = r#"
(* blackbox, rt_spec = "x.leaf" *)
module rt_leaf(inout wire p); endmodule
"#;

    fn project(files: &[(&str, &str)]) -> (tempfile::TempDir, Project) {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            std::fs::write(dir.path().join(name), text).unwrap();
        }
        std::fs::write(
            dir.path().join("design.json"),
            r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"]}"#,
        )
        .unwrap();
        let project = Project::load(dir.path().join("design.v")).unwrap();
        (dir, project)
    }

    fn both(source: &str) -> Result<Compared, String> {
        let (_dir, project) = project(&[("design.v", &format!("{LEAF}{source}"))]);
        compare_project(&project)
    }

    fn expect_equal_failure(source: &str, needle: &str) {
        match both(source) {
            Ok(Compared::Fallback(reason)) => {
                assert!(reason.starts_with("both fail"), "{reason}");
                assert!(reason.contains(needle), "{reason}");
            }
            other => panic!("expected both to fail with `{needle}`: {other:?}"),
        }
    }

    /// The reader itself, not the fallback, produces these errors.
    fn native_error(source: &str) -> String {
        let (_dir, project) = project(&[("design.v", &format!("{LEAF}{source}"))]);
        let result = elaborator(&project, Frontend::Native)
            .elaborate_native_only(&project, &BTreeMap::new());
        match result {
            Err(e) => error_key(&e),
            Ok(Ok(_)) => "elaborated".into(),
            Ok(Err(reason)) => format!("fallback: {reason}"),
        }
    }

    #[test]
    fn a_dead_error_branch_reports_nothing() {
        let source = r#"
module design #(parameter N = 1);
    wire w;
    if (N > 5) begin : too_big
        rt_error_n_too_big fail();
    end else begin : fine
        rt_leaf l(.p(w));
    end
endmodule
"#;
        match both(source) {
            Ok(Compared::Equal { instances, .. }) => assert_eq!(instances, 1),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_live_error_branch_is_the_missing_module_error_at_the_same_place() {
        let source = r#"
module design #(parameter N = 9);
    wire w;
    if (N > 5) begin : too_big
        rt_error_n_too_big fail();
    end else begin : fine
        rt_leaf l(.p(w));
    end
endmodule
"#;
        expect_equal_failure(source, "rt_error_n_too_big");
        let text = native_error(source);
        assert!(text.contains("is not part of the design"), "{text}");
        assert!(text.contains("too_big.fail"), "{text}");
        // under a derived parent, in a child module
        let nested = r#"
module sub #(parameter K = 0);
    if (K == 3) begin : bad rt_error_k_is_three oops(); end
endmodule
module design;
    sub #(.K(3)) s();
endmodule
"#;
        expect_equal_failure(nested, "rt_error_k_is_three");
    }

    #[test]
    fn a_missing_plain_module_names_its_source_line() {
        let source = "module design;\n    wire w;\n    rt_nowhere n(.p(w));\nendmodule\n";
        expect_equal_failure(source, "rt_nowhere");
        let text = native_error(source);
        assert!(text.contains("design.v:"), "{text}");
    }

    #[test]
    fn an_unknown_rt_attribute_is_rejected_at_its_value() {
        let source = "(* rt_bogus = \"x\" *)\nmodule design; endmodule\n";
        expect_equal_failure(
            source,
            "unknown physical attribute rt_bogus in source module design",
        );
        let valueless = "(* rt_other *)\nmodule design; endmodule\n";
        expect_equal_failure(valueless, "unknown physical attribute rt_other");
    }

    #[test]
    fn behavioural_nodes_are_rejected_outside_a_blackbox() {
        let source = r#"
module design(inout wire a);
    always @(a) begin end
endmodule
"#;
        expect_equal_failure(source, "unsupported behavioral construct AST_ALWAYS");
        assert!(
            native_error(source).contains("unsupported behavioral construct AST_ALWAYS at "),
            "{}",
            native_error(source)
        );
        // inside a blackbox it is skipped, not an error
        let boxed = r#"
(* blackbox, rt_spec = "x.core" *)
module rt_core(inout wire a);
    always @(a) begin end
endmodule
module design; wire w; rt_core c(.a(w)); endmodule
"#;
        assert!(
            matches!(both(boxed), Ok(Compared::Equal { .. })),
            "{:?}",
            both(boxed)
        );
        let initial = "module design; initial begin end endmodule\n";
        expect_equal_failure(initial, "unsupported behavioral construct AST_INITIAL");
    }

    #[test]
    fn assign_delays_and_timing_specifications_are_rejected() {
        let delay = "module design; wire a, b; assign #1 a = b; endmodule\n";
        expect_equal_failure(delay, "unsupported continuous-assignment delay at");
        let specify = "module design(inout wire a, inout wire b);\n specify (a => b) = 1; endspecify\nendmodule\n";
        expect_equal_failure(specify, "unsupported timing specification at");
    }

    #[test]
    fn rt_spec_must_resolve_to_a_specification_identifier() {
        // An empty string is written by Yosys as one space, so it is not an error there either.
        let empty = r#"
(* blackbox, rt_spec = "" *)
module rt_bare(inout wire p); endmodule
module design; wire w; rt_bare b(.p(w)); endmodule
"#;
        assert!(
            matches!(both(empty), Ok(Compared::Equal { .. })),
            "{:?}",
            both(empty)
        );
        // Yosys settles a module's cells last first. A parameterised reference met after the
        // plain module exists keeps its overrides on the cell and takes the plain module's
        // specification, which the reader does not reproduce: it hands that design to Yosys.
        let hazard = r#"
(* blackbox, rt_spec = K == 0 ? "x.zero" : "x.other" *)
module rt_by #(parameter K = 0)(inout wire p);
endmodule
module design; wire w; rt_by #(.K(1)) a(.p(w)); rt_by b(.p(w)); endmodule
"#;
        match both(hazard) {
            Ok(Compared::Fallback(reason)) => {
                assert!(reason.contains("after its plain module exists"), "{reason}")
            }
            other => panic!("{other:?}"),
        }
        // In the other textual order the parameterised cell settles first and both agree.
        let benign = hazard.replace(
            "rt_by #(.K(1)) a(.p(w)); rt_by b(.p(w));",
            "rt_by b(.p(w)); rt_by #(.K(1)) a(.p(w));",
        );
        assert!(
            matches!(both(&benign), Ok(Compared::Equal { .. })),
            "{:?}",
            both(&benign)
        );
        let missing = r#"
(* blackbox *)
module rt_bare(inout wire p); endmodule
module design; wire w; rt_bare b(.p(w)); endmodule
"#;
        expect_equal_failure(missing, "unregistered blackbox rt_bare");
        let unresolved = r#"
(* blackbox, rt_spec = NOWHERE *)
module rt_bare(inout wire p); endmodule
module design; wire w; rt_bare b(.p(w)); endmodule
"#;
        expect_equal_failure(unresolved, "NOWHERE");
    }

    #[test]
    fn duplicate_native_cell_identities_are_refused_without_yosys() {
        for source in [
            "module child; endmodule
module design; child Lab(); child Lab(); endmodule
",
            "module design; wire a, b; rt_leaf Lab(.p(a)); rt_leaf Lab(.p(b)); endmodule
",
        ] {
            expect_equal_failure(source, "Yosys elaborate failed");
            let (_dir, project) = project(&[("design.v", &format!("{LEAF}{source}"))]);
            let mut frontend = elaborator(&project, Frontend::Native);
            frontend.executable = "/disabled/no-fallback-yosys".into();
            let error = frontend
                .elaborate_reporting(&project, &BTreeMap::new())
                .unwrap_err();
            let message = format!("{error:#}");
            assert!(
                message.contains(
                    "Cannot add cell `\\Lab' because a cell with the same name was already created"
                ),
                "{message}"
            );
            assert_eq!(message.matches("design.v:").count(), 2, "{message}");
        }

        let source = r#"
module design;
    wire a, b, c;
    rt_leaf Lab(.p(a));
    rt_leaf Peer(.p(a));
    if (1) begin : first rt_leaf Lab(.p(b)); end
    if (1) begin : second rt_leaf Lab(.p(c)); end
endmodule
"#;
        match both(source) {
            Ok(Compared::Equal { instances, .. }) => assert_eq!(instances, 4),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_duplicate_module_is_rejected_at_both_declarations() {
        let source =
            "module design; endmodule\nmodule helper; endmodule\nmodule helper; endmodule\n";
        expect_equal_failure(source, "Re-definition of module `$abstract\\helper'!");
        assert!(
            native_error(source).contains("design.v:"),
            "{}",
            native_error(source)
        );
    }

    /// Yosys replaces an existing blackbox module, so its AST dump (not its parser) finds the
    /// second declaration; the reader words it the same way.
    #[test]
    fn a_duplicate_blackbox_is_the_declaration_error_at_both_places() {
        let source = format!("{LEAF}module design; endmodule\n");
        expect_equal_failure(&source, "duplicate module declaration rt_leaf");
        let text = native_error(&source);
        assert!(
            text.contains("duplicate module declaration rt_leaf at "),
            "{text}"
        );
        assert!(text.contains("(first declared at "), "{text}");
    }

    #[test]
    fn a_construct_outside_the_subset_takes_the_yosys_path() {
        let source = "module design;\n    wire w;\n    rt_leaf l(w);\nendmodule\n";
        match both(source) {
            Ok(Compared::Fallback(reason)) => {
                assert!(reason.contains("positional port connection"), "{reason}")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn generate_scopes_restore_shadowed_names_after_each_iteration() {
        let source = r#"
module design;
    wire [3:0] bus;
    localparam [128:0] MASK = 129'h100000000000000000000000000000001;
    genvar i;
    for (i=0; i<2; i=i+1) begin : rows
        localparam CH = i + MASK[128];
        if (1) begin : nested
            wire CH;
            assign CH = bus[i];
            rt_leaf nested_leaf(.p(CH));
        end
        rt_leaf sibling_leaf(.p(bus[CH]));
    end
endmodule
"#;
        match both(source) {
            Ok(Compared::Equal { .. }) => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn constant_function_reads_module_parameter_inside_shadowing_generate_scope() {
        let source = r#"
module design #(parameter BASE = 2);
    wire [2:0] bus;
    function integer pin;
        input integer offset;
        begin pin = BASE + offset; end
    endfunction
    genvar i;
    for (i=0; i<2; i=i+1) begin : rows
        localparam BASE = i;
        rt_leaf from_function(.p(bus[pin(0)]));
        rt_leaf from_scope(.p(bus[BASE]));
    end
endmodule
"#;
        match both(source) {
            Ok(Compared::Equal { .. }) => {}
            other => panic!("{other:?}"),
        }
    }

    /// Parameter-dependent connectivity, unnamed generate numbering, constant functions and
    /// string parameters: a small design that exercises what the corpus relies on.
    #[test]
    fn generate_numbering_functions_and_derived_names_match() {
        let source = r#"
module mid #(parameter N = 2, parameter signed [63:0] S = -5, parameter T = "abc")(inout wire [N*2-1:0] a, inout wire b);
    localparam K = N * 2 + 1;
    localparam [7:0] KK = 8'd5 + N;
    function integer rank;
        input integer x, y;
        integer i;
        begin
            rank = 0;
            for (i = 0; i < x; i = i + 1) if (i % 3 != y) rank = rank + i;
        end
    endfunction
    wire [K-1:0] w1;
    wire [3:0] x;
    genvar i, j;
    rt_leaf l0(.p(b));
    if (N == 1) rt_leaf a1(.p(b));
    else if (N == 2) rt_leaf a2(.p(b));
    else rt_leaf a3(.p(b));
    for (i = 0; i < 2; i = i + 1) begin
        rt_leaf l4(.p(x[i]));
    end
    for (i = 0; i < 2; i = i + 1) begin : lp
        for (j = 0; j < 2; j = j + 1) begin
            rt_leaf l5(.p(x[i * 2 + j]));
        end
    end
    case (N)
        2: begin : c2 rt_leaf l6(.p(x[rank(5, 1) % 4])); end
        default: rt_leaf l7(.p(x[1]));
    endcase
    if (N == 2) begin
        wire spare;
        rt_leaf f1(.p(spare));
    end
    assign x[3] = b;
    assign w1[3:0] = a[3:0];
endmodule
module design;
    wire [3:0] q;
    wire z;
    mid #(.N(2), .T("zzz"), .S(7)) m1(.a(q), .b(z));
    mid #(.N(2)) m2(.a(q), .b(z));
    mid #(.S(64'd5)) m3(.a(q), .b(z));
endmodule
"#;
        match both(source) {
            Ok(Compared::Equal { types, .. }) => assert_eq!(types, 5),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn ascending_wire_indexed_part_selects_match_yosys() {
        let source = r#"
module design(
    input wire [0:3] w,
    input wire [4:7] w2,
    output wire [1:0] a,
    output wire [1:0] b,
    output wire [1:0] c,
    output wire [1:0] d,
    output wire [1:0] e
);
    assign a = w[0 +: 2];
    assign b = w[1 +: 2];
    assign c = w[2 +: 2];
    assign d = w2[4 +: 2];
    assign e = w2[5 +: 2];
endmodule
"#;
        match both(source) {
            Ok(Compared::Equal { .. }) => {}
            other => panic!("{other:?}"),
        }

        for bad in [
            "module design(input wire [0:3] w, output wire o); assign o = w[0 +: 0]; endmodule\n",
            "module design(input wire [0:3] w, output wire o); assign o = w[0 +: -1]; endmodule\n",
        ] {
            match both(bad) {
                Ok(Compared::Fallback(reason)) => {
                    assert!(reason.contains("non-positive"), "{reason}");
                }
                other => panic!("expected fallback for `{bad}`: {other:?}"),
            }
        }
    }

    #[test]
    fn typed_vector_ranges_match_yosys() {
        let source = r#"
module design #(parameter [7:4] PP = 4'b1010, parameter [0:3] PA = 4'b1100);
    localparam [7:4] LP = 4'b1010;
    localparam [0:3] LA = 4'b1100;
    localparam UNTYPED_FROM_LP = LP;
    localparam A0 = LP[7];
    localparam A1 = LP[4];
    localparam [1:0] A2 = LP[6:5];
    localparam [1:0] A3 = LP[5 +: 2];
    localparam B0 = LA[0];
    localparam B1 = LA[3];
    localparam [1:0] B2 = LA[0:1];
    localparam [1:0] B3 = LA[1 +: 2];
    localparam C0 = PP[7];
    localparam C1 = PA[0];
    localparam D0 = UNTYPED_FROM_LP[3];

    function [7:4] fn_desc;
        input [7:4] x;
        reg [0:3] tmp;
        begin
            tmp = x;
            fn_desc = 0;
            fn_desc[7] = tmp[0];
            fn_desc[4] = tmp[3];
            fn_desc[6:5] = x[5 +: 2];
        end
    endfunction

    function [0:3] fn_asc;
        input [0:3] x;
        begin
            fn_asc = 0;
            fn_asc[0:1] = {x[0], x[1]};
            fn_asc[2 +: 2] = {x[2], x[3]};
        end
    endfunction

    localparam [7:4] R_DESC = fn_desc(4'b1010);
    localparam [0:3] R_ASC = fn_asc(4'b1100);
    localparam R_DESC_BIT = R_DESC[7];
    localparam R_ASC_BIT = R_ASC[0];
endmodule
"#;
        match both(source) {
            Ok(Compared::Equal { .. }) => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn non_positive_indexed_part_select_width_in_constant_eval_falls_back() {
        for source in [
            "module design; localparam [3:0] P = 4'b1010; localparam X = P[0 +: 0]; endmodule\n",
            "module design; localparam [3:0] P = 4'b1010; localparam X = P[0 +: -1]; endmodule\n",
        ] {
            match both(source) {
                Ok(Compared::Fallback(reason)) => {
                    assert!(reason.contains("non-positive"), "{reason}");
                }
                other => panic!("expected fallback: {other:?}"),
            }
        }
    }

    #[test]
    fn unsigned_128_bit_with_msb_set_matches_yosys() {
        let source = r#"
module design;
    localparam [127:0] BIG = 128'h80000000000000000000000000000000;
    localparam EQ = (BIG == 128'h80000000000000000000000000000000);
    localparam LT = (BIG < 128'hffffffffffffffffffffffffffffffff);
endmodule
"#;
        match both(source) {
            Ok(Compared::Equal { .. }) => {}
            other => panic!("{other:?}"),
        }

        // Shifting by +2^127 (which does not fit in i128) must not silently wrap to -2^127.
        let shift_by_2_127 = r#"
module design;
    localparam [127:0] SH = 128'h80000000000000000000000000000000;
    localparam [128:0] SHW = 129'h080000000000000000000000000000000;
    localparam A = 1 << SH;
    localparam B = 1 << SHW;
endmodule
"#;
        match both(shift_by_2_127) {
            Ok(Compared::Fallback(reason)) => {
                assert!(reason.contains("wide value used as an integer"), "{reason}");
            }
            other => panic!("expected fallback: {other:?}"),
        }
    }
}

/// Front-end time for one design, natively, up to the block tree and net classes (no expansion):
/// `NATIVE_BENCH_PROJECT=<design.v> NATIVE_BENCH_PARAMS=HALLS=1,ROWS_PER_HALL=4` (the parameters
/// are optional). Prints seconds per stage and the resident size; without the variable the test
/// does nothing. Run under `/usr/bin/time -l` (macOS) or `-v` (Linux) for the peak.
#[test]
fn native_front_end_bench() {
    use fabric_verilog::native::{elaborate, Input, Outcome};
    let Ok(path) = std::env::var("NATIVE_BENCH_PROJECT") else {
        return;
    };
    let project = Project::load(PathBuf::from(&path)).unwrap();
    let mut parameters = project.manifest.parameters.clone();
    for kv in std::env::var("NATIVE_BENCH_PARAMS")
        .unwrap_or_default()
        .split(',')
        .filter(|kv| !kv.is_empty())
    {
        let (k, v) = kv.split_once('=').unwrap();
        parameters.insert(k.to_owned(), ParameterValue::Integer(v.parse().unwrap()));
    }
    let sources = fabric_verilog::elaborate::ordered_sources(&project).unwrap();
    let total = std::time::Instant::now();
    let Outcome::Done(mut native) = elaborate(&Input {
        project: &project,
        parameters: &parameters,
        sources: &sources,
        include_dirs: project
            .include_roots
            .iter()
            .map(|r| (r.clone(), r.clone()))
            .collect(),
        max_depth: 256,
        omit_index_copies: false,
    }) else {
        panic!("the design is outside the native subset");
    };
    let front = total.elapsed().as_secs_f64();
    let limits = fabric_verilog::elaborate::Limits::default();
    let tail = std::time::Instant::now();
    // The widest vectors and their runs, as the reader returns them and after canonical
    // numbering (RT-ARCH-814 step 4b.3d).
    let widest = |modules: &BTreeMap<String, fabric_verilog::elaborate::Module>| {
        let mut all: Vec<(usize, usize, String)> = modules
            .iter()
            .flat_map(|(m, module)| {
                let ports = module.ports.iter().map(move |(p, port)| {
                    (
                        port.bits.len(),
                        port.bits.runs().len(),
                        format!("{m} port {p}"),
                    )
                });
                let nets = module.netnames.iter().map(move |(p, net)| {
                    (
                        net.bits.len(),
                        net.bits.runs().len(),
                        format!("{m} net {p}"),
                    )
                });
                ports.chain(nets)
            })
            .collect();
        all.sort_by(|a, b| b.cmp(a));
        all.truncate(12);
        all
    };
    for (bits, runs, name) in widest(&native.modules) {
        eprintln!("native_bench_runs raw {name} bits={bits} runs={runs}");
    }
    {
        let (mut nets, mut net_runs, mut cells, mut conn_runs, mut conn_bits) = (0, 0, 0, 0, 0);
        for module in native.modules.values() {
            nets += module.netnames.len();
            net_runs += module
                .netnames
                .values()
                .map(|n| n.bits.runs().len())
                .sum::<usize>();
            cells += module.cells.len();
            for cell in module.cells.values() {
                conn_runs += cell
                    .connections
                    .values()
                    .map(|b| b.runs().len())
                    .sum::<usize>();
                conn_bits += cell.connections.values().map(|b| b.len()).sum::<usize>();
            }
        }
        let unions: usize = native.provenance.values().map(|p| p.unions.len()).sum();
        eprintln!(
            "native_bench_counts netnames={nets} net_runs={net_runs} cells={cells} conn_runs={conn_runs} conn_bits={conn_bits} alias_unions={unions} rss_mb={}",
            rss_mb()
        );
    }
    canonical_bits(&mut native.modules);
    for (bits, runs, name) in widest(&native.modules) {
        eprintln!("native_bench_runs canonical {name} bits={bits} runs={runs}");
    }
    fabric_verilog::elaborate::decode_parameters(&mut native.modules).unwrap();
    fabric_verilog::elaborate::validate_modules(&native.modules).unwrap();
    let tree = BlockTree::build(
        &project.manifest.top,
        &native.modules,
        &native.declarations,
        limits.max_unique_work,
        limits.max_depth,
    )
    .unwrap();
    let tree_secs = tail.elapsed().as_secs_f64();
    let nets_started = std::time::Instant::now();
    let nets = NetClasses::build(&project.manifest.top, &native.modules).unwrap();
    let summary = tree.summary();
    eprintln!(
        "native_front_end_bench parse={:.3}s elaborate={:.3}s front_end={front:.3}s block_tree={tree_secs:.3}s nets={:.3}s module_types={} types_with_cells={} unique_work={} flat_instances={} terms={} flat_nets={} rss_mb={}",
        native.parse_secs,
        native.elaborate_secs,
        nets_started.elapsed().as_secs_f64(),
        summary.module_types,
        summary.types_with_cells,
        summary.unique_work,
        summary.flat_instances,
        native.terms.len(),
        nets.summary().flat_nets,
        rss_mb(),
    );
}

/// Peak resident size where the kernel reports it (Linux `VmHWM`), else the current size.
fn rss_mb() -> u64 {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(kb) = status
            .lines()
            .find_map(|l| l.strip_prefix("VmHWM:"))
            .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
        {
            return kb / 1024;
        }
    }
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok();
    out.and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map_or(0, |kb| kb / 1024)
}
