use fabric_verilog::project::Project;
use std::{fs, process::Command};

/// Write a test executable and wait until this process can actually run it.
///
/// Test threads fork concurrently. A child forked while another thread still
/// holds the freshly written script open for writing inherits that descriptor
/// until it execs, and spawning the script meanwhile fails with `ETXTBSY`
/// ("Text file busy"). Probing the script until a spawn succeeds leaves the
/// code under test to exercise its own path without that scheduler race.
#[cfg(unix)]
fn write_executable(path: &std::path::Path, contents: String) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, contents).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        match Command::new(path).arg("-V").output() {
            Ok(_) => return,
            Err(error) if error.raw_os_error() == Some(libc::ETXTBSY) => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "test executable {} stayed busy: {error}",
                    path.display()
                );
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Err(error) => panic!("probe test executable {}: {error}", path.display()),
        }
    }
}

fn yosys() -> String {
    std::env::var("COMPUTWIN_YOSYS").unwrap_or_else(|_| "yosys".to_owned())
}

#[test]
fn production_project_accepts_a_real_elaborator_validated_design() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("design.v"), "module design; endmodule\n").unwrap();
    fs::write(
        dir.path().join("design.json"),
        r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"]}"#,
    )
    .unwrap();
    let output = Command::new(yosys())
        .current_dir(dir.path())
        .args([
            "-Q",
            "-T",
            "-p",
            "read_verilog -defer design.v; hierarchy -check -top design; write_json control.json",
        ])
        .output()
        .expect("installed pinned Yosys is required");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Project::load(dir.path().join("design.v"))
        .expect("valid production authoring project must load");
}

fn project(source: &str, extra: serde_json::Value) -> tempfile::TempDir {
    project_in(tempfile::tempdir().unwrap(), source, extra)
}
fn project_in(dir: tempfile::TempDir, source: &str, extra: serde_json::Value) -> tempfile::TempDir {
    fs::write(dir.path().join("design.v"), source).unwrap();
    let mut manifest =
        serde_json::json!({"format":"computwin.design.v1","top":"design","sources":["design.v"]});
    for (name, value) in extra.as_object().unwrap() {
        manifest[name] = value.clone();
    }
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    dir
}
fn elaborate(
    dir: &tempfile::TempDir,
) -> anyhow::Result<fabric_verilog::elaborate::ElaboratedDesign> {
    fabric_verilog::elaborate::Elaborator::new(yosys()).elaborate(
        &Project::load(dir.path().join("design.v"))?,
        &Default::default(),
    )
}
const CHIP: &str = "(* blackbox, rt_spec=\"chip.v1\" *) module chip(inout wire p); endmodule\n";

#[test]
fn rt314_rejects_part_identity_on_internal_nets_and_ports() {
    for spec in ["chip.v1", "nonexistent.part.v1"] {
        for port in [false, true] {
            let declaration = if port {
                format!("module design((* rt_spec=\"{spec}\" *) inout wire attachment);")
            } else {
                format!("module design; (* rt_spec=\"{spec}\" *) wire attachment;")
            };
            let dir = project(
                &format!("{CHIP}\n{declaration}\nchip c(.p(attachment)); endmodule"),
                serde_json::json!({}),
            );
            let error = match elaborate(&dir) {
                Ok(_) => panic!("accepted net-level rt_spec={spec}, port={port}"),
                Err(error) => format!("{error:#}"),
            };
            assert!(error.contains("rt_spec is a module attribute"), "{error}");
            assert!(error.contains("attachment"), "{error}");
            assert!(error.contains("design.v:"), "{error}");
        }
    }
}

#[test]
fn rt314_preserves_module_part_identity_and_nonphysical_net_attributes() {
    let dir = project(
        &format!("{CHIP}\nmodule design((* keep=1 *) inout wire attachment);\n(* keep=1 *) wire internal_attachment;\nchip c(.p(attachment)); chip d(.p(internal_attachment)); endmodule"),
        serde_json::json!({}),
    );
    let design = elaborate(&dir).unwrap();
    assert_eq!(design.instances.len(), 2);
    assert!(design
        .instances
        .iter()
        .all(|instance| instance.specification.as_deref() == Some("chip.v1")));
}

#[test]
fn real_elaboration_preserves_passive_hierarchy_generate_and_unused_registry() {
    let source = format!(
        "{CHIP}
module unused #(parameter N=0); if (N==0) begin: invalid missing_definition fail(); end endmodule
module bank #(parameter N=0)(inout wire [N-1:0] p);
 if (N==0) begin: invalid missing_definition fail(); end
 genvar i; for(i=0;i<N;i=i+1) begin: hosts chip c(.p(p[i])); end
 chip \\foo.bar[1] (.p());
endmodule
module design #(parameter N=0); wire [N-1:0] p;
 bank #(.N(N)) left(.p(p)); bank #(.N(N)) right(.p(p)); endmodule"
    );
    let dir = project(&source, serde_json::json!({"parameters":{"N":2}}));
    let first = elaborate(&dir).unwrap();
    let second = elaborate(&dir).unwrap();
    assert_eq!(first.instances.len(), 8);
    let paths: Vec<_> = first.instances.iter().map(|i| i.path.canonical()).collect();
    assert!(paths.contains(&"left/hosts[0]/c".into()));
    assert!(paths.contains(&"left/foo%2Ebar%5B1%5D".into()));
    assert!(first.declarations.contains_key("unused"));
    assert!(!first
        .instances
        .iter()
        .any(|i| i.original_module == "unused"));
    assert_eq!(
        serde_json::to_value(first).unwrap(),
        serde_json::to_value(second).unwrap()
    );
}

#[test]
fn rejects_unsupported_behavior_metadata_constants_and_duplicates() {
    let cases = [
        ("module design(input a,output reg b); always @* b=a; endmodule".to_owned(),"behavioral"),
        ("module design(input a,output b); assign #5 b=a; endmodule".to_owned(),"delay"),
        ("module design(input a,b,output c); assign c=a&b; endmodule".to_owned(),"logic"),
        (format!("{CHIP} module design; chip c(.p(1'b0)); endmodule"),"constant"),
        ("(* rt_magic=1 *) module design; endmodule".to_owned(),"unknown physical attribute"),
        ("(* blackbox *) module chip(inout p); endmodule module design; wire p;chip c(.p(p));endmodule".to_owned(),"unregistered blackbox"),
        (format!("{CHIP}{CHIP} module design; endmodule"),"duplicate"),
    ];
    for (source, expected) in cases {
        let dir = project(&source, serde_json::json!({}));
        let error = format!("{:#}", elaborate(&dir).unwrap_err());
        assert!(
            error.to_lowercase().contains(expected),
            "expected {expected}, got {error}"
        );
    }
}

/// A blackbox module may be the part's real RTL (RT-ARCH-799): its ports are kept, its body is
/// left to simulation. Behaviour in any module that is not a blackbox is still rejected.
const REAL_RTL: &str = "(* blackbox, rt_spec=\"core.v1\" *)\nmodule core(input clk, output reg q);\n  reg [3:0] n;\n  initial n = 0;\n  always @(posedge clk) begin n <= n + 1; q <= n[0]; end\nendmodule\n";
const USES_CORE: &str = "module design; wire clk, q; core u(.clk(clk), .q(q)); endmodule\n";

#[test]
fn a_blackbox_module_may_carry_the_parts_real_rtl() {
    let dir = project(&format!("{REAL_RTL}{USES_CORE}"), serde_json::json!({}));
    let design = elaborate(&dir).expect("a blackbox module's behaviour is not rejected");
    assert_eq!(design.instances.len(), 1, "the part is one instance");
}

#[test]
fn behaviour_outside_a_blackbox_module_is_still_rejected() {
    // A plain module beside, and after, a blackbox one: the allowance ends with its module.
    let plain =
        "module plain(input clk, output reg q);\n  always @(posedge clk) q <= ~q;\nendmodule\n";
    for (label, source) in [
        ("plain module", format!("{plain}{USES_CORE}")),
        ("plain module after a blackbox", format!("{REAL_RTL}{plain}{USES_CORE}")),
        ("plain module before a blackbox", format!("{plain}{REAL_RTL}{USES_CORE}")),
        (
            "blackbox=0",
            "(* blackbox=0, rt_spec=\"core.v1\" *)\nmodule design(input clk, output reg q); always @(posedge clk) q <= ~q; endmodule\n".to_owned(),
        ),
    ] {
        let dir = project(&source, serde_json::json!({}));
        let error = format!("{:#}", elaborate(&dir).unwrap_err());
        assert!(
            error.contains("unsupported behavioral construct AST_ALWAYS"),
            "{label}: {error}"
        );
    }
}

#[test]
fn hashes_transitive_includes_and_supporting_inputs() {
    let dir = project(
        "`include \"defs.vh\"\nmodule design; wire p; chip c(.p(p)); endmodule",
        serde_json::json!({}),
    );
    fs::write(dir.path().join("defs.vh"), CHIP).unwrap();
    let first = elaborate(&dir).unwrap();
    assert!(first
        .evidence
        .inputs
        .iter()
        .any(|p| p.path.ends_with("defs.vh")));
    fs::write(
        dir.path().join("defs.vh"),
        format!("{CHIP}// changed source\n"),
    )
    .unwrap();
    let second = elaborate(&dir).unwrap();
    assert_ne!(first.evidence.inputs, second.evidence.inputs);
}

#[test]
fn rejects_undeclared_include_root_and_ambiguous_project_fields() {
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("defs.vh"), CHIP).unwrap();
    let dir = project(
        &format!(
            "`include \"{}\"\nmodule design; endmodule",
            outside.path().join("defs.vh").display()
        ),
        serde_json::json!({}),
    );
    assert_undeclared_rejected(
        &elaborate(&dir).unwrap_err(),
        &outside.path().join("defs.vh"),
    );
    let dir = project("module design;endmodule", serde_json::json!({"devices":[]}));
    assert!(Project::load(dir.path().join("design.v")).is_err());
}

/// Native admission rejects undeclared HDL reads using dependency receipts.
/// An unreadable include may instead fail directly in Yosys.
fn assert_undeclared_rejected(error: &anyhow::Error, path: &std::path::Path) {
    // Yosys reports the include exactly as authored, not canonicalized.
    let error = format!("{error:#}");
    assert!(
        error.contains("undeclared source root")
            || (error.contains("Can't open include file")
                && error.contains(&path.display().to_string())),
        "{error}"
    );
}

/// Sources, nested includes, include roots and library roots under host `/tmp`
/// must resolve; native admission must reject undeclared dependencies.
#[test]
fn projects_under_host_tmp_resolve_declared_roots_and_reject_undeclared_reads() {
    let in_tmp = || {
        tempfile::Builder::new()
            .prefix("rt141-")
            .tempdir_in("/tmp")
            .unwrap()
    };
    let dir = project_in(
        in_tmp(),
        "`include \"local.vh\"\n`include \"count.vh\"\nmodule design; wire [`COUNT-1:0] p; genvar i; for(i=0;i<`COUNT;i=i+1) begin: nodes chip c(.p(p[i])); end endmodule",
        serde_json::json!({"include_dirs":["inc"],"library_dirs":["lib"],"defines":{"BUILD_COUNT":"2"}}),
    );
    fs::write(dir.path().join("local.vh"), "`define LOCAL 1\n").unwrap();
    fs::create_dir(dir.path().join("inc")).unwrap();
    fs::create_dir(dir.path().join("lib")).unwrap();
    fs::write(
        dir.path().join("inc/count.vh"),
        "`define COUNT `BUILD_COUNT\n",
    )
    .unwrap();
    fs::write(dir.path().join("lib/chip.v"), CHIP).unwrap();
    let design = elaborate(&dir).unwrap();
    assert_eq!(design.instances.len(), 2);
    for name in [
        "design.v",
        "local.vh",
        "inc/count.vh",
        "lib/chip.v",
        "design.json",
    ] {
        let path = dir.path().join(name).canonicalize().unwrap();
        assert!(
            design
                .evidence
                .inputs
                .iter()
                .any(|input| input.path == path),
            "missing input {name}"
        );
    }

    let outside = in_tmp();
    fs::write(outside.path().join("defs.vh"), CHIP).unwrap();
    let dir = project_in(
        in_tmp(),
        &format!(
            "`include \"{}\"\nmodule design; endmodule",
            outside.path().join("defs.vh").display()
        ),
        serde_json::json!({}),
    );
    assert_undeclared_rejected(
        &elaborate(&dir).unwrap_err(),
        &outside.path().join("defs.vh"),
    );
}

#[test]
fn parameter_domains_require_authored_concrete_choices() {
    use fabric_verilog::{elaborate::Elaborator, project::ParameterValue};
    let dir=project(&format!("{CHIP} module design #(parameter N=1); genvar i; for(i=0;i<N;i=i+1) begin: nodes chip c(); end endmodule"),serde_json::json!({"parameter_domains":{"N":[1,3]}}));
    let p = Project::load(dir.path().join("design.v")).unwrap();
    let e = Elaborator::new(yosys());
    assert!(
        format!("{:#}", e.elaborate(&p, &Default::default()).unwrap_err())
            .contains("concrete choice")
    );
    let choice = std::collections::BTreeMap::from([("N".into(), ParameterValue::Integer(3))]);
    assert_eq!(e.elaborate(&p, &choice).unwrap().instances.len(), 3);
}

/// RT-ARCH-814 step 4b: `elaborate_blocks` is `elaborate` without the instance list. Expanding
/// its design gives the same instances; a design whose identities the types cannot prove distinct
/// is refused there and keeps the flat check's own error in `elaborate`.
#[test]
fn elaborate_blocks_is_elaborate_before_the_instance_list() {
    use fabric_verilog::elaborate::Elaborator;
    let source = format!(
        "{CHIP}module pair; wire w; chip a(.p(w)); chip b(.p(w)); endmodule
module design; genvar i; for(i=0;i<3;i=i+1) begin: pairs pair p(); end endmodule
"
    );
    let dir = project(&source, serde_json::json!({}));
    let p = Project::load(dir.path().join("design.v")).unwrap();
    let e = Elaborator::new(yosys());
    let blocks = e.elaborate_blocks(&p, &Default::default()).unwrap();
    assert_eq!(blocks.tree.flat_instances(), 9);
    let flat = e.elaborate(&p, &Default::default()).unwrap();
    let expanded = blocks.expand(e.limits.max_expansion).unwrap();
    let paths = |instances: &[fabric_verilog::elaborate::Instance]| {
        instances
            .iter()
            .map(|i| (i.path.canonical(), i.module_type.clone(), i.source.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(paths(&expanded.instances), paths(&flat.instances));
    assert_eq!(expanded.top, flat.top);

    // The colliding design of the next test: refused by blocks, worded by the flat check.
    let collide = format!(
        "{CHIP}module wrap; wire w; chip c(.p(w)); endmodule
module design;
 wrap g();
 if (1) begin: g wire w; chip c(.p(w)); end
endmodule
"
    );
    let dir = project(&collide, serde_json::json!({}));
    let p = Project::load(dir.path().join("design.v")).unwrap();
    let error = format!(
        "{:#}",
        e.elaborate_blocks(&p, &Default::default()).unwrap_err()
    );
    assert!(error.contains("needs the flat identity check"), "{error}");
    let error = format!("{:#}", e.elaborate(&p, &Default::default()).unwrap_err());
    assert!(
        error.contains("colliding canonical instance identities g/c"),
        "{error}"
    );
}

/// RT-ARCH-124: invalid finite `parameter_domains` are rejected at project load,
/// before any elaboration. Each row is one authored defect and the exact
/// rejection it must produce; the positive control shows the same manifest shape
/// loads once the defect is removed, so a rejection is never a parse accident.
#[test]
fn invalid_parameter_domains_are_rejected_before_elaboration() {
    const SOURCE: &str = "module design #(parameter N=1, parameter KIND=\"a\"); endmodule";
    let cases: [(&str, serde_json::Value, &str); 7] = [
        (
            "fixed and domain overlap",
            serde_json::json!({"parameters":{"N":2},"parameter_domains":{"N":[1,2]}}),
            "parameter N is both fixed and a domain",
        ),
        (
            "empty domain",
            serde_json::json!({"parameter_domains":{"N":[]}}),
            "parameter domain N is empty",
        ),
        (
            "mixed integer and string values",
            serde_json::json!({"parameter_domains":{"N":[1,"two"]}}),
            "parameter domain N mixes integer and string values",
        ),
        (
            "mixed string then integer values",
            serde_json::json!({"parameter_domains":{"KIND":["a",2]}}),
            "parameter domain KIND mixes integer and string values",
        ),
        (
            "duplicate integer values",
            serde_json::json!({"parameter_domains":{"N":[1,3,1]}}),
            "parameter domain N contains duplicate values",
        ),
        (
            "duplicate string values",
            serde_json::json!({"parameter_domains":{"KIND":["a","b","a"]}}),
            "parameter domain KIND contains duplicate values",
        ),
        (
            "domain name is not an HDL identifier",
            serde_json::json!({"parameter_domains":{"2N":[1,2]}}),
            "expected an ordinary HDL identifier",
        ),
    ];
    for (label, manifest, expected) in cases {
        let dir = project(SOURCE, manifest);
        let error = match Project::load(dir.path().join("design.v")) {
            Ok(_) => panic!("{label}: invalid parameter domain was accepted"),
            Err(error) => format!("{error:#}"),
        };
        assert!(error.contains(expected), "{label}: {error}");
    }
    // Positive control: disjoint fixed parameters and well-formed domains load,
    // and nothing is inferred (the domain is exactly the authored list).
    let dir = project(
        SOURCE,
        serde_json::json!({"parameters":{"N":2},"parameter_domains":{"KIND":["a","b"]}}),
    );
    let project = Project::load(dir.path().join("design.v")).unwrap();
    assert_eq!(
        project.manifest.parameter_domains["KIND"],
        vec![
            fabric_verilog::project::ParameterValue::String("a".into()),
            fabric_verilog::project::ParameterValue::String("b".into())
        ]
    );
    assert_eq!(
        project.manifest.parameters["N"],
        fabric_verilog::project::ParameterValue::Integer(2)
    );
}

/// RT-ARCH-124: a candidate assignment must name an authored domain and a value
/// inside it; a domain with no choice never elaborates with a guessed default.
#[test]
fn parameter_choices_outside_or_without_a_domain_are_rejected() {
    use fabric_verilog::{elaborate::Elaborator, project::ParameterValue};
    let dir = project(
        &format!("{CHIP} module design #(parameter N=1, M=1); genvar i; for(i=0;i<N;i=i+1) begin: nodes chip c(); end endmodule"),
        serde_json::json!({"parameter_domains":{"N":[1,3]}}),
    );
    let p = Project::load(dir.path().join("design.v")).unwrap();
    let e = Elaborator::new(yosys());
    let choice = |pairs: &[(&str, i64)]| {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), ParameterValue::Integer(*value)))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let outside = format!("{:#}", e.elaborate(&p, &choice(&[("N", 2)])).unwrap_err());
    assert!(
        outside.contains("parameter N choice is outside its authored domain"),
        "{outside}"
    );
    let undeclared = format!(
        "{:#}",
        e.elaborate(&p, &choice(&[("N", 3), ("M", 2)])).unwrap_err()
    );
    assert!(
        undeclared.contains("parameter choice M is not an authored domain"),
        "{undeclared}"
    );
    let typed = format!(
        "{:#}",
        e.elaborate(
            &p,
            &std::collections::BTreeMap::from([(
                "N".to_owned(),
                ParameterValue::String("3".into())
            )])
        )
        .unwrap_err()
    );
    assert!(
        typed.contains("parameter N choice is outside its authored domain"),
        "a string spelling of an integer member is not a member: {typed}"
    );
    assert_eq!(
        e.elaborate(&p, &choice(&[("N", 3)]))
            .unwrap()
            .instances
            .len(),
        3
    );
}

#[test]
fn canonical_identifier_roundtrip_distinguishes_generated_and_literal_indices() {
    use fabric_verilog::identity::{escape, unescape, HierarchyPath, PathSegment};
    for name in [
        "foo.bar",
        "foo/bar",
        "nodes[1]",
        "back\\slash",
        "percent%",
        "quoted'identifier",
    ] {
        assert_eq!(unescape(&escape(name)).unwrap(), name);
    }
    assert!(unescape("foo%2ebar").is_err());
    let literal = HierarchyPath(vec![PathSegment::Instance {
        name: "nodes[1]".into(),
    }]);
    let generated = HierarchyPath(vec![PathSegment::Generate {
        name: "nodes".into(),
        index: Some(1),
    }]);
    assert_ne!(literal.canonical(), generated.canonical());
}

#[test]
fn parameter_metadata_preserves_signed_values_and_binary_looking_strings() {
    use fabric_verilog::project::ParameterValue;
    let dir=project("(* blackbox,rt_spec=\"chip\" *) module chip #(parameter NEG=-1, TEXT=\"01\", parameter [7:0] U=255)(); endmodule module design; chip #(.NEG(-2),.TEXT(\"10\")) c(); endmodule",serde_json::json!({}));
    let design = elaborate(&dir).unwrap();
    let module = &design.modules[&design.instances[0].module_type];
    assert_eq!(module.typed_parameters["NEG"], ParameterValue::Integer(-2));
    assert_eq!(
        module.typed_parameters["TEXT"],
        ParameterValue::String("10".into())
    );
    assert_eq!(module.typed_parameters["U"], ParameterValue::Integer(255));
    assert!(module.netnames.is_empty());
}

#[test]
fn explicit_include_library_and_macro_inputs_work_without_cwd_search() {
    let dir=project("`include \"count.vh\"\nmodule design; wire [`COUNT-1:0] p; genvar i; for(i=0;i<`COUNT;i=i+1) begin: nodes chip c(.p(p[i])); end endmodule",serde_json::json!({"include_dirs":["include files"],"library_dirs":["library files"],"defines":{"BUILD_COUNT":"3"}}));
    fs::create_dir(dir.path().join("include files")).unwrap();
    fs::create_dir(dir.path().join("library files")).unwrap();
    fs::write(
        dir.path().join("include files/count.vh"),
        "`define COUNT `BUILD_COUNT\n",
    )
    .unwrap();
    fs::write(dir.path().join("library files/chip.v"), CHIP).unwrap();
    let design = elaborate(&dir).unwrap();
    assert_eq!(design.instances.len(), 3);
    assert_eq!(design.evidence.inputs.len(), 4);
}

#[test]
fn width_mismatch_does_not_silently_truncate_physical_attachments() {
    let dir = project(
        &format!("{CHIP} module design; wire [1:0] p; chip c(.p(p)); endmodule"),
        serde_json::json!({}),
    );
    assert!(format!("{:#}", elaborate(&dir).unwrap_err()).contains("width mismatch"));
}

#[test]
fn resource_limits_stop_instance_expansion_and_tool_runtime() {
    use fabric_verilog::elaborate::{Elaborator, Limits};
    let dir = project(
        &format!("{CHIP} module design; chip a(),b(); endmodule"),
        serde_json::json!({}),
    );
    let p = Project::load(dir.path().join("design.v")).unwrap();
    let mut e = Elaborator::new(yosys());
    e.limits.max_expansion = 1;
    let error = e.elaborate(&p, &Default::default()).unwrap_err();
    assert!(error.is::<fabric_verilog::elaborate::ElaborationBudgetExceeded>());
    assert!(format!("{error:#}").contains("instance budget"));
    e.limits.max_expansion = 1_000_000;
    // The tree budget stops the build before any expansion.
    e.limits.max_unique_work = 1;
    let error = e.elaborate(&p, &Default::default()).unwrap_err();
    assert!(error.is::<fabric_verilog::elaborate::ElaborationBudgetExceeded>());
    assert!(format!("{error:#}").contains("unique-work budget"));
    e.limits.max_unique_work = Limits::default().max_unique_work;
    e.limits.timeout = std::time::Duration::ZERO;
    let error = e.elaborate(&p, &Default::default()).unwrap_err();
    assert!(
        error.is::<fabric_verilog::watchdog::WatchdogExpired>(),
        "{error:#}"
    );
    assert!(!error.is::<fabric_verilog::elaborate::ElaborationBudgetExceeded>());
    e.limits.timeout = fabric_verilog::watchdog::DEFAULT_WATCHDOG;
    e.elaborate(&p, &Default::default()).unwrap();
}

#[test]
fn manifest_string_parameter_uses_hdl_string_semantics() {
    use fabric_verilog::project::ParameterValue;
    let dir = project(
        "module design #(parameter NAME=\"default\"); endmodule",
        serde_json::json!({"parameters":{"NAME":"01"}}),
    );
    let d = elaborate(&dir).unwrap();
    assert_eq!(
        d.modules["design"].typed_parameters["NAME"],
        ParameterValue::String("01".into())
    );
}

#[test]
fn rejects_logic_even_if_elaborator_would_fold_it_to_an_alias() {
    let dir = project(
        "module design(input a,output b); assign b=a&1'b1; endmodule",
        serde_json::json!({}),
    );
    assert!(format!("{:#}", elaborate(&dir).unwrap_err()).contains("logic"));
}

#[test]
fn rejects_unknown_physical_attributes_in_unused_library_declarations() {
    let dir = project(
        "(* rt_typo=1 *) module unused;endmodule module design;endmodule",
        serde_json::json!({}),
    );
    assert!(format!("{:#}", elaborate(&dir).unwrap_err()).contains("unknown physical attribute"));
}

#[test]
fn nested_conditional_generate_and_alias_vectors_keep_exact_hierarchy() {
    let source = format!(
        "{CHIP}
module bank #(parameter N=2)(inout wire [N-1:0] p);
function integer count; input integer n; begin count=n+1; end endfunction
localparam M=count(N)-1;
genvar i;for(i=0;i<M;i=i+1) begin: nodes
 if(i==0)begin: primary chip c(.p(p[i]));end
 else if(i==1)begin: secondary chip c(.p(p[i]));end
end endmodule
module design;wire[1:0] a,b;assign b={{a[1]}},a[0];bank x(.p(a));endmodule"
    );
    // Use a standard concatenation; source arithmetic above is constant-only.
    let source = source.replace("assign b={a[1]},a[0];", "assign b={a[1],a[0]};");
    let dir = project(&source, serde_json::json!({}));
    let d = elaborate(&dir).unwrap();
    let paths: Vec<_> = d.instances.iter().map(|i| i.path.canonical()).collect();
    assert!(paths.contains(&"x/nodes[0]/primary/c".into()));
    assert!(paths.contains(&"x/nodes[1]/genblk1/secondary/c".into()));
}

#[test]
fn project_manifest_cannot_change_between_loading_and_elaboration() {
    let dir = project("module design;endmodule", serde_json::json!({}));
    let loaded = Project::load(dir.path().join("design.v")).unwrap();
    fs::write(
        dir.path().join("design.json"),
        r#"{"format":"computwin.design.v1","top":"changed","sources":["design.v"]}"#,
    )
    .unwrap();
    let error = fabric_verilog::elaborate::Elaborator::new(yosys())
        .elaborate(&loaded, &Default::default())
        .unwrap_err();
    assert!(format!("{error:#}").contains("manifest changed"));
}

#[test]
fn loaded_project_configuration_cannot_detach_from_manifest_evidence() {
    let dir = project(
        "module design #(parameter N=1); endmodule",
        serde_json::json!({"parameters":{"N":1}}),
    );
    let mut loaded = Project::load(dir.path().join("design.v")).unwrap();
    loaded.manifest.parameters.insert(
        "N".into(),
        fabric_verilog::project::ParameterValue::Integer(2),
    );
    let result =
        fabric_verilog::elaborate::Elaborator::new(yosys()).elaborate(&loaded, &Default::default());
    let error = match result {
        Ok(_) => panic!("altered project configuration cited the unchanged manifest"),
        Err(error) => error,
    };
    assert!(
        format!("{error:#}").contains("project configuration differs from declared manifest"),
        "{error:#}"
    );
}

#[test]
fn explicitly_selected_blackbox_top_receives_parameter_overrides() {
    use fabric_verilog::project::ParameterValue;
    let dir = project(
        "(* blackbox,rt_spec=\"chip\" *) module design #(parameter N=1); endmodule",
        serde_json::json!({"parameters":{"N":3}}),
    );
    let d = elaborate(&dir).unwrap();
    assert_eq!(
        d.modules["design"].typed_parameters["N"],
        ParameterValue::Integer(3)
    );
}

#[cfg(unix)]
#[test]
fn native_elaboration_rejects_extra_version_output() {
    let dir = project("module design; endmodule", serde_json::json!({}));
    let wrapper = dir.path().join("noisy-yosys");
    let executable = yosys().replace('\'', "'\\''");
    write_executable(&wrapper, format!("#!/bin/sh\nif [ \"$1\" = -V ]; then echo 'unexpected launcher diagnostic' >&2; fi\nexec '{executable}' \"$@\"\n"));
    // The version probe belongs to the Yosys path (fallback, oracle): force it.
    let mut elaborator = fabric_verilog::elaborate::Elaborator::new(wrapper);
    elaborator.frontend = fabric_verilog::elaborate::Frontend::Yosys;
    let error = elaborator
        .elaborate(
            &Project::load(dir.path().join("design.v")).unwrap(),
            &Default::default(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("unsupported elaborator version"));
    // The rejection names how to get the pinned toolchain (RT-ARCH-737).
    assert!(
        error.to_string().contains("tools/verilog/install.py"),
        "{error}"
    );
}

/// RT-ARCH-771 (XIAO): elaborator identity and startup failures are one
/// typed toolchain error, not untyped design errors.
#[cfg(unix)]
#[test]
fn elaborator_toolchain_failures_are_typed() {
    use fabric_verilog::elaborate::{Elaborator, ToolchainError, YOSYS_VERSION};
    let dir = tempfile::tempdir().unwrap();
    let fake = dir.path().join("fake-yosys");
    write_executable(
        &fake,
        "#!/bin/sh\necho 'Yosys 0.70+post (git sha1 0c11ea0, clang 17)'\n".into(),
    );
    let error = Elaborator::new(&fake).probe().unwrap_err();
    match error.downcast_ref::<ToolchainError>() {
        Some(ToolchainError::Unsupported {
            executable,
            found,
            required,
        }) => {
            assert_eq!(executable, &fake);
            assert_eq!(found, "Yosys 0.70+post (git sha1 0c11ea0, clang 17)");
            // The pinned version as one balanced string: the admission prefix without its comma,
            // closed.
            assert_eq!(
                required,
                &format!("{})", YOSYS_VERSION.trim_end_matches(','))
            );
            assert_eq!(required, "Yosys 0.70 (git sha1 28ba3cb92)");
        }
        other => panic!("expected an unsupported toolchain, got {other:?}: {error:#}"),
    }

    let missing = dir.path().join("no-such-yosys");
    let error = Elaborator::new(&missing).probe().unwrap_err();
    let Some(unavailable @ ToolchainError::Unavailable { .. }) =
        error.downcast_ref::<ToolchainError>()
    else {
        panic!("expected an unavailable toolchain, got {error:#}");
    };
    let text = unavailable.to_string();
    assert!(text.contains(&missing.display().to_string()), "{text}");
    assert!(text.contains("COMPUTWIN_YOSYS"), "{text}");
}

#[test]
fn manifest_parameter_overrides_preserve_negative_integers() {
    use fabric_verilog::project::ParameterValue;
    for value in [-1_i64, -2, -3, i64::MIN] {
        let dir=project(
            "module design #(parameter signed [63:0] VALUE=0, parameter TEXT=\"default\", POSITIVE=0)(); endmodule",
            serde_json::json!({"parameters":{"VALUE":value,"TEXT":"10","POSITIVE":17}}));
        let design = elaborate(&dir).unwrap_or_else(|e| {
            panic!("manifest signed override {value} must reach elaboration: {e:#}")
        });
        let module = &design.modules[&design.top];
        assert_eq!(
            module.typed_parameters["VALUE"],
            ParameterValue::Integer(value)
        );
        assert_eq!(
            module.typed_parameters["TEXT"],
            ParameterValue::String("10".into())
        );
        assert_eq!(
            module.typed_parameters["POSITIVE"],
            ParameterValue::Integer(17)
        );
    }
}

/// RT-ARCH-124: a parameter that is neither fixed nor a domain keeps its HDL
/// source default, including when another parameter is chosen from a domain.
#[test]
fn unspecified_parameters_keep_their_source_defaults() {
    use fabric_verilog::{elaborate::Elaborator, project::ParameterValue};
    let source = format!(
        "{CHIP} module design #(parameter N=2, M=1); genvar i; \
         for(i=0;i<N*M;i=i+1) begin: nodes chip c(); end endmodule"
    );
    let e = Elaborator::new(yosys());
    let plain = project(&source, serde_json::json!({}));
    let p = Project::load(plain.path().join("design.v")).unwrap();
    assert_eq!(
        e.elaborate(&p, &Default::default())
            .unwrap()
            .instances
            .len(),
        2,
        "N keeps its default 2 and M its default 1"
    );
    let chosen = project(
        &source,
        serde_json::json!({"parameter_domains":{"M":[1,3]}}),
    );
    let p = Project::load(chosen.path().join("design.v")).unwrap();
    let choice = std::collections::BTreeMap::from([("M".to_owned(), ParameterValue::Integer(3))]);
    assert_eq!(
        e.elaborate(&p, &choice).unwrap().instances.len(),
        6,
        "unspecified N keeps its default 2 while M takes the chosen 3"
    );
}

/// Every authored `design.v` line named by a diagnostic, in order of mention.
fn design_lines(error: &str) -> std::collections::BTreeSet<usize> {
    regex::Regex::new(r"design\.v:(\d+)")
        .unwrap()
        .captures_iter(error)
        .map(|c| c[1].parse().unwrap())
        .collect()
}

/// RT-ARCH-120 box 1b: each unsupported construct is rejected at the authored
/// `design.v` line of the offending construct and no other design line. Each
/// case puts its construct on a line distinct from the module header, and its
/// control removes only the construct and must elaborate.
#[test]
fn unsupported_constructs_are_rejected_at_their_source_line() {
    let cases: [(&str, String, String, &str, &[usize]); 10] = [
        (
            "behavioral process",
            "module design(input a, output reg b);\n\n  always @* b = a;\nendmodule\n".into(),
            "module design(input a, output b);\n\n  assign b = a;\nendmodule\n".into(),
            "unsupported behavioral construct",
            &[3],
        ),
        (
            // An include and a multi-line comment precede the delay, so the
            // reported line must follow the preprocessor's file markers.
            "continuous-assignment delay",
            "`include \"defs.vh\"\nmodule design(input a, output b);\n  /* two\n     lines */\n  assign #5 b = a;\nendmodule\n".into(),
            "`include \"defs.vh\"\nmodule design(input a, output b);\n  /* two\n     lines */\n  assign b = a;\nendmodule\n".into(),
            "continuous-assignment delay",
            &[5],
        ),
        (
            "logic cell",
            "module design(input a, b, output c);\n\n  assign c = a & b;\nendmodule\n".into(),
            "module design(input a, b, output c);\n\n  assign c = a;\nendmodule\n".into(),
            "unsupported logic",
            &[3],
        ),
        (
            "constant on a cell attachment",
            format!("{CHIP}module design;\n  wire w;\n  chip c(.p(1'b0));\nendmodule\n"),
            format!("{CHIP}module design;\n  wire w;\n  chip c(.p(w));\nendmodule\n"),
            "constant on attachment design/c/p",
            &[4],
        ),
        (
            // A module port has no cell; the diagnostic names the port's
            // declaring module header, where the attachment port is authored.
            "constant on a module attachment port",
            "\nmodule design(inout wire p);\n\n  assign p = 1'b0;\nendmodule\n".into(),
            "\nmodule design(inout wire p);\n\n\nendmodule\n".into(),
            "constant on attachment port design/p",
            &[2],
        ),
        (
            "unknown physical attribute on a module",
            "\n\n(* rt_magic=1 *)\nmodule design; endmodule\n".into(),
            "\n\n\nmodule design; endmodule\n".into(),
            "unknown physical attribute rt_magic",
            &[3],
        ),
        (
            "unknown physical attribute on a cell",
            format!("{CHIP}module design;\n  wire w;\n  (* rt_magic=1 *) chip c(.p(w));\nendmodule\n"),
            format!("{CHIP}module design;\n  wire w;\n  chip c(.p(w));\nendmodule\n"),
            "unknown physical attribute rt_magic",
            &[4],
        ),
        (
            "unregistered blackbox",
            "module design; wire p; chip c(.p(p)); endmodule\n\n(* blackbox *)\nmodule chip(inout p); endmodule\n".into(),
            "module design; wire p; chip c(.p(p)); endmodule\n\n(* blackbox, rt_spec=\"chip.v1\" *)\nmodule chip(inout p); endmodule\n".into(),
            "unregistered blackbox chip",
            &[4],
        ),
        (
            "part identity on an instance",
            format!("{CHIP}module design;\n  wire w;\n  (* rt_spec=\"other.v1\" *) chip c(.p(w));\nendmodule\n"),
            format!("{CHIP}module design;\n  wire w;\n  chip c(.p(w));\nendmodule\n"),
            "rt_spec is a module attribute; instance c",
            &[4],
        ),
        (
            // Both declarations are named: the second is the offending one and
            // the first is the declaration it duplicates.
            "duplicate module declaration",
            format!("{CHIP}\n{CHIP}module design; endmodule\n"),
            format!("{CHIP}\n\nmodule design; endmodule\n"),
            "duplicate module declaration chip",
            &[1, 3],
        ),
    ];
    let project = |source: &str| {
        let dir = project(source, serde_json::json!({}));
        fs::write(dir.path().join("defs.vh"), "`define WIDTH 1\n\n").unwrap();
        dir
    };
    for (label, source, control, expected, lines) in cases {
        let dir = project(&source);
        let error = match elaborate(&dir) {
            Ok(_) => panic!("{label}: unsupported construct was accepted"),
            Err(error) => format!("{error:#}"),
        };
        assert!(error.contains(expected), "{label}: {error}");
        assert_eq!(
            design_lines(&error),
            lines.iter().copied().collect(),
            "{label}: diagnostic must name exactly the authored line(s): {error}"
        );
        let dir = project(&control);
        if let Err(error) = elaborate(&dir) {
            panic!("{label}: control without the construct must elaborate: {error:#}");
        }
    }
}

/// RT-ARCH-120 box 3a: every declared HDL input and the explicit top must
/// exist; nothing is skipped or searched for.
#[test]
fn missing_declared_source_include_and_library_inputs_are_rejected() {
    let source = format!("{CHIP}module design; wire w; chip c(.p(w)); endmodule\n");
    let control = project(&source, serde_json::json!({}));
    assert_eq!(elaborate(&control).unwrap().instances.len(), 1);
    for (label, manifest, expected) in [
        (
            "absent HDL source",
            serde_json::json!({"sources":["design.v","absent.v"]}),
            "missing declared input absent.v",
        ),
        (
            "absent include root",
            serde_json::json!({"include_dirs":["absent-include"]}),
            "missing declared input absent-include",
        ),
        (
            "absent library root",
            serde_json::json!({"library_dirs":["absent-library"]}),
            "missing declared input absent-library",
        ),
    ] {
        let dir = project(&source, manifest);
        let error = match Project::load(dir.path().join("design.v")) {
            Ok(_) => panic!("{label}: project with a missing declared input loaded"),
            Err(error) => format!("{error:#}"),
        };
        assert!(error.contains(expected), "{label}: {error}");
    }
    let dir = project(&source, serde_json::json!({"top":"elsewhere"}));
    let error = format!("{:#}", elaborate(&dir).unwrap_err());
    assert!(
        error.contains("explicit top is not a declared module"),
        "{error}"
    );
}

/// RT-ARCH-120 box 3b: a parameter override enters elaboration evidence by
/// value, not only through the manifest bytes. A finite-domain choice leaves
/// every hashed input unchanged and must still change the evidence.
#[test]
fn parameter_overrides_enter_elaboration_evidence() {
    use fabric_verilog::{elaborate::Elaborator, project::ParameterValue};
    let source = "module design #(parameter TAG=1); endmodule\n";
    let dir = project(source, serde_json::json!({"parameters":{"TAG":1}}));
    let evidence =
        |dir: &tempfile::TempDir| serde_json::to_value(elaborate(dir).unwrap().evidence).unwrap();
    let first = evidence(&dir);
    assert_eq!(first["parameters"], serde_json::json!({"TAG":1}));
    assert_eq!(
        first,
        evidence(&dir),
        "identical manifests give equal evidence"
    );
    let manifest = |tag: i64| {
        serde_json::to_vec(&serde_json::json!({
            "format":"computwin.design.v1","top":"design","sources":["design.v"],
            "parameters":{"TAG":tag}
        }))
        .unwrap()
    };
    fs::write(dir.path().join("design.json"), manifest(2)).unwrap();
    let second = evidence(&dir);
    assert_eq!(second["parameters"], serde_json::json!({"TAG":2}));
    assert_ne!(first["parameters"], second["parameters"]);
    assert_ne!(
        first["inputs"], second["inputs"],
        "the manifest is a hashed input"
    );
    fs::write(dir.path().join("design.json"), manifest(1)).unwrap();
    assert_eq!(
        first,
        evidence(&dir),
        "restoring the override restores evidence"
    );

    let dir = project(
        source,
        serde_json::json!({"parameter_domains":{"TAG":[1,2]}}),
    );
    let loaded = Project::load(dir.path().join("design.v")).unwrap();
    let chosen = |tag: i64| {
        let choice =
            std::collections::BTreeMap::from([("TAG".to_owned(), ParameterValue::Integer(tag))]);
        serde_json::to_value(
            Elaborator::new(yosys())
                .elaborate(&loaded, &choice)
                .unwrap()
                .evidence,
        )
        .unwrap()
    };
    let (one, two) = (chosen(1), chosen(2));
    assert_eq!(
        one["inputs"], two["inputs"],
        "a choice changes no hashed input"
    );
    assert_eq!(one["parameters"], serde_json::json!({"TAG":1}));
    assert_eq!(two["parameters"], serde_json::json!({"TAG":2}));
}

/// RT-ARCH-120 box 4: one module elaborated under two parameter bindings keeps
/// its authored module identity and authored instance paths; the tool's
/// specialized module names never enter identity and are not parsed.
#[test]
fn differing_specializations_share_original_module_without_display_name_parsing() {
    use fabric_verilog::project::ParameterValue;
    let source = format!(
        "{CHIP}module bank #(parameter N=1)(inout wire [N-1:0] p);
 genvar i; for(i=0;i<N;i=i+1) begin: hosts chip c(.p(p[i])); end
endmodule
module design; wire [0:0] a; wire [1:0] b;
 bank #(.N(1)) one(.p(a)); bank #(.N(2)) two(.p(b));
endmodule
"
    );
    let dir = project(&source, serde_json::json!({}));
    let design = elaborate(&dir).unwrap();
    let paths: std::collections::BTreeSet<_> = design
        .instances
        .iter()
        .map(|i| i.path.canonical())
        .collect();
    assert_eq!(
        paths,
        [
            "one",
            "one/hosts[0]/c",
            "two",
            "two/hosts[0]/c",
            "two/hosts[1]/c"
        ]
        .into_iter()
        .map(String::from)
        .collect()
    );
    let bank = |name: &str| {
        design
            .instances
            .iter()
            .find(|i| i.path.canonical() == name)
            .unwrap()
    };
    let (one, two) = (bank("one"), bank("two"));
    assert_eq!(one.original_module, "bank");
    assert_eq!(two.original_module, "bank");
    assert_ne!(one.module_type, two.module_type, "two specializations");
    assert_eq!(
        design.modules[&one.module_type].typed_parameters["N"],
        ParameterValue::Integer(1)
    );
    assert_eq!(
        design.modules[&two.module_type].typed_parameters["N"],
        ParameterValue::Integer(2)
    );
    for instance in &design.instances {
        assert!(
            !instance.path.canonical().contains("paramod")
                && !instance.local_name.contains("paramod"),
            "specialized tool names leaked into identity: {}",
            instance.path.canonical()
        );
        if instance.local_name == "c" {
            assert_eq!(instance.original_module, "chip");
        }
    }
}

/// RT-ARCH-120 box 4: instance `g` holding `c` and generate scope `g` holding
/// `c` are distinct typed paths with one canonical selector `g/c`; the real
/// elaborator accepts the source, so the frontend must reject it at both
/// authored lines. Renaming the scope elaborates. An escaped literal
/// `\nodes[1] ` beside generate scope `nodes[1]` does not collide: the literal
/// bracket is escaped in its canonical spelling.
#[test]
fn colliding_canonical_instance_identities_are_rejected() {
    let collide = format!(
        "{CHIP}module wrap; wire w; chip c(.p(w)); endmodule
module design;
 wrap g();
 if (1) begin: g wire w; chip c(.p(w)); end
endmodule
"
    );
    let dir = project(&collide, serde_json::json!({}));
    let error = match elaborate(&dir) {
        Ok(design) => panic!(
            "colliding identities were accepted: {:?}",
            design
                .instances
                .iter()
                .map(|i| i.path.canonical())
                .collect::<Vec<_>>()
        ),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains("colliding canonical instance identities g/c"),
        "{error}"
    );
    // wrap's `c` is authored on line 2; the generated `c` on line 5.
    assert_eq!(
        design_lines(&error),
        [2, 5].into_iter().collect(),
        "{error}"
    );

    let renamed = collide.replace("begin: g wire", "begin: h wire");
    let dir = project(&renamed, serde_json::json!({}));
    let paths: std::collections::BTreeSet<_> = elaborate(&dir)
        .unwrap()
        .instances
        .iter()
        .map(|i| i.path.canonical())
        .collect();
    assert!(paths.contains("g/c") && paths.contains("h/c"), "{paths:?}");

    let literal = format!(
        "{CHIP}module design; wire [1:0] p; wire q;
 genvar i; for(i=0;i<2;i=i+1) begin: nodes chip c(.p(p[i])); end
 chip \\nodes[1] (.p(q));
endmodule
"
    );
    let dir = project(&literal, serde_json::json!({}));
    let paths: std::collections::BTreeSet<_> = elaborate(&dir)
        .unwrap()
        .instances
        .iter()
        .map(|i| i.path.canonical())
        .collect();
    assert!(
        paths.contains("nodes[1]/c") && paths.contains("nodes%5B1%5D"),
        "{paths:?}"
    );
}

/// RT-ARCH-120 box 1a: the §1 attribute catalog in the conventions contract is
/// the oracle. Each documented row is placed on a module declaration, an
/// instance and a net, and the real elaborator must accept or reject exactly
/// as documented; a rejection names the attribute's authored line. The catalog
/// must contain the closed `rt_` rows, so dropping or adding a row is caught.
#[test]
fn documented_attribute_catalog_matches_the_elaborator() {
    let contract = fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/contracts/verilog-design-conventions.md"),
    )
    .unwrap();
    let start = contract
        .find("<!-- rt-attribute-catalog:start -->")
        .expect("§1 attribute catalog start marker");
    let end = contract
        .find("<!-- rt-attribute-catalog:end -->")
        .expect("§1 attribute catalog end marker");
    let rows: Vec<Vec<String>> = contract[start..end]
        .lines()
        .filter(|line| line.starts_with("| `"))
        .map(|line| {
            line.trim_matches('|')
                .split('|')
                .map(|cell| cell.trim().trim_matches('`').to_owned())
                .collect()
        })
        .collect();
    let names: Vec<&str> = rows.iter().map(|row| row[0].as_str()).collect();
    assert_eq!(
        names,
        [
            "rt_spec=\"example.part.v1\"",
            "blackbox",
            "rt_magic=1",
            "keep"
        ],
        "the catalog rows are the closed rt_ namespace plus its two stand-ins"
    );
    let placements = ["module", "instance", "net"];
    for row in &rows {
        assert_eq!(row.len(), 4, "{row:?}");
        let attribute = &row[0];
        for (placement, expected) in placements.iter().zip(&row[1..]) {
            // Line 2 carries the attribute in every placement.
            let source = match *placement {
                "module" => format!(
                    "module design; wire w; part u(.p(w)); endmodule\n(* {attribute} *) module part(inout wire p); endmodule\n"
                ),
                "instance" => format!(
                    "module part(inout wire p); endmodule\nmodule design; wire w; (* {attribute} *) part u(.p(w)); endmodule\n"
                ),
                _ => format!(
                    "module part(inout wire p); endmodule\nmodule design; (* {attribute} *) wire w; part u(.p(w)); endmodule\n"
                ),
            };
            let result = elaborate(&project(&source, serde_json::json!({})));
            match expected.as_str() {
                "accepted" | "captured" => {
                    if let Err(error) = result {
                        panic!("{attribute} on a {placement} is documented {expected}: {error:#}");
                    }
                }
                "rejected" => {
                    let error = match result {
                        Ok(_) => panic!("{attribute} on a {placement} is documented rejected"),
                        Err(error) => format!("{error:#}"),
                    };
                    assert_eq!(
                        design_lines(&error),
                        [2].into_iter().collect(),
                        "{attribute} on a {placement}: {error}"
                    );
                }
                "requires rt_spec" => {
                    assert!(
                        result.is_err(),
                        "{attribute} on a {placement} without rt_spec was accepted"
                    );
                    let paired = source.replace(
                        &format!("(* {attribute} *)"),
                        &format!("(* {attribute}, rt_spec=\"example.part.v1\" *)"),
                    );
                    if let Err(error) = elaborate(&project(&paired, serde_json::json!({}))) {
                        panic!("{attribute} with rt_spec on a {placement}: {error:#}");
                    }
                }
                other => panic!("unknown catalog status {other:?} for {attribute}"),
            }
        }
    }
}

/// RT349: the parser sees the staged include, never the later original bytes.
#[cfg(unix)]
fn parse_failure_snapshot_control(action: &str, staged: bool) {
    use fabric_verilog::elaborate::{Elaborator, SourceDiagnostic, YOSYS_VERSION};
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("includes")).unwrap();
    let include = dir.path().join("includes/broken.vh");
    let parsed_bytes = "// original snapshot\nmalformed source\n";
    fs::write(&include, parsed_bytes).unwrap();
    let dir = project_in(
        dir,
        "`include \"broken.vh\"\nmodule design; endmodule\n",
        serde_json::json!({"include_dirs": [if staged { "includes" } else { "." }]}),
    );
    let include = if staged {
        include
    } else {
        let source = dir.path().join("design.v");
        fs::write(&source, parsed_bytes).unwrap();
        source
    }
    .canonicalize()
    .unwrap();
    let parsed_path = if staged {
        "__computwin_include_0/broken.vh"
    } else {
        include.to_str().unwrap()
    };
    let original_hash = fabric_verilog::project::digest(&include).unwrap().sha256;
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let mutation = match action {
        "modify" => format!(
            "printf 'replacement never parsed\\n' > {}",
            quote(include.to_str().unwrap())
        ),
        "delete" => format!("rm {}", quote(include.to_str().unwrap())),
        "stable" => ":".to_owned(),
        _ => unreachable!(),
    };
    let parser = dir.path().join("fake-parser");
    write_executable(&parser, format!("#!/bin/sh\nset -eu\nif [ \"$1\" = -V ]; then printf '%s\\n' {}; exit 0; fi\ngrep -q 'original snapshot' {}\n{}\nprintf '%s\\n' {} >&2\nexit 1\n", quote(YOSYS_VERSION), quote(parsed_path), mutation, quote(&format!("{parsed_path}:2: ERROR: syntax error"))));
    let project = Project::load(dir.path().join("design.v")).unwrap();
    let error = Elaborator::new(parser)
        .elaborate(&project, &Default::default())
        .unwrap_err();
    if let Some(diagnostic) = error.downcast_ref::<SourceDiagnostic>() {
        assert_eq!(
            diagnostic.sha256, original_hash,
            "diagnostic must bind parsed bytes"
        );
        assert_eq!(
            diagnostic.path,
            if staged {
                "includes/broken.vh"
            } else {
                "design.v"
            }
        );
        assert_eq!(diagnostic.line, 2);
    } else {
        assert_ne!(action, "stable", "stable source lost location: {error:#}");
        assert!(
            format!("{error:#}").contains("source changed during parse"),
            "drift must fail closed explicitly, not silently lose source evidence: {error:#}"
        );
    }
}
#[test]
#[cfg(unix)]
fn parse_failure_binds_parsed_snapshot() {
    parse_failure_snapshot_control("modify", true);
}
#[test]
#[cfg(unix)]
fn parse_failure_deleted_source_fails_closed() {
    parse_failure_snapshot_control("delete", true);
}
#[test]
#[cfg(unix)]
fn parse_failure_stable_source_keeps_location() {
    parse_failure_snapshot_control("stable", true);
}

#[test]
#[cfg(unix)]
fn parse_failure_direct_source_binds_snapshot() {
    for action in ["modify", "delete", "stable"] {
        parse_failure_snapshot_control(action, false);
    }
}

#[test]
fn native_toolchain_profile_is_v1() {
    assert_eq!(
        fabric_verilog::elaborate::PROFILE,
        "computwin.verilog-2005.v1"
    );
}

#[test]
fn native_toolchain_rejects_retired_webassembly_identity() {
    use fabric_verilog::elaborate::is_supported_yosys_version;
    assert!(is_supported_yosys_version(
        "Yosys 0.70 (git sha1 28ba3cb92, Release, GNU /usr/bin/g++ 12.2.0)"
    ));
    assert!(!is_supported_yosys_version("Yosys 0.70 (git sha1 28ba3cb92, Release, Clang /workspace/YoWASP/yosys/wasi-sdk/bin/clang++ 22.1.0)"));
    assert!(!is_supported_yosys_version(
        "Yosys 0.70 (git sha1 000000000, Release)"
    ));
}
