# Dragonfly structure fabric

This native project preserves the pinned Dragonfly structure original: four
physical Rows containing 128 computers and sixteen configured 32-port switches.
The [intent variant](../dragonfly-source/README.md) instead records logical
DragonflyGroup scopes with no physical Row ownership. Each variant is compared
against its own original; one is not used as evidence for the other.

Both share the same Verilog wiring and device catalog. The project’s `scope.json`
selects the structure original’s explicit Row facts; rack ownership follows that
typed ancestry. No vendor SKU, chip inventory or electrical lane map is invented.
Connector geometry remains unknown, so cable reach remains unassessed.

From the repository root with the pinned authoring toolchain:

```sh
computwin validate examples/designs/dragonfly-source-structure/design.v
computwin build examples/designs/dragonfly-source-structure/design.v -o /tmp/dragonfly-source-structure.graph
computwin inspect /tmp/dragonfly-source-structure.graph
```

Exact source, persistence and CLI checks pass with independent review under
RT186.
The final public gate remains pending.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/dragonfly-source.json`, `examples/designs/dragonfly-source-structure/scope.json`
- Constraints: `../dragonfly-source/constraints.tcl`
- Expected outcome: `computwin validate examples/designs/dragonfly-source-structure/design.json` passes.
