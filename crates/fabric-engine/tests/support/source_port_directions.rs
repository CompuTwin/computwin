//! Exact topology-role comparison against the independently expanded source.
pub fn assert_source_port_directions(
    source: &fabric_model::FabricDef,
    native: &fabric_model::FabricDef,
    map_path: impl Fn(&str) -> String,
) {
    use std::collections::BTreeMap;
    fn ports(fabric: &fabric_model::FabricDef) -> Vec<&fabric_model::PortDef> {
        let mut result = Vec::new();
        for compute in fabric
            .computes
            .iter()
            .chain(fabric.groups.iter().flat_map(|g| &g.computes))
        {
            result.extend(&compute.ports);
            result.extend(&compute.nvlink_ports);
        }
        for switch in fabric
            .switches
            .iter()
            .chain(fabric.groups.iter().flat_map(|g| &g.switches))
        {
            result.extend(&switch.ports);
        }
        result
    }
    let mut source_roles = BTreeMap::<String, usize>::new();
    for compute in source
        .computes
        .iter()
        .chain(source.groups.iter().flat_map(|g| &g.computes))
    {
        for port in &compute.ports {
            *source_roles
                .entry(format!("computer_ethernet.{:?}", port.direction))
                .or_default() += 1;
        }
        for port in &compute.nvlink_ports {
            *source_roles
                .entry(format!("computer_nvlink.{:?}", port.direction))
                .or_default() += 1;
        }
    }
    for switch in source
        .switches
        .iter()
        .chain(source.groups.iter().flat_map(|g| &g.switches))
    {
        for port in &switch.ports {
            *source_roles
                .entry(format!("switch_{}.{:?}", switch.tier, port.direction))
                .or_default() += 1;
        }
    }
    eprintln!("independent_source_port_roles {source_roles:?}");
    let source_ports = ports(source);
    let native_ports = ports(native);
    let expected: BTreeMap<_, _> = source_ports
        .iter()
        .map(|p| (map_path(&p.path), p.direction))
        .collect();
    let actual: BTreeMap<_, _> = native_ports
        .iter()
        .map(|p| (p.path.clone(), p.direction))
        .collect();
    assert_eq!(
        expected.len(),
        source_ports.len(),
        "source terminal mapping is injective"
    );
    assert_eq!(
        actual.len(),
        native_ports.len(),
        "native terminal identities are unique"
    );
    assert_eq!(
        actual.len(),
        expected.len(),
        "complete Ethernet/NVLink terminal inventory"
    );
    for (path, direction) in expected {
        assert_eq!(
            actual.get(&path),
            Some(&direction),
            "source-authored topology direction at {path}"
        );
    }
}
