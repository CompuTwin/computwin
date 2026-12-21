# DGX B200 SuperPOD compute fabric

A single scalable unit (SU) of the NVIDIA InfiniBand reference design.
The first SU reserves room for Unified Fabric Manager (UFM) connectivity.
That leaves **31 DGX systems and 248 B200 GPUs**. The saved model reports
33 computers because two configured support endpoints carry the four UFM
links. Count `nvidia.dgx_b200.system.v1` to size the worker pool.

```sh
g=/tmp/b200.graph
computwin build examples/designs/nvidia-dgx-b200-superpod/design.v -o "$g"
computwin target brief "$g" --json
computwin ports "$g" 'unit/racks[0]/rack/hosts[0]/node'
computwin reach "$g" 'unit/racks[0]/rack/hosts[0]/node/nic0' \
    'unit/racks[7]/rack/hosts[2]/node/nic0'
PYTHONPATH=python/computwin_topology/src python3 examples/showcase/node_resources.py \
    "$g" 'unit/racks[0]/rack/hosts[0]/node'
```

## What is inside a worker

| Resource | One 10U worker | One SU |
| --- | --- | --- |
| CPU | 2 Xeon 8570 packages × 56 cores | 62 packages, 3,472 cores |
| GPU | 8 B200, 1,440 GB combined | 248 GPUs, 44.64 TB combined |
| Host memory | 2 TB across 32 DIMMs | 62 TB across 992 DIMMs |
| Scale-up | 2 fifth-generation NVSwitch ASICs | 62 ASICs |
| Compute network | 8 ConnectX-7 interfaces on 4 dual-port OSFPs | 248 interfaces |
| Storage and in-band management | 2 BlueField-3 DPUs | 62 DPUs |
| Local storage | 2 × 1.92 TB M.2 for RAID 1, 8 × 3.84 TB U.2 for RAID 0 | 62 boot and 248 cache devices |

Capacities use decimal GB and TB. The GPU value is an equal division of
the documented total. Count host bytes once at `host_memory`. The DIMMs
have unknown individual capacities. The storage figures are raw. CPU
affinity, installed filesystems, free memory and live device numbers
require runtime evidence. NVSwitch inventory does not describe local
NVLink routes.

## Follow the rail

Each GPU position has the same leaf across all DGX systems. The physical
port mapping in [specifications.json](specifications.json) follows the
user guide's Network Modules table. `p[i]` maps to `nic<i>` with `i` the
guide's GPU index. The order of ports on the chassis is different.

| Chassis cage | P1 → GPU / rail | P2 → GPU / rail | CPU module |
| --- | ---: | ---: | ---: |
| OSFP1 | 7 | 4 | 1 |
| OSFP2 | 6 | 5 | 1 |
| OSFP3 | 2 | 1 | 0 |
| OSFP4 | 3 | 0 | 0 |

The same-rail query has one switch and four graph edges. Use `nic7`
as the destination for a cross-rail path through a spine. These names
do not assert CUDA, PCI bus or RDMA ordinals on a running host.

Each of eight 64-port leaves has 31 GPU-facing ports, one support or
empty port, and 32 uplinks. Four leaves also serve a UFM connection.
Eight parallel links join each leaf to each of four 64-port spines.
The resulting 252 endpoint cables plus 256 inter-switch cables match
the one-SU row. Each cable carries 400 Gb/s. The switch ends use
384 populated dual-port OSFP cages, with four unused slices on the
leaves. Add 124 dual-port DGX optics and four configured single-port
UFM optics for 512 transceivers. See the [small QM9700 fixture](../hardware-nvidia-qm9700/README.md)
for a partially populated pair.

## Scope and assumptions

- Seven racks hold four systems each and an eighth holds three. A ninth
  houses the switches and support peers. Rack positions, 42U packing,
  UFM grouping, leaf order, uplink distribution, MPO12 representation
  and 15 m / 8 m stock are configured. Connector-level reach is unassessed.
- The compute-only budget is `31 × 14.3 kW = 443.3 kW` of maximum input.
  The warning means the cap is exactly used. Six 3.3 kW supplies per
  chassis support 5+1 redundancy. Summing their nameplates would give
  the wrong system input. Switches, cooling, UFM and feed wiring are excluded.
- The reference distinguishes compute, storage, in-band and out-of-band
  fabrics. Only the first is wired here. A four-SU expansion has 127
  DGX systems, so multiplying this design by four would reserve UFM
  ports too many times. Compare the [H100 study](../nvidia-dgx-h100-superpod/README.md)
  and [Vera Rubin SU](../vera-rubin-nvl72/README.md).

## NVIDIA sources retrieved 2026-12-13

- [DGX B200 User Guide, 17 October 2026](https://docs.nvidia.com/dgx/dgxb200-user-guide/introduction-to-dgxb200.html) for the 1,440 GB system, input rating, PSUs and network modules.
- [SuperPOD Network Fabrics, table 4, 2 September 2026](https://docs.nvidia.com/dgx-superpod/reference-architecture-scalable-infrastructure-b200/latest/network-fabrics.html) for SU counts and rail alignment.
- [Major Components, table 7, 2 September 2026](https://docs.nvidia.com/dgx-superpod/reference-architecture-scalable-infrastructure-b200/latest/components.html) for the four-SU equipment selection extrapolated to this study.
- [NDR cabling guide, figure 13, 19 November 2025](https://docs.nvidia.com/dgx-superpod/design-guide-cabling-data-centers/latest/ndr-components.html) for the 1U QM9700 and dual-port OSFPs.
