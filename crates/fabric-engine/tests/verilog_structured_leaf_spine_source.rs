#![cfg(feature = "verilog")]
//! RT-ARCH-381 / RT-ARCH-809: one parametric native library builds three structured leaf/spine
//! sites (edge, pod, enterprise) that differ only in constants. Each site is verified by
//! analysis: its wiring is written below as formulas of the variant's parameters (the cabling
//! tables of `libraries/topologies/structured_leaf_spine.v` restated independently), checked
//! with the shared tier analysis and the product's validation; wrong designs are rejected.
//! No saved expansion is read.
//!
//! The authored native fixtures are expected-invalid. The sources state no link protocol or
//! rate, so every terminal mode set stays unknown and native physical admission rejects the
//! first cable. A test-only mode then exposes the second gap: the MPO24 backbone trunks join
//! panel backs whose fronts nothing patches, and native passive composition rejects a path with
//! no device end. Only with test-only modes and test-only probe terminations on those fronts
//! does the model compile; the wiring is then checked.
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::{fs, path::Path, path::PathBuf};

#[path = "support/tier_wiring.rs"]
mod tier_wiring;

const PROBE: &str = "PROBE";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct Variant {
    /// HDL VARIANT value and generate label of the selected products.
    index: u32,
    label: &'static str,
    fixture: &'static str,
    racks_per_row: usize,
    /// NIC ports (cable positions) per computer.
    width: usize,
    leaf_ports: usize,
    spine_ports: usize,
    uplinks: usize,
    uplink_base: usize,
    mmr_positions: usize,
    row_positions: usize,
    /// Cable positions of host links and of uplinks; cable lengths in millimetres.
    host_positions: u16,
    uplink_positions: u16,
    host_mm: u64,
    uplink_mm: u64,
    mmr_trunk_mm: u64,
    row_trunk_mm: u64,
    /// Leaf and NIC-port of computer `i`'s link `k`; spine and spine port of leaf `l` uplink `u`.
    down_leaf: fn(usize) -> usize,
    down_port: fn(usize, usize) -> usize,
    up_spine: fn(usize) -> usize,
    up_port: fn(usize, usize) -> usize,
}

const EDGE: Variant = Variant {
    index: 0,
    label: "edge",
    fixture: "star-edge-modular-90kw",
    racks_per_row: 6,
    width: 1,
    leaf_ports: 52,
    spine_ports: 32,
    uplinks: 4,
    uplink_base: 48,
    mmr_positions: 6,
    row_positions: 6,
    host_positions: 2,
    uplink_positions: 12,
    host_mm: 3000,
    uplink_mm: 12000,
    mmr_trunk_mm: 32000,
    row_trunk_mm: 42000,
    down_leaf: |i| if i < 8 { i / 2 } else { i - 8 },
    down_port: |i, _| if i < 8 { i % 2 } else { 2 },
    up_spine: |u| u / 2,
    up_port: |l, u| l * 2 + u % 2,
};
const POD: Variant = Variant {
    index: 1,
    label: "pod",
    fixture: "star-ai-pod-liquid-16racks",
    racks_per_row: 8,
    width: 8,
    leaf_ports: 64,
    spine_ports: 64,
    uplinks: 32,
    uplink_base: 32,
    mmr_positions: 36,
    row_positions: 18,
    host_positions: 8,
    uplink_positions: 8,
    host_mm: 4000,
    uplink_mm: 20000,
    mmr_trunk_mm: 122000,
    row_trunk_mm: 62000,
    down_leaf: |i| i / 4,
    down_port: |i, k| (i % 4) * 8 + k,
    up_spine: |u| u % 2,
    up_port: |l, u| l * 16 + u / 2,
};
const ENTERPRISE: Variant = Variant {
    index: 2,
    label: "ent",
    fixture: "star-enterprise-240kw-20racks-air",
    racks_per_row: 10,
    width: 1,
    leaf_ports: 56,
    spine_ports: 64,
    uplinks: 8,
    uplink_base: 48,
    mmr_positions: 12,
    row_positions: 6,
    host_positions: 2,
    uplink_positions: 12,
    host_mm: 3500,
    uplink_mm: 15000,
    mmr_trunk_mm: 82000,
    row_trunk_mm: 62000,
    down_leaf: |i| i / 5,
    down_port: |i, _| i % 5,
    up_spine: |u| u / 4,
    up_port: |l, u| l * 4 + u % 4,
};

impl Variant {
    fn computers(&self) -> usize {
        2 * self.racks_per_row
    }
    fn probes(&self) -> usize {
        2 * (self.mmr_positions + 2 * self.row_positions)
    }
    /// Test-only probe-to-probe backbone trunks (one per panel position pair).
    fn trunks(&self) -> usize {
        self.mmr_positions + 2 * self.row_positions
    }
}

fn leaf(v: &Variant, l: usize) -> String {
    format!("SITE/leaves[{l}]/leaf/{}/u", v.label)
}
fn spine(v: &Variant, s: usize) -> String {
    format!("SITE/spines[{s}]/spine/{}/u", v.label)
}
fn pair(a: String, b: String) -> (String, String) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

/// The exact wiring of the variant: computer links to leaves, leaf uplinks to spines and the
/// backbone trunks between probe banks.
fn expected_pairs(v: &Variant, f: &fabric_model::FabricDef) -> BTreeSet<(String, String)> {
    let mut out = BTreeSet::new();
    for i in 0..v.computers() {
        let path = format!("SITE/computers[{i}]/node/{}/u", v.label);
        let computer = f
            .computes
            .iter()
            .find(|c| c.path == path)
            .expect("computer");
        for k in 0..v.width {
            out.insert(pair(
                format!("{}/p{}", leaf(v, (v.down_leaf)(i)), (v.down_port)(i, k)),
                if v.width == 1 {
                    computer.ports[0].path.clone()
                } else {
                    format!("{path}/nic{}_c{}", k / 2, k % 2)
                },
            ));
        }
    }
    for l in 0..4 {
        for u in 0..v.uplinks {
            out.insert(pair(
                format!("{}/p{}", leaf(v, l), v.uplink_base + u),
                format!("{}/p{}", spine(v, (v.up_spine)(u)), (v.up_port)(l, u)),
            ));
        }
    }
    for i in 0..v.mmr_positions {
        out.insert(pair(
            format!("PROBE_MMR/ends[{i}]/node/p0"),
            format!("PROBE_HDA_MMR/ends[{i}]/node/p0"),
        ));
    }
    for i in 0..2 * v.row_positions {
        out.insert(pair(
            format!("PROBE_HDA_ROW/ends[{i}]/node/p0"),
            format!("PROBE_EDA/ends[{i}]/node/p0"),
        ));
    }
    out
}

fn wiring_violations(v: &Variant, f: &fabric_model::FabricDef) -> Vec<String> {
    let want = expected_pairs(v, f);
    let got: BTreeSet<(String, String)> = f
        .connections
        .iter()
        .map(|c| pair(c.src_path.clone(), c.dst_path.clone()))
        .collect();
    let mut bad = Vec::new();
    if let Some(p) = want.difference(&got).next() {
        bad.push(format!("missing {p:?}"));
    }
    if let Some(p) = got.difference(&want).next() {
        bad.push(format!("unexpected {p:?}"));
    }
    bad
}

fn expect(v: &Variant) -> tier_wiring::Expect {
    let host_links = v.computers() * v.width;
    let uplinks = 4 * v.uplinks;
    tier_wiring::Expect {
        hosts: v.computers() + v.probes(),
        switches: BTreeMap::from([("leaf", 4), ("spine", 2)]),
        links: BTreeMap::from([
            (("host", "host"), v.trunks()),
            (("host", "leaf"), host_links),
            (("leaf", "spine"), uplinks),
        ]),
        degree: BTreeMap::from([
            (("leaf", "spine"), v.uplinks),
            (("spine", "leaf"), uplinks / 2),
        ]),
        // Every leaf has the same number of links to each of the two spines.
        full_bipartite: BTreeMap::from([(("leaf", "spine"), v.uplinks / 2)]),
        radix: BTreeMap::from([("leaf", v.leaf_ports), ("spine", v.spine_ports)]),
        // Two frames per row, one MMR, one HDA: six panels.
        panels: Some(6),
        skip_reachability: true,
        host_path_contains: Some("/computers["),
        ..Default::default()
    }
}

fn build_structured_star(
    path: &Path,
) -> anyhow::Result<(
    Option<tempfile::TempDir>,
    fabric_engine::model_store::StoredModel,
)> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let archive = tempfile::tempdir()?;
    physical::build_archive_with(
        path,
        archive.path(),
        ConstraintMode::Strict,
        false,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    Ok((Some(archive), stored))
}

fn compile_error(path: &Path) -> String {
    let error = build_structured_star(path).unwrap_err();
    let diagnostic = fabric_engine::verilog_diagnostics::authoring_error(&error);
    assert_eq!(diagnostic.class, "authoring_error");
    assert_eq!(diagnostic.outcome, "failed");
    format!("{error:#}")
}

/// A private copy of the authored fixture. `modes` adds one test-only protocol
/// mode with no rate to every terminal-bearing specification; `probes` patches a
/// test-only MPO24 termination onto every panel front. Neither is a claim about
/// the source hardware; all other inventory and wiring stay authored.
fn control(
    v: &Variant,
    modes: bool,
    probes: bool,
    variant_override: Option<i64>,
) -> tempfile::TempDir {
    let root = root();
    let dir = tempfile::tempdir().unwrap();
    let fixture = root.join("tests/fixtures/verilog").join(v.fixture);
    fs::copy(
        fixture.join("constraints.tcl"),
        dir.path().join("constraints.tcl"),
    )
    .unwrap();
    fs::create_dir(dir.path().join("lib")).unwrap();
    for kind in ["devices", "topologies"] {
        fs::copy(
            root.join(format!("libraries/{kind}/structured_leaf_spine.v")),
            dir.path().join(format!("lib/{kind}.v")),
        )
        .unwrap();
    }
    let mut specs: Value = serde_json::from_slice(
        &fs::read(root.join("specifications/configured/structured-leaf-spine.json")).unwrap(),
    )
    .unwrap();
    let test_source = json!({"title":"Test-only control, not source hardware",
        "reference":"fixture:structured-leaf-spine-control","revision":"1"});
    if modes {
        for component in specs["components"].as_array_mut().unwrap() {
            if component["terminals"]
                .as_array()
                .is_some_and(|t| !t.is_empty())
            {
                assert!(
                    component.get("modes").is_none(),
                    "source modes must stay unknown"
                );
                for terminal in component["terminals"].as_array_mut().unwrap() {
                    assert_eq!(terminal["modes"], json!([]));
                    terminal["modes"] = json!(["test"]);
                }
                component["modes"] = json!([{"id":"test","protocol":"ethernet"}]);
            }
        }
    }
    let mut design = fs::read_to_string(fixture.join("design.v")).unwrap();
    if probes {
        let link = |t: &str| json!({"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":[t]},"required":true});
        let components = specs["components"].as_array_mut().unwrap();
        components.push(
            json!({"id":"test.probe.node.v1","revision":"1","kind":"computer","source":test_source,
            "interfaces":{"p":link("p0")},"modes":[{"id":"test","protocol":"ethernet"}],
            "terminals":[{"id":"p0","modes":["test"],"logical_index":0,"connector":"Mpo24"}]}),
        );
        components.push(json!({"id":"test.probe.patch.v1","revision":"1","kind":"cable","source":test_source,
            "interfaces":{"a":link("a"),"b":link("b")},"modes":[{"id":"test","protocol":"ethernet"}],
            "terminals":[{"id":"a","modes":["test"],"connector":"Mpo24"},{"id":"b","modes":["test"],"connector":"Mpo24"}],
            "cable":{"medium":"fiber","positions":{"literal":24}},
            "facts":{"length":{"value":{"literal":1000},"unit":"millimeters"}}}));
        let (m, r) = (v.mmr_positions, 2 * v.row_positions);
        let original = "    rt_structured_leaf_spine #(.VARIANT(VARIANT)) SITE();\n";
        assert_eq!(design.matches(original).count(), 1);
        design = design.replace(
            original,
            &format!(
                "    wire [{}:0] mf, hmf; wire [{}:0] hrf, ef;
    rt_structured_leaf_spine #(.VARIANT(VARIANT)) SITE(.mmr_front(mf),.hda_mmr_front(hmf),.hda_row_front(hrf),.eda_front(ef));
    probe_bank #(.N({m})) {PROBE}_MMR(.p(mf));
    probe_bank #(.N({m})) {PROBE}_HDA_MMR(.p(hmf));
    probe_bank #(.N({r})) {PROBE}_HDA_ROW(.p(hrf));
    probe_bank #(.N({r})) {PROBE}_EDA(.p(ef));
",
                m - 1,
                r - 1
            ),
        );
        design.push_str(
            "module probe_bank #(parameter N=1)(inout wire [N-1:0] p);
    wire [N-1:0] x;
    genvar i;
    for (i=0; i<N; i=i+1) begin : ends
        probe_node node(.p(x[i]));
        probe_patch patch(.a(x[i]),.b(p[i]));
    end
endmodule
(* blackbox, rt_spec=\"test.probe.node.v1\" *)
module probe_node(inout wire p); endmodule
(* blackbox, rt_spec=\"test.probe.patch.v1\" *)
module probe_patch(inout wire a,b); endmodule
",
        );
    }
    fs::write(dir.path().join("design.v"), design).unwrap();
    fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(fixture.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["lib"]);
    manifest["specifications"] = json!(["specifications.json"]);
    if let Some(value) = variant_override {
        manifest["parameters"]["VARIANT"] = json!(value);
    }
    fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

fn verify(v: &Variant) {
    // The authored fixture fails on the unknown protocol, before any trunk check.
    let fixture = root()
        .join("tests/fixtures/verilog")
        .join(v.fixture)
        .join("design.v");
    let error = compile_error(&fixture);
    assert!(
        error.contains(&format!(
            "cable SITE/computers[0]/links[0]/cable/{}/u has no compatible physical protocol mode",
            v.label
        )),
        "{error}"
    );
    // With test-only modes, the unpatched backbone trunks are the remaining gap.
    let modes_only = control(v, true, false, None);
    let error = compile_error(&modes_only.path().join("design.v"));
    assert!(
        error.contains("closed passive cable loop has no device endpoint"),
        "{error}"
    );
    // The variant selector rejects an unauthored value by its named guard.
    let unauthored = control(v, true, true, Some(3));
    let error = format!(
        "{:#}",
        build_structured_star(&unauthored.path().join("design.v")).unwrap_err()
    );
    assert!(
        error.contains("rt_error_structured_leaf_spine_variant"),
        "{error}"
    );

    let closed = control(v, true, true, None);
    let (archive, native) = build_structured_star(&closed.path().join("design.v"))
        .unwrap_or_else(|e| panic!("{} test-only control must compile: {e:#}", v.fixture));
    let fabric = native.fabric().unwrap();
    let f = &fabric;
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    // Exact formulas for the structure and wiring, the product's validation, and every generic
    // wrong design (removed link, swapped endpoints, wrong role, missing port) rejected.
    tier_wiring::assert_verified_with(v.fixture, &native, &expect(v), &|f| wiring_violations(v, f));
    // Cable facts per link kind.
    let mm = |c: &fabric_model::ConnectionDef| c.length_nm.unwrap().nm() / 1_000_000;
    for c in &f.connections {
        let probes = [&c.src_path, &c.dst_path]
            .iter()
            .filter(|p| p.contains("PROBE"))
            .count();
        let uplink = c.src_path.contains("/leaf/") && c.dst_path.contains("/spine/");
        let (positions, length) = match (probes, uplink) {
            (2, _) => (
                24,
                if c.src_path.contains("MMR") {
                    v.mmr_trunk_mm
                } else {
                    v.row_trunk_mm
                },
            ),
            (_, true) => (v.uplink_positions, v.uplink_mm),
            _ => (v.host_positions, v.host_mm),
        };
        assert_eq!(c.positions, positions, "{} - {}", c.src_path, c.dst_path);
        assert_eq!(mm(c), length, "{} - {}", c.src_path, c.dst_path);
    }
    // Panels: the MMR and HDA/MMR panels have `mmr_positions`, the row panels `row_positions`.
    let mut sizes: Vec<usize> = f.panels.iter().map(|p| p.positions as usize).collect();
    sizes.sort();
    let mut want = vec![v.mmr_positions; 2];
    want.extend([v.row_positions; 4]);
    want.sort();
    assert_eq!(sizes, want);
    // Racks: both rows of compute racks plus the MMR, HDA and two EDA frames.
    assert_eq!(f.racks.len(), 2 * v.racks_per_row + 4);
    // Probe terminations are exactly the test additions: one per panel front.
    assert_eq!(f.computes.len(), v.computers() + v.probes());
    assert_eq!(
        view.cables.len(),
        v.computers() * v.width + 4 * v.uplinks + 3 * v.trunks()
    );
    // Unknown stays unknown: no geometry, rack placement, optics or bundles.
    assert!(f.device_geometry.is_empty());
    assert!(f.device_rack_placements.is_empty());
    assert!(f.transceivers.is_empty());
    assert!(f.bundles.is_empty());
    assert!(f.racks.iter().all(|r| r.position_3d.is_none()));
    assert!(fabric_trust::validate_materialized(f, &view).is_empty());
    if let Some(archive) = archive {
        let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        let decoded = fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap();
        assert_eq!(
            serde_json::to_value(&decoded).unwrap(),
            serde_json::to_value(f).unwrap()
        );
    } else {
        let decoded = fabric_engine::model_store::StoredModel::new(native.model.clone())
            .unwrap()
            .fabric()
            .unwrap();
        assert_eq!(
            serde_json::to_value(&decoded).unwrap(),
            serde_json::to_value(f).unwrap()
        );
    }
}

#[test]
fn edge_modular_star_satisfies_its_parameter_derived_structure() {
    verify(&EDGE);
}

#[test]
fn ai_pod_liquid_star_satisfies_its_parameter_derived_structure() {
    verify(&POD);
}

#[test]
fn enterprise_air_star_satisfies_its_parameter_derived_structure() {
    verify(&ENTERPRISE);
}
