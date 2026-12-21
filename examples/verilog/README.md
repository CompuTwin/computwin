# Verilog module corpus

RackTwin designs are structural Verilog (`design.v`) with a `design.json` manifest,
`specifications.json` hardware facts and `constraints.tcl`; the engine turns them
into a **system model** for viewers and other clients. The maintained native
designs live in [`examples/designs/`](../designs/). This directory holds the
reusable topology libraries, three hand-authored port-and-net prototypes, their
checkers, and `corpus/`.

`corpus/` keeps the 108 module designs translated from the retired YAML examples,
with the six source blockers recorded in [the manifest](corpus/manifest.json).
They are historical: the YAML they were checked against is deleted, and the
adapter that lowered them is gone. Native checks run by analysis (below), not
against `corpus/`.

## Native checks by analysis

`crates/fabric-cli/tests/verilog_onboarding.rs` builds three native designs with the CLI and
verifies their stored models (the flat view of the sealed model) by analysis, not by comparison with a saved expansion: every
cable endpoint is a device port used once and every connector mated; the
wiring, lengths, device counts and rack positions equal formulas of each
design's own HDL parameters; breakout optics partition the compute's lanes and
their capacity is lanes times the far end's lane rate; the service example's
internal topology, resources and links agree with the specification that
authors them; and every device is placed inside its rack, units never overlap.
Mutation controls (changed endpoints, lengths, counts, overrides, missing
specifications, unknown metadata, unbound Tcl selectors) must fail.
[`corpus-native-manifest.json`](../../tests/verilog/oracles/corpus-native-manifest.json)
lists the examples the coverage check requires.

## Reusable topology libraries

Verilog-compatible structural modules are the chosen authoring direction. The
first reusable connection module is [`rt_leaf_spine_links`](lib/leaf_spine.v).
It connects every leaf to every spine with a caller-specified number of parallel
duplex LC fiber cables. Its parameters are `LEAVES`, `SPINES`, `LINKS_PER_PAIR`,
and `LENGTH_MM`; all must be explicitly positive. Zero defaults deliberately fail
elaboration, rather than supply guessed dimensions or cable lengths.

The library owns connection patterns. Callers instantiate devices and map their
actual ports to the library's attachment vectors. Leaf attachments are ordered
by leaf, then spine, then parallel link; spine attachments are ordered by spine,
then leaf, then parallel link. HDL concatenations and slices select the actual
device ports. The [minimal fabric](minimal_leaf_spine.v) uses this library with
two leaves, one spine, and four parallel links per pair, preserving the original
port mapping and all 16 cables including downlinks.

The executable regression in `tests/verilog/test_libraries.py` elaborates four
sizes, checks every cable endpoint, composes two independent planes, and rejects
invalid counts and unspecified length. Run it with the same pinned tools:

```sh
YOSYS=yosys python3 -m unittest discover \
  -s tests/verilog -p test_libraries.py
```

The auditor reads with `read_verilog -defer` so parameterized modules are
elaborated with their actual overrides before hierarchy checking. The generated
invalid-parameter branch references an intentionally undefined diagnostic
module, which `hierarchy -check` rejects. No behavioral simulation is involved.

This first library exercises explicit wiring in the inventory prototype.

### Devices, requirements, and preferences

The intended authoring contract separates these responsibilities:

| Input | Meaning | Example |
| --- | --- | --- |
| Component specification | Facts about a selected device and its pinout | Port identifiers, supported link modes, lanes, connectors, height and power |
| Structural design | Instances, hierarchy, selected devices, and connections | Two planes of leaf/spine modules using selected switch wrappers |
| Hard constraint | A condition every accepted realization must satisfy | A pinned port or rack position, a capacity bound, disjoint cable routes |
| Preference | A ranking among legal realizations | Preferred device models, cable stock, or routes |

This table records the design direction, not a claim that a new constraint API
or optimizer exists. Verilog provides modules, parameters, named ports, generate
loops, conditional generation, and instance identities. RackTwin must interpret
physical types and enforce constraints; preferences must never relax hard
requirements. An explicitly chosen device model is a requirement, whereas an
ordered set of acceptable models can be a selection preference. Missing facts
must be supplied in component specifications or remain explicitly unknown;
they cannot be filled in by an optimization preference.

Explicit connections must be preserved. Automatic port assignment, device
selection, placement, or routing requires an explicit engine-owned operation
and a defined constraint contract. Verilog `generate` performs deterministic
elaboration; it does not search for a physically feasible design. Unsupported
requirements must fail explicitly. General pinout typing, preference ranking,
instance constraint overrides and conflict diagnostics remain open work.

## Run the checks

The HDL lane builds the native CLI and runs every check with native Yosys:

```sh
make test-verilog-examples YOSYS=yosys VERILOG_PYTHON=python3
```

## Original port-and-net prototypes

Three structural Verilog designs re-express retired RackTwin examples to explore
module composition. Yosys parses and elaborates the actual HDL; the expected
inventory and cables are closed-form formulas of the HDL parameters in `check.py`
(`closed_form`), not a saved expansion.

These three prototypes use a separate inventory checker (`check.py`). Their
experimental JSON inventory is not the engine system-model contract. They do not
add packet simulation, CPU implementation, or a synthesis flow.

| Top module | Source | What is preserved and checked |
| --- | --- | --- |
| [`cpu_node`](cpu_node.v) | formulas in `check.py` | Physical hierarchy, one compute/NIC, eight CPU components, eight memory components, eight configured NUMA domains across two socket IDs, and the internal NIC binding |
| [`gpu_node`](gpu_node.v) | formulas in `check.py` | Physical hierarchy and two named compute placeholders, each with one NIC; no GPU count or NVLink wiring is invented |
| [`minimal_leaf_spine`](minimal_leaf_spine.v) | formulas in `check.py` | Eight computes, two leaves, one spine, all 16 physical cables with exact port endpoints, and bound rack positions/capacities |

### Read the design

Start with `minimal_leaf_spine.v`. The top instantiates a datacenter and hall.
The hall instantiates the same `compute_row` twice. Each row contains a reusable
parameterized compute rack and a leaf rack. The compute rack uses a named
`generate` loop to instantiate its nodes. The hall connects both rows to a spine.

This prototype expresses one particular result and is not a Verilog Clos solver.
Changing a parameter is an ordinary Verilog edit, but the closed-form
expectations in `check.py` are the acceptance contract, so an inventory-changing
edit fails until the formulas are deliberately revised.

`primitives.v` defines passive inventory primitives with standard Verilog port
syntax and attributes. The `blackbox` attribute is recognized by Yosys. CPUs,
memories, switches and cables have no behavioral implementation in this study.

One bit of an `inout wire` is one **attachment point in this modeling convention**.
A 16-bit switch port vector represents 16 physical port positions. It does not
model a 16-bit electrical bus, bandwidth, protocol timing or voltage. Direction
is bidirectional to avoid inventing signal-flow facts about physical connectors.

Each cable is a separate `rt_fiber` instance with distinct `a` and `b` attachment
nets. Its parameters specify stock length in millimeters and strand count; its
attributes name medium and connector type. Plain HDL aliases only carry an
attachment through hierarchy. They do not create a cable. The auditor rejects
multiple cables occupying one device port and bare nets shorting device ports.

The auditor uses `read_verilog -defer; hierarchy -check; write_json`, without `synth`,
`opt`, or `flatten`. Circuit optimization could remove inventory whose signals
have no behavior, so an optimized circuit netlist is not our inventory artifact.

### Identity and physical facts

Actual HDL instance paths and original RackTwin paths are both retained. For
example, a generated node has an HDL path ending in `nodes[0].node` and an explicit
source identity `node0`. The `rt_name_prefix`/`rt_index` attributes declare that
mapping. Duplicate resulting identities fail. CPU socket and domain IDs are
membership metadata on components, not invented containment or physical wires.

The companion `*.constraints.json` files bind physical facts to exact elaborated
rack instances. They include rack capacity and position, plus the authored rack
geometry for the fill-in templates. The minimal fabric also carries its common
optic specification. Missing/duplicate targets and changed values fail the audit.
These are an experimental JSON binding format, not XDC, and do not implement a
placement solver or a general constraint language. The fill-in rack geometry
remains the source's display envelope, not evidence of measured hardware.

Omitted capacity, distance, hostname, device ordinal and GPU-count facts remain
omitted. Verilog `x` and `z` are not used as missing-physical-fact encodings. All
`rt_*` attributes are checked against a bounded vocabulary; unsupported additions
fail instead of silently becoming facts.

The check covers hierarchy, device port counts/heights, NUMA membership and NIC
binding, cable endpoints/medium/connector/length/strand count, rack facts and the
fabric optic. It does not claim lossless equivalence of every native field,
intent policy, derived connector geometry, graph reachability contract, or
construction proof.

### Tools and prototype checks

Python 3.11+, native Yosys on `PATH` and the repository's native build
dependencies are required:

```sh
make test-verilog-examples YOSYS=yosys VERILOG_PYTHON=python3
```

The gate first builds the current native CLI, then runs parity and mutation
controls. It does not silently skip missing tools. On macOS, the native build may
need the Z3/libclang environment described by the repository's build setup.

To retain elaborated JSON, the native oracle, command logs, input hashes, binary
identity and the comparison report, choose a fresh output directory:

```sh
python3 examples/verilog/check.py \
  --yosys yosys \
  --computwin target/debug/computwin \
  --output /tmp/racktwin-verilog-evidence
```

The checker copies the exact HDL inputs into the output directory to retain the exact
source bytes used by native Yosys. Generated artifacts remain
outside the repository. Each design's `inventory.json` retains both hierarchies;
`elaborated.json` is Yosys's unoptimized representation. A final `report.json` is
written only after all three examples match their closed-form expectations. Tool logs retain native warnings;
this is a parity check, not `computwin validate --require-checked`.

The source study used PicoRV32 commit
[`ef203c2`](https://github.com/YosysHQ/picorv32/tree/ef203c2b0a3fb793280f5114941416c425c5b461),
particularly the reusable CPU, composed PicoSoC, board wrapper and separate pin
constraints. No PicoRV32 implementation code is copied into these examples.
