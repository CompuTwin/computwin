#![cfg(feature = "verilog")]
//! Getting-started 06 and the two cut-sheet designs (`onboarding-checked-resolved`,
//! `cutsheet-co-constraints`, `cutsheet-sample-infer`) are verified by analysis, not by comparison
//! with a saved expansion (RT-ARCH-809).
//!
//! Each design is written below as formulas of its parameters:
//!
//! - gs06 (`COMPUTERS = n`): computer `i` patches 2 m to port 0 of leaf `i`, leaf `i` port 1 runs
//!   4 m to spine port `i`.
//! - co-constraints: computer `n` of rack `r` runs 3 m to port `r` of leaf `n`; leaf `l` uplink
//!   `k` runs 18 m to port `l` of spine `(l + k) % 2`.
//! - sample-infer: computer `n` patches 1 m to face `n` of its rack panel, a 3 m trunk joins
//!   back face `n` to back face `n` of the leaf rack's panel, and 1 m reaches leaf port `n`; leaf
//!   port `16 + k` runs 6 m to spine port `k`.
//!
//! The built models are checked against those formulas, the specification's panel declarations,
//! the product's physical route tracer, port-level reachability, `validate_materialized` and the
//! persistence round trip. The same check is shown to reject deliberately wrong designs, and
//! forged persisted models are rejected on load.
#[path = "support/onboarding_analysis.rs"]
mod oa;
use oa::Expected;
use serde_json::Value;
use std::{fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const TOP: u32 = 42;

/// A design with its authored specification and the population parameter it is built with.
struct Design {
    project: &'static str,
    spec: &'static str,
}

const GS06: Design = Design {
    project: "onboarding-checked-resolved",
    spec: "onboarding-checked-resolved.json",
};
const CO: Design = Design {
    project: "cutsheet-co-constraints",
    spec: "cutsheet-co-constraints.json",
};
const INFER: Design = Design {
    project: "cutsheet-sample-infer",
    spec: "cutsheet-sample-infer.json",
};

/// getting-started 06 with `n` complete computer/leaf legs under one two-port spine.
fn expected_gs06(n: usize) -> Expected {
    let files = [GS06.spec];
    let mut e = Expected::for_device(&files, "configured.gs06.leaf.v1");
    let unit = |kind: &str| oa::spec_rack_units(&files, &format!("configured.gs06.{kind}.v1"));
    let (node_u, leaf_u, spine_u) = (unit("computer"), unit("leaf"), unit("spine"));
    let spine = "DC/HALL/spine_row/rack";
    e.rack(spine, "DC/HALL/spine_row", 0, 2400);
    e.switch(&format!("{spine}/spine"), "spine", 2, spine_u);
    e.place(&format!("{spine}/spine"), spine, TOP + 1 - spine_u, spine_u);
    for i in 0..n {
        let (rack, leaf_rack) = (
            format!("DC/HALL/row/racks[{i}]/rack"),
            format!("DC/HALL/row/leaves[{i}]/rack"),
        );
        let (node, leaf) = (format!("{rack}/node"), format!("{leaf_rack}/leaf"));
        e.rack(&rack, "DC/HALL/row", (i * 600) as i64, 0);
        e.rack(&leaf_rack, "DC/HALL/row", ((n + i) * 600) as i64, 0);
        e.compute(&node, 1, 0, node_u);
        e.place(&node, &rack, TOP + 1 - node_u, node_u);
        e.switch(&leaf, "leaf", 2, leaf_u);
        e.place(&leaf, &leaf_rack, TOP + 1 - leaf_u, leaf_u);
        e.direct(&format!("{node}/nic0"), &format!("{leaf}/p0"), 2, 2000);
        e.direct(
            &format!("{leaf}/p1"),
            &format!("{spine}/spine/p{i}"),
            2,
            4000,
        );
    }
    e
}

/// The cut-sheet walkthrough: 4 computers in 2 racks, 2 four-port leaves, 2 two-port spines.
fn expected_co() -> Expected {
    let files = [CO.spec];
    let mut e = Expected::for_device(&files, "configured.cutsheet_co.leaf.v1");
    let unit =
        |kind: &str| oa::spec_rack_units(&files, &format!("configured.cutsheet_co.{kind}.v1"));
    let (node_u, leaf_u, spine_u) = (unit("computer"), unit("leaf"), unit("spine"));
    let leaf = |l: usize| format!("DC/HALL/row/leaves[{l}]/rack/leaf");
    let spine = |s: usize| format!("DC/HALL/spine_row/racks[{s}]/rack/spine");
    for r in 0..2 {
        let rack = format!("DC/HALL/row/racks[{r}]/rack");
        e.rack(&rack, "DC/HALL/row", (r * 600) as i64, 0);
        for n in 0..2 {
            let node = format!("{rack}/nodes[{n}]/node");
            e.compute(&node, 1, 0, node_u);
            e.place(&node, &rack, TOP + 1 - node_u * (n as u32 + 1), node_u);
            // Computer `n` of rack `r` to leaf `n`, port `r`.
            e.direct(
                &format!("{node}/nic0"),
                &format!("{}/p{r}", leaf(n)),
                2,
                3000,
            );
        }
        let leaf_rack = format!("DC/HALL/row/leaves[{r}]/rack");
        e.rack(&leaf_rack, "DC/HALL/row", ((2 + r) * 600) as i64, 0);
        e.switch(&leaf(r), "leaf", 4, leaf_u);
        e.place(&leaf(r), &leaf_rack, TOP + 1 - leaf_u, leaf_u);
        let spine_rack = format!("DC/HALL/spine_row/racks[{r}]/rack");
        e.rack(&spine_rack, "DC/HALL/spine_row", (r * 600) as i64, 2400);
        e.switch(&spine(r), "spine", 2, spine_u);
        e.place(&spine(r), &spine_rack, TOP + 1 - spine_u, spine_u);
    }
    // Leaf `l` uplink `k` (port `2 + k`) to spine `(l + k) % 2`, port `l`.
    for l in 0..2 {
        for k in 0..2 {
            e.direct(
                &format!("{}/p{}", leaf(l), 2 + k),
                &format!("{}/p{l}", spine((l + k) % 2)),
                2,
                18000,
            );
        }
    }
    e
}

/// Sample inference: 8 MPO12 computers through rack panels to one leaf and one spine.
fn expected_infer() -> Expected {
    let files = [INFER.spec];
    let mut e = Expected::for_device(&files, "configured.cutsheet_infer.leaf.v1");
    let unit =
        |kind: &str| oa::spec_rack_units(&files, &format!("configured.cutsheet_infer.{kind}.v1"));
    let (node_u, leaf_u, spine_u) = (unit("computer"), unit("leaf"), unit("spine"));
    let panel_spec = "configured.cutsheet_infer.panel8.v1";
    let (rack, leaf_rack, spine_rack) = (
        "DC/HALL/row/racks[0]/rack",
        "DC/HALL/row/leaves[0]/rack",
        "DC/HALL/spine_row/rack",
    );
    let (compute_panel, leaf_panel) = (format!("{rack}/panel"), format!("{leaf_rack}/panel"));
    let (leaf, spine) = (format!("{leaf_rack}/leaf"), format!("{spine_rack}/spine"));
    e.rack(rack, "DC/HALL/row", 0, 0);
    e.rack(leaf_rack, "DC/HALL/row", 600, 0);
    e.rack(spine_rack, "DC/HALL/spine_row", 0, 2400);
    e.panel(&compute_panel, rack, panel_spec, TOP);
    e.panel(&leaf_panel, leaf_rack, panel_spec, TOP);
    e.switch(&leaf, "leaf", 32, leaf_u);
    e.place(&leaf, leaf_rack, TOP - leaf_u, leaf_u);
    e.switch(&spine, "spine", 32, spine_u);
    e.place(&spine, spine_rack, TOP + 1 - spine_u, spine_u);
    for n in 0..8 {
        let node = format!("{rack}/nodes[{n}]/node");
        e.compute(&node, 1, 0, node_u);
        // Computers stack downward below the panel in the top unit.
        e.place(&node, rack, TOP - node_u * (n as u32 + 1), node_u);
        e.routed(
            (&format!("{node}/nic0"), &compute_panel, n),
            (&format!("{leaf}/p{n}"), &leaf_panel, n),
            12,
            1000,
            3000,
            1000,
        );
        e.direct(
            &format!("{leaf}/p{}", 16 + n),
            &format!("{spine}/p{n}"),
            12,
            6000,
        );
    }
    e
}

/// Hop counts between NICs: the sample designs have one NIC per computer.
fn gs06_hops(_: &str, _: &str) -> usize {
    4 // NIC, leaf, spine, other leaf, NIC
}

/// Computers `n` of different racks share leaf `n` (2 hops); other pairs cross a spine (4 hops).
fn co_hops(a: &str, b: &str) -> usize {
    let node = |nic: &str| {
        nic.split("nodes[")
            .nth(1)
            .unwrap()
            .split(']')
            .next()
            .unwrap()
            .to_owned()
    };
    if node(a) == node(b) {
        2
    } else {
        4
    }
}

fn infer_hops(_: &str, _: &str) -> usize {
    2 // every computer is on the one leaf
}

fn compile(design: &Design, parameters: Option<Value>) -> anyhow::Result<oa::BuiltHall> {
    let project = root().join("examples/designs").join(design.project);
    assert!(
        project.join("design.v").is_file(),
        "{} needs a native project",
        design.project
    );
    let dir = tempfile::tempdir().unwrap();
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(project.join(file), dir.path().join(file)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(project.join("design.json")).unwrap()).unwrap();
    fs::create_dir(dir.path().join("lib")).unwrap();
    let mut sources = vec![Value::from("design.v")];
    for library in manifest["sources"].as_array().unwrap().iter().skip(1) {
        let path = project.join(library.as_str().unwrap());
        let name = path.file_name().unwrap().to_str().unwrap();
        fs::copy(&path, dir.path().join("lib").join(name)).unwrap();
        sources.push(format!("lib/{name}").into());
    }
    manifest["sources"] = sources.into();
    let spec = project.join(manifest["specifications"][0].as_str().unwrap());
    fs::copy(spec, dir.path().join("specifications.json")).unwrap();
    manifest["specifications"] = serde_json::json!(["specifications.json"]);
    if let Some(parameters) = parameters {
        manifest["parameters"] = parameters;
    }
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    oa::compile_path(&dir.path().join("design.v"))
}

fn analysis(
    f: &fabric_model::FabricDef,
    e: &Expected,
    hops: &dyn Fn(&str, &str) -> usize,
) -> Vec<String> {
    let mut bad = oa::violations(f, e);
    bad.extend(oa::plane_violations(f, e, Some(hops)));
    bad
}

/// The checks every design passes: the formulas, the product's analyses, the persistence round
/// trip (the reopened model passes the same checks) and the absence of derived constraints.
fn verify(native: &oa::BuiltHall, e: &Expected, hops: &dyn Fn(&str, &str) -> usize) {
    use fabric_engine::model_store::physical;
    let f = &native.fabric;
    oa::check(native, e);
    let bad = analysis(f, e, hops);
    assert!(bad.is_empty(), "{:#?}", &bad[..bad.len().min(5)]);
    let (_seal, db) = physical::open_archive(native.archive_dir.path()).unwrap();
    let reopened = physical::load_primary(&db).unwrap().fabric().unwrap();
    let bad = analysis(&reopened, e, hops);
    assert!(bad.is_empty(), "{:#?}", &bad[..bad.len().min(5)]);

    // Single-plane, non-isolated designs carry no explicit reachability partition; the global
    // NIC contract applies.
    assert!(f.required_reachability_domains.is_empty());
    assert!(native.checks.producer.isolation_findings.is_empty());
    assert!(native.checks.producer.power_budgets.is_empty());
    assert!(f
        .internal_topology
        .as_ref()
        .is_none_or(|t| t.instances.is_empty()));
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    assert!(
        view.constraint_results
            .iter()
            .all(|c| c.severity != "error"),
        "{:?}",
        view.constraint_results
    );
}

/// A model with a mutation must be reported by the same analysis; the persisted archive with a
/// forged field must not load.
fn rejects(
    native: &oa::BuiltHall,
    e: &Expected,
    hops: &dyn Fn(&str, &str) -> usize,
    with_panels: bool,
) {
    use fabric_engine::model_store::{physical, MODEL_FILE, SEAL_FILE};
    let check = |m: &fabric_model::FabricDef| {
        let mut bad = analysis(m, e, hops);
        bad.extend(oa::route_violations(m));
        bad
    };
    let mut groups = vec![oa::standard_mutations(), oa::common_mutations()];
    if with_panels {
        groups.push(oa::panel_mutations());
    }
    oa::assert_rejects(&native.fabric, &check, groups);

    let copy_archive = || {
        let copy = tempfile::tempdir().unwrap();
        fs::create_dir_all(copy.path().join("trust")).unwrap();
        fs::copy(
            native.archive_dir.path().join(MODEL_FILE),
            copy.path().join(MODEL_FILE),
        )
        .unwrap();
        fs::copy(
            native.archive_dir.path().join(SEAL_FILE),
            copy.path().join(SEAL_FILE),
        )
        .unwrap();
        copy
    };

    // Unresealed mutation of installed optic fact in SQLite fails archive seal verification.
    let forged = copy_archive();
    {
        let db = rusqlite::Connection::open(forged.path().join(MODEL_FILE)).unwrap();
        let updated = db
            .execute(
                "update physical_fact set value=replace(value, 'catalog_ref', 'catalog_ref_bad') where collection='transceivers'",
                [],
            )
            .unwrap();
        assert!(updated > 0);
    }
    assert!(
        physical::open_archive(forged.path()).is_err(),
        "unresealed installed optic mutation must reject"
    );

    // Resealed mutation of component specification (port/panel/optic definition) fails binding verification.
    let forged = copy_archive();
    let sqlite_path = forged.path().join(MODEL_FILE);
    {
        let db = rusqlite::Connection::open(&sqlite_path).unwrap();
        db.execute(
            "update component_specification set value=replace(value, '\"revision\":\"1\"', '\"revision\":\"forged\"')",
            [],
        )
        .unwrap();
    }
    let seal = physical::seal(&sqlite_path).unwrap();
    fs::write(forged.path().join(SEAL_FILE), seal.to_json().unwrap()).unwrap();
    let (_, db) = physical::open_archive(forged.path()).unwrap();
    assert!(
        physical::load_primary(&db).is_err(),
        "source-free component specification mutation must reject"
    );

    // Resealed mutation of authored clause fails installation clause verification.
    let forged = copy_archive();
    let sqlite_path = forged.path().join(MODEL_FILE);
    {
        let db = rusqlite::Connection::open(&sqlite_path).unwrap();
        db.execute("update authored_clause set value='999'", [])
            .unwrap();
    }
    let seal = physical::seal(&sqlite_path).unwrap();
    fs::write(forged.path().join(SEAL_FILE), seal.to_json().unwrap()).unwrap();
    let (_, db) = physical::open_archive(forged.path()).unwrap();
    assert!(
        physical::load_primary(&db).is_err(),
        "source-free authored clause mutation must reject"
    );
}

#[test]
fn gs06_checked_resolved_design_matches_its_parameter_formulas() {
    let native = compile(&GS06, None).unwrap();
    let e = expected_gs06(2);
    verify(&native, &e, &gs06_hops);
    let f = &native.fabric;
    // Populations as formulas of COMPUTERS: computers, leaves + 1 spine, racks, links, optics.
    let n = 2;
    assert_eq!(
        (
            f.computes.len(),
            f.switches.len(),
            f.racks.len(),
            f.panels.len(),
            f.connections.len(),
            f.transceivers.len()
        ),
        (n, n + 1, 2 * n + 1, 0, 2 * n, n + 2 * n + 2)
    );
    rejects(&native, &e, &gs06_hops, false);
}

#[test]
fn gs06_one_leg_population_matches_its_parameter_formulas() {
    // The editable COMPUTERS=1 project is one endpoint and one leaf under the same spine.
    let native = compile(&GS06, Some(serde_json::json!({"COMPUTERS": 1}))).unwrap();
    assert_eq!(native.fabric.computes.len(), 1);
    let one = expected_gs06(1);
    // With one computer no NIC has a peer, so only the leg's own wiring and distances remain.
    verify(&native, &one, &gs06_hops);
    rejects(&native, &one, &gs06_hops, false);
    // The default population is not the one-leg design, and the reverse.
    let default = compile(&GS06, None).unwrap();
    assert!(!analysis(&default.fabric, &one, &gs06_hops).is_empty());
    assert!(!analysis(&native.fabric, &expected_gs06(2), &gs06_hops).is_empty());
}

#[test]
fn gs06_rejects_populations_beyond_the_two_port_spine() {
    for computers in [0, 3] {
        let error = compile(&GS06, Some(serde_json::json!({"COMPUTERS": computers}))).unwrap_err();
        assert!(
            format!("{error:#}").contains("rt_error_gs06_computers_must_be_one_or_two"),
            "{error:#}"
        );
    }
}

#[test]
fn cutsheet_co_constraints_matches_its_parameter_formulas() {
    let native = compile(&CO, None).unwrap();
    let e = expected_co();
    verify(&native, &e, &co_hops);
    let f = &native.fabric;
    assert_eq!(
        (
            f.computes.len(),
            f.switches.len(),
            f.racks.len(),
            f.panels.len(),
            f.connections.len(),
            f.transceivers.len()
        ),
        (4, 4, 6, 0, 8, 4 + 2 * 4 + 2 * 2)
    );
    rejects(&native, &e, &co_hops, false);
}

#[test]
fn cutsheet_sample_infer_matches_its_parameter_formulas() {
    let native = compile(&INFER, None).unwrap();
    let e = expected_infer();
    verify(&native, &e, &infer_hops);
    let f = &native.fabric;
    // 8 computers, 1 leaf and 1 spine of 32 ports, 3 racks, 2 panels; each of the 8 computer
    // links is 3 cables, each of the 8 uplinks one.
    assert_eq!(
        (
            f.computes.len(),
            f.switches.len(),
            f.racks.len(),
            f.panels.len(),
            f.connections.len(),
            oa::fabric_cable_count(f),
            f.transceivers.len()
        ),
        (8, 2, 3, 2, 16, 8 * 3 + 8, 8 + 2 * 32)
    );
    rejects(&native, &e, &infer_hops, true);
}
