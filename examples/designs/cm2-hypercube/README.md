# CM-2-style hypercube corpus sketch

The [CM-2 subcube](../cm-2-subcube/README.md) associates 16 bit-serial
data processors with each routing chip. Use it for a small program that
decodes processor addresses or counts the bits changed along a witness.
This larger configured graph keeps one endpoint per router.

This is a structural translation of the repository's configured CM-2-style
example, not a historical hardware specification. Its default twelve dimensions
produce 4,096 routers, 4,096 single-NIC endpoints, 24,576 hypercube cables and
4,096 endpoint cables.

```sh
computwin build examples/designs/cm2-hypercube/design.v -o /tmp/cm2-hypercube.graph
```

`design.v` instantiates ordinary device wrappers and `rt_hypercube_links`.
The project selects its own `rt_fiber` wrapper and 1G optical specifications;
it does not import the shared 100G devices library. The neighboring
`specifications.json` defines every physical terminal and supported mode.
Change `DIMENSIONS` through a manifest parameter override for a smaller model.
The focused integration test uses three dimensions and checks actual graph
cable identities as well as materialized physical inventory.

<a id="authored-corpus-sketch-facts"></a>
## Authored corpus sketch facts

These executable facts come from `examples/showcase/cm-2/cm2.intent.yaml`:

- Twelve hypercube dimensions and one single-NIC endpoint per topology node.
- Fourteen ports per router, with a declared `processor` network role.
- One rack unit per router and two rack units per endpoint.
- A configured 1 Gb/s optical link profile with duplex LC fiber terminations.
- Two-metre topology links and one-metre direct endpoint patch cables.

The final `DIMENSIONS` router ports are the hypercube bank, matching the source
allocator's endpoint-ports-first layout. At twelve dimensions they are ports
2–13; the local endpoint uses port 0, leaving port 1 unused. The example uses
`Optical` as the physical mode and leaves lane count unknown. It does not infer
Ethernet or historical electrical signaling from the configured SFP label.

The source comments describe sixteen single-bit processors per node, RAM per
processor and an optional FPU. Those comments do not define a structured chip
inventory or its wiring, so this model leaves processor and memory internals
unspecified. GPU count is unknown. It does not divide or multiply capacities
to manufacture missing hardware facts.

The source's rack population, physical placement coordinates, row/hall layout,
SFP form-factor inventory and rack elevation are not reproduced here. The
current modeled facts establish port connectivity, configured rate, cable
identity and length; they do not establish full hardware/placement parity or
historical accuracy. The explicit role remains `processor` and GraphIR keeps
these ports generic rather than labeling the routers as leaf switches.

## Measured resource budgets

`design.json` authors `elaboration_seconds` because the default leaves less than
the required 4x headroom on the canonical gate host (galatheus/epyc (linux x86-64, 96-CPU pod), 2026-10-18). The project
has no Tcl constraints, and the default 300 s resolution budget already gives at
least 4x the release need, 2x the debug need and 4x `elaboration_seconds`.

| Budget | Default | Measured need | Authored |
| --- | --- | --- | --- |
| `elaboration_seconds` | 300 | Yosys elaborate pass 16.8-17.5 s | 300 |

Resolution needed 24.6 s in release and 74.0 s in debug against the 300 s default.
A smaller budget still rejects as a resource limit.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `devices.v`
- Library roots: `libraries/topologies/`
- Specifications: `examples/designs/cm2-hypercube/specifications.json`
- Constraints: none
- Expected outcome: `computwin validate examples/designs/cm2-hypercube/design.json` passes.
