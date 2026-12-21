# Rack to chip

```sh
computwin build examples/designs/rack-to-chip/design.v -o /tmp/rack-to-chip.graph
```

The top composes a 42U rack and a separate two-spine fixture. The rack contains
eight computers at U1, U3, U5, U7, U9, U11, U13 and U15, with ToR switches at U39
and U40: exactly 18U occupied. Four computers are CPU-only and four contain two
GPU packages. Placement and the explicit first NIC binding live in
`constraints.tcl`.

Follow `rack/servers[0]/host/hardware/sockets[0]/socket` to its CPU package, die,
eight cores, four DIMMs, PCIe switch, NIC controller and NVMe controller. Each
DIMM contains eight modeled DRAM packages. CPU packages export exact die
interfaces; computer and switch ports export exact NIC or ASIC terminations.
Two explicitly configured NUMA domains per computer reference those instances.

The native output preserves 16 CPU packages, 16 dies, 128 cores, 64 DIMMs,
512 DRAM packages, 8 GPUs, 16 PCIe switches, 16 NICs, 16 NVMe devices/controllers,
and four network ASICs. Only two ASICs are in the rack. The 64 DIMMs have an
explicit 512 GiB total; per-DRAM and GPU capacities remain unknown.

There are 24 external cable segments: socket-0 NICs reach ToR A, socket-1 NICs
reach ToR B, and each ToR has two connections to each spine. Native internal link
and shared-bus instances retain their own identities and terminal attachments.
They are not included in the external cable inventory.

For a smaller fixture set `SERVER_COUNT` and `GPU_SERVER_COUNT` in a copy of the
manifest, and update the placement loop bound to that exact population. The
supported rack profile contains 1–8 computers. The same computer module supports
both GPU variants in one elaborated design. Constraints targeting removed
instances deliberately fail rather than silently disappearing.

GPU capacity and execution identity stay unknown in this baseline. A
specification may author them per exact GPU package: `capacity` in bytes and
`cuda_ordinal` with unit `ordinal`, typically from HDL parameters. Only a
`gpu_package` specification may declare an ordinal, and two GPUs in one computer
cannot share one. A computer-level ordinal or GPU count never numbers its chips.
The regression variants in `crates/fabric-engine/tests/verilog_rack.rs` and
`crates/fabric-dev-context/tests/verilog_rack_paths.rs` author 40/80 GiB and
ordinals 0/1 on the two sockets. Clients then see `configured_cuda_ordinal` and
`capacity_bytes` on each GPU component. Host identity stays unknown.

Clients can trace `dimms[0]/dimm` → `dimms[0]/channel` → `cpu/die` → `upstream`
→ `pcie_switch` → `nic_link` → `nic` → `rack/servers[0]/host/nic0` →
`rack/tor_a_switch/p0` → `rack/tor_a_switch/asic` through explicit incident
relations alone. That is a structural relationship, not simulated execution or
packet forwarding.

The PCIe switch says `forwarding` in its specification (`illustrative.pcie_switch.v1`), so it
joins its `upstream`, `nic`, `nvme` and `gpu` terminals through one hub, and `computwin trace`
goes from a NIC's PCIe terminal (`nic/pcie`) through `pcie_switch/nic`, the hub `pcie_switch#net`
and `pcie_switch/upstream` to the CPU die's PCIe terminal (`cpu/die/pcie`). A NIC, a CPU die and a
CPU package do not forward: a trace from the NIC's PCIe terminal to its `nic0` port, or from the
die's PCIe terminal to its memory terminals, stops.

The [specification notes](../../../specifications/README.md) distinguish authored
fixture facts from unknown product details. Native clients consume the resulting
system model without reading Verilog; execution, scheduling and workload sizing
remain client responsibilities.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/illustrative.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/rack-to-chip/design.json` passes.
