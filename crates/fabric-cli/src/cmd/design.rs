use super::*;

pub(crate) fn cmd_design(
    input: &Path,
    workspace_path: &Path,
    name_override: Option<String>,
    full_report: bool,
    authority_policy: AuthorityPolicy,
) -> Result<()> {
    let full_report = full_report || crate::VERBOSE.load(std::sync::atomic::Ordering::Relaxed);
    info!(
        "Saving design from {:?} to workspace {:?}",
        input, workspace_path
    );
    let start = Instant::now();

    let state = load_native_workspace_state("design", input, authority_policy, full_report)?;
    let name = name_override.unwrap_or_else(|| state.name());
    let workspace = save_workspace_revision(
        workspace_path,
        &name,
        &state,
        "design",
        None,
        AuthorityOutcome::new(authority_policy, EvidenceLevel::DiagnosticOnly),
    )?;
    println!(
        "Design saved to workspace {:?} in {:.2}s",
        workspace_path,
        start.elapsed().as_secs_f64()
    );
    println!(
        "System model: {}",
        workspace.root.join("desired/model.sqlite").display()
    );
    println!("Scope: diagnostic engineering review.");
    // The same defaults as `artifacts`: the workspace `fabric.workspace`, output inside it.
    let workspace_flag = if workspace_path == Path::new("fabric.workspace") {
        String::new()
    } else {
        format!(" --workspace {}", shell_path(workspace_path))
    };
    println!(
        "Export cable schedule and BOM to {}:\n  {} artifacts{workspace_flag}",
        workspace_path.join("artifacts").display(),
        shell_executable(),
    );
    Ok(())
}

#[cfg(test)]
mod design_decode_tests {
    use super::*;

    fn saved_project(dir: &Path) {
        let input = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/direct/design.v");
        cmd_build(
            &input,
            dir,
            false,
            AuthorityPolicy::DiagnosticReview,
            Default::default(),
        )
        .unwrap();
    }

    #[test]
    fn design_admits_a_saved_physical_model_by_directory_or_explicit_file() {
        crate::cmd::register();
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("model.graph");
        saved_project(&project);
        let model = project.join("model.sqlite");
        let seal = project.join("trust/model.sqlite.json");
        let document = std::fs::read(&model).unwrap();
        let integrity = std::fs::read(&seal).unwrap();
        for (input, label) in [(&project, "directory"), (&model, "file")] {
            let workspace = tmp.path().join(label);
            cmd_design(
                input,
                &workspace,
                None,
                false,
                AuthorityPolicy::DiagnosticReview,
            )
            .unwrap();
            assert!(workspace.join("desired/model.sqlite").is_file());
            assert_eq!(
                std::fs::read(workspace.join("desired/model.sqlite")).unwrap(),
                document
            );
        }
        assert_eq!(std::fs::read(model).unwrap(), document);
        assert_eq!(std::fs::read(seal).unwrap(), integrity);
    }

    #[test]
    fn design_from_a_tampered_saved_project_fails_closed() {
        crate::cmd::register();
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("model.graph");
        saved_project(&project);
        let path = project.join("model.sqlite");
        let mut bytes = std::fs::read(&path).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 0x01;
        std::fs::write(&path, bytes).unwrap();
        let workspace = tmp.path().join("ws");
        let error = cmd_design(
            &project,
            &workspace,
            None,
            false,
            AuthorityPolicy::DiagnosticReview,
        )
        .unwrap_err();
        assert!(
            format!("{error:#}").contains("integrity mismatch"),
            "{error:#}"
        );
        assert!(!workspace.exists());
    }
}
