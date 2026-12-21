use fabric_engine::verilog_resolution::ResolutionFailure;
use fabric_verilog::constraint_diagnostics::{ConstraintFailure, ConstraintFailureClass};
use std::fs;

/// A full-scale project's authored budgets, plus a deterministic insufficient
/// stage budget. Elapsed time cannot establish a design's minimum work.
/// One output byte is exceeded even by the tool identity, without requiring
/// expensive full-scale elaboration merely to test authored limit plumbing.
/// The direct-fixture test above separately checks the instance limit.
pub(super) struct Measured {
    pub(super) project: &'static str,
    pub(super) authored: &'static [(&'static str, u64)],
    below_need: (&'static str, u64),
}

pub(super) const MEASURED: [Measured; 21] = [
    Measured {
        project: "azure-ai-inspired",
        authored: &[
            ("elaboration_seconds", 300),
            ("constraint_seconds", 300),
            ("resolution_seconds", 1300),
        ],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "datacenter",
        authored: &[
            ("elaboration_seconds", 300),
            ("constraint_seconds", 300),
            ("resolution_seconds", 600),
        ],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "nvl72-greenfield-fill",
        authored: &[
            ("elaboration_seconds", 300),
            ("constraint_seconds", 300),
            ("resolution_seconds", 1000),
        ],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "cm2-hypercube",
        authored: &[("elaboration_seconds", 300)],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "showcase-cm-2",
        authored: &[
            ("elaboration_seconds", 300),
            ("constraint_seconds", 300),
            ("resolution_seconds", 600),
        ],
        // Exercise the authored Tcl command counter, independent of host speed.
        below_need: ("constraint_commands", 1),
    },
    Measured {
        project: "gb200-ai-pod-960kw",
        authored: &[("constraint_seconds", 300), ("resolution_seconds", 1400)],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "gb200-dual-row",
        authored: &[("constraint_seconds", 300), ("resolution_seconds", 1500)],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "gb200-4plane-breakout",
        authored: &[("constraint_seconds", 300), ("resolution_seconds", 1400)],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "gb200-16rack",
        authored: &[
            ("elaboration_seconds", 300),
            ("constraint_seconds", 300),
            ("resolution_seconds", 1800),
        ],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "gb200-merged-core",
        authored: &[("constraint_seconds", 300), ("resolution_seconds", 700)],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "gb200-aria-800g",
        authored: &[("constraint_seconds", 300), ("resolution_seconds", 600)],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "gb200-single-hall-leaf",
        authored: &[
            ("elaboration_seconds", 300),
            ("constraint_seconds", 300),
            ("resolution_seconds", 1100),
        ],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "nvidia-gb300-ai-factory-8su",
        authored: &[("constraint_seconds", 300), ("resolution_seconds", 600)],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "showcase-cm-5",
        authored: &[
            ("elaboration_seconds", 300),
            ("constraint_seconds", 300),
            ("resolution_seconds", 400),
        ],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "showcase-lumi",
        authored: &[
            ("elaboration_seconds", 300),
            ("constraint_seconds", 300),
            ("resolution_seconds", 1_800),
        ],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "showcase-alps",
        authored: &[
            ("elaboration_seconds", 300),
            ("constraint_seconds", 300),
            ("resolution_seconds", 1_800),
        ],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "showcase-summit",
        authored: &[
            ("elaboration_seconds", 300),
            ("constraint_seconds", 300),
            ("resolution_seconds", 1_800),
        ],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "showcase-frontier",
        authored: &[
            ("elaboration_seconds", 300),
            ("constraint_seconds", 300),
            ("constraint_commands", 20_000_000),
            ("constraint_memory_bytes", 1_073_741_824),
            ("constraint_output_bytes", 16_777_216),
            ("resolution_seconds", 3_600),
        ],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "showcase-el-capitan",
        authored: &[
            ("elaboration_seconds", 400),
            ("constraint_seconds", 300),
            ("constraint_commands", 20_000_000),
            ("constraint_memory_bytes", 1_207_959_552),
            ("constraint_output_bytes", 16_777_216),
            ("resolution_seconds", 3_600),
        ],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "showcase-aurora",
        authored: &[
            ("elaboration_seconds", 400),
            ("constraint_seconds", 300),
            ("constraint_commands", 40_000_000),
            ("constraint_memory_bytes", 1_610_612_736),
            ("constraint_output_bytes", 25_165_824),
            ("resolution_seconds", 7_200),
        ],
        below_need: ("elaboration_output_bytes", 1),
    },
    Measured {
        project: "showcase-colossus",
        authored: &[
            ("elaboration_seconds", 500),
            ("constraint_seconds", 720),
            ("constraint_commands", 4_000_000),
            ("constraint_memory_bytes", 5_368_709_120),
            ("constraint_output_bytes", 67_108_864),
            ("resolution_seconds", 15_000),
        ],
        below_need: ("elaboration_output_bytes", 1),
    },
];

pub(super) fn repository() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Copy one project with the repository-relative layout its manifest uses.
fn copied(name: &str, budgets: serde_json::Value) -> (tempfile::TempDir, std::path::PathBuf) {
    let root = repository();
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("examples/designs").join(name);
    copy_tree(&root.join("examples/designs").join(name), &project);
    copy_tree(&root.join("libraries"), &dir.path().join("libraries"));
    let path = project.join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for specification in manifest["specifications"].as_array().unwrap() {
        let relative = specification.as_str().unwrap();
        if let Some(shared) = relative.strip_prefix("../../../") {
            let target = dir.path().join(shared);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::copy(root.join(shared), target).unwrap();
        }
    }
    for (key, value) in budgets.as_object().unwrap() {
        manifest["resource_budgets"][key] = value.clone();
    }
    fs::write(&path, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
    (dir, project)
}

pub(super) fn assert_below_need_rejects(name: &str) {
    let measured = MEASURED.iter().find(|m| m.project == name).unwrap();
    let (key, value) = measured.below_need;
    let (_dir, project) = copied(name, serde_json::json!({ key: value }));
    let archive = tempfile::tempdir().unwrap();
    let error = match fabric_engine::model_store::physical::build_archive(
        &project.join("design.v"),
        archive.path(),
        Default::default(),
        false,
    ) {
        Err(error) => error,
        Ok(_) => panic!("{name}: a budget smaller than the measured need must fail closed"),
    };
    if let Some(failure) = error.downcast_ref::<ResolutionFailure>() {
        assert!(
            matches!(failure, ResolutionFailure::ResourceLimit(_)),
            "{name}: {error:#}"
        );
    }
    if key == "constraint_commands" {
        let cause = error
            .downcast_ref::<ConstraintFailure>()
            .unwrap_or_else(|| panic!("{name}: {error:#}"));
        assert_eq!(cause.class, ConstraintFailureClass::ResourceLimit, "{name}");
    } else {
        assert!(
            error
                .downcast_ref::<fabric_verilog::elaborate::ElaborationBudgetExceeded>()
                .is_some(),
            "{name}: {error:#}"
        );
    }
}
