# hdd-stream

Native configured service topology corresponding to `examples/simulation/hdd-stream.structure.yaml`. Focused source, persistence, simulation and source-free CLI checks pass; the full public gate remains pending.
The project declares `../../../libraries/devices` and uses the conventional modules in
`libraries/devices/service_machines.v`; its facts and constraints are local files.
The original has three racks, two computers and one two-port switch. Resource capacities
are explicit bytes/s inputs; PCIe labels never supply service capacity.

```sh
computwin validate examples/designs/hdd-stream/design.v
computwin build examples/designs/hdd-stream/design.v -o /tmp/hdd-stream.graph
```

Paths map source dots to native slashes. Exact internal component, service stage and
resource IDs remain unchanged. Explicit relation cells are not physical chips or cables.
The two native physical cables `uplink_A` and `uplink_B` map respectively to the source's
`rr-0` and `rr-1` endpoint pairs; their exact 10m length and two strands are preserved.
Source rack positions and U placement remain authored. Legacy display coordinates derived
from rack placement are not asserted as measured device XYZ; device XYZ stays unknown.
Generic rack and component specification IDs record source provenance, not vendor products.

The original three-stage workload retains repeated owner resources and shared
fabric contention: the verified configured model gives 150 MB/s for one stream
and 75 MB/s each for two streams. These are model outputs for the authored
capacities, not measured hardware throughput.


## Simulation boundary

`fabric_sim::stream::simulate_streams` reads the materialized service resources.
A workload has a positive synthetic payload and contiguous named stages; each
stage uses deterministic minimum-hop traversal over the declared links and
transitions, with ties broken by exact identity. The workload explicitly stages
source HDD data in source DRAM, moves it between the DRAM endpoints through
both NICs and the fabric, then stages it into the destination HDD. It never
opens a disk or sends data.

The model is a steady-state fluid simulation over the authored capacities,
not a calibrated hardware prediction:

- Stages pipeline with no startup latency, queueing or protocol overhead. Each
  resource traversal demands one service byte per payload byte, and repeated
  uses accumulate: each machine's memory and host-I/O resources serve two
  bytes per payload byte, and the shared fabric resource three.
- Simultaneous streams receive max-min fair rates, valid while all of them are
  active; this is not a scheduler for unequal finite transfers.
- If any required capacity is unknown, the scenario is incomplete and no rate
  or completion estimate is given. Missing facts never become infinite
  bandwidth.
- CPU execution, filesystems, caching, transport costs, disk seek and
  rotation, DMA setup and unmodeled buses are outside the declared stages.

The workload fixture is `crates/fabric-sim/tests/fixtures/hdd-stream.workload.json`
(a 1,500,000,000-byte payload). `crates/fabric-sim/tests/verilog_service_streams.rs`
runs it against this native model: one stream gets 150,000,000 B/s for 10
modeled seconds, and two streams 75,000,000 B/s each for 20 seconds.
`crates/fabric-sim/tests/staged_stream.rs` runs the same model and workload
through the stage, contention, missing-capacity, broken-link and ordering
cases.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`
- Specifications: `examples/designs/hdd-stream/specifications.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/hdd-stream/design.json` passes.
