# c-layout-machine

Native configured service topology corresponding to `examples/c-layout/machine.structure.yaml`. Focused source, persistence, simulation and source-free CLI checks pass; the full public gate remains pending.
The project declares `../../../libraries/devices` and uses the conventional modules in
`libraries/devices/service_machines.v`; its facts and constraints are local files.
The original has three racks, two computers and one two-port switch. Resource capacities
are explicit bytes/s inputs; PCIe labels never supply service capacity.

```sh
computwin validate examples/designs/c-layout-machine/design.v
computwin build examples/designs/c-layout-machine/design.v -o /tmp/c-layout-machine.graph
```

Paths map source dots to native slashes. Exact internal component, service stage and
resource IDs remain unchanged. Explicit relation cells are not physical chips or cables.
The two native physical cables `uplink_A` and `uplink_B` map respectively to the source's
`rr-0` and `rr-1` endpoint pairs; their exact 10m length and two strands are preserved.
Source rack positions and U placement remain authored. Legacy display coordinates derived
from rack placement are not asserted as measured device XYZ; device XYZ stays unknown.
Generic rack and component specification IDs record source provenance, not vendor products.

The original does not author CPU memory-to-I/O forwarding, so a memory-to-memory
stream has no route. The authored NIC-to-NIC path retains unknown NIC service
capacity despite the PCIe label.


## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`
- Specifications: `examples/designs/c-layout-machine/specifications.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/c-layout-machine/design.json` passes.
