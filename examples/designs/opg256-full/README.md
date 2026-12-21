# OCP OPG256 dual-plane, full backend and frontend

Configured native translation of the full OCP structure
`examples/reference/ocp/opg256-dual-plane-full.structure.yaml`, covering all 896
published logical pairs: 512 backend compute-to-leaf, 256 backend leaf-to-spine,
64 frontend compute-to-leaf and 64 frontend leaf-to-spine. The separate
`opg256-backend` project covers only the 768 backend pairs.

Eight compute racks hold four 2U computers each. Every computer has eight
two-face CX8 2x400G optics (backend NICs 0 to 15) and one two-face BF3 2x200G
optic (frontend NICs 16 and 17). Backend NIC `k` of server `s` reaches rail leaf
`k mod 8` at port `2s + k/8`. Each rail leaf sends 32 one-face 800G uplinks to
its plane's two spines in contiguous order. The two frontend leaves alternate
four-face 4x200G and one-face 1x800G optics; frontend NIC `16+l` reaches
frontend leaf `l` at port `5r + c`, and leaf uplink `k` (port `5k+4`) reaches
frontend spine port `32l + k`. Every cable is the source's authored 30 m length.

Libraries: `libraries/devices/opg256_full_devices.v` and
`libraries/topologies/opg256_full_fabric.v`. `RACKS` selects 1 to 8 compute
racks; values above the original fail an explicit guard. Smaller populations
are not independently compared with an original. Tcl supplies rack origins,
top-down rack units and the source's three reachability domains: even backend
rails, odd backend rails and the frontend pair.

Connector shells and lengths are source assumptions, not vendor qualification.
Device depth, connector coordinates, optic part numbers and electrical lane
mapping remain unknown.

```sh
computwin validate examples/designs/opg256-full/design.v --format json
computwin build examples/designs/opg256-full/design.v -o /tmp/opg256-full.graph
computwin inspect /tmp/opg256-full.graph
```

`crates/fabric-engine/tests/verilog_opg256_full_source.rs` compares the native
model with the frozen original.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../../../libraries/devices/opg256_full_devices.v`, `../../../libraries/topologies/opg256_full_fabric.v`
- Library roots: none
- Specifications: `specifications/configured/opg256-full.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/opg256-full/design.json` passes.
