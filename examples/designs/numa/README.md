# Configured NUMA machine

This native Verilog project represents an authored two-socket EPYC 9654
configuration with NPS4 and L3-as-NUMA disabled. Its eight domains are a
configuration inference, not an operating-system observation. CPU and memory
components are logical groups, not enumerated cores or DIMMs.

`design.v` instantiates one computer, `host`. The ordinary reusable module in
`components.v` instantiates `hardware/cpu_a` through `cpu_h`, `hardware/memory_a`
through `memory_h`, and `hardware/nic`. `specifications.json` declares these
logical kinds and the configured membership. The NIC's `fabric` attachment is
exported as `host/nic0` with the original expansion's `up` topology hint;
its protocol, rate and connector are unspecified. There
are no authored internal links or external cables.

| Domains | Configured socket |
| --- | --- |
| `domain_a`, `domain_b`, `domain_c`, `domain_d` | `socket_a` |
| `domain_e`, `domain_f`, `domain_g`, `domain_h` | `socket_b` |

Each domain owns the CPU and memory group with the same letter. Configured socket
labels have no physical socket reference. Capacity, OS identifiers, distances,
device affinity, physical OEM wiring, device height and placement remain unknown.
The source model's synthetic display rack/tray envelope is intentionally absent.
The logical owner changes from the old dotted display hierarchy to `host`; group
identities carry the explicit `hardware/` composition prefix.

[The interleaved variant](../numa-interleaved/README.md) reuses these modules and
specifications, selecting its separately authored membership specification.
Neither project reads YAML or infers additional hardware facts.

## Qualification

The native engine compiles this project and round-trips its producer-owned native
output. Independent exact inventory, membership, unknown-fact and rejection
oracles run with the installed authoring toolchain:

```sh
cargo test -p fabric-engine --test integration_7 verilog_numa_examples::
cargo test -p fabric-engine --test integration_7 verilog_machine_envelope_sources::
```

The second target compares the complete expanded original (all three
byte-identical aliases, and the interleaved variant) with this model, field by
field, after removing only the display envelope the original disclaims.

The design declares no switch, panel or cable, so no network check applies; standalone
validation does not require an external fabric connection. Unknown height remains
unknown through persistence and client capture. Viewer output retains the host
as unplaced inventory without manufacturing a chassis or coordinates.

```sh
computwin validate examples/designs/numa/design.v
computwin build examples/designs/numa/design.v -o /tmp/numa.graph
computwin inspect /tmp/numa.graph
```

These commands produce diagnostic evidence, not checked source-refinement
authority.

## Source-envelope entrypoint

`source-envelope.json` is a second entrypoint in this project. It places the
same configured machine in the original's authored display envelope: the
`Lab` datacenter, a 4U rack at the origin and 1U tray and device slots
(`source-envelope.v`, `source-envelope.tcl` and
`source-envelope.specifications.json`). The original disclaims that
envelope as display geometry, so it is carried as configured source facts,
never as OEM or hardware facts. The default `design.v` entrypoint above is
unchanged and keeps height and placement unknown.

```sh
computwin validate examples/designs/numa/source-envelope.json
cargo test --locked -p fabric-engine --test integration_7 verilog_machine_envelope_sources::
```

The second command compares the complete expanded original with this entrypoint,
including the envelope.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `components.v`
- Library roots: none
- Specifications: `examples/designs/numa/specifications.json`
- Constraints: none
- Expected outcome: `computwin validate examples/designs/numa/design.json` passes.
