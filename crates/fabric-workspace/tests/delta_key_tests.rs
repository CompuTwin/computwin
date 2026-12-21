//! Unit tests: canonical link keys for observed topologies remain exact and
//! deterministic (Review-ID: DRF-2).

use std::collections::BTreeSet;

use fabric_model::{
    CableMedium, ComputeDef, ConnectionDef, FabricDef, PortDef, PortDirection, SwitchDef,
};
use fabric_reconcile::{fabric_to_observed, Evidence};
use fabric_workspace::timeline::canonical::{canonical_observed_bytes, decode_canonical_link_rows};
use fabric_workspace::timeline::change::structural_from_canonical;

fn conn(src: &str, dst: &str, strands: u16, len_cm: u32) -> ConnectionDef {
    ConnectionDef {
        src_path: src.into(),
        dst_path: dst.into(),
        positions: strands,
        length_nm: Some(fabric_model::Length::from_cm(u64::from(len_cm)).unwrap()),
        length_unknown: None,
        cable_name: None,
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium: CableMedium::Fiber,
        mate_key: None,
        polarity: None,
    }
}

fn minimal_fabric() -> FabricDef {
    let mut connections = Vec::new();
    for spine in 0..2 {
        for leaf in 0..4 {
            connections.push(conn(
                &format!("DC.Spine{spine}.p{leaf}"),
                &format!("dc/leaf{leaf}/p{spine}"),
                12,
                800,
            ));
        }
    }
    for leaf in 0..4 {
        for endpoint in 0..2 {
            connections.push(conn(
                &format!("dc/leaf{leaf}/p{}", endpoint + 2),
                &format!("DC.Node{}.nic0", leaf * 2 + endpoint),
                2,
                200,
            ));
        }
    }
    let mut f = FabricDef::default();
    f.name = "minimal-leaf-spine-fixture".into();
    f.connections = connections;
    for spine in 0..2 {
        f.add_switch(SwitchDef {
            name: format!("spine{spine}"),
            path: format!("DC.Spine{spine}"),
            tier: "spine".into(),
            num_ports: 4,
            ports: (0..4)
                .map(|leaf| PortDef {
                    index: leaf,
                    path: format!("DC.Spine{spine}.p{leaf}"),
                    direction: PortDirection::Down,
                })
                .collect(),
            ..Default::default()
        });
    }
    for leaf in 0..4 {
        f.add_switch(SwitchDef {
            name: format!("leaf{leaf}"),
            path: format!("dc/leaf{leaf}"),
            tier: "leaf".into(),
            num_ports: 4,
            ports: (0..4)
                .map(|port| PortDef {
                    index: port,
                    path: format!("dc/leaf{leaf}/p{port}"),
                    direction: PortDirection::Fabric,
                })
                .collect(),
            ..Default::default()
        });
        for endpoint in 0..2 {
            let node = leaf * 2 + endpoint;
            f.add_compute(ComputeDef {
                name: format!("node{node}"),
                path: format!("DC.Node{node}"),
                num_nics: 1,
                ports: vec![PortDef {
                    index: 0,
                    path: format!("DC.Node{node}.nic0"),
                    direction: PortDirection::Up,
                }],
                ..Default::default()
            });
        }
    }
    f
}

fn link_key_set(bytes: &[u8]) -> BTreeSet<(String, String)> {
    decode_canonical_link_rows(bytes)
        .expect("canonical blob decodes")
        .rows
        .into_keys()
        .collect()
}

#[test]
fn observed_canonical_keys_are_exact_and_zero_drift_against_self() {
    let fabric = minimal_fabric();
    assert_eq!(fabric.connections.len(), 16);

    let observed = fabric_to_observed(&fabric, Evidence::synthetic_now("test"))
        .expect("fixture has exact endpoint ownership");
    assert_eq!(observed.links.len(), 16);

    let observed_bytes = canonical_observed_bytes(&observed);
    let observed_keys = link_key_set(&observed_bytes);
    assert_eq!(observed_keys.len(), 16);

    let delta = structural_from_canonical(&observed_bytes, &observed_bytes).unwrap();
    assert!(
        delta.links_added.is_empty()
            && delta.links_removed.is_empty()
            && delta.links_changed.is_empty(),
        "expected zero drift, got {delta:?}"
    );
}
