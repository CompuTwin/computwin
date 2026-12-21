# RISC-V multi-row hall

Step 5 of the [learning path](../../../docs/wiki/learning-path.html#hall). The
full configuration in `design.v` has four compute rows, each with eight compute
racks and two leaf racks, plus two spine racks at the hall end: 42 racks and
256 chips (4 rows × 8 compute racks × 2 trays × 2 boards × 2 chips). Every chip
is the source-bound 128-core, 16×8 mesh128 RISC-V design of the
[RISC-V datacenter](../riscv-datacenter/README.md) project, so the hall models
32,768 cores. Each board has one NIC attached directly to a row leaf, and every
leaf connects to every spine.

The developer tuple `ROWS=2`, `LEAVES=SPINES=TRAYS=BOARDS=CHIPS=1` keeps two
rows of eight compute racks, two leaf racks in total and one spine: 19 racks,
16 chips and 2,048 cores. The [hall runbook](../../workloads/riscv-life/HALL.md)
makes that copy without changing the checkout.

## Inputs

- Top module: `design` in `design.v`, which instantiates
  `rt_riscv_hall_datacenter`.
- Sources: `design.v`, `libraries/devices/riscv_datacenter.v`,
  `libraries/devices/riscv_hall.v`, `libraries/topologies/riscv_mesh.v` and
  `libraries/topologies/riscv_hall.v`.
- Specifications: the shared `examples/designs/riscv-datacenter/specifications.json`
  and this project's `specifications.json`. The hall capacity and geometry are
  authored assumptions, not vendor hardware facts; see the
  [hall contract](../../../docs/contracts/riscv-hall.md) for the admitted
  parameter values, ports and population formulas.
- Constraints: `constraints.tcl`.
- Resource budget: `constraint_memory_bytes` is 2 GiB (2,147,483,648 bytes).

## Run

From the repository root:

```sh
computwin validate examples/designs/riscv-hall/design.json
computwin build examples/designs/riscv-hall/design.v -o /tmp/computwin-riscv-hall.graph
computwin target brief /tmp/computwin-riscv-hall.graph --json
```

From a source checkout without the installed binary, replace `computwin` with
`cargo run --locked -p fabric-cli --`. The full hall is much larger than the
first examples; use fresh output paths and allow minutes and enough scratch
space. `make qualify-riscv-hall` runs the hall qualifier with the arguments the
[hall runbook](../../workloads/riscv-life/HALL.md) describes, which also
covers the changed-row and cable-cut models.
