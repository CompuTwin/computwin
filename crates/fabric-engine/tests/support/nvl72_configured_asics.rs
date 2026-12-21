//! RT-ARCH-119: exact typed NVSwitch ASIC ownership for the configured NVL72
//! source translations.
//!
//! The expected owner of each tray terminal is the configured wrapper's
//! authored terminal map (tray terminal with logical index `2j+a` exports ASIC
//! `a` port `j`), restated here independently of the engine. The source-bound
//! profile itself reads only typed chip bindings.
use fabric_engine::nvlink_asic_incidence::{
    validate_nvl72_asic_incidence, Nvl72AsicProfile, GB200_NVL72, GB300_NVL72,
};
use fabric_model::{internal_topology::ComponentKind, schema::NodeKind, FabricDef};
use std::collections::{BTreeMap, BTreeSet};

/// Hierarchy paths of typed ASIC chips: NvSwitch nodes whose parent is an
/// NvSwitch tray enclosure.
pub fn asic_chip_paths(f: &FabricDef) -> BTreeSet<String> {
    let kinds: BTreeMap<_, _> = f
        .graph_hierarchy
        .iter()
        .map(|n| (n.path.as_str(), &n.kind))
        .collect();
    f.graph_hierarchy
        .iter()
        .filter(|n| {
            n.kind == NodeKind::NvSwitch
                && n.parent_path
                    .as_deref()
                    .is_some_and(|p| kinds.get(p) == Some(&&NodeKind::NvSwitch))
        })
        .map(|n| n.path.clone())
        .collect()
}

/// Assert that every NVLink switch tray is a typed wrapper over exactly two
/// bound `profile` ASICs, that every GPU owner binds the profile GPU, and that
/// every rack passes the source-bound NVL72 incidence profile. A count-preserving
/// swap of two GPUs' ASIC links must be rejected by that profile.
pub fn assert_asic_ownership(f: &FabricDef, profile: &Nvl72AsicProfile) {
    let topology = f.internal_topology.as_ref().unwrap();
    assert!(
        topology.device_forwarding.is_empty(),
        "tray-level forwarding hides ASIC ownership"
    );
    let trays: Vec<_> = f.switches.iter().filter(|s| s.tier == "nvlink").collect();
    assert!(!trays.is_empty() && trays.len() % 9 == 0, "{}", trays.len());
    let mut expected_asics = BTreeSet::new();
    for tray in &trays {
        let instance = topology
            .instances
            .iter()
            .find(|i| i.owner_path == tray.path)
            .unwrap_or_else(|| panic!("tray {} has no typed ASIC instance", tray.path));
        assert_eq!(instance.topology.components.len(), 2, "{}", tray.path);
        assert!(instance.topology.links.is_empty() && instance.topology.resources.is_empty());
        for (a, chip) in instance.topology.components.iter().enumerate() {
            assert_eq!(chip.id, format!("asics[{a}]/chip"));
            assert_eq!(chip.kind, ComponentKind::NetworkAsic);
            assert_eq!(
                chip.specification_id.as_deref(),
                Some(profile.asic_specification)
            );
            assert!(chip.forwarding.is_some(), "ASIC {} forwards", chip.id);
            expected_asics.insert(format!("{}/asics[{a}]/chip", tray.path));
        }
        assert_eq!(tray.ports.len(), 144);
        let expected: BTreeSet<_> = tray
            .ports
            .iter()
            .map(|p| {
                (
                    format!("asics[{}]/chip", p.index % 2),
                    Some(format!("nvlink{}", p.index / 2)),
                    p.path.clone(),
                )
            })
            .collect();
        let actual: BTreeSet<_> = instance
            .bindings
            .iter()
            .map(|b| {
                (
                    b.endpoint.component.clone(),
                    b.endpoint.port.clone(),
                    b.fabric_port_path.clone(),
                )
            })
            .collect();
        assert_eq!(actual.len(), instance.bindings.len());
        assert_eq!(
            actual, expected,
            "exact ASIC-owned terminals at {}",
            tray.path
        );
    }
    assert_eq!(asic_chip_paths(f), expected_asics, "typed ASIC hierarchy");
    for instance in &topology.instances {
        for chip in &instance.topology.components {
            if chip.kind == ComponentKind::GpuPackage {
                assert_eq!(
                    chip.specification_id.as_deref(),
                    Some(profile.gpu_specification),
                    "{}/{}",
                    instance.owner_path,
                    chip.id
                );
            }
        }
    }

    let racks = validate_nvl72_asic_incidence(f, profile)
        .unwrap_or_else(|e| panic!("{} profile: {e:#}", profile.product));
    assert_eq!(racks.len(), trays.len() / 9);
    for rack in &racks {
        assert_eq!(
            (
                rack.compute_trays,
                rack.switch_trays,
                rack.asics,
                rack.gpus,
                rack.links,
                rack.gpu_terminations,
                rack.switch_terminations,
            ),
            (18, 9, 18, 72, 1296, 1296, 1296),
            "{}",
            rack.rack
        );
        assert_eq!(rack.switch_terminations_per_tray, BTreeSet::from([144]));
        assert_eq!(rack.gpu_terminations_per_compute_tray, BTreeSet::from([72]));
    }

    // Count-preserving cross-connection: GPU j=0's ASIC0 link and GPU j=1's
    // ASIC1 link on one tray exchange their switch-side terminals. Every port
    // still terminates exactly one link.
    let tray = trays[0];
    let port = |index: u32| {
        tray.ports
            .iter()
            .find(|p| p.index == index)
            .unwrap()
            .path
            .clone()
    };
    let (first, second) = (port(0), port(3));
    let mut swapped = f.clone();
    let links = &mut swapped.internal_topology.as_mut().unwrap().logical_links;
    let mut ends = Vec::new();
    for link in links.iter_mut() {
        for end in [&mut link.from_port, &mut link.to_port] {
            if *end == first || *end == second {
                ends.push(end);
            }
        }
    }
    assert_eq!(ends.len(), 2);
    let (a, b) = ends.split_at_mut(1);
    std::mem::swap(a[0], b[0]);
    let error = format!(
        "{:#}",
        validate_nvl72_asic_incidence(&swapped, profile).unwrap_err()
    );
    assert!(error.contains("links to ASIC"), "{error}");

    // The remaining one-fact fabric mutations on this translation.
    let reject = |what: &str, changed: &FabricDef, check: &Nvl72AsicProfile, needle: &str| {
        let error = validate_nvl72_asic_incidence(changed, check)
            .err()
            .unwrap_or_else(|| panic!("{what} must reject"));
        let error = format!("{error:#}");
        assert!(error.contains(needle), "{what}: {error}");
    };
    let mut omitted = f.clone();
    omitted
        .internal_topology
        .as_mut()
        .unwrap()
        .logical_links
        .remove(0);
    reject(
        "omitted link",
        &omitted,
        profile,
        "has no exact physical connector or authored logical link",
    );
    let mut duplicated = f.clone();
    let instance = duplicated
        .internal_topology
        .as_mut()
        .unwrap()
        .instances
        .iter_mut()
        .find(|i| i.owner_path == tray.path)
        .unwrap();
    for binding in &mut instance.bindings {
        if binding.endpoint.component == "asics[1]/chip" {
            binding.endpoint.component = "asics[0]/chip".into();
        }
    }
    reject(
        "duplicated ASIC identity",
        &duplicated,
        profile,
        "internal topology ambiguous binding",
    );
    // The other product generation's profile is never satisfied.
    let other = if profile.product == GB200_NVL72.product {
        &GB300_NVL72
    } else {
        &GB200_NVL72
    };
    reject("other product profile", f, other, "specification");
}
