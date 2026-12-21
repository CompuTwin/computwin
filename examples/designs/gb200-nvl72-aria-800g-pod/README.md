# GB200 NVL72 Aria 800G pod

Configured native translation of
`examples/reference/nvidia/gb200-nvl72/gb200_nvl72_aria_800g.star`: the
`gb200-nvl72-pod` program (eight compute racks, two tier-0 racks, four planes,
1152 MPO-8 faces, 3456 cable segments) with the Aria switch part
(`SW-800G-64-TH5-ACF`, key `ARIA-SW-800G-64-TH5-ACF` in
`examples/references/parts/parts_reference.yaml`), `MPO-CHASSIS` panels and the
star's computed panel heights (128 positions per 1U row: 2U compute, 5U tier-0).
It reuses `libraries/topologies/nvidia_gb200_nvl72_pod.v` with `VARIANT=1`.

Unknowns and divergences: the star states no NVLink inventory, GPU count, rack
height, rack coordinates, rack-unit elevations, optic or port rate, so none is
modeled. It installs the switch at 1U although its part reference says 2RU; the
native model follows the star. Its graph edges state 1 m while its segments sum
to 8 m; the native model keeps 8 m. Parity:
`crates/fabric-engine/tests/verilog_gb200_nvl72_aria_800g_pod_source.rs`.

```sh
computwin validate examples/designs/gb200-nvl72-aria-800g-pod/design.v
```
