use super::*;

/// A workspace made of a sealed term project gives the outputs of the workspace made of the flat
/// project of the same design (RT-ARCH-833 R3). The term projects are built in process from the
/// example designs, with the default bound recorded as the build's expansion budget.
#[cfg(test)]
mod workspace_term_model_tests {
    use super::*;
    use fabric_workspace::timeline::{change, TimelineStore};

    const DESIGNS: [&str; 3] = [
        "lane-shuffle-800g",
        "lane-shuffle-two-stage",
        "striped-row-800g",
    ];

    /// RT-ARCH-1036 law 2: no placement is walked while the test runs when `exact`; otherwise the
    /// number walked is reported.
    struct NoWalks {
        before: u64,
        exact: bool,
    }

    impl NoWalks {
        fn new(exact: bool) -> Self {
            Self {
                before: fabric_reconcile::term_diff::route_walks(),
                exact,
            }
        }
    }

    impl Drop for NoWalks {
        fn drop(&mut self) {
            let walked = fabric_reconcile::term_diff::route_walks() - self.before;
            if self.exact && !std::thread::panicking() {
                assert_eq!(walked, 0, "a placement was walked");
            } else {
                eprintln!("route walks in this test: {walked}");
            }
        }
    }

    fn example(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs")
            .join(name)
            .join("design.json")
    }

    /// The term project of a design: the term entry's build, the default bound recorded, written
    /// as `build` writes a sealed term model.
    fn term_project(name: &str, output: &Path) -> Result<()> {
        cmd_build(
            &example(name),
            output,
            false,
            AuthorityPolicy::DiagnosticReview,
            Default::default(),
        )
    }

    fn load_stored(project: &Path) -> fabric_engine::model_store::StoredModel {
        let (_, db) = fabric_engine::model_store::physical::open_archive(project).unwrap();
        fabric_engine::model_store::physical::load_for_graph(&db).unwrap()
    }

    fn build_and_load_stored(source: &Path) -> fabric_engine::model_store::StoredModel {
        let dir = tempfile::tempdir().unwrap();
        crate::snapshot_compiler::build_archive(source, dir.path(), Default::default(), false)
            .unwrap();
        load_stored(dir.path())
    }

    fn design(project: &Path, workspace: &Path) -> Result<()> {
        cmd_design(
            project,
            workspace,
            None,
            false,
            AuthorityPolicy::DiagnosticReview,
        )
    }

    fn artifacts(workspace: &Path, output: &Path) -> Result<()> {
        cmd_artifacts(
            &workspace.to_path_buf(),
            &output.to_path_buf(),
            true,
            true,
            true,
            true,
            false,
            false,
            false,
            None,
            None,
            AuthorityPolicy::DiagnosticReview,
        )
    }

    /// Every file under `dir`, relative, with its bytes.
    fn tree(dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
        let mut found = std::collections::BTreeMap::new();
        let mut pending = vec![dir.to_path_buf()];
        while let Some(directory) = pending.pop() {
            for entry in std::fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    found.insert(
                        path.strip_prefix(dir)
                            .unwrap()
                            .to_string_lossy()
                            .into_owned(),
                        std::fs::read(&path).unwrap(),
                    );
                }
            }
        }
        found
    }

    struct BuiltWorkspace {
        _root: tempfile::TempDir,
        project: PathBuf,
        term: PathBuf,
    }

    fn built_workspace(name: &str) -> BuiltWorkspace {
        register();
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("term.graph");
        term_project(name, &project).unwrap();
        let term = root.path().join("term.ws");
        design(&project, &term).unwrap();
        BuiltWorkspace {
            _root: root,
            project,
            term,
        }
    }

    fn files_of(workspace: &Path) -> Vec<String> {
        // `authority.json` is the workspace's authority record.
        tree(&workspace.join("desired"))
            .into_keys()
            .filter(|file| file != "authority.json")
            .collect()
    }

    #[test]
    fn the_artifact_set_from_a_term_workspace_is_byte_identical_to_the_flat_one() {
        for name in DESIGNS {
            let built = built_workspace(name);
            assert_eq!(
                files_of(&built.term),
                ["model.sqlite", "trust/model.sqlite.json"],
                "{name}"
            );
            let stored = load_stored(&built.project);
            let fabric = fabric_engine::build::expand::expand_stored(&stored).unwrap();
            let oracle = crate::cmd::validated_workspace_view(&fabric, "artifact oracle").unwrap();
            let oracle_out = built.project.join("oracle-artifacts");
            std::fs::create_dir_all(&oracle_out).unwrap();
            fabric_artifacts::generate_validated_bom(&oracle, &oracle_out).unwrap();
            fabric_artifacts::generate_validated_cable_schedule(&oracle, &oracle_out).unwrap();
            fabric_artifacts::generate_validated_cable_labels(&oracle, &oracle_out).unwrap();
            fabric_artifacts::generate_validated_panel_face_sheets(&oracle, &oracle_out).unwrap();
            let oracle_files = tree(&oracle_out);

            let term_out = built.term.join("artifacts");
            let before = fabric_engine::model_store::flat_expansions_on_this_thread();
            artifacts(&built.term, &term_out).unwrap();
            assert_eq!(
                fabric_engine::model_store::flat_expansions_on_this_thread(),
                before,
                "{name}: artifact export must not expand flat fabric"
            );
            let term_files = tree(&term_out);
            assert!(!term_files.is_empty(), "{name}");
            for (file, expected_bytes) in &oracle_files {
                assert_eq!(&term_files[file], expected_bytes, "{name}: {file}");
            }
            let manifest: serde_json::Value =
                serde_json::from_slice(&term_files["computwin-artifact-set.v1.json"]).unwrap();
            assert!(
                manifest["inputs"]["materialized_view"]["digest"]
                    .as_str()
                    .is_some_and(|d| !d.is_empty()),
                "{name}: upstream digest names the sealed model"
            );
            let ws = Workspace::open(&built.term).unwrap();
            let state = ws.load_desired().unwrap();
            let term = state.term_model().unwrap();
            let path = built.term.join("desired/model.sqlite");
            assert_eq!(term.model_bytes(), std::fs::read(&path).unwrap());
            cmd_verify_artifacts(&term_out, None, Some(&built.term)).unwrap();
        }
    }

    #[test]
    fn a_detached_sqlite_file_exports_the_flat_artifacts_without_expansion() {
        use fabric_engine::model_store::{flat_expansions_on_this_thread, MODEL_FILE, SEAL_FILE};
        use std::fs;

        register();
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        let term_graph = root.join("term.graph");
        term_project("lane-shuffle-800g", &term_graph).unwrap();
        let dir_workspace = root.join("dir.workspace");
        design(&term_graph, &dir_workspace).unwrap();
        let dir_out = root.join("dir.artifacts");
        artifacts(&dir_workspace, &dir_out).unwrap();

        let detached = root.join("detached model");
        fs::create_dir_all(detached.join("trust")).unwrap();
        for file in [MODEL_FILE, SEAL_FILE] {
            fs::copy(term_graph.join(file), detached.join(file)).unwrap();
        }
        fs::remove_dir_all(&term_graph).unwrap();
        let term_workspace = root.join("term.workspace");
        let term_out = root.join("term.artifacts");
        let before = flat_expansions_on_this_thread();
        design(&detached.join(MODEL_FILE), &term_workspace).unwrap();
        artifacts(&term_workspace, &term_out).unwrap();
        let left = tree(&dir_out);
        let right = tree(&term_out);
        assert_eq!(
            left.keys().collect::<Vec<_>>(),
            right.keys().collect::<Vec<_>>()
        );
        for (file, bytes) in left {
            if file != "computwin-artifact-set.v1.json"
                && file != "validated_materialized_bom.receipt.json"
            {
                assert_eq!(bytes, right[&file], "{file}");
            }
        }
        for file in [MODEL_FILE, SEAL_FILE] {
            assert_eq!(
                fs::read(detached.join(file)).unwrap(),
                fs::read(term_workspace.join("desired").join(file)).unwrap()
            );
        }
        cmd_verify_artifacts(&term_out, None, Some(&term_workspace)).unwrap();
        cmd_verify_artifacts(&dir_out, None, Some(&dir_workspace)).unwrap();
        assert_eq!(flat_expansions_on_this_thread(), before);

        let seal = detached.join(SEAL_FILE);
        let original = fs::read(&seal).unwrap();
        fs::remove_file(&seal).unwrap();
        let missing_workspace = root.join("missing.workspace");
        let error = design(&detached.join(MODEL_FILE), &missing_workspace).unwrap_err();
        assert!(
            format!("{error:#}").contains("no integrity seal"),
            "{error:#}"
        );
        assert!(!missing_workspace.exists());

        fs::write(&seal, original).unwrap();
        let path = detached.join(MODEL_FILE);
        let mut tampered = fs::read(&path).unwrap();
        tampered[100] ^= 1;
        fs::write(&path, tampered).unwrap();
        let invalid_workspace = root.join("invalid.workspace");
        let error = design(&path, &invalid_workspace).unwrap_err();
        assert!(
            format!("{error:#}").contains("integrity mismatch"),
            "{error:#}"
        );
        assert!(!invalid_workspace.exists());
    }

    /// `design` of a source design writes the sealed term model into the workspace.
    #[test]
    fn design_of_a_source_design_saves_the_sealed_term_model() {
        crate::cmd::register();
        let source = example(DESIGNS[0]);
        let scratch = tempfile::tempdir().unwrap();
        let workspace = scratch.path().join("ws");
        design(&source, &workspace).unwrap();
        assert_eq!(
            files_of(&workspace),
            ["model.sqlite", "trust/model.sqlite.json"]
        );
        let state = Workspace::open(&workspace)
            .unwrap()
            .current_desired_state()
            .unwrap()
            .unwrap();
        assert!(state.term_model().is_some());
    }

    #[test]
    fn plan_and_gather_on_a_term_workspace_equal_the_flat_workspace() {
        let _no_walks = NoWalks::new(true);
        use fabric_reconcile::{receipt::ReconcilePolicy, ReconcileOptions};
        for name in DESIGNS {
            let built = built_workspace(name);
            let stored = load_stored(&built.project);
            let fabric = fabric_engine::build::expand::expand_stored(&stored).unwrap();
            // Gathering reads the exact desired-state co-constraints.
            let cutsheet = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples/cutsheets/sample_cutsheet.csv");
            let devices = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples/cutsheets/sample_devices.json");
            cmd_gather(
                Some(&cutsheet),
                &built.term,
                "csv",
                None,
                None,
                None,
                None,
                None,
                Vec::new(),
                None,
                Some(devices),
                "gathered",
                Some(CableMedium::Fiber),
                Vec::new(),
                Default::default(),
            )
            .unwrap();
            let as_of = fabric_reconcile::Evidence::import_now("clock").last_seen;
            let policy = ReconcilePolicy {
                lens: fabric_reconcile::Lens::Mixed,
                link_scope: fabric_reconcile::ReconcileLinkScope::ExternalOnly,
                stale_days: 30,
            };
            let ws = Workspace::open(&built.term).unwrap();
            let observed = ws.load_latest_observed().unwrap().unwrap();
            let plan_doc = ws.mint_plan(policy.clone(), as_of).unwrap();
            cmd_plan(&built.term, "mixed", 30, false).unwrap();

            let expected = fabric_reconcile::reconcile_at(
                &fabric,
                &observed,
                &ReconcileOptions {
                    lens: policy.lens,
                    stale_days: policy.stale_days,
                },
                policy.link_scope,
                as_of,
            );
            let term_state = Workspace::open(&built.term)
                .unwrap()
                .load_desired()
                .unwrap();
            let resolver =
                crate::term_resolver::resolver(term_state.term_model().unwrap().facts()).unwrap();
            assert_eq!(
                emitted(&expected),
                unfolded(plan_doc.plan(), &*resolver),
                "{name}"
            );

            cmd_plan(&built.term, "mixed", 30, true).unwrap();
            let rendered = built.term.join("rendered");
            cmd_render_artifacts(
                &built.term,
                &rendered,
                false,
                AuthorityPolicy::DiagnosticReview,
            )
            .unwrap();
            let rendered_files = tree(&rendered);
            for expected_file in [
                "computwin-artifact-set.v1.json",
                "work_orders.csv",
                "validated_materialized_bom.receipt.json",
                "bom.csv",
            ] {
                assert!(
                    rendered_files.contains_key(expected_file),
                    "{name}: missing {expected_file}"
                );
            }
            cmd_verify_artifacts(&rendered, None, Some(&built.term)).unwrap();
        }
    }

    #[test]
    fn a_term_plan_unfolded_equals_the_flat_plan() {
        let _no_walks = NoWalks::new(true);
        use fabric_reconcile::{
            receipt::ReconcilePolicy, Evidence, Lens, ObservedLink, ObservedTopology,
            ReconcileLinkScope, ReconcileOptions,
        };
        register();
        let flat_views = fabric_engine::model_store::flat_expansions_on_this_thread;
        let as_of = fabric_reconcile::Evidence::import_now("clock").last_seen;
        let policy = ReconcilePolicy {
            lens: Lens::Mixed,
            link_scope: ReconcileLinkScope::ExternalOnly,
            stale_days: 30,
        };
        let fixtures: Vec<_> = DESIGNS
            .into_iter()
            .map(|name| {
                let built = built_workspace(name);
                let fabric =
                    fabric_engine::build::expand::expand_stored(&load_stored(&built.project))
                        .unwrap();
                (name, built, fabric)
            })
            .collect();
        let before = flat_views();
        for (name, built, fabric) in &fixtures {
            let evidence = Evidence::import_now("test");
            let link = |src: &str, dst: &str, length: Option<f64>| ObservedLink {
                src_device: src.rsplit_once('/').map_or(src, |(d, _)| d).to_owned(),
                src_port: src.to_owned(),
                dst_device: dst.rsplit_once('/').map_or(dst, |(d, _)| d).to_owned(),
                dst_port: dst.to_owned(),
                cable_id: None,
                connector_type: None,
                medium: None,
                length_m: length,
                evidence: evidence.clone(),
            };
            let connections = &fabric.connections;
            let mut subset = ObservedTopology::empty_now("subset");
            for index in [0, 1, 5] {
                let c = &connections[index.min(connections.len() - 1)];
                subset.links.push(link(&c.src_path, &c.dst_path, None));
            }
            let (a, b) = (&connections[2], &connections[3]);
            // A wrong length, and a swap of two links' far ends.
            subset
                .links
                .push(link(&a.src_path, &a.dst_path, Some(123.0)));
            subset
                .links
                .push(link(&b.src_path, &connections[4].dst_path, None));
            let none = ObservedTopology::empty_now("none");
            for observed in [none, subset] {
                let mut ws = Workspace::open(&built.term).unwrap();
                ws.save_observed(&observed).unwrap();
                let plan_doc = ws.mint_plan(policy.clone(), as_of).unwrap();
                let expected = fabric_reconcile::reconcile_at(
                    fabric,
                    &observed,
                    &ReconcileOptions {
                        lens: policy.lens,
                        stale_days: policy.stale_days,
                    },
                    policy.link_scope,
                    as_of,
                );
                let term_state = Workspace::open(&built.term)
                    .unwrap()
                    .load_desired()
                    .unwrap();
                let facts = term_state.term_model().unwrap().facts();
                let resolver = crate::term_resolver::resolver(facts).unwrap();
                let flat = emitted(&expected);
                let term = unfolded(plan_doc.plan(), &*resolver);
                let (flat_diffs, term_diffs) = (
                    flat["diffs"].as_array().unwrap(),
                    term["diffs"].as_array().unwrap(),
                );
                for (f, t) in flat_diffs.iter().zip(term_diffs) {
                    assert_eq!(f, t, "{name}: {} links observed", observed.links.len());
                }
                assert_eq!(
                    flat_diffs.len(),
                    term_diffs.len(),
                    "{name}: the number of diffs"
                );
                assert_eq!(flat["summary"], term["summary"], "{name}: the summary");
            }
        }
        assert_eq!(flat_views(), before, "a flat view of a term state was made");
    }

    fn stage_striped_row(root: &Path, name: &str, edits: &[(&str, &str)]) -> PathBuf {
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/striped-row-800g");
        // The manifest names its specification relative to the design: stage the layout.
        let dir = root.join("examples/designs").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let specs = root.join("specifications/configured");
        std::fs::create_dir_all(&specs).unwrap();
        std::fs::copy(
            source.join("../../../specifications/configured/striped-row-800g.json"),
            specs.join("striped-row-800g.json"),
        )
        .unwrap();
        for file in ["components.v", "constraints.tcl", "design.v"] {
            let mut text = std::fs::read_to_string(source.join(file)).unwrap();
            // An edit applies to the file that holds its text once (the design or its script).
            if file != "components.v" {
                for (old, new) in edits {
                    if text.matches(old).count() == 1 {
                        text = text.replacen(old, new, 1);
                    }
                }
            }
            std::fs::write(dir.join(file), text).unwrap();
        }
        std::fs::copy(source.join("design.json"), dir.join("design.json")).unwrap();
        dir.join("design.json")
    }

    /// `diff` of two designs term by term, unfolded, equals the flat diff of the same two designs
    /// (RT-ARCH-1036, law 2), on a staged copy of `striped-row-800g` with one parameter changed:
    /// the length of every node trunk (a changed row of one term, placed many times) and the number
    /// of racks (placements of a term only one design has). The flat plan as emitted equals the
    /// term plan unfolded run by run, byte for byte, and the term plan is shorter.
    #[test]
    fn a_term_diff_unfolded_equals_the_flat_diff() {
        let _no_walks = NoWalks::new(true);
        use fabric_reconcile::{
            term_plan::{diff_terms, unfold_plan},
            Evidence, ObservedLink, ObservedTopology, ReconcileLinkScope, ReconcileOptions,
        };
        let root = tempfile::tempdir().unwrap();
        let stage = |name, edits: &[(&str, &str)]| stage_striped_row(root.path(), name, edits);
        let original = stage("a", &[]);
        let cases = [
            ("trunk length", stage("b", &[("localparam NODE_TRUNK_MM=20000;", "localparam NODE_TRUNK_MM=21000;")])),
            ("more racks", stage("c", &[("localparam RACKS=2; ", "localparam RACKS=4; ")])),
            // One set clause of the row's script, over a set that selects the even racks (a
            // `-regexp` in a block matches the block's own cells by their rendered relative path),
            // places those racks at one position: the even racks are a variant by context, the odd
            // ones are as they were, and no link changes, for a length is authored and a position
            // only checks it. Both plans are empty; with every trunk 1 m longer they differ.
            (
                "a set clause on the even racks (no link changes)",
                stage("e", &[("    set trunks 0\n    while {[get_cells [format {node_racks[0]/rack/trunks[%d]/trunk} $trunks]] ne {}} {incr trunks}\n    for {set P 0}", "    set trunks 0\n    while {[get_cells [format {node_racks[0]/rack/trunks[%d]/trunk} $trunks]] ne {}} {incr trunks}\n    set_property RT_POSITION_MM {1200 0 0} [get_cells -regexp {^node_racks\\[[02468]\\]/rack$}]\n    for {set P 0}")]),
            ),
            (
                "a set clause on the even racks and longer trunks",
                stage(
                    "f",
                    &[
                        ("    set trunks 0\n    while {[get_cells [format {node_racks[0]/rack/trunks[%d]/trunk} $trunks]] ne {}} {incr trunks}\n    for {set P 0}", "    set trunks 0\n    while {[get_cells [format {node_racks[0]/rack/trunks[%d]/trunk} $trunks]] ne {}} {incr trunks}\n    set_property RT_POSITION_MM {1200 0 0} [get_cells -regexp {^node_racks\\[[02468]\\]/rack$}]\n    for {set P 0}"),
                        ("localparam NODE_TRUNK_MM=20000;", "localparam NODE_TRUNK_MM=21000;"),
                    ],
                ),
            ),
            // The same clause at the root of the script, where a `-regexp` matches full paths at any
            // depth (a set handle): node 0 of one rack is placed from the root (RT_RACK_U takes exactly one
            // target), the rack's own script no longer places it, and that rack becomes a variant by
            // context (the count of variant terms is asserted below). No link changes; with longer trunks they do.
            (
                "a root set clause on one rack (variants, no link changes)",
                stage(
                    "g",
                    &[
                        (
                        "        set_property RT_RACK_U [expr {1+2*$n}] [get_cells [format {nodes[%d]/node} $n]]",
                        "        if {$n>0} {set_property RT_RACK_U [expr {1+2*$n}] [get_cells [format {nodes[%d]/node} $n]]}",
                    ),
                        (
                        "# The site: plane P over both rows.",
                        "set_property RT_RACK_U 21 [get_cells -regexp {^site/rows\\[0\\]/row/node_racks\\[0\\]/rack/nodes\\[0\\]/node$}]\n# The site: plane P over both rows.",
                    ),
                    ],
                ),
            ),
            (
                "a root set clause on one rack (variants) and longer trunks",
                stage(
                    "h",
                    &[
                        (
                        "        set_property RT_RACK_U [expr {1+2*$n}] [get_cells [format {nodes[%d]/node} $n]]",
                        "        if {$n>0} {set_property RT_RACK_U [expr {1+2*$n}] [get_cells [format {nodes[%d]/node} $n]]}",
                    ),
                        (
                        "# The site: plane P over both rows.",
                        "set_property RT_RACK_U 21 [get_cells -regexp {^site/rows\\[0\\]/row/node_racks\\[0\\]/rack/nodes\\[0\\]/node$}]\n# The site: plane P over both rows.",
                    ),
                        ("localparam NODE_TRUNK_MM=20000;", "localparam NODE_TRUNK_MM=21000;"),
                    ],
                ),
            ),
            // One rack of every row is a fork of its module (a variant of the rack term): its
            // trunks are 1 m longer, every other rack is as it was.
            (
                "a forked rack",
                stage(
                    "d",
                    &[(
                        "sr_node_rack #(.NODES(NODES),.NICS(NICS),.LENGTH_MM(TRUNK_MM)) rack(.far(far));",
                        "sr_node_rack #(.NODES(NODES),.NICS(NICS),.LENGTH_MM(r==0 ? TRUNK_MM+1000 : TRUNK_MM)) rack(.far(far));",
                    )],
                ),
            ),
        ];
        let flat_views = fabric_engine::model_store::flat_expansions_on_this_thread;
        let before = flat_views();
        let as_of = Evidence::import_now("clock").last_seen;
        let evidence = Evidence::import_now("test");
        let options = ReconcileOptions {
            lens: fabric_reconcile::Lens::Mixed,
            stale_days: 30,
        };
        let terms = |path: &Path| build_and_load_stored(path);
        let flat = |path: &Path| {
            fabric_engine::build::expand::expand_stored(&build_and_load_stored(path)).unwrap()
        };
        for (name, changed) in &cases {
            if name.contains("variants") {
                let model = build_and_load_stored(changed).model;
                assert!(
                    model.terms.values().any(|t| t.variant_of.is_some())
                        && !model.variant_contexts.is_empty(),
                    "{name}: the clause makes variant terms"
                );
            }
            let (fa, fb) = (flat(&original), flat(changed));
            let mut observed = ObservedTopology::empty_now("b");
            for c in &fb.connections {
                let device = |port: &str| port.rsplit_once('/').map_or(port, |(d, _)| d).to_owned();
                observed.links.push(ObservedLink {
                    src_device: device(&c.src_path),
                    src_port: c.src_path.clone(),
                    dst_device: device(&c.dst_path),
                    dst_port: c.dst_path.clone(),
                    cable_id: c.cable_name.clone().or_else(|| {
                        match c.segment_cable_ids.as_slice() {
                            [only] => Some(only.clone()),
                            _ => None,
                        }
                    }),
                    connector_type: None,
                    medium: None,
                    length_m: c.length_nm.map(fabric_model::Length::meters),
                    evidence: evidence.clone(),
                });
            }
            let flat_plan = fabric_reconcile::reconcile_at(
                &fa,
                &observed,
                &options,
                ReconcileLinkScope::ExternalOnly,
                as_of,
            );
            let (ra, rb) = (
                crate::term_resolver::resolver_of(terms(&original)),
                crate::term_resolver::resolver_of(terms(changed)),
            );
            let term_plan = diff_terms(
                &*ra,
                &*rb,
                &evidence,
                &options,
                ReconcileLinkScope::ExternalOnly,
                as_of,
            )
            .unwrap();
            let unfolded: Vec<serde_json::Value> = unfold_plan(
                &term_plan,
                &*ra,
                Some(&*rb),
                ReconcileLinkScope::ExternalOnly,
            )
            .unwrap()
            .map(|d| serde_json::to_value(d.unwrap()).unwrap())
            .collect();
            let emitted: Vec<serde_json::Value> = flat_plan
                .diffs
                .iter()
                .map(|d| serde_json::to_value(d).unwrap())
                .collect();
            assert_eq!(
                !emitted.is_empty(),
                !name.contains("no link changes"),
                "{name}: whether the two designs differ"
            );
            if std::env::var("B10B_DEBUG").is_ok() {
                for d in &term_plan.diffs {
                    if let fabric_reconcile::Diff::Conflict {
                        run, desired_src, ..
                    } = d
                    {
                        eprintln!(
                            "term run {:?} {desired_src}",
                            run.as_ref().map(|r| (&r.term, &r.row, r.count, &r.context))
                        );
                    }
                }
                let mut leaves: std::collections::BTreeMap<String, usize> = Default::default();
                for d in &flat_plan.diffs {
                    if let fabric_reconcile::Diff::Conflict {
                        desired_src,
                        desired_dst,
                        ..
                    } = d
                    {
                        let key = fabric_reconcile::canonical_link_key(desired_src, desired_dst);
                        let c = fa
                            .connections
                            .iter()
                            .find(|c| {
                                fabric_reconcile::canonical_link_key(&c.src_path, &c.dst_path)
                                    == key
                            })
                            .unwrap();
                        *leaves
                            .entry(format!(
                                "{:?}",
                                c.segment_cable_ids
                                    .iter()
                                    .map(|p| p
                                        .rsplit_once('/')
                                        .map_or(p.as_str(), |(_, l)| l)
                                        .to_owned())
                                    .collect::<Vec<_>>()
                            ))
                            .or_default() += 1;
                    }
                }
                eprintln!("flat conflicts by route leaves {leaves:?}");
            }
            assert_eq!(emitted.len(), unfolded.len(), "{name}: the number of diffs");
            for (i, (f, t)) in emitted.iter().zip(&unfolded).enumerate() {
                assert_eq!(f, t, "{name}: diff {i} of {}", emitted.len());
            }
            assert_eq!(emitted.len(), unfolded.len(), "{name}: the number of diffs");
            assert_eq!(
                serde_json::to_value(&flat_plan.summary).unwrap(),
                serde_json::to_value(&term_plan.summary).unwrap(),
                "{name}: the summary"
            );
            if *name == "more racks" {
                for lens in [Lens::ObservedOnly, Lens::DesiredOnly] {
                    let options = ReconcileOptions {
                        lens,
                        ..options.clone()
                    };
                    let expected = fabric_reconcile::reconcile_at(
                        &fa,
                        &observed,
                        &options,
                        ReconcileLinkScope::ExternalOnly,
                        as_of,
                    );
                    let actual = diff_terms(
                        &*ra,
                        &*rb,
                        &evidence,
                        &options,
                        ReconcileLinkScope::ExternalOnly,
                        as_of,
                    )
                    .unwrap();
                    let diffs: Vec<_> =
                        unfold_plan(&actual, &*ra, Some(&*rb), ReconcileLinkScope::ExternalOnly)
                            .unwrap()
                            .collect::<Result<_, _>>()
                            .unwrap();
                    assert_eq!(actual.summary, expected.summary, "{name}: {lens:?}");
                    assert_eq!(diffs, expected.diffs, "{name}: {lens:?}");
                }

                let reverse_observation = fabric_to_observed(&fa, evidence.clone()).unwrap();
                for lens in [Lens::Mixed, Lens::ObservedOnly, Lens::DesiredOnly] {
                    let options = ReconcileOptions {
                        lens,
                        ..options.clone()
                    };
                    let expected = fabric_reconcile::reconcile_at(
                        &fb,
                        &reverse_observation,
                        &options,
                        ReconcileLinkScope::ExternalOnly,
                        as_of,
                    );
                    assert_eq!(expected.summary.matched, 384);
                    let actual = diff_terms(
                        &*rb,
                        &*ra,
                        &evidence,
                        &options,
                        ReconcileLinkScope::ExternalOnly,
                        as_of,
                    )
                    .unwrap();
                    assert_eq!(actual.summary, expected.summary, "{name}: reverse {lens:?}");
                    let diffs: Vec<_> =
                        unfold_plan(&actual, &*rb, Some(&*ra), ReconcileLinkScope::ExternalOnly)
                            .unwrap()
                            .collect::<Result<_, _>>()
                            .unwrap();
                    assert_eq!(diffs, expected.diffs, "{name}: reverse {lens:?}");
                }
            }
            assert!(
                term_plan.diffs.len() <= flat_plan.diffs.len(),
                "{name}: runs never list more"
            );
            // The same two designs, the desired one as a flat list (a cut sheet is one) and the
            // other matched by address: the unfolded plan is the flat plan again.
            let sheet_plan = fabric_reconcile::term_plan::reconcile_against_terms(
                &fa,
                &*rb,
                &evidence,
                &options,
                ReconcileLinkScope::ExternalOnly,
                as_of,
            )
            .unwrap();
            let sheet_unfolded: Vec<serde_json::Value> =
                fabric_reconcile::term_plan::unfold_plan_against_terms(
                    &sheet_plan,
                    &fa,
                    &*rb,
                    ReconcileLinkScope::ExternalOnly,
                )
                .unwrap()
                .map(|d| serde_json::to_value(d.unwrap()).unwrap())
                .collect();
            assert_eq!(
                emitted.len(),
                sheet_unfolded.len(),
                "{name}: sheet, number of diffs"
            );
            for (i, (f, t)) in emitted.iter().zip(&sheet_unfolded).enumerate() {
                assert_eq!(f, t, "{name}: sheet, diff {i}");
            }
            assert_eq!(
                serde_json::to_value(&flat_plan.summary).unwrap(),
                serde_json::to_value(&sheet_plan.summary).unwrap(),
                "{name}: sheet, the summary"
            );
        }
        assert_eq!(flat_views(), before, "a flat view of a term state was made");
    }

    #[test]
    fn saved_diff_pairs_only_the_swapped_trunk_placements() {
        use fabric_reconcile::{
            canonical_link_key,
            term_plan::{diff_terms, unfold_plan},
            ReconcileLinkScope,
        };

        let _no_walks = NoWalks::new(true);
        register();
        let scratch = tempfile::tempdir().unwrap();
        let sources = scratch.path().join("source");
        let stage = |name: &str, edits: &[(&str, &str)]| {
            let input = stage_striped_row(&sources, name, edits);
            let archive = scratch.path().join(format!("{name}.graph"));
            cmd_build(
                &input,
                &archive,
                false,
                AuthorityPolicy::DiagnosticReview,
                Default::default(),
            )
            .unwrap();
            let flat = fabric_engine::build::expand::expand_stored(&load_stored(&archive)).unwrap();
            (flat, archive)
        };
        let more_racks = ("localparam RACKS=2; ", "localparam RACKS=4; ");
        let swap = (
            "=eor_far[w*PLANES*U*8+(P*TR+T)*4+:4];",
            "=eor_far[w*PLANES*U*8+(P*TR+((P==0 && (T==2 || T==3)) ? (T^1) : T))*4+:4];",
        );
        let longer = (
            "localparam EOR_TRUNK_MM=100000;",
            "localparam EOR_TRUNK_MM=101000;",
        );
        let (flat_small, small) = stage("small", &[]);
        let swapped = stage("swapped", &[more_racks, swap]);
        let lengthened = stage("lengthened", &[more_racks, swap, longer]);
        std::fs::rename(&sources, scratch.path().join("retired")).unwrap();

        let evidence = Evidence::import_now("whole trunk swap");
        let scope = ReconcileLinkScope::ExternalOnly;
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let bytes_small = tree(&small);
        let saved_small = saved_diff_resolver(&small).unwrap().unwrap();
        for (length_changed, (flat_large, large)) in [(false, swapped), (true, lengthened)] {
            let bytes_large = tree(&large);
            let saved_large = saved_diff_resolver(&large).unwrap().unwrap();
            let at_spine = |fabric: &fabric_model::FabricDef, plane| {
                let prefix = format!("site/halls[2]/hall/planes[{plane}]/rack/spines[0]/spine/");
                fabric
                    .connections
                    .iter()
                    .filter(|c| c.src_path.starts_with(&prefix) || c.dst_path.starts_with(&prefix))
                    .map(|c| canonical_link_key(&c.src_path, &c.dst_path))
                    .collect::<std::collections::BTreeSet<_>>()
            };
            let (first_before, first_after) = (at_spine(&flat_small, 0), at_spine(&flat_large, 0));
            assert_eq!(first_before.len(), first_after.len());
            assert!(!first_before.is_empty());
            assert!(first_before.is_disjoint(&first_after));
            let later = at_spine(&flat_small, 1);
            assert!(!later.is_empty());
            assert_eq!(later, at_spine(&flat_large, 1));

            for (flat_a, flat_b, a, b) in [
                (&flat_small, &flat_large, &saved_small, &saved_large),
                (&flat_large, &flat_small, &saved_large, &saved_small),
            ] {
                let observed = fabric_to_observed(flat_b, evidence.clone()).unwrap();
                for lens in [Lens::Mixed, Lens::DesiredOnly, Lens::ObservedOnly] {
                    let options = ReconcileOptions {
                        lens,
                        stale_days: 90,
                    };
                    let expected = fabric_reconcile::reconcile_at(
                        flat_a,
                        &observed,
                        &options,
                        scope,
                        evidence.last_seen,
                    );
                    assert_eq!(
                        expected.summary.conflicts,
                        if length_changed { 184 } else { 0 }
                    );
                    assert_eq!(
                        expected.summary.matched,
                        if length_changed { 192 } else { 376 }
                    );
                    let actual =
                        diff_terms(&**a, &**b, &evidence, &options, scope, evidence.last_seen)
                            .unwrap();
                    assert_eq!(actual.summary, expected.summary, "{large:?} {lens:?}");
                    if length_changed {
                        assert!(actual.diffs.iter().any(|diff| matches!(
                            diff,
                            fabric_reconcile::Diff::Conflict { run: Some(_), .. }
                        )));
                    }
                    let unfolded = unfold_plan(&actual, &**a, Some(&**b), scope)
                        .unwrap()
                        .collect::<anyhow::Result<Vec<_>>>()
                        .unwrap();
                    assert_eq!(unfolded.len(), expected.diffs.len());
                    for (actual, expected) in unfolded.iter().zip(&expected.diffs) {
                        assert_eq!(actual, expected, "{large:?} {lens:?}");
                    }
                }
            }
            assert_eq!(tree(&large), bytes_large);
        }
        assert_eq!(tree(&small), bytes_small);
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn saved_diff_detects_rewired_parent_nets_above_unchanged_cables() {
        use fabric_reconcile::term_plan::{diff_terms, unfold_plan};
        use fabric_reconcile::ReconcileLinkScope;
        use std::fs;

        register();
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("source");
        let source = example("minimal-leaf-spine");
        let repo = source.parent().unwrap().join("../../..");
        for file in [
            "libraries/devices/fabric.v",
            "libraries/topologies/leaf_spine.v",
            "specifications/illustrative.json",
        ] {
            let target = root.join(file);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::copy(repo.join(file), target).unwrap();
        }
        let reference = fs::read_to_string(source.with_file_name("design.v")).unwrap();
        let start = reference.find("        rt_server server").unwrap();
        let end = reference.find("    end endgenerate").unwrap();
        let manifest = fs::read_to_string(&source)
            .unwrap()
            .replace("[\"constraints.tcl\"]", "[]");
        let stage = |name: &str, index: &str, nested: bool| {
            let dir = root.join("examples/designs").join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("design.json"), &manifest).unwrap();
            let mut verilog = format!(
                "module rt_diff_host(inout p);\n\
                         wire nic;\n\
                         rt_server server(.uplink(nic));\n\
                         rt_fiber #(.LENGTH_MM(2000)) cable(.a(nic),.b(p));\n\
                     endmodule\n{}\
                         if (i<4) begin : first_leaf\n\
                             rt_diff_host host(.p(leaf0[{index}]));\n\
                         end else begin : second_leaf\n\
                             rt_diff_host host(.p(leaf1[i-4]));\n\
                         end\n{}",
                &reference[..start],
                &reference[end..]
            );
            if nested {
                verilog = verilog.replacen(
                    "module design;",
                    "module design; rt_diff_site site(); endmodule\nmodule rt_diff_site;",
                    1,
                );
            }
            fs::write(dir.join("design.v"), verilog).unwrap();
            let input = dir.join("design.json");
            let output = scratch.path().join(format!("{name}.graph"));
            cmd_build(
                &input,
                &output,
                false,
                AuthorityPolicy::DiagnosticReview,
                Default::default(),
            )
            .unwrap();
            let flat = fabric_engine::build::expand::expand_stored(&load_stored(&output)).unwrap();
            (flat, output)
        };
        let cases = [
            (
                "",
                stage("original", "i", false),
                stage("rewired", "i<2 ? i^1 : i", false),
            ),
            (
                "site/",
                stage("site-original", "i", true),
                stage("site-rewired", "i<2 ? i^1 : i", true),
            ),
        ];
        fs::rename(&root, scratch.path().join("retired")).unwrap();

        let evidence = Evidence::import_now("parent nets");
        let scope = ReconcileLinkScope::ExternalOnly;
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        for (prefix, (desired, desired_path), (observed, observed_path)) in cases {
            let flat_observed = fabric_to_observed(&observed, evidence.clone()).unwrap();
            let (saved_desired, saved_observed) = (
                saved_diff_resolver(&desired_path).unwrap().unwrap(),
                saved_diff_resolver(&observed_path).unwrap().unwrap(),
            );
            for lens in [Lens::Mixed, Lens::DesiredOnly, Lens::ObservedOnly] {
                let options = ReconcileOptions {
                    lens,
                    stale_days: 90,
                };
                let expected = fabric_reconcile::reconcile_at(
                    &desired,
                    &flat_observed,
                    &options,
                    scope,
                    evidence.last_seen,
                );
                assert_eq!(
                    expected.summary.missing,
                    if lens == Lens::ObservedOnly { 0 } else { 2 }
                );
                assert_eq!(expected.summary.unexpected, 2);
                assert_eq!(expected.summary.matched, 14);
                let actual = diff_terms(
                    &*saved_desired,
                    &*saved_observed,
                    &evidence,
                    &options,
                    scope,
                    evidence.last_seen,
                )
                .unwrap();
                let unfolded: Vec<_> =
                    unfold_plan(&actual, &*saved_desired, Some(&*saved_observed), scope)
                        .unwrap()
                        .map(|diff| diff.unwrap())
                        .collect();
                assert_eq!(actual.summary, expected.summary);
                assert_eq!(unfolded, expected.diffs);
            }
            let unchanged = diff_terms(
                &*saved_desired,
                &*saved_desired,
                &evidence,
                &ReconcileOptions {
                    lens: Lens::Mixed,
                    stale_days: 90,
                },
                scope,
                evidence.last_seen,
            )
            .unwrap();
            assert_eq!(unchanged.summary.matched, 16);
            assert!(unchanged.diffs.is_empty());

            // Packing splits the leaf's former four-port span. The third and fourth
            // hosts keep their wiring even though their containing end record changed.
            let a = saved_desired.model();
            let b = saved_observed.model();
            let mut changed = a
                .rows
                .iter()
                .filter(|(key, row)| b.rows.get(*key) != Some(*row));
            let (net, prior) = changed.next().unwrap();
            assert_eq!(net.table, fabric_model::normalized::Table::Nets);
            assert!(changed.next().is_none());
            let expected =
                [0, 1].map(|host| format!("{prefix}hosts[{host}]/first_leaf/host/cable"));
            for (side, peer) in [(&saved_desired, &b.rows[net]), (&saved_observed, prior)] {
                let owners = side
                    .session()
                    .rewired_scope_owners(net.term, prefix.trim_end_matches('/'), peer)
                    .unwrap()
                    .unwrap();
                assert_eq!(owners, expected);
            }
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn source_diff_admits_the_canonical_single_scope_rack_choice() {
        let (_root, source) =
            crate::source_validate_tests::variant("lane-shuffle-800g", |script| {
                let fixed = "set_property RT_RACK_U 1 [get_cells eor]";
                assert!(script.contains(fixed));
                script.replace(
                    fixed,
                    "set_property RT_ALLOWED_RACK_U {4 1} [get_cells eor]",
                )
            });
        let manifest = source.with_file_name("design.json");
        let mut json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        std::fs::write(&manifest, json.to_string()).unwrap();

        let stored = build_and_load_stored(&source);
        let selected = stored.producer["resolution"]["selected_placements"]
            .as_array()
            .unwrap();
        assert_eq!(selected.len(), 1, "{:?}", stored.producer["resolution"]);
        let selection = &selected[0];
        assert_eq!(selection["target"], "plane/eor");
        assert_eq!(selection["start_u"], 1);
        assert_eq!(selection["pinned"], false);
        let expanded = fabric_engine::build::expand::expand_stored(&stored).unwrap();
        let expected = &expanded.device_rack_placements["plane/eor"];
        assert_eq!(expected.start_u, 1);
        let reader = fabric_engine::scoped_records::ScopedRecords::new(stored.into()).unwrap();
        let scope = reader.placement("plane").unwrap();
        let actual = reader.fabric(&scope).unwrap();
        assert_eq!(actual.device_rack_placements["plane/eor"], *expected);

        // U2 collides with a fixed frame. The rack solver must reject it before accepting U4.
        let constraints = source.with_file_name("constraints.tcl");
        let script = std::fs::read_to_string(&constraints).unwrap();
        assert!(script.contains("RT_ALLOWED_RACK_U {4 1}"));
        std::fs::write(
            constraints,
            script.replace("RT_ALLOWED_RACK_U {4 1}", "RT_ALLOWED_RACK_U {2 4}"),
        )
        .unwrap();
        json.as_object_mut().unwrap().remove("resource_budgets");
        std::fs::write(source.with_file_name("design.json"), json.to_string()).unwrap();
        let stored_u4 = build_and_load_stored(&source);
        let resolved = &stored_u4.producer["resolution"];
        let [first, second] = resolved["candidates"].as_array().unwrap().as_slice() else {
            panic!("expected two rack candidates: {resolved}");
        };
        assert_eq!(first["placements"][0]["start_u"], 2);
        assert_eq!(first["feasible"], false);
        let rejection = first["rejection"].as_str().unwrap();
        assert!(
            rejection.starts_with("rack plane overlap: plane/eor at U2"),
            "{rejection}"
        );
        assert_eq!(second["feasible"], true);
        assert_eq!(resolved["selected_placements"][0]["start_u"], 4);
        let expanded_u4 = fabric_engine::build::expand::expand_stored(&stored_u4).unwrap();
        assert_eq!(expanded_u4.device_rack_placements["plane/eor"].start_u, 4);
    }

    #[test]
    fn workspace_sources_use_the_same_normalized_rack_choices_as_build() {
        register();
        for name in DESIGNS {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples/designs")
                .join(name)
                .join("design.json");
            let _ = build_and_load_stored(&path);
        }
        let (_root, fault) = crate::term_fault_words_tests::direct_with_unattached_nics(1);
        let fault_out = tempfile::tempdir().unwrap();
        let rejected = crate::snapshot_compiler::build_archive(
            &fault,
            fault_out.path(),
            Default::default(),
            false,
        )
        .err()
        .expect("an uncovered compute NIC fails E2");
        assert!(
            !fabric_engine::build::uncomposed::is_uncomposed(&rejected),
            "{rejected:#}"
        );
        assert!(format!("{rejected:#}").contains("[E2:NicCoverage]"));
        let dispatch =
            load_native_workspace_state("design", &fault, AuthorityPolicy::DiagnosticReview, false)
                .err()
                .expect("the design fault reaches the workspace reader");
        assert_eq!(format!("{dispatch:#}"), format!("{rejected:#}"));

        let (_direct, direct_design) = crate::source_validate_tests::two_rack_choices(10);
        let (_nested, nested_design) =
            crate::source_validate_tests::rack_choices_at_multiple_paths_in_repeated_parents(10);
        let (_mixed, mixed_design) =
            crate::source_validate_tests::rack_choices_across_repeated_parent_types(10);
        for design_path in [&direct_design, &nested_design, &mixed_design] {
            let built = build_and_load_stored(design_path);
            let ws_state = load_native_workspace_state(
                "design",
                design_path,
                AuthorityPolicy::DiagnosticReview,
                false,
            )
            .unwrap();
            let ws_term = ws_state.term_model().unwrap();
            let ws_tmp = tempfile::tempdir().unwrap();
            let ws_sqlite = ws_tmp.path().join("model.sqlite");
            std::fs::write(&ws_sqlite, ws_term.model_bytes()).unwrap();
            let ws_seal =
                fabric_engine::model_store::Seal::from_json(ws_term.seal_bytes()).unwrap();
            let ws_stored = fabric_engine::model_store::read_sealed(&ws_sqlite, &ws_seal).unwrap();
            let ws_resolution = &ws_stored.producer["resolution"];
            assert_eq!(ws_resolution, &built.producer["resolution"]);
            assert!(
                ws_resolution["selected_placements"]
                    .as_array()
                    .is_some_and(|s| !s.is_empty()),
                "{ws_resolution}"
            );
        }
    }

    /// The NetBox identity map reads a term model through its catalog (RT-ARCH-1036): every device
    /// and port of the flat catalog is answered the same, by path down the cell chain, and
    /// no flat view is made.
    #[test]
    fn the_catalog_of_a_term_model_answers_as_the_flat_catalog() {
        use fabric_reconcile::desired_catalog::{DesignCatalog, DesiredCatalog};
        register();
        let fixtures: Vec<_> = DESIGNS
            .into_iter()
            .map(|name| {
                let built = built_workspace(name);
                let fabric =
                    fabric_engine::build::expand::expand_stored(&load_stored(&built.project))
                        .unwrap();
                let flat = DesiredCatalog::from_fabric(&fabric).unwrap();
                (name, built, flat)
            })
            .collect();
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        for (name, built, flat) in &fixtures {
            let state = Workspace::open(&built.term)
                .unwrap()
                .load_desired()
                .unwrap();
            let resolver = state.term_model().unwrap().resolver().unwrap();
            let term = fabric_reconcile::term_plan::TermCatalog(resolver.session());
            let mut seen = 0;
            for device in flat.devices() {
                let Some(found) = term.device(&device.path) else {
                    let model = &state.term_model().unwrap().facts().model;
                    let index = fabric_reconcile::term_runs::PlacementIndex::new(model);
                    let resolved = index.resolve(&device.path);
                    let t = index.term_of(&resolved.chain);
                    let rows: Vec<String> = model
                        .rows
                        .iter()
                        .filter(|(k, _)| k.term == t)
                        .map(|(k, v)| {
                            format!(
                                "{} {:?} {}",
                                k.table.name(),
                                k.key,
                                v.to_string().chars().take(160).collect::<String>()
                            )
                        })
                        .collect();
                    panic!(
                        "{name}: no device {} (chain {:?}, rest {:?}, rows {rows:#?})",
                        device.path, resolved.chain, resolved.rest
                    );
                };
                assert_eq!(
                    found.device_type, device.device_type,
                    "{name}: {}",
                    device.path
                );
                assert_eq!(found.tier, device.tier, "{name}: {}", device.path);
                let (mut a, mut b) = (found.ports.clone(), device.ports.clone());
                a.sort();
                b.sort();
                assert_eq!(a, b, "{name}: the ports of {}", device.path);
                for port in &device.ports {
                    assert_eq!(
                        term.port_owner(port).as_deref(),
                        Some(device.path.as_str()),
                        "{name}: {port}"
                    );
                }
                let leaf = device.path.rsplit('/').next().unwrap().to_owned();
                let base: String = leaf.chars().take_while(|c| c.is_alphabetic()).collect();
                let flat_paths: Vec<String> = flat.devices().map(|d| d.path.clone()).collect();
                for query in [
                    device.path.clone(),
                    device.path.to_uppercase(),
                    leaf.clone(),
                    device.path.replace('/', "-"),
                    format!("{base} 0"),
                    format!("{base} 1"),
                    format!("{base} 1 1"),
                    format!("{base}-{}", 7),
                ] {
                    let pool = term.candidates(&query);
                    assert_eq!(
                        fabric_reconcile::netbox_map_proposal::rank_devices(&query, &pool),
                        fabric_reconcile::netbox_map_proposal::rank_devices(&query, &flat_paths),
                        "{name}: the ranked list of {query:?}"
                    );
                }
                seen += 1;
            }
            assert!(seen > 0, "{name}: the design has devices");
            assert!(term.device("no/such/device").is_none());
            assert!(term.port_owner("no/such/device/p0").is_none());
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before,
            "a flat view was made"
        );
    }

    #[test]
    fn saved_netbox_candidates_keep_flat_natural_order_when_scores_tie() {
        use fabric_reconcile::desired_catalog::{DesignCatalog, DesiredCatalog};
        use fabric_reconcile::netbox_map_proposal::rank_devices;
        use std::fs;

        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        fs::create_dir(&source).unwrap();
        let manifest = source.join("design.json");
        let mut project: serde_json::Value =
            serde_json::from_slice(&fs::read(example("board-pads")).unwrap()).unwrap();
        project["constraints"] = serde_json::json!([]);
        fs::write(&manifest, serde_json::to_vec(&project).unwrap()).unwrap();
        fs::copy(
            example("board-pads").with_file_name("specifications.json"),
            source.join("specifications.json"),
        )
        .unwrap();
        let mut verilog = String::new();
        for depth in 0..9 {
            let name = if depth == 0 {
                "design".to_owned()
            } else {
                format!("tier{depth}")
            };
            verilog.push_str(&format!(
                "module {name}; genvar i; for (i=5; i<6; i=i+1) begin: layer tier{} branch(); end endmodule\n",
                depth + 1
            ));
        }
        verilog.push_str(
            r#"module tier9;
                   genvar i;
                   for (i=0; i<6; i=i+1) begin: members
                     tray tray();
                   end
                 endmodule
                 module tray; board_leaf leaf(); endmodule
                 (* blackbox, rt_spec="bp.board.v1" *) module board_leaf(); endmodule"#,
        );
        fs::write(source.join("design.v"), verilog).unwrap();
        let graph = root.path().join("saved.graph");
        cmd_build(
            &manifest,
            &graph,
            false,
            AuthorityPolicy::DiagnosticReview,
            Default::default(),
        )
        .unwrap();
        assert!(!graph.join("meta.json").exists());
        fs::remove_dir_all(source).unwrap();

        let expanded = fabric_engine::build::expand::expand_stored(&load_stored(&graph)).unwrap();
        let catalog = DesiredCatalog::from_fabric(&expanded).unwrap();
        let flat_paths: Vec<_> = catalog
            .devices()
            .map(|device| device.path.clone())
            .collect();
        assert_eq!(flat_paths.len(), 6);

        register();
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let workspace = root.path().join("saved.workspace");
        design(&graph.join("model.sqlite"), &workspace).unwrap();
        let stored = Workspace::open(&workspace).unwrap().load_desired().unwrap();
        let resolver = stored.term_model().unwrap().resolver().unwrap();
        let term = fabric_reconcile::term_plan::TermCatalog(resolver.session());
        let tied = "leaf 5 aa bb cc dd ee ff gg hh ii jj";
        let expected = rank_devices(tied, &flat_paths);
        assert_eq!(expected.len(), 5);
        for (index, (path, score)) in expected.iter().enumerate() {
            assert!(
                path.ends_with(&format!("/members[{index}]/tray/leaf")),
                "{path}"
            );
            assert_eq!(*score, 0.0341);
        }
        let distinct = "leaf 5";
        let expected = rank_devices(distinct, &flat_paths);
        assert!(expected[0].0.ends_with("/members[5]/tray/leaf"));
        assert!(expected[0].1 > expected[1].1);
        for query in [tied, distinct] {
            assert_eq!(
                rank_devices(query, &term.candidates(query)),
                rank_devices(query, &flat_paths),
                "{query}"
            );
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    /// `plan` with every run unfolded to its members, in the order of the plan, with the summary.
    fn unfolded(
        plan: &fabric_reconcile::ReconcilePlan,
        resolver: &dyn fabric_reconcile::term_plan::TermResolver,
    ) -> serde_json::Value {
        let diffs: Vec<serde_json::Value> = fabric_reconcile::term_plan::unfold_plan(
            plan,
            resolver,
            None,
            fabric_reconcile::ReconcileLinkScope::ExternalOnly,
        )
        .unwrap()
        .map(|diff| serde_json::to_value(diff.unwrap()).unwrap())
        .collect();
        serde_json::json!({"diffs": diffs, "summary": plan.summary})
    }

    /// `plan` as emitted, with its summary.
    fn emitted(plan: &fabric_reconcile::ReconcilePlan) -> serde_json::Value {
        serde_json::json!({"diffs": plan.diffs, "summary": plan.summary})
    }

    /// The first change, its delta, the log, show, revert, baseline and capture.
    #[test]
    fn the_change_commands_on_a_term_workspace_equal_the_flat_workspace() {
        register();
        let root = tempfile::tempdir().unwrap();
        let [first, second] = ["lane-shuffle-800g", "lane-shuffle-two-stage"];
        let first_spec = root.path().join(format!("term-{first}.graph"));
        let second_spec = root.path().join(format!("term-{second}.graph"));
        term_project(first, &first_spec).unwrap();
        term_project(second, &second_spec).unwrap();
        let first_bytes = std::fs::read(first_spec.join("model.sqlite")).unwrap();
        let first_seal = std::fs::read(first_spec.join("trust/model.sqlite.json")).unwrap();

        let term = root.path().join("term.ws");
        design(&first_spec, &term).unwrap();
        let initial_name = Workspace::open(&term)
            .unwrap()
            .load_desired()
            .unwrap()
            .name();
        cmd_capture(&term, false).unwrap();
        cmd_change(ChangeAction::Apply {
            workspace: term.clone(),
            message: "second".into(),
            scope: None,
            spec: second_spec.clone(),
        })
        .unwrap();
        std::fs::remove_dir_all(&first_spec).unwrap();
        std::fs::remove_dir_all(&second_spec).unwrap();

        let store = TimelineStore::read_only(&term);
        let changes = change::load_changes(&store).unwrap();
        assert_eq!(changes.len(), 2);
        let term_views: Vec<serde_json::Value> = changes
            .iter()
            .map(|c| serde_json::to_value(change::change_view(&store, c).unwrap()).unwrap())
            .collect();
        let delta_of = |value: &serde_json::Value| value["expected_delta"].clone();
        assert!(delta_of(&term_views[0]).is_object());
        for key in ["links_added", "links_removed", "links_changed"] {
            assert_eq!(
                delta_of(&term_views[1])[key],
                serde_json::json!([]),
                "{key}"
            );
        }
        let runs = |value: &serde_json::Value, key: &str| -> u64 {
            value["expected_delta"][key].as_array().map_or(0, |runs| {
                runs.iter().map(|r| r["count"].as_u64().unwrap()).sum()
            })
        };
        assert!(runs(&term_views[0], "runs_added") > 0, "{}", term_views[0]);
        assert!(
            runs(&term_views[1], "runs_added") + runs(&term_views[1], "runs_removed") > 0,
            "the second change has a structural delta: {}",
            term_views[1]
        );
        // The log, show and the delta read the timeline alone; the term workspace's blobs open
        // again without the build directory.
        cmd_change(ChangeAction::Log {
            workspace: term.clone(),
            format: OutputFormat::Text,
        })
        .unwrap();
        cmd_change(ChangeAction::Show {
            workspace: term.clone(),
            change_id: changes[1].id.clone(),
        })
        .unwrap();
        cmd_delta(&term, &changes[0].id, &changes[1].id, OutputFormat::Json).unwrap();
        cmd_baseline(&term, Some(changes[0].id.clone())).unwrap();
        cmd_baseline(&term, None).unwrap();

        // Revert restores the term state as the first design, byte for byte.
        cmd_change(ChangeAction::Revert {
            workspace: term.clone(),
            change_id: changes[1].id.clone(),
        })
        .unwrap();
        assert_eq!(files_of(&term), ["model.sqlite", "trust/model.sqlite.json"]);
        let reverted = Workspace::open(&term).unwrap().load_desired().unwrap();
        assert_eq!(reverted.name(), initial_name);
        assert_eq!(
            std::fs::read(term.join("desired/model.sqlite")).unwrap(),
            first_bytes
        );
        assert_eq!(
            std::fs::read(term.join("desired/trust/model.sqlite.json")).unwrap(),
            first_seal
        );
        cmd_capture(&term, false).unwrap();

        // Refusing an invalid import preserves the workspace, including its timeline.
        let invalid_spec = root.path().join("invalid.graph");
        std::fs::create_dir_all(&invalid_spec).unwrap();
        std::fs::write(invalid_spec.join("model.sqlite"), b"unsealed").unwrap();
        let term_before = tree(&term);
        let error = cmd_change(ChangeAction::Apply {
            workspace: term.clone(),
            message: "import unsealed".into(),
            scope: None,
            spec: invalid_spec,
        })
        .unwrap_err();
        assert!(
            format!("{error:#}").contains("no integrity seal"),
            "{error:#}"
        );
        assert_eq!(tree(&term), term_before);
    }

    #[test]
    fn the_design_of_a_term_project_prints_the_stored_rows_and_its_saved_form() {
        register();
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("term.graph");
        term_project("lane-shuffle-800g", &project).unwrap();
        let state = load_native_workspace_state(
            "design",
            &project,
            AuthorityPolicy::DiagnosticReview,
            true,
        )
        .unwrap();
        let fabric_workspace::DesiredState::TermModel(model) = &state else {
            panic!("a term project loads as a term model state");
        };
        assert_eq!(
            model.model_bytes(),
            std::fs::read(project.join("model.sqlite")).unwrap()
        );
        assert_eq!(
            model.seal_bytes(),
            fabric_engine::model_store::Seal::from_json(
                &std::fs::read(project.join("trust/model.sqlite.json")).unwrap()
            )
            .unwrap()
            .to_json()
            .unwrap()
        );
        // The workspace holds the built pair, byte for byte.
        let saved = root.path().join("saved.ws");
        design(&project, &saved).unwrap();
        for (built, kept) in [
            ("model.sqlite", "desired/model.sqlite"),
            ("trust/model.sqlite.json", "desired/trust/model.sqlite.json"),
        ] {
            assert!(
                std::fs::read(project.join(built)).unwrap()
                    == std::fs::read(saved.join(kept)).unwrap(),
                "{kept}"
            );
        }
        // A tampered file or seal fails with the verify words, before any workspace exists.
        let workspace = root.path().join("ws");
        let model_path = project.join("model.sqlite");
        let good = std::fs::read(&model_path).unwrap();
        let mut bad = good.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        std::fs::write(&model_path, bad).unwrap();
        let error = format!("{:#}", design(&project, &workspace).unwrap_err());
        assert!(error.contains("integrity mismatch"), "{error}");
        assert!(
            !workspace.exists(),
            "nothing is written for an unverified model"
        );
        std::fs::write(&model_path, good).unwrap();
    }

    #[test]
    fn the_design_checks_of_a_term_project_are_the_flat_projects() {
        register();
        for name in DESIGNS {
            let root = tempfile::tempdir().unwrap();
            let term = root.path().join("term.graph");
            term_project(name, &term).unwrap();
            let stored = load_stored(&term);
            let expanded = fabric_engine::build::expand::expand_stored(&stored).unwrap();
            let producer = stored.disclosures().unwrap();
            let expected_report =
                run_design_checks(verilog_check_inputs(&expanded, &producer), None, None).unwrap();
            let term_state = load_term_workspace_state("design", &term, true).unwrap();
            // The term state's report is the stored rows the build decided (RT-ARCH-1036).
            let term_report = fabric_validate::ValidationReport::from_checks(
                term_state
                    .term_model()
                    .unwrap()
                    .facts()
                    .checks
                    .iter()
                    .map(|row| fabric_validate::CheckResult::from_stored_row(row).unwrap())
                    .collect(),
                0,
            );
            let rows = |report: &fabric_validate::ValidationReport| {
                report
                    .checks()
                    .iter()
                    .map(|check| serde_json::to_value(check).unwrap())
                    .collect::<Vec<_>>()
            };
            assert!(!rows(&expected_report).is_empty(), "{name}");
            assert_eq!(rows(&expected_report), rows(&term_report), "{name}");
        }
    }

    /// A model over the bound it records is a desired state like any other: no count decides what
    /// a workspace command reads (RT-ARCH-1036).
    #[test]
    fn a_term_project_over_its_bound_is_a_workspace_state_like_any_other() {
        register();
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("over.graph");
        term_project("lane-shuffle-800g", &project).unwrap();
        let workspace = root.path().join("ws");
        design(&project, &workspace).unwrap();
        let seal = std::fs::read(project.join("trust/model.sqlite.json")).unwrap();
        fabric_workspace::TermModel::read(&project.join("model.sqlite"), &seal, "test").unwrap();
    }

    fn export_manufacturing_test(
        workspace: &PathBuf,
        output: &PathBuf,
        manufacturing: bool,
        anchor: Option<&PathBuf>,
    ) -> Result<()> {
        cmd_artifacts(
            workspace,
            output,
            true,
            true,
            false,
            false,
            false,
            false,
            manufacturing,
            None,
            anchor,
            AuthorityPolicy::DiagnosticReview,
        )
    }

    #[test]
    fn manufacturing_and_anchor_refuse_unsupported_or_invalid_inputs() {
        let built = built_workspace("lane-shuffle-800g");
        let output = built.term.join("artifacts");
        let error = export_manufacturing_test(&built.term, &output, true, None).unwrap_err();
        let error = format!("{error:#}");
        assert!(
            error.contains("grouped-lane panel profiles are unsupported"),
            "{error}"
        );
        assert!(!output.exists());

        let anchor = built.term.join("anchor.json");
        std::fs::write(&anchor, "{}").unwrap();
        let error =
            export_manufacturing_test(&built.term, &output, false, Some(&anchor)).unwrap_err();
        let error = format!("{error:#}");
        assert!(
            error.contains("invalid design manifest") && error.contains("missing field"),
            "{error}"
        );
        assert!(!output.exists());
    }

    #[test]
    fn sealed_workspace_exports_exact_manufacturing_cables_and_bom() {
        register();
        let name = "binary-cable-shuffle";
        let source = example(name);
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("term.graph");
        let workspace = root.path().join("workspace");
        term_project(name, &project).unwrap();
        assert_eq!(
            tree(&project).into_keys().collect::<Vec<_>>(),
            [
                "model.sqlite",
                "trust/authority.json",
                "trust/model.sqlite.json"
            ]
        );
        design(&project, &workspace).unwrap();
        let output = root.path().join("bundle");
        export_manufacturing_test(&workspace, &output, true, Some(&source)).unwrap();

        let expanded = fabric_engine::build::expand::expand_stored(&load_stored(&project)).unwrap();
        let oracle =
            crate::cmd::validated_workspace_view(&expanded, "manufacturing oracle").unwrap();
        let view = oracle.get();
        assert_eq!(view.cables.len(), 4);
        assert_eq!(view.binary_cable_position_maps.len(), 2);
        // A standalone flat CSV cannot carry the position maps. Use the independent
        // materialized cable and connector rows as the schedule oracle.
        let flat_output = root.path().join("flat");
        let error =
            fabric_artifacts::generate_validated_cable_schedule(&oracle, &flat_output).unwrap_err();
        let error = format!("{error:#}");
        assert!(
            error.contains("an exact versioned companion is required"),
            "{error}"
        );
        assert!(!flat_output.exists());
        let mut expected = BTreeMap::new();
        for cable in &view.cables {
            let endpoint = |id| {
                let connector = view.connectors.iter().find(|row| &row.id == id).unwrap();
                let port = connector.bind_port.as_deref().unwrap();
                let (owner, _) = port.rsplit_once('/').unwrap();
                (
                    owner.to_owned(),
                    port.to_owned(),
                    connector.connector_type.clone(),
                )
            };
            let (a_owner, a_port, a_type) = endpoint(&cable.connector_a);
            let (b_owner, b_port, b_type) = endpoint(&cable.connector_b);
            expected.insert(
                cable.id.clone(),
                [
                    a_owner,
                    a_port,
                    b_owner,
                    b_port,
                    a_type,
                    b_type,
                    cable.strand_count.to_string(),
                    fabric_artifacts::length_text(cable.length_m, cable.length_unknown.as_deref()),
                    cable.medium.to_string(),
                ],
            );
        }

        let mut schedule = csv::Reader::from_path(output.join("cable_schedule.csv")).unwrap();
        for row in schedule.records() {
            let row = row.unwrap();
            let id = &row[0];
            let expected_row = expected
                .remove(id)
                .unwrap_or_else(|| panic!("unexpected cable {id}"));
            assert_eq!(
                row.iter().skip(1).take(9).collect::<Vec<_>>(),
                expected_row,
                "{id}"
            );
            assert_eq!(&row[18], "computwin.native-manufacturing.v1", "{id}");
        }
        assert!(expected.is_empty(), "missing cables {expected:?}");

        let flat_bom = fabric_artifacts::generate_validated_bom(&oracle, &flat_output).unwrap();
        assert_eq!(
            std::fs::read(output.join("bom.csv")).unwrap(),
            std::fs::read(flat_bom).unwrap(),
        );
        let imported = crate::native_manufacturing::import_bundle(&output, None).unwrap();
        assert_eq!(
            std::fs::read(imported.model_file).unwrap(),
            std::fs::read(workspace.join("desired/model.sqlite")).unwrap(),
        );
        assert_eq!(
            imported.seal,
            std::fs::read(workspace.join("desired/trust/model.sqlite.json")).unwrap(),
        );
    }
}

/// RT-ARCH-046: `apply` names a physical/state transition. The public core
/// has no versioned actuation or commit adapter, so it fails as unavailable
/// before reading or writing anything, and records no audit row. Artifact
/// rendering is the separately named `render-artifacts` command.
pub(crate) fn cmd_apply(
    _workspace_path: &PathBuf,
    _output: &PathBuf,
    _dry_run: bool,
    _authority_policy: AuthorityPolicy,
) -> Result<()> {
    anyhow::bail!(
        "physical apply is unavailable: the public core has no versioned actuation or commit \
         adapter, so no equipment or topology state can be changed. To generate construction \
         artifacts and work orders (files only), run `{} render-artifacts`.",
        shell_executable()
    )
}

/// A cut-sheet parse error. An unclassified device names `--devices` when no
/// device metadata was given, so the first error line says how to fix it
/// (XIAO w2, RT-ARCH-771).
fn cutsheet_error(error: fabric_model::TierError, devices_given: bool) -> anyhow::Error {
    match error {
        fabric_model::TierError::UnclassifiedDevice(_) if !devices_given => {
            anyhow::anyhow!("{error}; pass device metadata JSON with --devices to classify it")
        }
        fabric_model::TierError::CutSheet(ref message)
            if message.contains("no decommissioned-row policy") =>
        {
            anyhow::anyhow!("{error}; pass --decommissioned exclude or --decommissioned include")
        }
        fabric_model::TierError::CutSheet(ref message)
            if message.contains("no planned-row policy") =>
        {
            anyhow::anyhow!("{error}; pass --planned exclude or --planned include")
        }
        error => error.into(),
    }
}

/// A parsed cut sheet plus the printable account of its rows and columns.
pub(crate) struct ImportedCutSheet {
    pub(crate) import: fabric_model::cutsheet::CutSheetResult,
    pub(crate) disposition_lines: Vec<String>,
}

/// Parse a cut-sheet CSV under the authored import policy shared by `gather`,
/// `diff` and any later import command: the decommissioned-row policy, the
/// typed panel contract, and the optional disposition record.
pub(super) fn import_cutsheet(
    input: &Path,
    options: CutSheetOptions,
    args: &CutSheetImportArgs,
) -> Result<ImportedCutSheet> {
    let file = std::fs::File::open(input)
        .with_context(|| format!("Failed to open cut-sheet CSV {}", input.display()))?;
    import_cutsheet_from(file, options, args)
}

/// [`import_cutsheet`] over cut-sheet text already in hand (`init --from-cutsheet` and
/// `diff --local-port-names` qualify the port cells first).
pub(crate) fn import_cutsheet_from(
    file: impl std::io::Read,
    options: CutSheetOptions,
    args: &CutSheetImportArgs,
) -> Result<ImportedCutSheet> {
    import_cutsheet_with_device_lookup(file, options, args, None)
}

pub(super) fn import_cutsheet_with_device_lookup(
    file: impl std::io::Read,
    mut options: CutSheetOptions,
    args: &CutSheetImportArgs,
    lookup: Option<&fabric_model::cutsheet::CutSheetDeviceLookup<'_>>,
) -> Result<ImportedCutSheet> {
    options.decommissioned = args.decommissioned;
    options.planned = args.planned;
    let contract = args
        .panels
        .as_deref()
        .map(CutSheetPanelContract::from_json_file)
        .transpose()
        .context("Failed to load --panels contract")?;
    let devices_given = options.device_metadata.is_some();
    let import = fabric_model::cutsheet::parse_cutsheet_with_device_lookup(
        file,
        &options,
        contract.as_ref(),
        lookup,
    )
    .map_err(|error| cutsheet_error(error, devices_given))?;
    let report = import.disposition_report(&options);
    if let Some(out) = args.dispositions_out.as_deref() {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(out)
            .with_context(|| {
                format!("Failed to create new --dispositions-out {}", out.display())
            })?;
        std::io::Write::write_all(
            &mut file,
            format!("{}\n", serde_json::to_string_pretty(&report)?).as_bytes(),
        )
        .with_context(|| format!("Failed to write {}", out.display()))?;
    }
    let mut disposition_lines = report.summary_lines();
    if contract.is_some() {
        let panels: std::collections::BTreeSet<&str> = import
            .panel_bindings
            .iter()
            .map(|binding| binding.panel.as_str())
            .collect();
        disposition_lines.push(format!(
            "panel contract: {} panels, {} face bindings",
            panels.len(),
            import.panel_bindings.len()
        ));
    }
    Ok(ImportedCutSheet {
        disposition_lines,
        import,
    })
}

/// Parse an observed cut-sheet CSV into the typed fabric used for comparison.
fn load_cutsheet_fabric(
    input: &Path,
    options: CutSheetOptions,
    args: &CutSheetImportArgs,
) -> Result<fabric_model::FabricDef> {
    let imported = import_cutsheet(input, options, args)
        .with_context(|| format!("Failed to parse cut-sheet {}", input.display()))?;
    for w in &imported.import.warnings {
        eprintln!("  WARNING: {}", w);
    }
    for line in &imported.disposition_lines {
        eprintln!("  {}: {line}", input.display());
    }
    Ok(imported.import.fabric)
}

/// A cut sheet read for `diff --local-port-names` and `--wiring-only`: port labels resolved
/// against the design's specifications, and devices with no class accepted when only the
/// wiring is compared.
fn load_local_cutsheet_fabric(
    input: &Path,
    mut options: CutSheetOptions,
    args: &CutSheetImportArgs,
    design: Option<
        &dyn Fn(
            &str,
            &str,
        ) -> Result<String, fabric_model::faceplate_numbering::FaceplateLabelError>,
    >,
    wiring_only: bool,
) -> Result<fabric_model::FabricDef> {
    use crate::cutsheet_local::{
        consumed_columns, device_metadata_file, port_path, qualify_ports, ResolvedPort,
    };
    let bytes = std::fs::read(input)
        .with_context(|| format!("Failed to open cut-sheet CSV {}", input.display()))?;
    let qualified = match design {
        Some(design) => {
            let mut resolve = |device: &str, label: &str| -> Result<ResolvedPort, String> {
                let escaped = fabric_model::identifier_escape::escape(device);
                match design(&escaped, label) {
                    Ok(path) => Ok(ResolvedPort { path }),
                    Err(error @ fabric_model::faceplate_numbering::FaceplateLabelError::UnknownLabel { .. }) => {
                        Err(error.to_string())
                    }
                    Err(fabric_model::faceplate_numbering::FaceplateLabelError::NoNumbering { .. }) => {
                        Ok(ResolvedPort { path: port_path(device, label) })
                    }
                }
            };
            qualify_ports(&bytes, args, &mut resolve).with_context(|| {
                format!("Failed to resolve the port names of {}", input.display())
            })?
        }
        None => {
            // Wiring only: ports keep their own spelling; the devices are read for their names.
            let mut keep = |device: &str, label: &str| -> Result<ResolvedPort, String> {
                let _ = device;
                Ok(ResolvedPort {
                    path: label.to_string(),
                })
            };
            qualify_ports(&bytes, args, &mut keep)?
        }
    };
    let (bytes, devices) = (&qualified.csv, &qualified.devices);
    // Rack, U and label columns have no model field; reading local port names consumes them.
    let consumed = consumed_columns(bytes, &options.ignored_columns)?;
    options.ignored_columns.extend(consumed);
    let metadata = if wiring_only {
        let (file, _) = device_metadata_file(
            options.device_metadata.as_deref(),
            devices,
            &std::collections::BTreeMap::new(),
            true,
            false,
        )?;
        file
    } else {
        None
    };
    if let Some(file) = &metadata {
        options.device_metadata = Some(file.path().to_path_buf());
    }
    let imported = import_cutsheet_from(bytes.as_slice(), options, args)
        .map_err(|error| anyhow::anyhow!("{}", qualified.restore_labels(&format!("{error:#}"))))
        .with_context(|| format!("Failed to parse cut-sheet {}", input.display()))?;
    for w in &imported.import.warnings {
        eprintln!("  WARNING: {}", w);
    }
    for line in &imported.disposition_lines {
        eprintln!("  {}: {line}", input.display());
    }
    Ok(imported.import.fabric)
}

fn diff_term_dir(path: &Path) -> Option<&Path> {
    crate::term_graph::explicit_term_model_dir(path)
        .or_else(|| crate::term_graph::sealed_term_model_dir(path))
}

fn admit_reconciliation_report(report: &fabric_validate::ValidationReport) -> Result<()> {
    anyhow::ensure!(
        report.passed(),
        "system model failed native validation: {}",
        summarize_failed_report(report)
    );
    for check in report.checks().iter().filter(|check| !check.passed) {
        eprintln!("WARNING: {}: {}", check.check_name(), check.message);
    }
    Ok(())
}

fn admit_diff_term_checks(checks: &[serde_json::Value]) -> Result<()> {
    let rows = checks
        .iter()
        .map(fabric_validate::CheckResult::from_stored_row)
        .collect::<std::result::Result<Vec<_>, _>>()
        .context("the stored report rows are malformed")?;
    let report = fabric_validate::ValidationReport::from_checks(rows, 0);
    admit_reconciliation_report(&report)
}

fn saved_diff_resolver(
    path: &Path,
) -> Result<Option<Box<dyn fabric_reconcile::term_plan::TermResolver>>> {
    let Some(dir) = diff_term_dir(path) else {
        return Ok(None);
    };
    let seal = std::fs::read(dir.join(crate::term_graph::SEAL_FILE))
        .context("the model has no integrity seal (trust/model.sqlite.json)")?;
    authority_for_seal(dir, &fabric_engine::model_store::Seal::from_json(&seal)?)?;
    let model =
        fabric_workspace::TermModel::read(&dir.join(crate::term_graph::MODEL_FILE), &seal, "diff")?;
    admit_diff_term_checks(&model.facts().checks)?;
    Ok(Some(model.resolver()?))
}

/// Compare two state files directly and print a reconciliation plan, reusing
/// the same `reconcile()` engine and plan rendering as the workspace `plan`
/// command (no workspace required).
pub(crate) fn cmd_diff(
    desired_path: &Path,
    observed_path: &Path,
    lens_str: &str,
    stale_days: u64,
    format: OutputFormat,
    cutsheet_name: &str,
    cutsheet_medium: Option<CableMedium>,
    cutsheet_devices: Option<&Path>,
    ignored_columns: &[String],
    local_port_names: bool,
    wiring_only: bool,
    cutsheet: &CutSheetImportArgs,
) -> Result<()> {
    // Note: progress/info goes to stderr so stdout stays clean for `--format
    // json` consumers piping the plan.
    eprintln!(
        "Diffing desired {} against observed {}",
        desired_path.display(),
        observed_path.display()
    );
    let start = Instant::now();

    let lens = Lens::from_str(lens_str).ok_or_else(|| {
        anyhow::anyhow!(
            "Invalid lens: '{}'. Use: observed-only, mixed, or desired-only",
            lens_str
        )
    })?;

    let is_csv = |path: &Path| {
        diff_term_dir(path).is_none()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("csv"))
    };
    let csv_inputs = [desired_path, observed_path]
        .into_iter()
        .filter(|path| is_csv(path))
        .count();
    let has_csv = csv_inputs != 0;
    anyhow::ensure!(
        cutsheet_devices.is_none() || has_csv,
        "--devices applies only to cut-sheet CSV inputs"
    );
    anyhow::ensure!(
        ignored_columns.is_empty() || has_csv,
        "--ignore-column applies only to cut-sheet CSV inputs"
    );
    anyhow::ensure!(
        has_csv
            || (cutsheet.decommissioned.is_none()
                && cutsheet.planned.is_none()
                && cutsheet.panels.is_none()),
        "--decommissioned, --planned and --panels apply only to cut-sheet CSV inputs"
    );
    anyhow::ensure!(
        cutsheet.dispositions_out.is_none() || csv_inputs == 1,
        "--dispositions-out needs exactly one cut-sheet CSV input; run gather for each sheet"
    );
    anyhow::ensure!(
        !(local_port_names || wiring_only) || has_csv,
        "--local-port-names and --wiring-only apply only to cut-sheet CSV inputs"
    );
    anyhow::ensure!(
        !local_port_names || (csv_inputs == 1 && [desired_path, observed_path].iter().any(|p| is_verilog_project(p) || diff_term_dir(p).is_some())),
        "--local-port-names needs exactly one cut-sheet CSV and one design (design.v, design.json or a sealed model.sqlite) to resolve its port names against"
    );
    let read_design =
        |path: &Path| -> Result<Option<Box<dyn fabric_reconcile::term_plan::TermResolver>>> {
            if let Some(saved) = saved_diff_resolver(path)? {
                return Ok(Some(saved));
            }
            if !is_verilog_project(path) {
                return Ok(None);
            }
            let model = compile_workspace_term("diff", path, admit_reconciliation_report)?;
            Ok(Some(model.resolver()?))
        };
    let desired = read_design(desired_path).with_context(|| {
        format!(
            "Failed to load desired state from {}",
            desired_path.display()
        )
    })?;
    let observed = read_design(observed_path).with_context(|| {
        format!(
            "Failed to load observed state from {}",
            observed_path.display()
        )
    })?;
    let local_design = local_port_names
        .then(|| desired.as_ref().or(observed.as_ref()))
        .flatten();
    let local_session = local_design.map(|resolver| resolver.session());
    let faceplate = |device: &str, label: &str| {
        local_session
            .as_ref()
            .expect("local port names need a design")
            .faceplate_label(device, label)
    };
    let read_sheet = |path: &Path| -> Result<fabric_model::FabricDef> {
        anyhow::ensure!(
            is_csv(path),
            "diff: '{}' is not a comparison input. Pass design.v, design.json, a sealed model.sqlite, or a cut-sheet CSV",
            path.display()
        );
        let options = CutSheetOptions {
            name: cutsheet_name.to_string(),
            medium: cutsheet_medium,
            device_metadata: cutsheet_devices.map(Path::to_path_buf),
            ignored_columns: ignored_columns.to_vec(),
            ..Default::default()
        };
        if !local_port_names && !wiring_only {
            load_cutsheet_fabric(path, options, cutsheet)
        } else {
            load_local_cutsheet_fabric(
                path,
                options,
                cutsheet,
                local_port_names.then_some(&faceplate as &dyn Fn(&str, &str) -> _),
                wiring_only,
            )
        }
    };
    let as_of = Evidence::import_now("diff").last_seen;
    let options = ReconcileOptions { lens, stale_days };
    let evidence = Evidence::import_now(format!("diff:{}", observed_path.display()));
    let scope = fabric_reconcile::ReconcileLinkScope::default();
    let plan = match (desired.as_deref(), observed.as_deref()) {
        (Some(desired), Some(observed)) => fabric_reconcile::term_plan::diff_terms(
            desired, observed, &evidence, &options, scope, as_of,
        )?,
        (Some(desired), None) => {
            let observed_fabric = read_sheet(observed_path).with_context(|| {
                format!(
                    "Failed to load observed state from {}",
                    observed_path.display()
                )
            })?;
            let observed = fabric_to_observed(&observed_fabric, evidence)?;
            fabric_reconcile::term_plan::reconcile_terms(
                desired, &observed, &options, scope, as_of,
            )?
        }
        (None, Some(observed)) => {
            let desired = read_sheet(desired_path).with_context(|| {
                format!(
                    "Failed to load desired state from {}",
                    desired_path.display()
                )
            })?;
            fabric_reconcile::term_plan::reconcile_against_terms(
                &desired, observed, &evidence, &options, scope, as_of,
            )?
        }
        (None, None) => {
            let desired = read_sheet(desired_path).with_context(|| {
                format!(
                    "Failed to load desired state from {}",
                    desired_path.display()
                )
            })?;
            let observed_fabric = read_sheet(observed_path).with_context(|| {
                format!(
                    "Failed to load observed state from {}",
                    observed_path.display()
                )
            })?;
            let observed = fabric_to_observed(&observed_fabric, evidence)?;
            reconcile(&desired, &observed, &options)
        }
    };

    match format {
        OutputFormat::Json => {
            let json = serde_json::to_string_pretty(&plan)
                .context("Failed to serialize reconciliation plan to JSON")?;
            println!("{}", json);
        }
        OutputFormat::Text => {
            // Same Display rendering the workspace `plan` command uses.
            println!("{}", plan);
            eprintln!(
                "Diffed {} (desired) vs {} (observed) in {:.2}s",
                desired_path.display(),
                observed_path.display(),
                start.elapsed().as_secs_f64()
            );
        }
    }

    Ok(())
}

/// Prepare a normalized desired model from source or a verified saved model.
/// Input validation runs before any workspace or timeline is created.
pub(super) fn load_native_workspace_state(
    command: &str,
    input: &Path,
    policy: AuthorityPolicy,
    full_report: bool,
) -> Result<fabric_workspace::DesiredState> {
    if crate::term_graph::explicit_term_model_dir(input).is_some()
        || input.is_dir() && crate::term_graph::is_sealed_term_model(input)
    {
        AuthorityOutcome::new(policy, EvidenceLevel::DiagnosticOnly)
            .require("native workspace design")?;
        return load_term_workspace_state(command, input, full_report);
    }
    if !is_verilog_project(input) {
        anyhow::bail!(
            "{command}: '{}' is not a native input. Pass design.v, design.json, or a sealed model.sqlite.",
            input.display()
        );
    }
    AuthorityOutcome::new(policy, EvidenceLevel::DiagnosticOnly)
        .require("native workspace design")?;
    let model = compile_workspace_term(command, input, |report| {
        admit_design_report(report, input, full_report)
    })?;
    Ok(fabric_workspace::DesiredState::TermModel(model))
}

/// Use the same sealed archive for authored inputs to workspace and reconciliation commands.
fn compile_workspace_term(
    command: &str,
    input: &Path,
    admit: impl FnOnce(&fabric_validate::ValidationReport) -> Result<()>,
) -> Result<fabric_workspace::TermModel> {
    let scratch = tempfile::tempdir()?;
    let built = match crate::snapshot_compiler::build_archive(
        input,
        scratch.path(),
        Default::default(),
        false,
    ) {
        Ok(built) => built,
        Err(error) => {
            if let Some(failed) = error.downcast_ref::<crate::snapshot_compiler::FailedChecks>() {
                if !failed.violations.is_empty() {
                    print_text_report(&failed.checks.report);
                    return Err(error);
                }
                admit(&failed.checks.report)?;
            }
            return Err(error);
        }
    };
    admit(&built.checks.report)?;
    fabric_workspace::TermModel::read(
        &scratch.path().join(crate::term_graph::MODEL_FILE),
        &built.seal.to_json()?,
        command,
    )
}

/// Preflight existing state without creating or repairing workspace files.
fn prior_workspace_state(path: &Path) -> Result<Option<fabric_workspace::DesiredState>> {
    // With desired history the current state is Some or an error (a first
    // save interrupted before its model reads HEAD-desired, RT-ARCH-768), so
    // an empty replacement base can only mean a workspace without history.
    let state = if path.exists() {
        Workspace::open(path)?.current_desired_state().context(
            "Failed to parse existing desired state; refusing to replace it as a fresh design",
        )?
    } else {
        None
    };
    let store = fabric_workspace::timeline::TimelineStore::read_only(path);
    fabric_workspace::timeline::change::validate_desired_append(&store)
        .context("Failed to validate drift timeline before saving desired state")?;
    fabric_workspace::timeline::change::validate_desired_base(&store, state.as_ref())?;
    Ok(state)
}

/// Save complete desired facts; the separately reported delta describes cables.
pub(super) fn save_workspace_revision(
    path: &Path,
    name: &str,
    state: &fabric_workspace::DesiredState,
    message: &str,
    scope: Option<String>,
    authority: AuthorityOutcome,
) -> Result<Workspace> {
    use fabric_workspace::timeline::{canonical, change, TimelineStore};
    let base = prior_workspace_state(path)?;
    // Each state is encoded once. Its bytes are decoded here only when the state does not carry
    // the proof that a decode already validated exactly them (a design from sources, or a model
    // whose canonical encoding differs from the bytes it was decoded from); the preparation then
    // serves the timeline blob, the link rows and the files written below.
    let base = base
        .as_ref()
        .map(canonical::PreparedDesiredSnapshot::new)
        .transpose()?;
    // Admit the exact proposed payload before creating any workspace files.
    let prepared = canonical::PreparedDesiredSnapshot::new(state)?;
    let mut workspace = Workspace::open_or_create(path, name)?;
    let store = TimelineStore::open(path)?;
    let base_bytes = base.as_ref().map_or(
        canonical::EMPTY_DESIRED_SNAPSHOT_BYTES,
        canonical::PreparedDesiredSnapshot::bytes,
    );
    if base_bytes != prepared.bytes() {
        change::apply_prepared_change(&store, base.as_ref(), &prepared, message, scope)?;
    }
    drop(base);
    workspace.save_prepared_desired_state(&prepared)?;
    write_workspace_authority_metadata(path, authority)?;
    Ok(workspace)
}

pub(crate) fn cmd_capture(workspace: &Path, observed: bool) -> Result<()> {
    use fabric_workspace::timeline::{canonical, change, TimelineStore};
    let ws = Workspace::open(workspace)?;
    let readonly = TimelineStore::read_only(&ws.root);
    if observed {
        let obs: ObservedTopology = ws
            .load_latest_observed()?
            .context("no observed state; run 'computwin gather' first")?;
        change::validate_observed_append(&readonly)?;
        let store = TimelineStore::open(&ws.root)?;
        let c = change::capture_observed(&store, &obs, "capture")?;
        eprintln!("captured observed {}", &c.id[..12.min(c.id.len())]);
    } else {
        let desired = ws
            .load_desired()
            .context("workspace has no valid desired state")?;
        change::validate_desired_append(&readonly)?;
        let base = change::head_desired_snapshot(&readonly)?.map(|snapshot| snapshot.into_state());
        // Each state is encoded once, and decoded only if it is not already proven (both come
        // from decodes here); the comparison, the link rows and the blobs share those bytes.
        let base = base
            .as_ref()
            .map(canonical::PreparedDesiredSnapshot::new)
            .transpose()?;
        let desired = canonical::PreparedDesiredSnapshot::new(&desired)?;
        let base_bytes = base.as_ref().map_or(
            canonical::EMPTY_DESIRED_SNAPSHOT_BYTES,
            canonical::PreparedDesiredSnapshot::bytes,
        );
        if base_bytes == desired.bytes() {
            eprintln!("no change: desired state is identical to captured state");
        } else {
            let store = TimelineStore::open(&ws.root)?;
            let c =
                change::apply_prepared_change(&store, base.as_ref(), &desired, "capture", None)?;
            eprintln!("captured desired {}", &c.id[..12.min(c.id.len())]);
        }
    }
    Ok(())
}

pub(crate) fn cmd_change(action: ChangeAction) -> Result<()> {
    use fabric_workspace::timeline::{change, TimelineStore};
    match action {
        ChangeAction::Apply {
            workspace,
            message,
            scope,
            spec,
        } => {
            let new_desired = load_native_workspace_state(
                "change apply",
                &spec,
                AuthorityPolicy::DiagnosticReview,
                true,
            )?;
            save_workspace_revision(
                &workspace,
                &new_desired.name(),
                &new_desired,
                &message,
                scope,
                AuthorityOutcome::new(
                    AuthorityPolicy::DiagnosticReview,
                    EvidenceLevel::DiagnosticOnly,
                ),
            )?;
            eprintln!("desired state saved");
            Ok(())
        }
        ChangeAction::Revert {
            workspace,
            change_id,
        } => {
            let mut ws = Workspace::open(&workspace)?;
            // Before appending the revert or restoring any desired file: check
            // the index and refs, check the current pair against HEAD-desired,
            // and decode the target's base payload (revert_change decodes the
            // current base and the target again). Other history is not read.
            let current = ws.load_desired()?;
            let readonly = TimelineStore::read_only(&ws.root);
            change::validate_desired_base(&readonly, Some(&current))?;
            let target = change::revert_target_snapshot(&readonly, &change_id)?;
            let store = TimelineStore::open(&ws.root)?;
            let c = change::revert_change(&store, &change_id)?;
            match target {
                Some(snapshot) => {
                    ws.save_desired_state(&snapshot.into_state())?;
                    write_workspace_authority_metadata(
                        &ws.root,
                        AuthorityOutcome::new(
                            AuthorityPolicy::DiagnosticReview,
                            EvidenceLevel::DiagnosticOnly,
                        ),
                    )?;
                }
                None => ws.clear_desired()?,
            }
            eprintln!("reverted as {}", &c.id[..12.min(c.id.len())]);
            Ok(())
        }
        ChangeAction::Log { workspace, format } => {
            let ws = fabric_workspace::Workspace::open(&workspace)?;
            let store = TimelineStore::read_only(&ws.root);
            let changes = change::load_changes(&store)?;
            if format == OutputFormat::Json {
                let views = changes
                    .iter()
                    .map(|c| change::change_view(&store, c))
                    .collect::<Result<Vec<_>>>()?;
                println!("{}", serde_json::to_string_pretty(&views)?);
            } else {
                // The row counts suffice; the text log reads no delta blob.
                for c in changes.iter().rev() {
                    println!(
                        "{}  {}  (+{} -{} ~{})",
                        &c.id[..12.min(c.id.len())],
                        c.message,
                        c.expected_delta.links_added,
                        c.expected_delta.links_removed,
                        c.expected_delta.links_changed,
                    );
                }
            }
            Ok(())
        }
        ChangeAction::Show {
            workspace,
            change_id,
        } => {
            let ws = fabric_workspace::Workspace::open(&workspace)?;
            let store = TimelineStore::read_only(&ws.root);
            let c = match change::resolve_ref(&store, &change_id)? {
                fabric_workspace::timeline::TimelineRef::Change(change) => change,
                fabric_workspace::timeline::TimelineRef::Observed(_) => {
                    anyhow::bail!(
                        "timeline ref `{change_id}` names an observed commit, not a change"
                    )
                }
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&change::change_view(&store, &c)?)?
            );
            Ok(())
        }
    }
}

pub(crate) fn cmd_delta(
    workspace: &Path,
    from: &str,
    to: &str,
    format: OutputFormat,
) -> Result<()> {
    use fabric_reconcile::delta::TopologyDelta;
    use fabric_workspace::timeline::{change, TimelineStore};
    let ws = fabric_workspace::Workspace::open(workspace)?;
    // A delta only reads the timeline (RT-ARCH-771).
    let store = TimelineStore::read_only(&ws.root);
    let rf = change::resolve_ref(&store, from)?;
    let rt = change::resolve_ref(&store, to)?;
    let from_bytes = change::state_bytes(&store, &rf)?;
    let to_bytes = change::state_bytes(&store, &rt)?;
    let structural = change::structural_from_canonical(&from_bytes, &to_bytes)?;
    let td = TopologyDelta {
        structural,
        drift: None,
    };
    if format == OutputFormat::Json {
        println!("{}", serde_json::to_string_pretty(&td)?);
    } else {
        let count = |links: usize, runs: &[fabric_reconcile::delta::LinkRun]| {
            links as u128 + runs.iter().map(|run| u128::from(run.count)).sum::<u128>()
        };
        let delta = &td.structural;
        println!(
            "+{} links, -{} links, ~{} links",
            count(delta.links_added.len(), &delta.runs_added),
            count(delta.links_removed.len(), &delta.runs_removed),
            count(delta.links_changed.len(), &delta.runs_changed)
        );
    }
    Ok(())
}

pub(crate) fn cmd_baseline(workspace: &Path, set: Option<String>) -> Result<()> {
    use fabric_workspace::timeline::{change, TimelineStore};
    let ws = fabric_workspace::Workspace::open(workspace)?;
    match set {
        Some(id) => {
            let store = TimelineStore::open(&ws.root)?;
            let change = match change::resolve_ref(&store, &id)? {
                fabric_workspace::timeline::TimelineRef::Change(change) => change,
                fabric_workspace::timeline::TimelineRef::Observed(_) => {
                    anyhow::bail!("baseline ref `{id}` names an observed commit, not a change")
                }
            };
            store.set_ref("baseline", &change.id)?;
            eprintln!(
                "baseline pinned to {}",
                &change.id[..12.min(change.id.len())]
            );
        }
        // Showing the baseline only reads the timeline (RT-ARCH-771).
        None => match TimelineStore::read_only(&ws.root).refs()?.get("baseline") {
            Some(b) => println!("{b}"),
            None => eprintln!("no baseline pinned"),
        },
    }
    Ok(())
}
