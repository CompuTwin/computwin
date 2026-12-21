#![cfg(feature = "verilog")]
//! RT-ARCH-121/122: pin and bus interface granularity lowers natively only
//! through an explicit internal-link realization. A `bus` terminal attaches to
//! a typed shared bus; a `pin` terminal attaches to an explicit internal link.
//! Neither becomes an external cable, a panel face or a network port.
use serde_json::{json, Value};
use std::{fs, path::Path};

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The unchanged rack-to-chip project, with its specification made editable.
fn rack_project(change: impl FnOnce(&mut Value)) -> tempfile::TempDir {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = tempfile::tempdir().unwrap();
    let design = repo.join("examples/designs/rack-to-chip");
    for name in ["design.v", "constraints.tcl"] {
        fs::copy(design.join(name), dir.path().join(name)).unwrap();
    }
    copy_dir(
        &repo.join("libraries/devices"),
        &dir.path().join("lib/devices"),
    );
    copy_dir(
        &repo.join("libraries/topologies"),
        &dir.path().join("lib/topologies"),
    );
    let mut specs: Value =
        serde_json::from_slice(&fs::read(repo.join("specifications/illustrative.json")).unwrap())
            .unwrap();
    change(&mut specs);
    fabric_verilog::specification::SpecificationRegistry::from_json(&specs.to_string())
        .expect("granularity variants are schema-valid specifications");
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(design.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["lib/devices", "lib/topologies"]);
    manifest["specifications"] = json!(["devices.json"]);
    fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

fn set_granularity(specs: &mut Value, id: &str, interfaces: &[&str], granularity: &str) {
    let component = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == id)
        .unwrap_or_else(|| panic!("missing fixture component {id}"));
    for interface in interfaces {
        let entry = &mut component["interfaces"][*interface];
        assert!(entry.is_object(), "missing interface {id}/{interface}");
        entry["granularity"] = json!(granularity);
    }
}

/// DRAM chips hang off the DIMM's shared bus; each CPU die memory channel is a
/// point-to-point DDR link. Both declarations describe the existing hardware.
fn bus_and_pin(specs: &mut Value) {
    set_granularity(specs, "illustrative.dram.v1", &["memory"], "bus");
    set_granularity(specs, "illustrative.dimm_bus.v1", &["host", "chips"], "bus");
    set_granularity(specs, "illustrative.cpu_die.v1", &["memory"], "pin");
    set_granularity(specs, "illustrative.ddr_channel.v1", &["a", "b"], "pin");
}

struct BusModel {
    archive: tempfile::TempDir,
    seal: fabric_engine::model_store::Seal,
    fabric: fabric_model::FabricDef,
}

fn compile(dir: &tempfile::TempDir) -> anyhow::Result<BusModel> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive = tempfile::tempdir()?;
    let built = physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    let fabric = stored.fabric()?;
    Ok(BusModel {
        archive,
        seal: built.seal,
        fabric,
    })
}

fn rejects(change: impl FnOnce(&mut Value), expected: &str) {
    let dir = rack_project(change);
    let error = match compile(&dir) {
        Ok(_) => {
            panic!("native lowering accepted a non-link interface that must reject: {expected}")
        }
        Err(error) => format!("{error:#}"),
    };
    assert!(
        !error.contains("check of pin and bus attachments"),
        "the attachments are still refused: {error}"
    );
    assert!(
        error.contains(expected),
        "expected {expected:?}, got {error}"
    );
}

#[test]
fn bus_and_pin_interfaces_lower_through_their_explicit_internal_links() {
    // One project directory: only the specification's granularity declarations change.
    let dir = rack_project(|_| {});
    let reference = compile(&dir).expect("link-granularity rack-to-chip baseline");
    let mut specs: Value =
        serde_json::from_slice(&fs::read(dir.path().join("devices.json")).unwrap()).unwrap();
    bus_and_pin(&mut specs);
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    let model = compile(&dir).unwrap_or_else(|error| {
        panic!("bus/pin interfaces with explicit realizations must lower: {error:#}")
    });
    // Independent oracle: granularity is a declaration about the HDL interface,
    // so the native model equals the existing link-granularity lowering of the
    // same explicit internal links. Nothing becomes an external cable or port.
    // Source provenance differs only in the edited specification document's digest.
    let mut left = serde_json::to_value(&model.fabric).unwrap();
    let mut right = serde_json::to_value(&reference.fabric).unwrap();
    let documents = |value: &mut Value| -> Vec<Value> {
        let documents = value["source_origins"]["documents"].take();
        documents
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["path"].clone())
            .collect()
    };
    assert_eq!(documents(&mut left), documents(&mut right));
    let differing: Vec<_> = left
        .as_object()
        .unwrap()
        .keys()
        .filter(|key| left.get(*key) != right.get(*key))
        .cloned()
        .collect();
    assert!(
        differing.is_empty(),
        "native fabric fields differ: {differing:?}"
    );
    assert_eq!(left, right);
    let view = model
        .fabric
        .internal_topology
        .as_ref()
        .expect("internal topology");
    let shared = serde_json::to_string(view)
        .unwrap()
        .matches("\"shared_bus\"")
        .count();
    assert!(
        shared > 0,
        "DIMM shared buses must survive as typed shared buses"
    );
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let (_, db) = physical::open_archive(model.archive.path()).unwrap();
    let reopened = physical::load_primary(&db).unwrap();
    assert_eq!(
        serde_json::to_value(reopened.fabric().unwrap()).unwrap(),
        serde_json::to_value(&model.fabric).unwrap()
    );
    let replay_dir = tempfile::tempdir().unwrap();
    assert_eq!(
        physical::rebuild_matching(
            &dir.path().join("design.v"),
            replay_dir.path(),
            ConstraintMode::Strict,
            &model.seal,
        )
        .unwrap(),
        model.seal
    );
}

#[test]
fn bus_interface_rejects_a_point_to_point_realization() {
    // The CPU die memory channel is realized by a point-to-point DDR link.
    rejects(
        |specs| {
            bus_and_pin(specs);
            set_granularity(specs, "illustrative.cpu_die.v1", &["memory"], "bus");
        },
        "requires an explicit shared-bus internal link",
    );
}

#[test]
fn pin_interface_rejects_a_network_attachment() {
    // The NIC uplink reaches an external cable through its socket and computer.
    rejects(
        |specs| set_granularity(specs, "illustrative.nic.v1", &["uplink"], "pin"),
        "requires an explicit internal-link realization",
    );
}

#[test]
fn cables_cannot_declare_non_link_granularity() {
    rejects(
        |specs| {
            let cable = specs["components"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["kind"] == "cable")
                .unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned();
            set_granularity(specs, &cable, &["a"], "bus");
        },
        "cannot carry Bus granularity",
    );
}
