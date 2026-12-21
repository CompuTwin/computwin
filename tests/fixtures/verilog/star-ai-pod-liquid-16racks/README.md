# Expected-invalid native counterpart of `examples/reference/nvidia/gb200-nvl72/ai_pod_960kw_16racks_liquid.star`

`design.v` selects `VARIANT=1` of the parametric `rt_structured_leaf_spine`
library (`libraries/topologies/structured_leaf_spine.v`, devices in
`libraries/devices/structured_leaf_spine.v`, specifications in
`specifications/configured/structured-leaf-spine.json`). The three legacy
Starlark sources are one program with different constants; this variant keeps
its 16 computers, 6 switches, 20 racks, 6 panels, 256 logical links and 328 physical cables (128 MPO8 compute, 128 MPO8 uplink, 72 MPO24 trunks).

Facts come only from the source and its cited parts reference: port counts,
tiers, 1U heights, connector types, strand counts, cable lengths, part numbers,
panel positions, heights and adapter modules, rack rows and slot order, and the
exact port assignment loops. Computers are not placed in racks, because the
source assigns no rack ownership.

This fixture is not a deployable design and fails for two recorded reasons:

1. The source states no link protocol or rate (only text labels), so every
   terminal mode set is unknown. `racktwin validate` fails with
   `cable SITE/computers[0]/links[0]/cable/.../u has no compatible physical protocol mode`.
2. The source's MPO24 backbone trunks join panel backs whose fronts nothing
   patches. With a test-only mode added, native passive composition rejects
   them: `closed passive cable loop has no device endpoint`.

`crates/fabric-engine/tests/verilog_structured_leaf_spine_source.rs` checks both
failures. It then adds a test-only mode and test-only probe terminations on the
panel fronts, and compares every source relation exactly: devices, ports,
racks, rows, panels, hierarchy, logical links and physical cables. Bundle
membership, connector labels, vendor names and prices, rack U heights and all
geometry are not modeled.

```sh
cargo run -p fabric-cli -- validate tests/fixtures/verilog/star-ai-pod-liquid-16racks/design.v
cargo test -p fabric-engine --features verilog,z3-solver --test integration_6 verilog_structured_leaf_spine_source::
```

The first command fails on purpose.
