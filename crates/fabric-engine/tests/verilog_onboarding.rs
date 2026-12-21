#![cfg(feature = "verilog")]
//! The one-plane and four-plane onboarding halls are verified by analysis, not by comparison with
//! a saved expansion (RT-ARCH-809).
//!
//! Each hall is written below as formulas of its parameters (rows, compute racks per row, nodes
//! per rack, planes, leaf and spine radix): computer `c` of a row (rack `c / 4`, node `c % 4`)
//! attaches NIC `p` to port `c` of the row's plane-`p` leaf, the leaf's uplink `k` goes to port
//! `row * uplinks + k` of the plane-`p` spine, and a plane never touches another plane. The
//! built model is checked against those formulas and against the product's analyses
//! (`validate_materialized`, port-level hop distances, plane isolation, the persistence round
//! trip). The same checks are shown to reject deliberately wrong halls.
#[path = "support/onboarding_analysis.rs"]
mod oa;
use oa::Expected;
use serde_json::Value;
use std::{fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The authored dimensions of one hall design (HDL parameters of `onboarding.v`).
struct Hall {
    project: &'static str,
    planes: usize,
    racks_per_row: usize,
    nodes_per_rack: usize,
    /// Leaf ports below the uplink block are host ports; uplinks start here.
    uplink_base: usize,
    uplinks: usize,
    radix: usize,
    host_mm: u64,
    uplink_mm: u64,
    positions: u32,
    /// Prefix of the configured components (`configured.onboarding.<prefix>.<kind>.v1`).
    prefix: &'static str,
}

const ONE: Hall = Hall {
    project: "onboarding-leaf-spine",
    planes: 1,
    racks_per_row: 1,
    nodes_per_rack: 4,
    uplink_base: 8,
    uplinks: 4,
    radix: 16,
    host_mm: 2000,
    uplink_mm: 8000,
    positions: 2,
    prefix: "one",
};
const FOUR: Hall = Hall {
    project: "onboarding-four-planes",
    planes: 4,
    racks_per_row: 2,
    nodes_per_rack: 4,
    uplink_base: 16,
    uplinks: 8,
    radix: 32,
    host_mm: 3000,
    uplink_mm: 15000,
    positions: 8,
    prefix: "four",
};

impl Hall {
    fn computers_per_row(&self) -> usize {
        self.racks_per_row * self.nodes_per_rack
    }
    fn node(&self, row: usize, c: usize) -> String {
        let (k, n) = (c / self.nodes_per_rack, c % self.nodes_per_rack);
        format!("DC/HALL/rows[{row}]/row/racks[{k}]/rack/nodes[{n}]/node")
    }
    fn compute_rack(&self, row: usize, k: usize) -> String {
        format!("DC/HALL/rows[{row}]/row/racks[{k}]/rack")
    }
    /// The single-plane hall has no plane scope between the row and the leaf rack.
    fn plane(&self) -> &'static str {
        if self.planes == 1 {
            ""
        } else {
            "/plane"
        }
    }
    fn leaf_rack(&self, row: usize, p: usize) -> String {
        format!("DC/HALL/rows[{row}]/row/planes[{p}]{}/rack", self.plane())
    }
    fn spine_rack(&self, p: usize) -> String {
        format!("DC/HALL/planes[{p}]{}/row/rack", self.plane())
    }
    fn spec(&self, kind: &str) -> String {
        format!("configured.onboarding.{}.{kind}.v1", self.prefix)
    }

    fn expected(&self, rows: usize) -> Expected {
        let files = ["onboarding.json"];
        let mut e = Expected::for_device(&files, &self.spec("leaf"));
        let unit = |kind: &str| oa::spec_rack_units(&files, &self.spec(kind));
        let (node_u, leaf_u, spine_u) = (unit("computer"), unit("leaf"), unit("spine"));
        let top = 42; // rack units of every rack of the design
        for r in 0..rows {
            let row = format!("DC/HALL/rows[{r}]/row");
            for k in 0..self.racks_per_row {
                let rack = self.compute_rack(r, k);
                e.rack(&rack, &row, (k * 600) as i64, (r * 2400) as i64);
                for n in 0..self.nodes_per_rack {
                    let node = format!("{rack}/nodes[{n}]/node");
                    e.compute(&node, self.planes as u32, 0, node_u);
                    // Nodes stack downward from the top unit.
                    e.place(&node, &rack, top + 1 - node_u * (n as u32 + 1), node_u);
                }
            }
            for p in 0..self.planes {
                let rack = self.leaf_rack(r, p);
                let x = ((self.racks_per_row + p) * 600) as i64;
                e.rack(&rack, &row, x, (r * 2400) as i64);
                let leaf = format!("{rack}/leaf");
                e.switch(&leaf, "leaf", self.radix as u32, leaf_u);
                e.place(&leaf, &rack, top + 1 - leaf_u, leaf_u);
                // Computer `c` of the row: NIC `p` to leaf port `c`.
                for c in 0..self.computers_per_row() {
                    e.direct(
                        &format!("{}/nic{p}", self.node(r, c)),
                        &format!("{leaf}/p{c}"),
                        self.positions,
                        self.host_mm,
                    );
                }
                // Uplink `k` of row `r` to spine port `r * uplinks + k`.
                for k in 0..self.uplinks {
                    e.direct(
                        &format!("{leaf}/p{}", self.uplink_base + k),
                        &format!("{}/spine/p{}", self.spine_rack(p), r * self.uplinks + k),
                        self.positions,
                        self.uplink_mm,
                    );
                }
            }
        }
        for p in 0..self.planes {
            let rack = self.spine_rack(p);
            let spine = format!("{rack}/spine");
            let row = rack.strip_suffix("/rack").unwrap().to_owned();
            e.rack(&rack, &row, 0, ((rows + p) * 2400) as i64);
            e.switch(&spine, "spine", self.radix as u32, spine_u);
            e.place(&spine, &rack, top + 1 - spine_u, spine_u);
            e.planes.insert(
                format!("domain:plane{p}"),
                (0..rows)
                    .flat_map(|r| (0..self.computers_per_row()).map(move |c| (r, c)))
                    .map(|(r, c)| format!("{}/nic{p}", self.node(r, c)))
                    .collect(),
            );
        }
        e
    }

    /// Computers terminate paths: two NICs of one plane are 2 hops apart through their leaf when
    /// the computers share a row and 4 hops apart through the spine otherwise.
    fn hops(&self) -> impl Fn(&str, &str) -> usize {
        let row = |nic: &str| {
            nic.split("rows[")
                .nth(1)
                .unwrap()
                .split(']')
                .next()
                .unwrap()
                .to_owned()
        };
        move |a: &str, b: &str| if row(a) == row(b) { 2 } else { 4 }
    }

    fn compile(&self, rows: usize) -> oa::BuiltHall {
        let dir = root().join(format!("examples/designs/{}", self.project));
        if rows == 2 {
            return oa::compile_path(&dir.join("design.v"))
                .unwrap_or_else(|e| panic!("native {}: {e:#}", self.project));
        }
        let temp = copied(self.project, rows);
        oa::compile_path(&temp.path().join("design.v"))
            .unwrap_or_else(|e| panic!("native {} with {rows} rows: {e:#}", self.project))
    }
}

/// The design with its `ROWS` parameter changed, in a scratch directory.
fn copied(project: &str, rows: usize) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let dir = root().join(format!("examples/designs/{project}"));
    fs::create_dir(temp.path().join("lib")).unwrap();
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(dir.join(file), temp.path().join(file)).unwrap();
    }
    fs::copy(
        root().join("libraries/devices/onboarding.v"),
        temp.path().join("lib/onboarding.v"),
    )
    .unwrap();
    fs::copy(
        root().join("specifications/configured/onboarding.json"),
        temp.path().join("specs.json"),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(dir.join("design.json")).unwrap()).unwrap();
    manifest["parameters"]["ROWS"] = rows.into();
    manifest["library_dirs"] = serde_json::json!(["lib"]);
    manifest["specifications"] = serde_json::json!(["specs.json"]);
    fs::write(
        temp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    temp
}

fn verify(hall: &Hall, rows: usize) {
    let native = hall.compile(rows);
    let f = &native.fabric;
    let e = hall.expected(rows);
    oa::check(&native, &e);
    let hops = hall.hops();
    let bad = oa::plane_violations(f, &e, Some(&hops));
    assert!(bad.is_empty(), "{:#?}", &bad[..bad.len().min(5)]);
    // Counts, as formulas of the parameters.
    let computers = rows * hall.computers_per_row();
    let leaves = rows * hall.planes;
    let spines = hall.planes;
    let nics = computers * hall.planes;
    let links = nics + leaves * hall.uplinks;
    assert_eq!(
        (
            f.computes.len(),
            f.switches.len(),
            f.racks.len(),
            f.connections.len(),
            f.transceivers.len()
        ),
        (
            computers,
            leaves + spines,
            rows * (hall.racks_per_row + hall.planes) + hall.planes,
            links,
            nics + (leaves + spines) * hall.radix
        )
    );
    // No panels, passive hardware or GPU ownership: every link is one cable.
    assert!(f.panels.is_empty());
    assert!(f
        .internal_topology
        .as_ref()
        .is_none_or(|i| i.instances.is_empty()));
    assert_eq!(f.connectors.len(), 2 * links);
    // The product's graph distances agree with the formulas' hops, plane by plane.
    assert_eq!(f.required_reachability_domains.len(), hall.planes);
}

#[test]
fn leaf_spine_hall_matches_its_parameter_formulas() {
    verify(&ONE, 2);
}

#[test]
fn four_plane_hall_matches_its_parameter_formulas() {
    verify(&FOUR, 2);
}

#[test]
fn editable_row_boundary_matches_its_parameter_formulas() {
    verify(&ONE, 1);
    verify(&FOUR, 1);
}

/// Deliberately wrong halls are reported by the same checks.
#[test]
fn wrong_halls_are_rejected() {
    for hall in [&ONE, &FOUR] {
        let native = hall.compile(2);
        let e = hall.expected(2);
        let hops = hall.hops();
        let check = |m: &fabric_model::FabricDef| {
            let mut bad = oa::violations(m, &e);
            bad.extend(oa::plane_violations(m, &e, Some(&hops)));
            bad
        };
        oa::assert_rejects(
            &native.fabric,
            &check,
            vec![
                oa::standard_mutations(),
                oa::common_mutations(),
                vec![(
                    "a leaf uplink moved to a spine port of another row",
                    Box::new(|m: &mut fabric_model::FabricDef| {
                        let c = m
                            .connections
                            .iter_mut()
                            .find(|c| c.dst_path.contains("/spine/p"))
                            .unwrap();
                        c.dst_path = c.dst_path.rsplit_once('/').unwrap().0.to_owned() + "/p15";
                    }),
                )],
            ],
        );
        // A hall built with one row is not the two-row hall, and the reverse.
        let one = hall.compile(1);
        assert!(!oa::violations(&one.fabric, &e).is_empty());
        let wrong_rows = hall.expected(1);
        assert!(!oa::violations(&native.fabric, &wrong_rows).is_empty());
    }
}

#[test]
fn onboarding_rejects_population_outside_authored_hall_capacity() {
    for project in ["onboarding-leaf-spine", "onboarding-four-planes"] {
        let temp = copied(project, 3);
        let error = oa::compile_path(&temp.path().join("design.v"))
            .err()
            .unwrap();
        let error = format!("{error:#}");
        assert!(
            error.lines().any(|line| line.contains("ERROR: Module")
                && line.contains("rt_error_onboarding_rows_must_be_one_or_two")),
            "{error}"
        );
    }
}
