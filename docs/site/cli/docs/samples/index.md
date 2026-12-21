# Choose a native example

Pick a hardware target and a decision your code needs to make. Start with
[serial pins on a board](../learning/coding-agent.md#trace-a-byte-on-a-circuit-board)
or compare [worker placement on two different computers](../learning/rank-placement.md).

## Pick a programming question

| Question | Worked example |
| --- | --- |
| Which pins should the firmware use? | [Trace a byte between a host and a XIAO board](../learning/coding-agent.md#trace-a-byte-on-a-circuit-board) |
| How does a write reach another core's memory? | [Follow the 128-core RISC-V mesh](https://github.com/CompuTwin/computwin/blob/main/specifications/riscv/README.md) |
| Where should a simulation place neighboring blocks? | [Compare CPU socket layouts](https://github.com/CompuTwin/computwin/blob/main/examples/workloads/README.md) |
| Which chips depend on a voltage regulator? | [Trace power through the board to the die](https://github.com/CompuTwin/computwin/blob/main/examples/designs/site-to-die/README.md) |
| Which nodes can hold a job across the fewest chassis? | [Place 15 nodes in Cray EX cabinets](https://github.com/CompuTwin/computwin/blob/main/examples/designs/cray-ex-cabinets/README.md) |
| Does a decoder placement fit in memory? | [Compare plans on Vera Rubin NVL72](https://github.com/CompuTwin/computwin/blob/main/examples/llm-topology/README.md#plan-inference-on-a-vera-rubin-nvl72-rack) |
| How does a memory stride affect bank reuse? | [Explore the CRAY-1 vector machine](https://github.com/CompuTwin/computwin/blob/main/examples/designs/cray-1-vector/README.md) |
| Which links back a proposed rank assignment? | [Inspect an Ironwood slice](https://github.com/CompuTwin/computwin/blob/main/examples/designs/ironwood-tpu7x/README.md) |

The [machine guide](https://github.com/CompuTwin/computwin/blob/main/examples/showcase/README.md)
separates published facts, configured examples and unknowns. It also covers
the [2 GW spherical space datacenter](https://github.com/CompuTwin/computwin/blob/main/examples/designs/space-datacenter-2gw/README.md),
a conceptual design with a power budget and offline cutaway.

## Pick a design

Follow the model from the first fabric to a board and die.

| Project | What to inspect |
| --- | --- |
| `examples/designs/minimal-leaf-spine` | Eight single-port computers, two leaves, one spine, and 16 external cables. |
| `examples/designs/rack-to-chip` | Rack placement, dual-connected computers, external spines, and internal chip hierarchy. |
| `examples/designs/site-to-die` | End-to-end physical model from site to hall, rack, board, package, and RTL die (`rtl/st_core.v`), with Specctra board routing check. |
| `examples/designs/site-to-die-fursoy` | Site-to-die Fursoy multi-domain variant exercising power, board traces, and die port bindings. |
| `examples/designs/xiao-uart-cluster` | Two XIAO ESP32-S3 boards with pad-level carrier wiring and host UART channel tracing. |
| `examples/designs/nanodc-mixed-media` | Mixed-media bench with two UART data networks and a USB management recovery domain. |

`minimal-leaf-spine` and `rack-to-chip` use `design.v`, `design.json`,
`constraints.tcl`, and the shared `specifications/illustrative.json`. The
`site-to-die` reference designs pair `design.json` (`computwin.design.v1`) with
their own `computwin.specifications.v1` hardware catalogs. Their hardware is
configured example data. The [quickstart](../learning/getting-started.md) walks
through building and querying them end to end.

## Explore a modeling question

- [Composition and wiring](topologies-wiring.md)
- [GPU inventory and internal connections](ai-gpu.md)
- [Scaling a design](datacenter-scale.md)
- [Evaluation workflow](customer-evals.md)
- [Observed CSV and NetBox data](cutsheets.md)
