# GB200 Aria Physical Invariants

This note records the physical interpretation enforced by the Aria GB200
reference tests.

## Units

- A GB200 tray has 4 external 800G NICs.
- Each 800G NIC is one OSFP-XD transceiver.
- Each OSFP-XD transceiver breaks out to 2 MPO8 connector endpoints.
- Patch panel `positions` are adapter positions for the panel connector type,
  not individual fibers and not transceiver cages.
- For an `Mpo8` straight-through panel, one position has one front MPO8
  connector face and one back MPO8 connector face.
- A physical connector face can terminate only one cable.

## Aria Counts

The current Aria pod has 8 compute racks. Each rack has 18 trays, each tray has
4 NICs, and each NIC has 2 MPO8 breakout connectors:

```text
18 trays/rack * 4 NICs/tray * 2 MPO8/NIC = 144 MPO8 positions/rack
8 racks * 144 MPO8 positions/rack = 1152 compute-facing MPO8 paths
```

Therefore each compute rack panel should be sized for 144 MPO8 adapter
positions, and the row should materialize 576 compute OSFP-XD transceivers with
1152 compute MPO8 connector endpoints.

For a 1:1 subscribed fabric, leaf downstream and upstream MPO8 path counts
should match the compute-facing count. Extra switch port capacity may exist,
but patch-panel positions should be sized to the terminated physical paths and
unused switch capacity must remain unused rather than creating unmatched
upstream trunks.

## Regression Targets

Two `fabric-engine` tests check the Aria designs; both derive their counts from the
pod's parameters.
`gb200_nvl72_aria_800g_pod_satisfies_its_parameter_derived_structure`
(`crates/fabric-engine/tests/verilog_gb200_nvl72_aria_800g_pod_source.rs`, checks in
`tests/support/nvl_pod_analysis.rs`) asserts, for `examples/designs/gb200-nvl72-aria-800g-pod`,
144 compute trays, one connection per NIC (144 x 8 = 1152), MPO8 fiber cables, panels with
144 positions on each compute panel, and every switch port cabled once.
`gb200_aria_800g_satisfies_its_parameter_derived_structure`
(`crates/fabric-engine/tests/verilog_nvidia_gb200_source.rs`) runs the pod analysis and the
materialized-view validation on `gb200-aria-800g` and `gb200-aria-800g-structure`. No test
asserts the literal leaf-panel and spine-panel position counts or the connector-ID
uniqueness below by name; they are the invariants the designs follow:

- Compute panels are generated with 144 MPO8 adapter positions per rack.
- Compute NIC transceivers are materialized with two MPO8 breakout connector
  endpoints each.
- Compute-to-leaf paths materialize as 1152 MPO8 paths.
- Leaf-to-spine paths materialize as 1152 MPO8 paths for the 1:1 subscribed
  fabric.
- Leaf panels declare 2304 total positions for 1152 downstream plus 1152
  upstream paths; spine panels declare 1152 total positions for the upstream
  leaf-to-spine paths.
- Leaf panel connector IDs and physical faces are globally unique across the
  compute-facing and spine-facing cable domains.
