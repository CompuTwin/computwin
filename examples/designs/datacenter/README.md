# Power-capped datacenter

This authored Verilog project translates the generic 200 MW power-capped source.
The default has 181 compute racks, 1448 computers, 11584 GPUs and 2896 Ethernet NICs.
Seven compute rows contain 24 racks each; the last contains 13. Each of two planes
has 23 leaf racks and 23 spine racks. These are configured model facts, not a vendor
product configuration or measured workload.

```sh
computwin validate examples/designs/datacenter/design.v
computwin build examples/designs/datacenter/design.v -o /tmp/datacenter.graph
computwin inspect /tmp/datacenter.graph
```

The full default is a substantial scale run. `COMPUTE_RACKS` controls composition;
edit that parameter in a copied project's manifest to experiment with smaller
populations. The same Tcl constraints independently enforce the 200,000 kW budget
against explicitly selected compute racks at 1,100 kW each. At most 181 racks fit.
The power basis is a configured rack accounting envelope, not chip power summed
from descendants, measured consumption or a client workload estimate.

The source's 24 racks/row and eight rows/hall are capacity maxima. Reusable
Verilog constant functions prefer the fewest-row exact rectangle within those
bounds, then use a partial final row when needed. Thus 25 racks occupy five rows
of five, while 181 occupy seven rows of 24 plus 13. Each row has its own required
leaf population; changing the layout also changes leaf/spine counts and authored
coordinates. The current project covers one compute hall (at most 192 rack slots).

`design.v` composes ordinary row modules, rack modules and the reusable
`rt_rotated_balanced_links` topology. The first compute rack's exact identity is
`DC/HALL/compute_budget/rows[0]/row/computes[0]/unit`. Typed datacenter, hall, row
and plane module scopes preserve the original expanded facility ownership.
`RT_ROW` binds racks to their row scopes; `RT_POSITION_MM` preserves authored global coordinates and
`RT_RACK_U` preserves rack elevation. Computer slots are 1, 3, …, 15U, the NVSwitch
tray is 17U and the endpoint panel 18U. Leaf panels occupy 1–3U and switches 4U.

Each computer has eight explicit generic GPU packages, two 400G MPO8 NIC faces,
and eight logical NVLink relations to its rack's switching tray. The source
supplies no ASIC population, connector product, generation or electrical lane
mapping for that tray. Its explicit device-level logical forwarding does not
invent child chips. The source's one relation per GPU/tray pair and 1 m length
intention remain distinct from physical realization, which is unknown; no
physical NVLink cable inventory or cable-removal failure domain is inferred.
CPU, memory, hostname, CUDA ordinal and unspecified dimensions stay unknown.

Ethernet endpoint paths retain three separate physical cables: 1 m patch, 3 m
trunk, 1 m leaf patch, through explicitly straight-through panels. Leaf/spine
cables are 6 m. Computer NICs each use one 400G OSFP parent and one MPO8 face.
Each switch 800G OSFP-XD parent accounts for two 400G MPO8 faces;
its product-specific lane/polarity map remains unknown. Explicit installed-optic
bindings retain the source's `xcvrN` identities, cage labels and opaque catalog
keys: 2,896 computer optics plus 4,416 switch optics at the default size.
These generic keys do not imply manufacturer part numbers. The rate partition is
not proof of optical conductor continuity inside a transceiver. Each panel's
whole-connector identity continuity is an explicit authored design assumption.

Two named NIC domains enforce reachability and the source's maximum 12 graph-edge
hops, including port/crossbar traversal. Physical isolation is a plane contract
over the two planes derived from those domains: no switch or cable is in both.

The source's generated identities map to reusable HDL instance paths as follows.
The same mapping applies to parent membership and materialized rack hall/row
references; it does not infer ownership from display names at runtime.

| Original identity below `DC.HALL` | Native identity below `DC/HALL` |
| --- | --- |
| `ROW_r` | `compute_budget/rows[r]/row` |
| `ROW_r.RACK_k` | `compute_budget/rows[r]/row/computes[k]/unit` |
| `ROW_r.LEAF_PLANE_p` | `compute_budget/rows[r]/row/planes[p]/plane` |
| `ROW_r.LEAF_PLANE_p.LEAF_RACK_l` | `compute_budget/rows[r]/row/planes[p]/plane/leaves[l]/unit` |
| `PLANE_p` | `planes[p]/plane` |
| `PLANE_p.SPINE_ROW` | `planes[p]/plane/spine_row` |
| `PLANE_p.SPINE_ROW.SPINE_RACK_s` | `planes[p]/plane/spine_row/spines[s]/unit` |

Native 2-, 24-, 25- and 181-rack variants pass independent connectivity, exact
plane membership, original-source facility/coordinate comparison, cable-stock,
power, output-trust and persisted-reload checks. The 182-rack variant rejects its
power cap. Actual CLI/client and public-gate evidence are still being collected.
No complete migration or independently checked source-refinement claim is made.

## Measured resource budgets

`design.json` authors wall-clock `resource_budgets` because the defaults leave
less than the required 4x headroom on the canonical gate host (galatheus/epyc (linux x86-64, 96-CPU pod), 2026-10-18).
Each value is at least 4x the worst release (gate profile) need and 2x the
worst debug need; the resolver also caps elaboration at a quarter of the
remaining resolution time.

| Budget | Default | Measured need | Authored |
| --- | --- | --- | --- |
| `elaboration_seconds` | 300 | Yosys elaborate pass 18.3-18.5 s | 300 |
| `constraint_seconds` | 300 | Tcl child 1.49-1.56 s (profile-independent) | 300 |
| `resolution_seconds` | 300 | 47 s release, 294 s debug | 600 |

Deterministic limits (instances, output bytes, Tcl commands/memory/output) keep
their defaults. A smaller budget still rejects as a resource limit.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `components.v`
- Library roots: `libraries/topologies/`
- Include roots: `libraries/topologies/`
- Specifications: `examples/designs/datacenter/specifications.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/datacenter/design.json` passes.
