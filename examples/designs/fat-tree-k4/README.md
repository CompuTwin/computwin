# Source fat-tree, radix four

This native project preserves the original 16-computer configured fabric:
8 leaf switches, 8 spine switches, 4 core switches, 28 racks, 96 installed
100 Gbit/s SFP/LC optics and 48 direct fiber segments. It uses reusable device
modules and the parameterized rotating-tier port mapper. The original source
uses rotating allocation across a shared spine tier; its wiring is distinct
from the pod-local textbook Clos example.

The configured devices have no asserted vendor SKU, chip inventory or electrical
lane mapping. Tcl preserves rack positions and rack units; individual device
and connector geometry remains unknown. The independent source comparison passes on a recorded engine checkpoint.
Actual CLI validation passes with `diagnostic_only` authority and the
`verify.CableLengthFeasibility` warning for all 48 cables because connector
coordinates are unknown. Source-free CLI checks also pass; final public qualification remains pending.

From the repository root with the pinned authoring toolchain:

```sh
computwin validate examples/designs/fat-tree-k4/design.v
computwin build examples/designs/fat-tree-k4/design.v -o /tmp/fat-tree-k4.graph
computwin inspect /tmp/fat-tree-k4.graph
```


## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/fat-tree.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/fat-tree-k4/design.json` passes.
