# Interleaved configured NUMA membership

This authored sensitivity variant alternates the eight domain labels between
the two configured sockets. It reuses the [NUMA project's](../numa/README.md)
ordinary `../numa/components.v` module and `../numa/specifications.json` through its explicit
`design.json` manifest. The 17 logical components, unknown facts and single
unconnected NIC attachment remain the same.

| Domains | Configured socket |
| --- | --- |
| `domain_a`, `domain_c`, `domain_e`, `domain_g` | `socket_a` |
| `domain_b`, `domain_d`, `domain_f`, `domain_h` | `socket_b` |

`design.v` selects `configured.numa.interleaved.v1` for `host`. It does not claim
that this alternate labeling was observed on an operating system, nor establish
NUMA distances, memory capacity, physical socket inventory or process affinity.

The native engine and persisted native output are covered by:

```sh
cargo test -p fabric-engine --test integration_7 verilog_numa_examples::
```

The manifest explicitly selects standalone machine validation. Native output and
client capture preserve unknown height and the unconnected attachment, as in the
standard project. No physical geometry or wiring is added to satisfy fabric checks.

```sh
computwin validate examples/designs/numa-interleaved/design.v
computwin build examples/designs/numa-interleaved/design.v -o /tmp/numa-interleaved.graph
computwin inspect /tmp/numa-interleaved.graph
```

Native authority remains diagnostic; final-candidate public qualification is a
separate gate.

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
computwin validate examples/designs/numa-interleaved/source-envelope.json
cargo test --locked -p fabric-engine --test integration_7 verilog_machine_envelope_sources::
```

The second command compares the complete expanded original with this entrypoint,
including the envelope.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../numa/components.v`
- Library roots: none
- Specifications: `examples/designs/numa/specifications.json`
- Constraints: none
- Expected outcome: `computwin validate examples/designs/numa-interleaved/design.json` passes.
