# OPG256 shared-nics

Configured native translation of the OCP backend topology.
The [local specification source records](specifications.json) retain OCP commit
`9e39c73ae6d98d5f35e62640ad22240c9c462230` and the historical connectivity-map
identity.
This project covers 512 compute-to-leaf and 256 leaf-to-spine backend links.
The separate published full composition also includes frontend wiring; this project
makes no 896-link claim.

`design.v` instantiates reusable computer, leaf, spine and rack modules with typed
Datacenter/Hall/Row/Plane ancestry. Original source identities map component-wise
from dotted hierarchy to slash hierarchy, for example
`DC.HALL.ROW_0.RACK_0.node0` → `DC/HALL/ROW_0/RACK_0/node0`.
The CSV compute index maps to rack `(index-1)/4`, node `(index-1)%4`.
Its GPU-position label order maps to NIC parents `[0,2,4,6,1,3,5,7]`; this is a
source label crosswalk, not a claim about independently verified board wiring.

The inventory contains 32 computers, 8 leaves, 4 spines and 20 racks. Backend NICs
retain eight 800G OSFP parents and sixteen 400G MPO12 faces per computer.
Each leaf retains 32 two-face 800G parents plus 32 single-face 800G MPO16 parents;
each spine retains 64 single-face 800G parents. The two backend domains retain
exact alternating connector-face membership and distinct leaf destinations.

The configured 42U racks, 2U devices, rack spacing, 30m fiber lengths and connector
shells are source-authored model assumptions. They are not verified mechanical
product specifications. Electrical lane mappings, chip populations, memory, power,
full device dimensions and endpoint world coordinates remain unknown. Device
rack/U placement is retained without copying legacy renderer offsets into facts.
There are no patch panels in these direct-cable projects.

The ninth NIC parent is a 400G QSFP-DD BF3 with two 200G MPO8 faces.
All 64 frontend faces remain present and uncabled, each in its own singleton
reachability domain. This is an intentionally incomplete network: ordinary
`validate` must reject uncovered compute ports. Successful elaboration, materialization
and persistence do not waive that network validation failure.

```bash
computwin validate examples/designs/opg256-shared-nics/design.v
```

Native source authority remains `diagnostic_only`.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: none
- Specifications: `examples/designs/opg256-shared-nics/specifications.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/opg256-shared-nics/design.json` fails with exactly one `E2:NicCoverage` error reporting 64 uncovered compute ports (retained expected negative).
