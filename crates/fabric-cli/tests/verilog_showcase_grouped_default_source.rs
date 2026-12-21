//! Default grouped-showcase journey in its own scheduled test binary.

#[path = "support/showcase_grouped.rs"]
mod showcase_grouped;

use showcase_grouped::{run, Project, CLOS, DRAGONFLY};

const PROJECTS: &[Project] = &[
    Project {
        name: "showcase-cm-5",
        libraries: CLOS,
        inventory: [1024, 48, 176, 160, 2048, 4096, 8192],
        connector: "LcDuplex",
        strands: "2",
        lengths: &[(1000, 2048), (3000, 1024), (6000, 1024)],
    },
    Project {
        name: "showcase-lumi",
        libraries: DRAGONFLY,
        inventory: [2978, 768, 1152, 1152, 24920, 61064, 97488],
        connector: "Mpo12",
        strands: "12",
        lengths: &[(1000, 23824), (2000, 11904), (3000, 11912), (10000, 1104)],
    },
    Project {
        name: "showcase-alps",
        libraries: DRAGONFLY,
        inventory: [2688, 768, 1104, 1104, 23760, 59904, 90528],
        connector: "Mpo12",
        strands: "12",
        lengths: &[(1000, 21504), (2000, 11904), (3000, 10752), (10000, 1104)],
    },
    Project {
        name: "showcase-summit",
        libraries: CLOS,
        inventory: [4608, 1320, 1896, 1104, 28224, 56736, 93312],
        connector: "Mpo12",
        strands: "12",
        lengths: &[(1000, 18432), (3000, 9216), (6000, 9504), (10000, 9504)],
    },
];

fn run_all(projects: &[Project]) {
    for project in projects {
        run(project);
    }
}

#[test]
fn showcase_grouped_projects_build_and_reopen_without_sources() {
    run_all(PROJECTS);
}

#[test]
fn source_free_checks_overlap_on_small_grouped_project() {
    showcase_grouped::run_parallel_reopens(&PROJECTS[0]);
}
