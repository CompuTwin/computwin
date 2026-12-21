use super::*;

pub(crate) struct ViewSession {
    /// The fabric of a session with a sealed term model's flat view (RT-ARCH-833 piece R4c).
    pub(crate) expanded_fabric: Option<fabric_model::FabricDef>,
    /// Where the admitted sealed model pair was written; only with
    /// `--output-dir`. The server itself serves the in-memory model.
    pub(crate) system_model_path: Option<PathBuf>,
    /// Authoritative reachability contract retained from source resolution.
    pub(crate) reachability_scope: Option<fabric_graph::ReachabilityScopeContract>,
    /// The built graph a graph-directory input was validated against.
    pub(crate) persisted_graph: Option<fabric_viewer::state::PersistedGraph>,
    /// The sealed term model the viewer answers by address from (RT-ARCH-1039).
    pub(crate) term: Option<std::sync::Arc<fabric_viewer::term::TermModel>>,
}

pub(crate) fn cmd_view(
    input: &Path,
    output_dir: Option<PathBuf>,
    port: u16,
    threads: Option<usize>,
    launch: fabric_viewer::desktop::ViewerLaunchOptions,
) -> Result<()> {
    // Record the launcher before anything slow, so its exit during
    // preparation is still noticed once the server runs.
    let idle_timeout = launch.effective_idle_timeout();
    let watch_launcher = launch.launcher_to_watch();
    if launch.exit_on_stdin_close {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            // Establish an exclusive group before native preparation can spawn
            // Yosys/Tcl children. The shared guardian only signals its own live
            // group, so parent loss cannot target a reused or unrelated PID.
            if rustix::process::getsid(None)? != rustix::process::getpid() {
                rustix::process::setsid()
                    .context("Failed to isolate the app-owned backend session")?;
            }
            // The backend stops by itself on stdin EOF and removes its
            // temporary files; the guardian kills it only if it has not
            // exited after the grace (for example when stopped).
            fabric_process_guard::arm_worker_parent_guard_with_grace(
                std::time::Duration::from_secs(3),
            )
            .context("Failed to guard the app-owned backend lifetime pipe")?;
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        anyhow::bail!("app-owned backend lifetime protection is unavailable on this platform");
    }
    if let Some(path) = &launch.editor_session {
        let path = path
            .canonicalize()
            .context("Cannot open editor viewer session")?;
        let desktop = fabric_viewer::desktop::DesktopLaunch::discover()?;
        let mut arguments = vec!["--port".to_string(), port.to_string()];
        if let Some(directory) = &output_dir {
            arguments.extend([
                "--output-dir".to_string(),
                directory.to_string_lossy().into_owned(),
            ]);
        }
        if let Some(count) = threads {
            arguments.extend(["--threads".to_string(), count.to_string()]);
        }
        return desktop.run_editor_session(&path, &arguments);
    }
    fabric_viewer::server::configure_threads(threads)?;
    // Bind before the (possibly long) preparation, so a held port fails at once.
    let listener = fabric_viewer::server::bind_loopback(port)?;
    let desktop = if launch.no_open {
        None
    } else {
        Some(fabric_viewer::desktop::DesktopLaunch::discover()?)
    };
    info!("Preparing viewer input from {:?}", input);
    let start = Instant::now();
    let session = prepare_view_session(input, output_dir)?;

    if let Some(path) = &session.system_model_path {
        println!("Viewer system input written to {}", path.display());
    }
    println!(
        "Prepared viewer input in {:.2}s",
        start.elapsed().as_secs_f64()
    );
    let server = fabric_viewer::server::ViewerServerConfig {
        desktop,
        session_file: launch.session_file,
        source_input: Some(
            input
                .canonicalize()
                .context("Failed to resolve viewer input path")?,
        ),
        listener: Some(listener),
        expanded_fabric: session.expanded_fabric,
        reachability_scope: session.reachability_scope,
        persisted_graph: session.persisted_graph,
        term: session.term,
        stop_on_stdin_eof: launch.exit_on_stdin_close,
        idle_timeout,
        watch_launcher,
        ..Default::default()
    };

    fabric_viewer::server::serve_blocking(server)
}

pub(crate) fn prepare_view_session(
    input: &Path,
    output_dir: Option<PathBuf>,
) -> Result<ViewSession> {
    let explicit_model = !input.is_dir()
        && input
            .file_name()
            .is_some_and(|name| name == crate::term_graph::MODEL_FILE);
    if explicit_model || crate::term_graph::is_sealed_term_model(input) {
        return crate::term_view::prepare_term_view(input, output_dir, true);
    }

    if is_verilog_project(input) {
        let scratch = tempfile::tempdir()?;
        let staged = scratch.path().join("model.graph");
        build::build_physical_archive(
            input,
            &staged,
            false,
            AuthorityPolicy::DiagnosticReview,
            fabric_model::optical::ConstraintMode::Strict,
        )?;
        return crate::term_view::prepare_term_view(&staged, output_dir, false);
    }

    anyhow::bail!(
        "view: '{}' is not a native input. Pass a Verilog project (design.v or design.json), \
         a built graph directory, or a sealed model.sqlite",
        input.display()
    )
}

#[cfg(test)]
mod verilog_viewer_authoring_tests {
    use super::*;

    fn yaml_or_starlark_files(root: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(directory) = pending.pop() {
            for entry in std::fs::read_dir(&directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else if path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| {
                        ["yaml", "yml", "star"]
                            .iter()
                            .any(|retired| extension.eq_ignore_ascii_case(retired))
                    })
                {
                    found.push(path);
                }
            }
        }
        found
    }

    #[test]
    fn build_inspect_and_view_session_write_no_yaml_or_starlark() {
        use fabric_engine::model_store::{self, MODEL_FILE, SEAL_FILE};

        let input = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/minimal-leaf-spine/design.v");
        let work = tempfile::tempdir().unwrap();
        let graph = work.path().join("minimal.graph");
        cmd_build(
            &input,
            &graph,
            true,
            AuthorityPolicy::DiagnosticReview,
            Default::default(),
        )
        .unwrap();
        cmd_inspect(&input).unwrap();
        cmd_inspect(&graph).unwrap();
        let view_dir = work.path().join("view");
        let session = prepare_view_session(&input, Some(view_dir.clone())).unwrap();
        assert_eq!(session.system_model_path, Some(view_dir.join(MODEL_FILE)));
        let seal = model_store::Seal::from_json(&std::fs::read(view_dir.join(SEAL_FILE)).unwrap())
            .unwrap();
        model_store::physical::open_sealed(&view_dir.join(MODEL_FILE), &seal).unwrap();
        let reopened = prepare_view_session(&view_dir.join(MODEL_FILE), None).unwrap();
        assert!(reopened.term.is_some());
        assert!(reopened.expanded_fabric.is_none());
        assert!(reopened.persisted_graph.is_none());
        let saved_dir = work.path().join("saved-view");
        let saved = prepare_view_session(&graph, Some(saved_dir.clone())).unwrap();
        assert_eq!(saved.system_model_path, Some(saved_dir.join(MODEL_FILE)));
        assert!(saved.term.is_some());
        assert!(saved.persisted_graph.is_none());
        assert!(saved.expanded_fabric.is_none());
        for relative in [MODEL_FILE, SEAL_FILE] {
            assert_eq!(
                std::fs::read(graph.join(relative)).unwrap(),
                std::fs::read(saved_dir.join(relative)).unwrap(),
                "{relative}"
            );
        }
        let unsaved = prepare_view_session(&input, None).unwrap();
        assert_eq!(unsaved.system_model_path, None);
        for root in [&graph, &view_dir, &saved_dir] {
            assert!(
                yaml_or_starlark_files(root).is_empty(),
                "{} contains retired-format files: {:?}",
                root.display(),
                yaml_or_starlark_files(root)
            );
        }
    }

    #[test]
    fn non_native_view_input_names_the_native_inputs() {
        let work = tempfile::tempdir().unwrap();
        let legacy = work.path().join("legacy.intent.yaml");
        std::fs::write(&legacy, "version: \"2\"\n").unwrap();
        let error = match prepare_view_session(&legacy, Some(work.path().join("out"))) {
            Ok(_) => panic!("YAML input must not be accepted"),
            Err(error) => format!("{error:#}"),
        };
        for native in ["design.v", "design.json", "graph directory", "model.sqlite"] {
            assert!(error.contains(native), "{error}");
        }
    }
    #[test]
    fn viewer_serves_the_direct_cable_from_source_and_the_saved_model() {
        let input = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/direct/design.v");
        let root = tempfile::tempdir().unwrap();
        let output = root.path().join("view");
        let session = prepare_view_session(&input, Some(output.clone())).unwrap();
        let model = output.join(crate::term_graph::MODEL_FILE);
        assert_eq!(session.system_model_path.as_ref(), Some(&model));
        let seal = fabric_engine::model_store::Seal::from_json(
            &std::fs::read(output.join(crate::term_graph::SEAL_FILE)).unwrap(),
        )
        .unwrap();
        fabric_engine::model_store::physical::open_sealed(&model, &seal).unwrap();
        assert_eq!(
            fabric_engine::model_store::physical::seal(&model)
                .unwrap()
                .model_id,
            seal.model_id
        );
        assert_direct_term_view(session.term.as_ref().unwrap());
        assert!(session.expanded_fabric.is_none());
        assert!(session.persisted_graph.is_none());

        let saved = root.path().join("saved.graph");
        cmd_build(
            &input,
            &saved,
            false,
            AuthorityPolicy::DiagnosticReview,
            Default::default(),
        )
        .unwrap();
        let reopened = prepare_view_session(&saved, None).unwrap();
        assert_eq!(reopened.system_model_path, None);
        assert_direct_term_view(reopened.term.as_ref().unwrap());

        let explicit = saved.join(crate::term_graph::MODEL_FILE);
        let export = root.path().join("existing");
        std::fs::create_dir(&export).unwrap();
        std::fs::write(export.join("sentinel"), "keep").unwrap();
        let detached = prepare_view_session(&explicit, Some(export.clone())).unwrap();
        assert_eq!(
            detached.system_model_path.as_ref(),
            Some(&export.join(crate::term_graph::MODEL_FILE))
        );
        assert_eq!(std::fs::read(export.join("sentinel")).unwrap(), b"keep");
        assert_eq!(
            std::fs::read(export.join(crate::term_graph::MODEL_FILE)).unwrap(),
            std::fs::read(&explicit).unwrap()
        );
        assert!(detached.persisted_graph.is_none());
        assert_direct_term_view(detached.term.as_ref().unwrap());

        let mut tampered = std::fs::read(&explicit).unwrap();
        let middle = tampered.len() / 2;
        tampered[middle] ^= 0x01;
        std::fs::write(&explicit, tampered).unwrap();
        let refused = root.path().join("unverified");
        let error = prepare_view_session(&explicit, Some(refused.clone()))
            .err()
            .expect("tampered viewer model must fail");
        assert!(
            format!("{error:#}").contains("integrity mismatch"),
            "{error:#}"
        );
        assert!(!refused.exists());
    }

    fn assert_direct_term_view(term: &fabric_viewer::term::TermModel) {
        let cables = term.cables(&Default::default()).unwrap();
        assert_eq!(cables["records"]["cables"].as_array().unwrap().len(), 1);
        assert_eq!(cables["records"]["cables"][0]["id"], "cable");
        let layout = term.layout(&Default::default()).unwrap();
        let unplaced: Vec<_> = layout["records"]["unplaced_devices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["path"].as_str().unwrap())
            .collect();
        assert_eq!(unplaced, ["left", "right"]);
        assert!(layout["records"]["racks"].as_array().unwrap().is_empty());
    }

    #[test]
    fn viewer_rack_layouts_include_translated_nested_equipment() {
        let input = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/riscv-hall/design.v");
        let session = prepare_view_session(&input, None).unwrap();
        let model = session.term.as_ref().unwrap();
        let row = "DC/hall/rows[3]/row";
        let rack = format!("{row}/racks[7]/p22/rack");
        for (scope, count) in [("DC/hall", 42), (row, 10), (rack.as_str(), 1)] {
            let query = fabric_viewer::term_scope::ScopeQuery {
                scope: Some(scope.into()),
                interior: true,
                ..Default::default()
            };
            let layout = model.layout(&query).unwrap();
            let racks = layout["interior"]["rack_layouts"]
                .as_array()
                .expect("include the visible cabinets");
            assert_eq!(racks.len(), count);
            let contents = &racks.iter().find(|r| r["address"] == rack).unwrap()["records"];
            let devices = contents["devices"].as_array().unwrap();
            assert_eq!(devices.len(), 4);
            for (i, device) in devices.iter().enumerate() {
                assert_eq!(
                    device["path"],
                    format!("trays[{}]/tray/boards[{}]/computer", i / 2, i % 2)
                );
                assert_eq!(device["rack_id"], "");
                assert_eq!(
                    device["owner"],
                    format!("{rack}/{}", device["path"].as_str().unwrap())
                );
                let center = &device["bounds"]["center"];
                assert!(
                    (center["x"].as_f64().unwrap() - 5.6).abs() < 1e-6,
                    "{device}"
                );
                assert!(
                    (center["z"].as_f64().unwrap() - 9.0).abs() < 1e-6,
                    "{device}"
                );
                assert!((center["y"].as_f64().unwrap() - (i as f64 + 0.5) * 0.088).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn rack_to_chip_native_model_initializes_viewer_and_retains_all_cables() {
        let input = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/rack-to-chip/design.v");
        let session = prepare_view_session(&input, None).unwrap();
        let term = session
            .term
            .as_ref()
            .expect("rack-to-chip initializes native term viewer");
        let layout = term
            .layout(&fabric_viewer::term_scope::ScopeQuery {
                scope: Some("rack".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            layout["records"]["racks"][0]["position_kind"], "diagram",
            "viewer must distinguish generated rack arrangement from authored physical coordinates"
        );
        let root_base = term.base(&Default::default()).unwrap();
        let switches: u64 = root_base["counts"]["switch"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let computes: u64 = root_base["counts"]["computer"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(switches + computes, 12);
        assert!(layout.get("interior").is_none());
        let socket = "rack/servers[4]/host/hardware/sockets[0]/socket";
        let inside = term
            .layout(&fabric_viewer::term_scope::ScopeQuery {
                scope: Some(socket.into()),
                interior: true,
                ..Default::default()
            })
            .unwrap();
        let view = &inside["interior"];
        assert_eq!(view["owner"], "rack/servers[4]/host");
        assert_eq!(view["chain"][1]["address"], view["owner"]);
        assert_eq!(view["chain"][3]["address"], socket);
        assert_eq!(view["chain"][3]["kind"], "socket");
        let parts = view["components"].as_array().unwrap();
        assert!(parts.iter().all(|p| p["id"]
            .as_str()
            .unwrap()
            .starts_with("hardware/sockets[0]/socket")));
        assert!(parts.iter().any(|p| p["kind"] == "gpu_package"));
        assert!(view["links"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["medium"] == "ddr"));
        let cables = term.cables(&Default::default()).unwrap();
        assert_eq!(cables["counts"]["cable"], "24");
    }
}
