# A 2 GW spherical datacenter in space

This is a **configured thought experiment**. Can one pair of optical fabrics
serve a faceted sphere, and can each face shed the heat of the hardware behind
it? The same saved system model drives placement, power, reachability, latency
and the input to a separate thermal calculation. None of the equipment is
specified for flight.

## How this compares with public space projects

- The EU [ASCEND periodic report](https://cordis.europa.eu/project/id/101082517/reporting)
  for project 101082517, updated 14 January 2026, describes a 10 MW
  first design and a 1 GW deployment objective for 2050. The 2 GW here
  is the electrical input of one hypothetical structure. The studies
  have different system boundaries.
- [Google Research's Suncatcher study](https://research.google/blog/exploring-a-space-based-scalable-ai-infrastructure-system-design/)
  of 4 November 2025 simulated 81 satellites in a formation of 1 km
  radius at a mean altitude of 650 km. The team reported 800 Gb/s in
  each direction on a bench optical link. [Google's 1 October 2026 update](https://blog.google/innovation-and-ai/models-and-research/google-research/project-suncatcher-prototype/)
  reported contact with a prototype built with Planet. The formation,
  bench test and prototype describe different stages of the project.
- This example replaces moving spacecraft and free-space optics with
  fixed face frames and guided fiber. Its own 800 Gb/s setting is a
  design choice. The thermal calculation assumes clear sky and omits
  Earth heating, so it cannot predict results in that orbit.

These reports were retrieved on 2026-12-13.

## Build and interrogate

Run the full build on the cluster per the [repository guidelines](../../../AGENTS.md).
These are commands for the job, with the CLI on `PATH`. For a small local
experiment copy this self-contained directory to `/tmp` and set `COLUMNS` to 2
in that copy of `design.json`. It keeps the 32 faces and consumes 521.6 MW.

```sh
d=examples/designs/space-datacenter-2gw
g=/tmp/space.graph
computwin build "$d/design.v" -o "$g"
computwin validate "$g" --sources "$d/design.v" --format json
computwin target brief "$g" --json
computwin reach "$g" 'shell/faces[0]/pod/banks[0]/slots[0]/rack/node/p0' \
  'shell/faces[31]/pod/banks[5]/slots[9]/rack/node/p0'
python3 "$d/thermal.py" "$g" --html /tmp/space.html
python3 "$d/thermal.py" "$g" --sun 0 1 0 --json > /tmp/space-geometry.json
```

`computwin view "$g"` opens the native placement viewer. Open the generated
`/tmp/space.html` in a browser for an offline cutaway. Rotate it by dragging,
switch to the exterior view, or select a face for a magnified local grid.
In the cutaway, the near panels are partly removed and the far-side pods
show the paths to the core. The grid symbols mark origins. The lines
are chords, with no claim of a physical cable route. Choose **Radiators**
and move the slider to 325 K. At full load with sunlight along +X, four
overloaded faces have dashed rims. At 300 K all 32 are overloaded.
The view varies emission with the fourth power of absolute temperature,
holding power and Sun direction fixed. The snapshot ID, starting
temperature and Sun direction appear at the bottom. The original model
and the JSON results remain unchanged.

For a portable analysis, save `computwin inspect "$g"` and give that JSON to
`python3 "$d/thermal.py" - --html /tmp/space.html` on standard input.
[thermal.py](thermal.py) uses the Python standard library. It fills the
[view template](shell.html) only when `--html` is set. The `--json` output
includes the model ID, 60 vertices,
ordered corner indices per face, outward normals, core positions, rack coordinates
in meters and heat margins in MW. Use the [public machine guide](../../showcase/README.md)
to interpret the target's evidence and runtime state.

## Electrical boundary

`RT_POWER_MEMBERS` selects each of the 1,752 populated racks once. The cap
is 2,000,000,000,000 mW. The bank rating follows the configured
[terrestrial power study](../datacenter/specifications.json). The service
envelopes are design allocations including conversion, pumps and controls,
not individual switch ratings. The endpoint behind a bank aggregates its
compute and has two NICs. Its GPU count, internal topology and workload are unknown.

| Budget member | Count at ten columns | MW per member | Total MW |
| --- | ---: | ---: | ---: |
| Compute banks | 12 × 4 × 10 + 20 × 6 × 10 = 1,680 | 1.1 | 1,848 |
| Local fabric and services | 32 × 2 = 64 | 2 | 128 |
| Core fabric and services | 2 × 4 = 8 | 3 | 24 |
| **Whole shell** | **1,752** | | **2,000** |

The near-cap warning is deliberate. There is **zero electrical headroom**.
For `1 ≤ COLUMNS ≤ 10` the load is `152 + 184.8 × COLUMNS` MW. Nine columns
free 184.8 MW. Input at the shell excludes remote generation and transmission losses.

## Reconstruct the 3D layout

[frames.tcl](frames.tcl) places one pentagonal pod 12 times and one hexagonal
pod 20 times. The 32 radiator surfaces, each divided into five or six triangular
sectors, are separate from the computing equipment. Each of the 180 sectors
joins a face center to an edge of the truncated icosahedron. The 90 seams and 60
vertices are potential structural and service corridors. No feed harness,
panel joints or docking equipment are claimed there.

For edge `a = 260 m` and `φ = (1 + √5)/2`, use unit vectors along the following
directions. Take both signs independently and the cyclic coordinate permutations.

| Surface | Normal before normalization | Distance to face plane | Face area |
| --- | --- | ---: | ---: |
| Pentagon | `(0, ±1, ±φ)` | `a √((125+41√5)/10)/2` ≈ 605.134 m | `5a²/(4 tan(π/5))` ≈ 116,303 m² |
| Hexagon | `(0, ±φ, ±(φ−1))` or `(±1, ±1, ±1)` | `a (3√3+√15)/4` ≈ 589.494 m | `3√3 a²/2` ≈ 175,630 m² |

The vertex radius is `a √(58+18√5)/4` ≈ 644.285 m, giving a 1.289 km
diameter. The 4.908 km² of facets provide 94.09% of the area of the
circumsphere. A smooth sphere of radius 624.97 m has the same area.
Using the smaller smooth-sphere radius for the vertices would undersize the shell.

Each local +Y points out of the face. The tangent +X and the cross product
+Z place the banks on a 5 m grid, 30 m inside the skin. The two leaf racks
sit 20 m inside at local X = ±3 m. The core frames are at Z = ±6 m, with
one turned 180°. Each contains four spine racks at 4 m pitch. The core
frames and the face centers use integer millimeters. The axes use the exact
golden-ratio representation from [oriented frames](../oriented-frames/README.md).

## Optical paths and failure boundaries

Each bank contributes one port to each plane. The two declared domains
each contain 1,680 NICs. In each plane a pod has a single 64-port leaf.
It uses 40 or 60 downlinks and four uplinks, one to each 32-port spine
in its hemisphere. All ports are configured at 800 Gb/s. Ratios of offered
downlink to uplink capacity are 10∶1 and 15∶1. This fabric is oversubscribed.

For a distributed job, consider grouping ranks by face before reducing
across faces. Per plane a face can inject at most `4 × 800 Gb/s = 3.2 Tb/s`
toward the core. With equal shares and all traffic leaving the face,
that gives 80 Gb/s per bank on a pentagon and about 53.3 Gb/s on a
hexagon, before protocol overhead. Across all 32 faces the uplinks
offer 102.4 Tb/s in one direction. This sum is an injection bound.
It gives no guarantee about a traffic matrix or collective throughput.

- 3,360 local drops at 50 m and 256 radial trunks at 650 m total 334.4 km
  of configured stock. The longest rack-origin chords are 30.11 m and
  593.40 m. The difference is available for routing and slack. CompuTwin
  reports all 3,616 runs **unassessed** for physical reach. Actual connector
  locations, routing, loss, slack storage and transceiver reach are unknown.
- At 5,000 ps/m of fiber and 1 µs per forwarding switch, a remote path uses
  `2 × (50 + 650)` m and three switches, or 10 µs. A same-pod path uses
  100 m and one switch, or 1.5 µs. The bound is ten graph edges. Inspect
  `producer_facts.latency_bounds.domains` for the 10,000,000 ps maximum
  and zero **alternative-path** spread per pair. Different pairs can have
  different latencies. Queueing, serialization and retries are outside the model.
- `radial_fabrics` checks disjoint switches and cables. Losing a core
  hemisphere removes one plane. Losing a single leaf isolates its bank
  ports on that plane. A failed face can affect both. Neither thermal
  independence nor automatic application failover follows from the contract.

## Thermal calculation

[thermal.py](thermal.py) intersects the placed planes, checks the 260 m edges,
matches the vertex and sector counts, and reconciles populated rack loads
with the saved power assessment. It spreads the 24 MW of core heat equally
over the faces. A pentagon must reject 48.75 MW and a hexagon 70.75 MW before
external heating. The calculation assumes all input becomes heat.

For area `A`, absolute radiator temperature `T` and unit direction `s` toward
the Sun, the available heat rejection is

```text
A × (0.90 × 0.90 × σ × T⁴ − 0.10 × 1361 × max(0, normal · s)) watts
```

The configured active fraction is 90%, infrared emissivity 0.90 and solar
absorptance 0.10 over the entire face. At 340 K with sunlight along +X the
shell emits 3,012.58 MW and absorbs 160.49 MW. Covering normal incidence
on any one face requires at least 331.59 K.

At full load with the same illumination, subtract absorbed sunlight and
2,000 MW from total emission to get the whole-shell margin.

| Radiator | Whole-shell margin | Worst face | Overloaded faces | Exit code |
| --- | ---: | ---: | --- | ---: |
| 340 K | +852.09 MW | +9.17 MW | None | 0 |
| 325 K | +354.62 MW | −3.08 MW | 4, 6, 20 and 21 | 1 |
| 300 K | −334.46 MW | −27.74 MW | All 32 | 1 |

At 325 K the total area looks sufficient, yet two pentagons and two
hexagons cannot shed their assigned heat. The model gives each face a
fixed share of core heat. It has no mechanism for moving a face's excess
load to a cooler neighbor. Check `overloaded` and `faces[i].margin_mw`
before admitting a workload under these assumptions.

```sh
# Full-load sensitivity test. The output remains available on thermal overload.
python3 examples/designs/space-datacenter-2gw/thermal.py /tmp/space.graph \
  --kelvin 300 --html /tmp/space-cold.html
```

At the same irradiance a separate Sun-normal photovoltaic field at 30%
conversion and 90% delivery would need 5.443 km² of active cells for
continuous 2 GW delivery. The calculation assumes a cold, unobstructed sky
near 1 AU, no eclipse or planetary heating and isothermal emitting surfaces.
It excludes heat transport capacity, temperature drops, array geometry,
degradation, storage, shielding, mass, orbital dynamics and construction.
The thermal result is an external estimate. It does not certify feasibility.
The separate 200 MW design ticket
tracks additional engineering requirements.

### Sources consulted 2026-12-13

- [NASA SmallSat thermal control, chapter 7](https://www.nasa.gov/smallsat-institute/sst-soa/thermal-control/) for heat balance, absorbed radiation and emission.
- [NASA Goddard solar irradiance science, SORCE and TSIS-1 results](https://earth.gsfc.nasa.gov/climate/projects/solar-irradiance/science) for the nominal 1,361 W/m² sensitivity point.
- [NIST SP 959, 2022 CODATA, May 2024](https://physics.nist.gov/cuu/pdf/wallet_2022.pdf) for `σ = 5.670374419 × 10⁻⁸ W m⁻² K⁻⁴`.

The dimensions, topology, electrical allocations, coatings, temperatures
and efficiencies are assumptions of this study.
