# Reusable Verilog libraries

`devices/` contains ordinary wrappers and physical leaves bound by `rt_spec`.
`topologies/` contains reusable composition modules. The generated
[module index](INDEX.md) lists every module in both directories with its
parameters, source defaults, ports and role; a test keeps it complete. For each
family (one source file) the index also states the supported dimensions and links
one example under [`examples/`](examples/). A test elaborates every example
against these libraries; families still marked pending are being documented in
batches. A project's adjacent
`design.json` declares library roots, specifications and Tcl constraints.

[HPC node wrappers](devices/hpc_nodes.v) expose eight independent component
inventories with the [node comparison specifications](../examples/designs/hpc-node-comparison/specifications.json).
The [LUMI-G electrical group](../examples/designs/lumi-g-group/README.md)
also wires `rt_lumig_node.p` through its four internal adapters.
For logical processor fabrics, [parallel machine adapters](devices/parallel_machine.v)
combine with the [torus wiring](topologies/parallel_torus.v) and the existing
[lattice mapper](topologies/torus_lattice.v). See the
[path interpretation guide](../examples/showcase/README.md#reading-a-logical-path)
before using these stand-ins in a model.

`rt_leaf_spine_links` is device independent. Its required positive parameters
are `LEAVES`, `SPINES`, `LINKS_PER_PAIR` and `LENGTH_MM`. The leaf attachment index
is `(leaf * SPINES + spine) * LINKS_PER_PAIR + link`; the spine attachment index
is `(spine * LEAVES + leaf) * LINKS_PER_PAIR + link`. Both vectors expose one
attachment per purchased cable. Callers bind these to their devices' pinouts.
The selected `rt_fiber` library explicitly models duplex LC stock.

`rt_computer` composes the illustrative two-socket computer. `GPU_COUNT` is
exactly 0 or 2; each socket conditionally instantiates one GPU package. The
`rt_computer_rack` library accepts 1–8 servers and an explicit GPU-server count.
The bounded rack profile reserves ToR ports 8–11 for fabric uplinks, so a larger
population requires another authored pinout/composition rather than reusing
occupied ports.

Start from [minimal leaf/spine](../examples/designs/minimal-leaf-spine/README.md)
or [rack to chip](../examples/designs/rack-to-chip/README.md). Extend a topology
with an ordinary module and named generate blocks. Add physical product facts
as a specification; do not encode hardware semantics in module names or hide a
whole topology inside an engine primitive.

The [rotating-tier port mapper](topologies/rotating_tier.v) exposes a reusable
round-robin destination schedule. `SOURCES`, `DESTINATIONS`,
`LINKS_PER_SOURCE` and `PORTS_PER_DESTINATION` are positive dimensions.
Source link `(s, k)` selects destination `(s + k) % DESTINATIONS`; destination
ports are assigned in source order. Every attachment uses a distinct port,
and elaboration rejects insufficient destination capacity. Callers instantiate
physical cables and select compatible devices; the mapper only aliases ports.
The [source fat-tree project](../examples/designs/fat-tree-k4/README.md) uses it
for both tiers of its original shared-spine configuration.

## Grid and Clos interfaces

The topology modules contain ordinary Verilog-2005 parameters, named generate
blocks and explicit `rt_fiber` instances. They only compose connections; callers
select devices and map attachment vectors to their physical pinouts. A vector bit
represents one complete physical attachment, not one data bit or electrical lane.
The current `rt_fiber` binding supplies 100G duplex LC fiber and requires an
explicit positive `LENGTH_MM`. It does not choose stock lengths or estimate
distance. Product substitution requires matching specifications and wrappers.

| Module | Parameters | Attachment layout |
| --- | --- | --- |
| `rt_mesh_links` | Positive `X`, `Y`, `LENGTH_MM` | `ports[(row*X+column)*4+direction]` |
| `rt_torus_links` | `X >= 2`, `Y >= 2`, positive `LENGTH_MM` | Same layout; both dimensions wrap |
| `rt_grid_links` | Grid dimensions, positive `LENGTH_MM`, `WRAP` exactly 0 or 1 | Shared implementation of mesh and torus |
| `rt_clos_links` | Even `K >= 2`, `1 <= PODS <= K`, positive `LOCAL_LENGTH_MM`, `FABRIC_LENGTH_MM` | Four vectors described below |

Grid directions are 0 east, 1 west, 2 north and 3 south. East connects to the
neighbor's west, and north to the neighbor's south. A mesh leaves boundary ports
unconnected; 1 × N and 1 × 1 are valid. Torus dimensions of two intentionally
produce two parallel physical cables between neighboring devices, using distinct
directional ports. Dimensions of one are rejected for a torus, avoiding implied
self-links. Physical local attachments must use spare device ports outside the
four grid attachments; the grid module does not allocate those ports.

For Clos, let `H = K/2`. Each pod has `H` edge and `H` aggregation switches;
`H*H` core switches are shared across all pods. `H` is a derived parameter and
overriding it inconsistently is rejected. The vectors expose:

- `edge_up[(pod*H+edge)*H+aggregation]`
- `agg_down[(pod*H+aggregation)*H+edge]`
- `agg_up[(pod*H+aggregation)*H+core_in_group]`
- `core_down[(aggregation*H+core_in_group)*PODS+pod]`

Each edge connects once to every aggregation switch in its pod. Aggregation
position `a` connects to all `H` cores in core group `a`, and each core has one
attachment per populated pod. The first pair of vectors uses `LOCAL_LENGTH_MM`;
the second pair uses `FABRIC_LENGTH_MM`. Partial pod populations are valid. A
device wrapper is responsible for exposing sufficient physical ports without
overlap; the engine rejects reused terminals or mismatched port widths.

Runnable projects are [mesh](../examples/designs/mesh/README.md),
[torus](../examples/designs/torus/README.md) and
[Clos](../examples/designs/clos/README.md). Independent planes are ordinary module
instances with separate attachment nets. Tests instantiate different grid
specializations together and compare their complete native endpoint sets.
Additional device wrappers may reverse or slice port banks; named bindings and
ordinary aliases preserve the authored physical port mapping.

## Dragonfly and local endpoint attachment

`rt_dragonfly_links` builds a complete local mesh inside each router group and
an authored number of global links between every group pair. This follows the
grouped-router organization of [Kim et al.'s Dragonfly topology](https://research.google.com/pubs/archive/34926.pdf).
Its particular global port arrangement preserves the repository's existing
Dragonfly example policy; the paper does not mandate this arrangement.

Supply `GROUPS >= 2`, `ROUTERS >= 1`, `1 <= LINKS_PER_PAIR <= ROUTERS`, positive
`GLOBAL_PORTS_PER_ROUTER`, `PORTS_PER_ROUTER`, `LOCAL_LENGTH_MM` and
`GLOBAL_LENGTH_MM`. `ports[(group*ROUTERS+router)*PORTS_PER_ROUTER+port]` is the
attachment vector. Local ports `0..ROUTERS-2` enumerate peer routers in increasing
order, skipping self. The next `GLOBAL_PORTS_PER_ROUTER` ports are reserved for
global links; the attachment bank must contain both windows without overlap.

For group pair `a < b` and link `l`, both ends use router
`((a+b)*LINKS_PER_PAIR+l)%ROUTERS`. Each router assigns its global ports in
ascending peer-group order. The module calculates every router's exact demand,
and rejects any router that exceeds its global budget. A group-wide average
does not establish capacity: with three groups, two routers per group and one
link per pair, one router needs two global ports even though each group only
needs two in total.

`rt_local_endpoint_links` is a separate, device-independent attachment policy.
Supply positive `NODES`, `ENDPOINTS`, `NICS_PER_ENDPOINT`, `PORTS_PER_NODE` and
`LENGTH_MM`. It connects endpoint `e` to node `e%NODES`, keeping all NICs of a
computer together. Endpoint bit `e*NICS_PER_ENDPOINT+nic` connects to node bank
bit `(e%NODES)*PORTS_PER_NODE+(e/NODES)*NICS_PER_ENDPOINT+nic`. The busiest node
requires `ceil(ENDPOINTS/NODES)*NICS_PER_ENDPOINT` ports. Insufficient local
capacity fails elaboration even when the sum of spare ports across nodes is
large enough. These are explicit authored counts, not workload estimates.

The modules select no device. Map their non-overlapping attachment banks onto
the actual product pinouts in a wrapper. Reuse the local attachment policy with
grid routers, or write a different ordinary module for a different ownership
policy. Separate Dragonfly instances and nets produce independent planes.

The [Dragonfly example](../examples/designs/dragonfly/README.md) composes four
groups, sixteen routers and 128 computers. It uses the same group-pair policy
as the earlier small corpus design while explicitly selecting the shared
illustrative 16-port product. It is a reusable authored design, not a resolved
inventory export.

## Hypercube

`rt_hypercube_links` accepts `DIMENSIONS` in 1–30, `PORTS_PER_NODE >= DIMENSIONS`
and positive `LENGTH_MM`. Its attachment vector is
`ports[node*PORTS_PER_NODE+dimension]` for `2^DIMENSIONS` nodes. Dimension `d`
joins node `n` to `n XOR (1 << d)` on port `d` at both ends. Only the endpoint
whose `d` bit is zero creates the cable, so each physical neighbor pair occurs
once. Spare bank ports are left unconnected; no dimension shares a terminal.

The dimension bound prevents invalid fixed-width shifts; it is not a promise
that every size fits the frontend's separate instance, memory or time budgets.
The [four-dimensional example](../examples/designs/hypercube/README.md) selects
the shared illustrative 16-port/100G hardware. The
[CM-2-style corpus sketch](../examples/designs/cm2-hypercube/README.md) instead
supplies project-local wrappers and specifications for its authored 14-port/1G
optical devices. Its manifest includes the topology library and its own device
source, so `rt_fiber` has exactly one selected definition. A different cable
profile does not require copying or modifying the hypercube wiring module.

`rt_rotated_balanced_links` connects equal source/destination populations with
`OWNERS` and `PORTS` attachments per owner. Source owner i starts its destination
round robin at i; each destination consumes slots in source order. This retains
all ports when PORTS is not divisible by OWNERS (for example64ports and23owners).
Both vectors use owner-major order. The caller supplies the `rt_fiber` binding
and positive `LENGTH_MM`; the datacenter project binds generic400G MPO8 stock.

Include `topologies/exact_packing.vh` inside a module to use ordinary Verilog
constant functions for explicit population layout. Declare its directory in
`include_dirs` so the header is captured with the project inputs.
`rt_exact_row_width(population, max_width, max_rows)` selects the fewest-row
exact rectangle within the authored dimensions, falling back to a partial final
row at `max_width`. It returns zero for nonpositive or over-capacity inputs;
callers must reject that result. `rt_row_owner_count(population, row_width,
capacity_per_owner)` sums the owners required by each physical row, preserving
row boundaries. These are author-selected composition policies and use no
workload estimates. The datacenter checks their results against the original
expanded source and independently authored Tcl placement constraints.

## Lane-diversity families

These four source families keep the original lane-diversity corpus as
maintained parameterized modules. Each is a complete datacenter composition
bound to one configured specification file; the modules select no other
hardware and estimate nothing. Electrical lane-to-silicon mapping, vendor part
numbers and endpoint geometry are unknown in every family and stay unknown.

| Family | Top module | Parameters | Supported dimensions |
| --- | --- | --- | --- |
| Single trunk ([topologies](topologies/lane_diversity.v), [devices](devices/lane_diversity.v)) | `rt_single_trunk_datacenter` | `RACKS` | 1–4 compute racks of 16 computers; `(RACKS+1)/2` spines; other values elaborate `rt_error_single_trunk_racks_must_fit_original_row` |
| Switch-side MPO8 breakout ([topologies](topologies/lane_diversity_breakout.v), [devices](devices/lane_diversity_breakout.v)) | `rt_breakout_datacenter` | `RACKS` | 1–4 compute racks, two NIC planes, `RACKS*16` uplinks per plane from leaf ports p64.. into all 128 switch cages; other values elaborate `rt_error_breakout_racks_must_fit_original_row` |
| One-face fanout ([topologies](topologies/lane_diversity_fanout.v), [devices](devices/lane_diversity_fanout.v)) | `rt_fanout_datacenter` | `PRODUCT`, `NICS`, `ROWS`, `SPINES`, `UPLINK_MM` | `PRODUCT` 0 = 100G SFP LC duplex, 1 = 200G QSFP-DD MPO8; NIC `n` of every computer joins plane `n`; four 16-computer racks and two leaves per plane per row; `SPINES` spines per plane stripe all row leaves round-robin. Exercised at `NICS=16, ROWS=1` (lane per connector) and `PRODUCT=1, NICS=8, ROWS=2, SPINES=2` (cross-row) |
| 800G lane faces ([topologies](topologies/lane_diversity_800g.v), [devices](devices/lane_diversity_800g.v)) | `rt_lane800_datacenter`, `rt_lane800_split_datacenter` | `PRODUCT` | One computer with one 800G OSFP optic; eight 100G lanes to eight planes, one leaf and one spine per plane; 3 m lane trunks, 6 m leaf uplinks. `PRODUCT` 0 = 8x LC duplex, 1 = 2x MPO8, 2 = 1x MPO16, 3 = 2x MPO8 with planes 0–3 and 4–7 in two leaf rows (`rt_lane800_split_datacenter`). Any other value elaborates `rt_error_lane800_product_must_be_0_to_3` |

In the 800G family an HDL bit is one Tx/Rx lane and a specification lane group
is one physical face. A face's lane count must equal its connector's active
pairs (LC duplex 1, MPO8 4, MPO16 8). `rt_lane800_compute_rack` derives
`FACES = 8 / LANES` from `PRODUCT` and instantiates one `rt_lane800_patch` per
optic face, so one MPO patch carries `LANES` lane routes and is one shared
failure segment; the compute panel fans each face out to per-lane LC back
positions. `rt_lane800_leaf_row #(FIRST, COUNT)` keeps global plane identity
`p = FIRST + index`, which is how the split hall places planes 0–3 and 4–7 in
different rows without renumbering them. Each `PRODUCT` value is bound to its
own configured specification file (`specifications/configured/lane-diversity-800g-*.json`);
a project selects exactly one. The four originals are the
[800G projects](../examples/designs/README.md).

## Fill-in machine inventory

[`devices/machine_templates.v`](devices/machine_templates.v) supplies reusable
`rt_fill_in_cpu_node` and `rt_fill_in_compute_boundary` modules for the
[CPU](../examples/designs/fill-in-cpu-node/README.md) and
[GPU-placeholder](../examples/designs/fill-in-gpu-node/README.md) projects. The CPU
module preserves eight logical CPU/memory groups and one NIC; the generic compute
boundary supplies one optional external NIC without inferring internal chips.
Their [configured specifications](../specifications/configured/machine-templates.json)
retain explicit socket/domain membership and leave capacities, cores and dimensions
unknown. Machine scope does not create network or NVLink wiring.

## Product reference wiring

[`devices/hardware_reference.v`](devices/hardware_reference.v) supplies exact
SN5600, QM9700, Arista 7060X6-64PE and Cisco N9364E-SG2-O switch bindings plus
configured host/cable definitions. Leaf and spine roles use the same exact part
identity with explicit port inventories; shared JSON specifications own facts.

[`topologies/product_reference.v`](topologies/product_reference.v) composes two
host-to-leaf and two leaf-to-spine physical cables with ordinary generate loops.
Its named vectors are two host faces, four leaf faces and two spine faces. Each
host face joins the same leaf index; leaf indices 2 and 3 join spine indices 0
and 1. `INFINIBAND=1` selects the configured InfiniBand cable module, otherwise
Ethernet is used. Cable lengths are 2 m and 8 m. The
[native product projects](../examples/designs/README.md) compose the appropriate
switch and rack wrappers around these attachment vectors.

## Configured onboarding rows

[`devices/onboarding.v`](devices/onboarding.v) provides reusable one-NIC and
four-NIC computers, 16/32-port switches, racks and one/two-row facility modules.
The two [native onboarding projects](../examples/designs/README.md) preserve
original configured endpoint demand, isolated planes and direct cable incidence.
An explicit capacity guard rejects populations outside the authored row range.
Specifications retain installed optics even when their faces are not cabled.

The [structured-cabling modules](devices/onboarding_panels.v) reuse those
configured devices with explicit 1m patch, 14m trunk and 18m uplink cables.
Compute and leaf rack modules export panel faces and preserve the original
plane-major patch assignment.

[`devices/onboarding_elevation.v`](devices/onboarding_elevation.v) adds the
original named GPU rack elevation: four computers, eight explicit GPUs per
computer, one NVSwitch forwarding boundary and a passive panel. Its NVLink
incidence is logical with separate length intent; it does not invent physical
ASICs or removable cables.

[`devices/onboarding_ai.v`](devices/onboarding_ai.v) extends the configured
onboarding model with eight-node racks, exact partial rows and cross-hall
three-tier wiring. `GPU_BUDGET` selects complete 64-GPU racks by integer division;
the declared eight-rack facility bound rejects larger required populations.
Physical panel allocation remains explicit and logical NVLink retains unknown
mechanical realization.

## Cable-independent Dragonfly pairing

[`topologies/dragonfly_ports.v`](topologies/dragonfly_ports.v) exports `a`/`b`
endpoint vectors for a full mesh within each group and explicit links between
group pairs. Local pairs come first, ordered by group and router pair; global
pairs follow in group-pair/link order. `GROUPS`, `ROUTERS`, `LINKS_PER_PAIR`,
`GLOBAL_PORTS_PER_ROUTER` and `PORTS_PER_ROUTER` describe the caller's port banks.
The mapper rejects per-router overflow and leaves spare ports distinct.

Instantiate the selected physical cable modules between corresponding vector
bits. Cable protocol, lane knowledge and length come from those specifications
and parameters. The [original Dragonfly project](../examples/designs/dragonfly-source/README.md)
uses this mapper and `rt_rotating_tier_ports` with configured 100G LC duplex
fibers whose electrical lane count remains unknown. Real-Yosys tests compare
hand-enumerated pin pairs, independent instances and invalid port budgets.

[`devices/onboarding_cluster.v`](devices/onboarding_cluster.v) provides the
configured AI cluster128 rack/row modules and exact round-robin leaf/spine
connections. It uses module-local decimal ordering for source panel schedules;
its explicitly supported one/two-row populations retain generic hardware facts.

- [Mixed-height modules](devices/mixed_height.v): configured 1U/4U computers, passive panels and exact original physical topology; uses the declared topology-library decimal permutation.

- [Original CLOS modules](devices/clos_source.v) preserve distinct intent/structure hardware boundaries and wiring. [Full-bipartite terminal permutation](topologies/full_bipartite.v) carries no hardware or cable facts; callers own logical link instances.

- [Jupiter-inspired modules](devices/jupiter_source.v) retain configured packed switch racks and exact whole-connector panel scheduling without claiming a deployed vendor network.
