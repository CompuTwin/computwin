use super::*;

/// Authoring formats are explicit; JSON here is the versioned design manifest.
pub(super) fn is_verilog_project(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s == "v" || s == "json")
}

#[cfg(test)]
pub(crate) fn verilog_check_inputs<'a>(
    fabric: &'a fabric_model::FabricDef,
    producer: &'a fabric_model::disclosures::ProducerDisclosures,
) -> DesignCheckInputs<'a> {
    DesignCheckInputs { fabric, producer }
}

pub(crate) fn cmd_build(
    input: &Path,
    output: &Path,
    emit_evidence: bool,
    policy: AuthorityPolicy,
    constraints: fabric_model::optical::ConstraintMode,
) -> Result<()> {
    cmd_build_with_publisher(
        input,
        output,
        emit_evidence,
        policy,
        constraints,
        |staged, out| publish_graph_directory(staged, &out.to_path_buf()),
    )
}

fn cmd_build_with_publisher(
    input: &Path,
    output: &Path,
    emit_evidence: bool,
    policy: AuthorityPolicy,
    constraints: fabric_model::optical::ConstraintMode,
    publish: impl FnOnce(&Path, &Path) -> Result<()>,
) -> Result<()> {
    if !is_verilog_project(input) {
        return Err(unsupported_input_error("build", input));
    }
    build_verilog_model_with_publisher(input, output, emit_evidence, policy, constraints, publish)
}

/// A failed rebuild must not leave the previous model readable at `output` as
/// if it were the result of the current inputs. A verified CompuTwin graph at
/// the output is retired through the same quarantine as replacement; any
/// other entry is never touched (preflight rejects it before replacement).
fn retire_previous_graph_after_failed_build(output: &Path, cause: anyhow::Error) -> anyhow::Error {
    let output = normalized_graph_output_path(output);
    let existing = match preflight_graph_output_replacement(&output) {
        Ok(Some(existing)) => existing,
        Ok(None) | Err(_) => return cause,
    };
    match retire_verified_graph(&output, existing) {
        Ok(()) => cause.context(format!(
            "build failed; the previous output '{}' was retired so it cannot be read as the current model",
            output.display()
        )),
        Err(error) => cause.context(format!(
            "build failed; the previous output '{}' does not reflect the current inputs and could not be retired: {error:#}",
            output.display()
        )),
    }
}

#[cfg(unix)]
fn retire_verified_graph(output: &Path, existing_graph: ExistingOutput) -> Result<()> {
    let parent = output.parent().unwrap_or_else(|| Path::new("."));
    let mut quarantine_builder = tempfile::Builder::new();
    quarantine_builder.prefix(".computwin-retired-graph-");
    {
        use std::os::unix::fs::PermissionsExt as _;
        quarantine_builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let quarantine = quarantine_builder.tempdir_in(parent).with_context(|| {
        format!(
            "Failed to create graph retirement quarantine in {}",
            parent.display()
        )
    })?;
    // Disarm the recursive destructor; cleanup below is explicit and verified.
    let quarantine_root = quarantine.keep();
    let quarantined_target = quarantine_root.join("previous.graph");
    if let Err(rename_error) = std::fs::rename(output, &quarantined_target) {
        let cause = anyhow::Error::from(rename_error).context(format!(
            "Failed to quarantine previous graph {}",
            output.display()
        ));
        return match std::fs::remove_dir(&quarantine_root) {
            Ok(()) => Err(cause),
            Err(cleanup_error) => Err(anyhow::anyhow!(
                "{cause:#}; quarantine data was preserved at '{}': {cleanup_error}",
                quarantine_root.display()
            )),
        };
    }
    if let Err(error) = verify_relocated_output(&existing_graph, &quarantined_target) {
        return Err(rollback_or_preserve_quarantined_target(
            &quarantine_root,
            &quarantined_target,
            output,
            error,
        ));
    }
    remove_verified_relocated_output(&existing_graph, &quarantined_target).with_context(|| {
        format!(
            "remaining previous graph data was preserved at '{}'",
            quarantined_target.display()
        )
    })?;
    std::fs::remove_dir(&quarantine_root).with_context(|| {
        format!(
            "non-empty graph quarantine was preserved at '{}'",
            quarantine_root.display()
        )
    })
}

#[cfg(not(unix))]
fn retire_verified_graph(_output: &Path, _existing_graph: ExistingOutput) -> Result<()> {
    anyhow::bail!("graph retirement requires Unix anchored filesystem operations")
}

fn build_verilog_model_with_publisher(
    input: &Path,
    output: &Path,
    emit_evidence: bool,
    policy: AuthorityPolicy,
    constraints: fabric_model::optical::ConstraintMode,
    publish: impl FnOnce(&Path, &Path) -> Result<()>,
) -> Result<()> {
    let pre_publication = (|| -> Result<_> {
        let staging = staged_graph_dir_for_output(&output.to_path_buf())?;
        let staged = staging.path().join("out.graph");
        let built = build_physical_archive(input, &staged, emit_evidence, policy, constraints)?;
        let bytes = std::fs::metadata(staged.join("model.sqlite"))?.len();
        Ok((staging, staged, built, bytes))
    })();
    let (_staging, staged, built, bytes) = pre_publication.map_err(|cause| {
        let cause =
            if let Some(failed) = cause.downcast_ref::<crate::snapshot_compiler::FailedChecks>() {
                print_text_report(&failed.checks.report);
                if failed.violations.is_empty() {
                    anyhow::anyhow!("Verilog system model failed native validation")
                } else {
                    cause
                }
            } else {
                cause
            };
        retire_previous_graph_after_failed_build(output, cause)
    })?;
    publish(&staged, output)?;
    fabric_model::stage_timing::mark("publish");
    if built.checks.report.summary().failed_warnings > 0 {
        print_text_report(&built.checks.report);
    }
    println!(
        "Built system model: {} components in {} terms",
        built.checks.instances, built.checks.terms
    );
    println!(
        "Model: {} ({bytes} bytes, model id {})",
        output.join("model.sqlite").display(),
        built.seal.model_id
    );
    print_optical_warnings(&built.checks.optical);
    if let Some(latency) = &built.checks.latency {
        print_latency_warnings(latency);
    }
    let exe = shell_executable();
    println!(
        "Next: for the cable schedule and BOM, run design, then artifacts:\n  {exe} design {}\n  {exe} artifacts",
        shell_path(output)
    );
    Ok(())
}

pub(super) fn build_physical_archive(
    input: &Path,
    staged: &Path,
    emit_evidence: bool,
    policy: AuthorityPolicy,
    constraints: fabric_model::optical::ConstraintMode,
) -> Result<crate::snapshot_compiler::BuiltArchive> {
    use fabric_engine::model_store::physical;
    let built = crate::snapshot_compiler::build_archive(input, staged, constraints, emit_evidence)?;
    let seal = &built.seal;
    let level = if policy == AuthorityPolicy::RequireChecked {
        let rebuilt_dir = tempfile::tempdir_in(
            staged
                .parent()
                .context("physical build has no staging directory")?,
        )?;
        let rebuilt_seal = crate::snapshot_compiler::rebuild_matching(
            input,
            rebuilt_dir.path(),
            constraints,
            seal,
        )?;
        let stored =
            physical::load_for_graph(&physical::open_sealed(&staged.join("model.sqlite"), &seal)?)?;
        let rebuilt = physical::load_for_graph(&physical::open_sealed(
            &rebuilt_dir.path().join("model.sqlite"),
            &rebuilt_seal,
        )?)?;
        let certificate = crate::term_certificate::mint(&stored, &seal.model_id, &rebuilt)?;
        fabric_trust::native_certificate::write_native_certificate(staged, &certificate)?;
        EvidenceLevel::Checked
    } else {
        EvidenceLevel::DiagnosticOnly
    };
    write_graph_authority_metadata_with_model(
        staged,
        AuthorityOutcome::new(policy, level),
        Some(PersistedModelFormat::Physical),
    )?;
    Ok(built)
}

/// RT-ARCH-1027: the saved-model report decides a board regulator at its stated current limit.
#[cfg(test)]
#[test]
fn site_to_die_power_checks_over_term_contexts_match_analytical_obligations() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/site-to-die");
    let stage = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(&source).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            std::fs::copy(entry.path(), stage.path().join(entry.file_name())).unwrap();
        }
    }
    for path in ["rtl/st_core.v", "vendor/st-package-pins.csv"] {
        let target = stage.path().join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::copy(source.join(path), target).unwrap();
    }
    let power = stage.path().join("power.json");
    let original_power = std::fs::read(&power).unwrap();
    let edit_buck = |edit: fn(&mut serde_json::Value)| {
        let mut spec: serde_json::Value = serde_json::from_slice(&original_power).unwrap();
        let mode = spec["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .filter_map(|part| part["modes"].as_array_mut())
            .flatten()
            .find(|mode| mode["id"] == "buck_out")
            .unwrap();
        edit(mode);
        std::fs::write(&power, spec.to_string()).unwrap();
    };

    let electrical = |rows: &[fabric_validate::CheckResult]| {
        rows.iter()
            .filter(|check| {
                ["P1:", "P2:", "P3:", "MK7:"]
                    .iter()
                    .any(|prefix| check.check_name().starts_with(prefix))
            })
            .map(|check| serde_json::to_value(check).unwrap())
            .collect::<Vec<_>>()
    };
    let assert_case = |path: &Path, check: &str, expected_count: usize, message: &str| {
        use fabric_engine::build::{scoped, term_lower, BuildCx};
        use fabric_verilog::{elaborate::Elaborator, project::Project};

        let project = Project::load(path).unwrap();
        let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
        let blocks = Elaborator::default()
            .elaborate_blocks(&project, &Default::default())
            .unwrap();
        let scoped = scoped::evaluate(&project, &blocks).unwrap();
        let cx = BuildCx::new(&blocks, &registry)
            .unwrap()
            .with_scoped(&scoped);
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let model = term_lower(&cx).unwrap();
        let actual =
            electrical(&fabric_engine::build::root_checks::conductor_rows(&cx, &model).unwrap());
        let matches = actual
            .iter()
            .filter(|row| row["check_name"].as_str().unwrap().starts_with(check))
            .collect::<Vec<_>>();
        assert_eq!(matches.len(), expected_count, "{actual:?}");
        assert!(matches
            .iter()
            .all(|row| row["message"].as_str().unwrap().contains(message)));
        assert!(matches
            .iter()
            .all(|row| row["passed"] == (expected_count == 1)));
        let scratch = tempfile::tempdir().unwrap();
        let report = match crate::snapshot_compiler::build_archive(
            path,
            scratch.path(),
            Default::default(),
            false,
        ) {
            Ok(built) => {
                assert!(built.checks.instances > 1);
                built.checks.report
            }
            Err(error) => {
                let failed = error
                    .downcast::<crate::snapshot_compiler::FailedChecks>()
                    .unwrap();
                assert!(failed.checks.instances > 1);
                failed.checks.report
            }
        };
        assert_eq!(electrical(report.checks()), actual);
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    };
    let entry = stage.path().join("design.v");
    assert_case(&source.join("design.v"), "P1:", 1, "63 power terminal");
    edit_buck(|mode| mode["current_limit_ma"] = serde_json::json!(1000));
    assert_case(&entry, "P1:", 4, "15790 mA at 855 mV");
    edit_buck(|mode| {
        mode["voltage_min_mv"] = serde_json::json!(950);
        mode["voltage_max_mv"] = serde_json::json!(1000);
    });
    assert_case(&entry, "P2:", 4, "950-1000 mV");
    std::fs::write(&power, original_power).unwrap();

    let connectors = stage.path().join("connectors.json");
    let original_connectors = std::fs::read(&connectors).unwrap();
    let mut catalog: serde_json::Value = serde_json::from_slice(&original_connectors).unwrap();
    let receptacle = catalog["connectors"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row["id"] == "UsbC4Receptacle")
        .unwrap();
    receptacle["contacts"][1]["function"] = serde_json::json!("d_plus");
    receptacle["contacts"][2]["function"] = serde_json::json!("d_minus");
    std::fs::write(&connectors, catalog.to_string()).unwrap();
    assert_case(&entry, "MK7:", 8, "contact 1");
    std::fs::write(connectors, original_connectors).unwrap();

    for (path, line) in [
        (
            "design.v",
            "st_rail core_supply(.a(core_rail), .b(ball_vdd));",
        ),
        ("constraints.tcl", "create_network_domain power\n"),
        (
            "constraints.tcl",
            "set_property RT_REACHABILITY_TERMINALS $rail [get_domains power]\n",
        ),
    ] {
        let file = stage.path().join(path);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains(line));
        std::fs::write(file, text.replace(line, "")).unwrap();
    }
    assert_case(&entry, "P3:", 4, "die/vdd has no source");
}

/// RT-ARCH-361 CLI composition root: the checked connector catalog of a design (the built-in
/// catalog extended by the connectors the design authors, RT-ARCH-740) that every trust root
/// admission in this command layer binds.
#[cfg(test)]
pub(crate) fn trust_connector_catalog(
    fabric: &fabric_model::FabricDef,
) -> Result<fabric_model::breakout::CheckedConnectorCatalog> {
    fabric
        .checked_connector_catalog()
        .map_err(anyhow::Error::msg)
}

/// A built graph directory reopened once (RT-ARCH-760): the graph is opened first, the sealed
/// model is read through the graph's own retained handle (its SHA-256 is cached there for the
/// lowering validation) and decoded with the root obligations, the FabricDef digest and the binary maps
/// each run once.
/// Exercise normalized publication and source-free readers through the in-process CLI.
#[cfg(all(test, unix))]
mod term_model_output_tests {
    use super::*;

    const MODEL_ENTRIES: [&str; 4] = [
        "model.sqlite",
        "trust",
        "trust/authority.json",
        "trust/model.sqlite.json",
    ];

    /// A staged copy of the hyperscale-2gw fixture at 2 halls, 2 floors, 2 spine halls and 2 rows
    /// of 2 racks: a design whose design rows the term track composes.
    fn design() -> (tempfile::TempDir, PathBuf) {
        design_at("two-gw")
    }

    /// [`design`] in a directory of the given name.
    fn design_at(name: &str) -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/hyperscale-2gw");
        let dir = root.path().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        for name in [
            "design.v",
            "components.v",
            "specifications.json",
            "constraints.tcl",
        ] {
            std::fs::copy(source.join(name), dir.join(name)).unwrap();
        }
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
        manifest["parameters"] = serde_json::json!({
            "HALLS": 2, "FLOORS": 2, "SPINE_HALLS": 2, "ROWS_PER_HALL": 2, "RACKS_PER_ROW": 2,
            "FLOOR_SCOPE": 0, "SPINE_FACES": 128
        });
        manifest["resource_budgets"] = serde_json::json!({
            "constraint_seconds": 1800,
            "constraint_commands": 50000000,
            "constraint_memory_bytes": 34359738368u64
        });
        std::fs::write(dir.join("design.json"), manifest.to_string()).unwrap();
        (root, dir.join("design.json"))
    }

    fn without_flat_expansion<R>(f: impl FnOnce() -> R) -> R {
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let out = f();
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before,
            "unexpected flat expansion on this thread"
        );
        out
    }

    fn build(input: &Path, output: &Path, policy: AuthorityPolicy) -> Result<()> {
        without_flat_expansion(|| cmd_build(input, output, false, policy, Default::default()))
    }

    fn entries(dir: &Path) -> Vec<String> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                out.push(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                );
                if path.is_dir() {
                    walk(root, &path, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out);
        out.sort();
        out
    }

    fn seal_of(dir: &Path) -> fabric_engine::model_store::Seal {
        fabric_engine::model_store::Seal::from_json(
            &std::fs::read(dir.join("trust/model.sqlite.json")).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn public_build_always_publishes_one_normalized_model() {
        let root = tempfile::tempdir().unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog");
        for (name, input) in [
            ("direct", fixtures.join("direct/design.v")),
            ("serial-bus", fixtures.join("serial-bus/design.v")),
            (
                "lane-shuffle-800g",
                crate::term_graph_tests::design("lane-shuffle-800g"),
            ),
        ] {
            let output = root.path().join(name);
            cmd_build(
                &input,
                &output,
                false,
                AuthorityPolicy::DiagnosticReview,
                Default::default(),
            )
            .unwrap();
            assert_eq!(entries(&output), MODEL_ENTRIES);
            let seal = seal_of(&output);
            assert!(seal.graph.is_none());
            let stored =
                fabric_engine::model_store::read_sealed(&output.join("model.sqlite"), &seal)
                    .unwrap();

            if name == "direct" {
                let cells = &stored.model.cells[&stored.model.root];
                let server = |name| cells.iter().find(|cell| cell.name == name).unwrap().child;
                assert_eq!(server("left"), server("right"));
                assert_eq!(stored.model.placement_counts[&server("left")], 2);
            } else if name == "serial-bus" {
                assert!(stored
                    .model
                    .placement_counts
                    .values()
                    .all(|count| *count == 1));
            } else {
                assert!(stored.instances > stored.model.terms.len() as u128);
            }
            let scratch = tempfile::tempdir().unwrap();
            crate::snapshot_compiler::rebuild_matching(
                &input,
                scratch.path(),
                Default::default(),
                &seal,
            )
            .unwrap();
        }
    }

    #[test]
    fn a_term_build_writes_the_model_its_seal_and_nothing_else() {
        let (root, input) = design();
        let output = root.path().join("out.graph");
        build(&input, &output, AuthorityPolicy::DiagnosticReview).unwrap();
        assert_eq!(entries(&output), MODEL_ENTRIES);
        let seal = seal_of(&output);
        let file = output.join("model.sqlite");
        let stored = fabric_engine::model_store::read_sealed(&file, &seal).unwrap();
        assert_eq!(
            fabric_engine::model_store::physical::seal(&file)
                .unwrap()
                .model_id,
            seal.model_id
        );
        assert!(stored.instances > 1);
        assert!(!stored.checks.is_empty(), "the report rows are stored");
        let authority: serde_json::Value =
            serde_json::from_slice(&std::fs::read(output.join("trust/authority.json")).unwrap())
                .unwrap();
        assert_eq!(
            authority["system_model_format"],
            fabric_engine::model_store::physical::FORMAT
        );
    }

    /// RT-ARCH-822: the model is a function of the design, not of the directory it sits in.
    #[test]
    fn the_model_does_not_depend_on_where_the_project_is_checked_out() {
        let (first_root, first_input) = design_at("a");
        let (second_root, second_input) =
            design_at("a-much-longer-project-directory-name/with/depth");
        assert_ne!(
            first_input.to_string_lossy().len(),
            second_input.to_string_lossy().len()
        );
        let first = first_root.path().join("out.graph");
        let second = second_root.path().join("out.graph");
        build(&first_input, &first, AuthorityPolicy::DiagnosticReview).unwrap();
        build(&second_input, &second, AuthorityPolicy::DiagnosticReview).unwrap();
        let (one, two) = (seal_of(&first), seal_of(&second));
        assert_eq!(one.model_id, two.model_id);
        assert_eq!(one.sha256, two.sha256);
        let (one_bytes, two_bytes) = (
            std::fs::read(first.join("model.sqlite")).unwrap(),
            std::fs::read(second.join("model.sqlite")).unwrap(),
        );
        assert!(one_bytes == two_bytes, "the model files differ");
        // No cell origin names the checkout.
        for root in [&first_root, &second_root] {
            let needle = root.path().to_string_lossy().into_owned();
            assert!(
                !one_bytes
                    .windows(needle.len())
                    .any(|w| w == needle.as_bytes()),
                "an absolute path is stored: {needle}"
            );
        }
    }

    #[test]
    fn a_second_build_onto_the_output_keeps_the_model_id() {
        let (root, input) = design();
        let output = root.path().join("out.graph");
        build(&input, &output, AuthorityPolicy::DiagnosticReview).unwrap();
        let first = seal_of(&output);
        build(&input, &output, AuthorityPolicy::DiagnosticReview).unwrap();
        assert_eq!(
            seal_of(&output),
            first,
            "the same sources give the same bytes"
        );
        assert_eq!(entries(&output), MODEL_ENTRIES);
        let leftovers: Vec<_> = entries(root.path())
            .into_iter()
            .filter(|name| name.starts_with('.') && !name.contains('/'))
            .collect();
        assert!(
            leftovers.is_empty(),
            "no staging or quarantine is left: {leftovers:?}"
        );
    }

    #[test]
    fn a_model_replaces_a_previous_model_and_a_companion_graph() {
        use fabric_graph::EdgeSink;
        let (root, input) = design();
        let output = root.path().join("out.graph");
        let mut builder = GraphBuilder::new(
            &output,
            TopologyMetadata {
                name: "companion".into(),
                num_vertices: 0,
                estimated_edges: 0,
            },
        )
        .unwrap();
        builder
            .set_typed_identity(
                vec![fabric_graph::HierarchyNodeSpec::new(
                    fabric_graph::HierarchyNodeId::from_stable_name("root"),
                    None,
                    fabric_graph::HierarchyKind::Datacenter,
                    0,
                    0,
                    "root",
                )],
                fabric_graph::ReachabilityScopeContract::Global,
            )
            .unwrap();
        builder.vertices_complete().unwrap();
        builder.finish().unwrap();
        assert!(output.join("meta.json").is_file());
        build(&input, &output, AuthorityPolicy::DiagnosticReview).unwrap();
        assert_eq!(entries(&output), MODEL_ENTRIES);
        let first = seal_of(&output);
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&input).unwrap()).unwrap();
        manifest["parameters"]["RACKS_PER_ROW"] = serde_json::json!(4);
        std::fs::write(&input, manifest.to_string()).unwrap();
        build(&input, &output, AuthorityPolicy::DiagnosticReview).unwrap();
        assert_eq!(entries(&output), MODEL_ENTRIES);
        assert_ne!(seal_of(&output).model_id, first.model_id);
    }

    #[test]
    fn a_foreign_file_in_the_output_refuses() {
        let (root, input) = design();
        let output = root.path().join("out.graph");
        build(&input, &output, AuthorityPolicy::DiagnosticReview).unwrap();
        std::fs::write(output.join("operator.keep"), b"keep\n").unwrap();
        let error = build(&input, &output, AuthorityPolicy::DiagnosticReview).unwrap_err();
        assert!(
            format!("{error:#}")
                .contains("is not a valid CompuTwin graph and will not be replaced"),
            "{error:#}"
        );
        assert_eq!(
            std::fs::read(output.join("operator.keep")).unwrap(),
            b"keep\n"
        );
        assert!(output.join("model.sqlite").is_file());
    }

    #[test]
    fn a_failed_build_retires_the_previous_model() {
        let (root, input) = design();
        let output = root.path().join("out.graph");
        build(&input, &output, AuthorityPolicy::DiagnosticReview).unwrap();
        let source = input.parent().unwrap().join("design.v");
        let mut text = std::fs::read_to_string(&source).unwrap();
        text.push_str("\nmodule broken(;\n");
        std::fs::write(&source, text).unwrap();
        let error = build(&input, &output, AuthorityPolicy::DiagnosticReview).unwrap_err();
        assert!(format!("{error:#}").contains("was retired"), "{error:#}");
        assert!(!output.exists());
    }

    #[test]
    fn a_post_publication_error_does_not_retire_the_output_graph() {
        let (root, input) = design();
        let output = root.path().join("out.graph");
        build(&input, &output, AuthorityPolicy::DiagnosticReview).unwrap();
        let error = cmd_build_with_publisher(
            &input,
            &output,
            false,
            AuthorityPolicy::DiagnosticReview,
            fabric_model::optical::ConstraintMode::Strict,
            |_staged, _out| anyhow::bail!("published graph retained, quarantine cleanup failed"),
        )
        .unwrap_err();
        let message = format!("{error:#}");
        assert!(
            !message.contains("was retired"),
            "publication errors must not invoke post-failure retirement: {message}"
        );
        assert!(
            output.join("model.sqlite").is_file(),
            "published or rolled-back graph at output must remain intact"
        );
    }

    /// Changed physical rows, an invalid stored graph in a historical archive and a
    /// changed file digest must each fail the corresponding certificate check.
    #[test]
    fn a_tampered_row_graph_table_or_seal_is_refused_by_name() {
        use super::validate_term::check_term_model_authority;
        use fabric_engine::model_store;
        let (root, input) = design();
        let output = root.path().join("physical.graph");
        build(&input, &output, AuthorityPolicy::RequireChecked).unwrap();
        let database = output.join(model_store::MODEL_FILE);
        let db = rusqlite::Connection::open(&database).unwrap();
        assert_eq!(
            db.execute(
                "update physical_fact set value=json_set(value,'$.name','tampered')
             where (term,collection,key)=(select term,collection,key from physical_fact
                 where collection='switches' order by term,key limit 1)",
                [],
            )
            .unwrap(),
            1
        );
        drop(db);
        let seal = model_store::physical::seal(&database).unwrap();
        std::fs::write(output.join(model_store::SEAL_FILE), seal.to_json().unwrap()).unwrap();
        let error = check_term_model_authority(&output).unwrap_err();
        let words = format!("{error:#}");
        assert!(
            words.contains("did not re-derive") && words.contains("certified model"),
            "a row altered and resealed: {words}"
        );
        // A seal altered: the file digest no longer matches.
        let (root, input) = design();
        let output = root.path().join("out.graph");
        build(&input, &output, AuthorityPolicy::RequireChecked).unwrap();
        let seal_path = output.join("trust/model.sqlite.json");
        let mut seal: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&seal_path).unwrap()).unwrap();
        let mut sha = seal["sha256"].as_str().unwrap().to_owned();
        let last = sha.pop().unwrap();
        sha.push(if last == '0' { '1' } else { '0' });
        seal["sha256"] = sha.into();
        std::fs::write(&seal_path, serde_json::to_vec(&seal).unwrap()).unwrap();
        let error = check_term_model_authority(&output).unwrap_err();
        assert!(
            format!("{error:#}").contains("integrity mismatch"),
            "{error:#}"
        );
    }

    /// RT-ARCH-1042 (decision D3): `validate --sources` admits the certificate by one rebuild
    /// from the sources, and a changed source is refused by name. Law 1: nothing of the checked
    /// path flattens the model (this thread's expansion count does not move).
    #[test]
    fn validate_with_sources_admits_the_certificate_and_a_changed_source_is_refused() {
        let flat_before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let (root, input) = design();
        let output = root.path().join("out.graph");
        build(&input, &output, AuthorityPolicy::RequireChecked).unwrap();
        let validate = |sources: Option<&Path>| {
            without_flat_expansion(|| {
                super::validate_term::validate_term_model(
                    &output,
                    sources,
                    None,
                    &[],
                    ValidateFormat::Text,
                    AuthorityPolicy::RequireChecked,
                    Default::default(),
                )
            })
        };
        validate(None).unwrap();
        validate(Some(&input)).unwrap();
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            flat_before,
            "no flat expansion at build --require-checked or at validate"
        );
        let source = input.parent().unwrap().join("design.v");
        let mut text = std::fs::read_to_string(&source).unwrap();
        text.push_str("\n// changed after the build\n");
        std::fs::write(&source, text).unwrap();
        let error = validate(Some(&input)).unwrap_err();
        let words = format!("{error:#}");
        assert!(
            words.contains("not built from these sources") || words.contains("rebuild"),
            "{words}"
        );
    }

    #[test]
    fn an_unavailable_required_check_never_mints_a_term_certificate() {
        use fabric_engine::model_store::physical;
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/board-pads");
        let temp = tempfile::tempdir().unwrap();
        let input_dir = temp.path().join("source");
        std::fs::create_dir(&input_dir).unwrap();
        for name in ["design.v", "constraints.tcl", "specifications.json"] {
            std::fs::copy(source.join(name), input_dir.join(name)).unwrap();
        }
        let input = input_dir.join("design.json");
        std::fs::copy(source.join("design.json"), &input).unwrap();

        let output = temp.path().join("diagnostic.graph");
        crate::snapshot_compiler::build_archive(&input, &output, Default::default(), false)
            .unwrap();
        write_graph_authority_metadata_with_model(
            &output,
            AuthorityOutcome::new(
                AuthorityPolicy::DiagnosticReview,
                EvidenceLevel::DiagnosticOnly,
            ),
            Some(PersistedModelFormat::Physical),
        )
        .unwrap();
        let sqlite = output.join("model.sqlite");
        let db = rusqlite::Connection::open(&sqlite).unwrap();
        assert_eq!(
            db.execute(
                "update validation set result = json_set(
                    result,
                    '$.passed', json('false'),
                    '$.details', json('{\"status\":\"not_computed\",\"reason\":\"stored cut evidence is incomplete\"}')
                 ) where json_extract(result, '$.check_name') = 'graph.no_bridges'",
                [],
            )
            .unwrap(),
            1
        );
        drop(db);
        let resealed = physical::seal(&sqlite).unwrap();
        std::fs::write(
            output.join("trust/model.sqlite.json"),
            resealed.to_json().unwrap(),
        )
        .unwrap();

        let reopened =
            physical::load_for_graph(&physical::open_sealed(&sqlite, &resealed).unwrap()).unwrap();
        let error = crate::term_certificate::require_complete_checks(&reopened)
            .and_then(|()| {
                crate::term_certificate::mint(&reopened, &resealed.model_id, &reopened).map(drop)
            })
            .unwrap_err();
        let message = format!("{error:#}");
        assert!(
            message.contains("graph.no_bridges") && message.contains("not computed"),
            "{message}"
        );
        assert!(!output.join("trust/native-design.json").exists());
        let row = reopened
            .checks
            .iter()
            .find(|row| row["check_name"] == "graph.no_bridges")
            .unwrap();
        assert_eq!(row["details"]["status"], "not_computed");
        assert_eq!(row["passed"], false);
        assert!(crate::term_graph_tests::seal_of(&output).graph.is_none());
        let validation = validate_term::validate_term_model(
            &output,
            None,
            Some("graph.no_bridges"),
            &[],
            ValidateFormat::Json,
            AuthorityPolicy::DiagnosticReview,
            Default::default(),
        );
        let error = validation.unwrap_err();
        assert!(
            format!("{error:#}").contains("stored report row graph.no_bridges differs"),
            "{error:#}"
        );
    }

    #[test]
    fn physical_site_designs_publish_checked_and_revalidate_from_sources() {
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs");
        let temp = tempfile::tempdir().unwrap();
        for name in ["board-pads", "site-to-die", "site-to-die-fursoy"] {
            let input = examples.join(name).join("design.v");
            let output = temp.path().join(format!("{name}.graph"));
            build(&input, &output, AuthorityPolicy::RequireChecked)
                .unwrap_or_else(|error| panic!("{name}: {error:#}"));
            assert!(output.join("model.sqlite").is_file(), "{name}");
            assert!(output.join("trust/native-design.json").is_file(), "{name}");
            assert_eq!(
                validate_term::check_term_model_authority(&output).unwrap(),
                EvidenceLevel::Checked,
                "{name}"
            );
            validate_term::validate_term_model(
                &output,
                Some(&input),
                Some("graph.no_bridges"),
                &[],
                ValidateFormat::Json,
                AuthorityPolicy::RequireChecked,
                Default::default(),
            )
            .unwrap_or_else(|error| panic!("{name}: {error:#}"));
        }
    }

    /// RT-ARCH-1042: `--require-checked` on a design the term entry builds takes the term track,
    /// mints the term certificate, and the authority claim stands only while it re-derives.
    #[test]
    fn require_checked_mints_the_term_certificate_and_a_tampered_one_is_refused() {
        use super::validate_term::check_term_model_authority;
        let (root, input) = design();
        let output = root.path().join("out.graph");
        build(&input, &output, AuthorityPolicy::RequireChecked).unwrap();
        let certificate_path = output.join("trust/native-design.json");
        assert!(certificate_path.is_file());
        assert!(output.join("model.sqlite").is_file());
        assert_eq!(entries(&output).len(), 5, "model + certificate entries");
        assert_eq!(
            check_term_model_authority(&output).unwrap(),
            EvidenceLevel::Checked
        );
        let original = std::fs::read_to_string(&certificate_path).unwrap();
        for (field, what) in [
            ("fabric_identity", "model id"),
            ("graph_digest", "graph digest"),
            ("source_digest", "source digest"),
            ("bindings_digest", "bindings digest"),
        ] {
            let mut value: serde_json::Value = serde_json::from_str(&original).unwrap();
            let slot = if field.ends_with("_digest") && field != "graph_digest" {
                &mut value["anchor"][field]
            } else {
                &mut value[field]
            };
            let mut text = slot.as_str().unwrap().to_owned();
            let last = text.pop().unwrap();
            let flipped = if last == '0' { '1' } else { '0' };
            *slot = format!("{text}{flipped}").into();
            std::fs::write(
                &certificate_path,
                serde_json::to_vec_pretty(&value).unwrap(),
            )
            .unwrap();
            let error = check_term_model_authority(&output).unwrap_err();
            assert!(
                format!("{error:#}").contains("the native certificate did not re-derive"),
                "{what}: {error:#}"
            );
        }
        std::fs::write(&certificate_path, original).unwrap();
        assert_eq!(
            check_term_model_authority(&output).unwrap(),
            EvidenceLevel::Checked
        );
    }

    #[test]
    fn readers_use_the_sealed_normalized_model() {
        use fabric_analysis::RoutingPolicy;
        use fabric_dev_context::service::Cancellation;

        register();
        let root = tempfile::tempdir().unwrap();
        let source_dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/site-to-die");
        let staged_source = root.path().join("authored");
        crate::term_graph_tests::copy_dir(&source_dir, &staged_source);
        let input = staged_source.join("design.json");
        let output = root.path().join("out.graph");
        build(&input, &output, AuthorityPolicy::DiagnosticReview).unwrap();
        std::fs::remove_dir_all(&staged_source).unwrap();
        assert!(
            !input.exists(),
            "readers must operate without authored sources"
        );
        assert_eq!(entries(&output), MODEL_ENTRIES);

        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        cmd_info(&output).unwrap();
        let session = crate::target::open(&output, false).unwrap();
        let description = session.describe(Cancellation::default()).unwrap();
        assert_eq!(description.value()["summary"]["devices"], 7);
        assert_eq!(description.value()["summary"]["internal_components"], 92);
        let invalid = r#"{"entity":{"kind":"device","path":"SITE/absent"}}"#;
        let missing = crate::target::one_shot_query(&session, "inspect", invalid).unwrap_err();
        let words = format!("{missing:#}");
        assert!(words.contains("unknown projection entity"), "{words}");
        cmd_trace(
            &output,
            "SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die/tx",
            "SITE/hall/row/racks[1]/rack/nodes[0]/node/board/pkg/die/rx",
            &[],
            RoutingPolicy::Any,
            false,
        )
        .unwrap();
        validate(&output, None, None).unwrap();

        let answer = crate::term_analyze::reachability_answer(&output)
            .unwrap()
            .expect("the three declared domains are present in the saved model");
        assert_eq!((answer.reachable_pairs, answer.required_pairs), (292, 292));
        assert_eq!(answer.report.fully_reachable, answer.report.compute_count);
        assert!(!answer.longest.0.is_empty());
        let (mut mismatched, _) = crate::term_analyze::load_verified_with_seal(&output).unwrap();
        let (_, data) = mismatched
            .model
            .rows
            .iter_mut()
            .find(|(key, _)| {
                key.table == fabric_model::normalized::Table::DomainDecls
                    && key.key == "listed:domain:data"
            })
            .unwrap();
        data["members"][0] = serde_json::json!("SITE/feed/out");
        assert!(
            crate::term_analyze::reachability_from_model(&mismatched, false, RoutingPolicy::Any)
                .unwrap()
                .is_none(),
            "a terminal from another domain was counted as a data peer"
        );
        cmd_analyze(&output, true, false, false, None, RoutingPolicy::Any).unwrap();
        cmd_simulate(
            Some(output.clone()),
            None,
            vec!["SITE/hall/row/racks[0]/rack/nodes[0]/node/board/rx_to_cap".into()],
            None,
            Vec::new(),
            None,
            1,
            RoutingPolicy::Any,
            false,
            false,
        )
        .unwrap();
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn reduced_hyperscale_reads_degrees_from_the_sealed_model() {
        register();
        let (root, input) = design();
        let output = root.path().join("out.graph");
        build(&input, &output, AuthorityPolicy::DiagnosticReview).unwrap();
        assert_eq!(entries(&output), MODEL_ENTRIES);

        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let report = crate::info::served(&output).unwrap();
        assert!(report.refused.is_empty(), "{:?}", report.refused);
        // Independent GraphIR of the same reduced source and parameters.
        assert_eq!(report.lines[1], "  Vertices: 40016");
        assert_eq!(report.lines[2], "  Edges: 52992");
        assert!(report
            .lines
            .iter()
            .any(|line| line == "Reachability: domains 32, compute endpoints 4608"));
        assert!(report
            .lines
            .ends_with(&crate::cmd::degree_lines(1, 72, 2.65)));
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    /// `validate` of a directory (RT-ARCH-814 step 7v), with the given `--sources`.
    fn validate(dir: &Path, sources: Option<&Path>, checks: Option<&str>) -> Result<()> {
        cmd_validate(
            dir,
            checks.map(str::to_owned),
            &[],
            ValidateFormat::Text,
            None,
            AuthorityPolicy::DiagnosticReview,
            Default::default(),
            sources,
        )
    }

    /// `validate` re-derives the model from its sources, under the budget the model was built
    /// under, and says so in words when the sources are not the ones the model was built from.
    #[test]
    fn validate_from_sources_passes_for_the_same_sources_and_fails_for_changed_ones() {
        let (root, input) = design();
        let output = root.path().join("out.graph");
        build(&input, &output, AuthorityPolicy::DiagnosticReview).unwrap();
        validate(&output, None, None).unwrap();
        without_flat_expansion(|| validate(&output, Some(&input), None)).unwrap();
        validate(&output, Some(&input), None).unwrap();
        // One changed parameter: another model.
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&input).unwrap()).unwrap();
        manifest["parameters"]["RACKS_PER_ROW"] = serde_json::json!(4);
        std::fs::write(&input, manifest.to_string()).unwrap();
        let error = without_flat_expansion(|| validate(&output, Some(&input), None)).unwrap_err();
        let id = seal_of(&output).model_id;
        let words = format!("{error:#}");
        assert!(
            words.starts_with(&format!(
                "the model was not built from these sources: model id {id}, sources give sha256:"
            )),
            "{words}"
        );
        // Source admission stays on the same producer even without a restricted flat budget.
        let default_error = validate(&output, Some(&input), None).unwrap_err();
        assert_eq!(format!("{default_error:#}"), words);
    }

    #[test]
    fn validate_selected_checks_report_the_typed_scope_and_unknown_names() {
        // NanoDC is a valid mixed-media model. The switch-removal option has
        // a NIC-only scope requirement, enforced by the saved reader.
        let authored = tempfile::tempdir().unwrap();
        let source = crate::term_graph_tests::design("nanodc-mixed-media");
        crate::term_graph_tests::copy_dir(source.parent().unwrap(), authored.path());
        let input = authored.path().join("design.v");
        let root = tempfile::tempdir().unwrap();
        let output = root.path().join("out.graph");
        build(&input, &output, AuthorityPolicy::DiagnosticReview).unwrap();
        authored.close().unwrap();
        assert!(!input.exists());
        let name = fabric_validate::graph::FabricOnlyNMinus1Resilience::DESCRIPTOR.name();
        let words = format!("{:#}", validate(&output, None, Some(name)).unwrap_err());
        assert!(
            words.contains("persisted graph failed validation: graph.fabric_only_n_minus_1_resilience (1 failed)"),
            "{words}"
        );
        // A name filter over the stored rows is the same meaning as on a flat model.
        validate(&output, None, Some("graph.no_bridges")).unwrap();
        let words = format!(
            "{:#}",
            validate(&output, None, Some("nonsense")).unwrap_err()
        );
        assert!(words.contains("unknown check name 'nonsense'"), "{words}");
    }

    #[test]
    fn sources_of_a_non_model_dir_or_a_design_are_an_error() {
        let (root, input) = design();
        let non_model = root.path().join("other.graph");
        std::fs::create_dir(&non_model).unwrap();
        for target in [&non_model, &input] {
            let words = format!("{:#}", validate(target, Some(&input), None).unwrap_err());
            assert!(
                words.starts_with("--sources is for a sealed term model"),
                "{words}"
            );
        }
    }
}
