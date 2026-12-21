# Structural Verilog composition

CompuTwin uses Verilog modules to compose hardware and connections. Module
instances provide hierarchy; parameters and generate blocks provide bounded
repetition. Nets and explicit connection modules describe the modeled links.
This is structural system modeling, not behavioral logic simulation.

Device wrappers live in `libraries/devices`; reusable topology modules live in
`libraries/topologies`. A wrapper's `rt_spec` attribute binds it to a component
specification selected by the project's manifest. A specification supplies
hardware facts and interface bindings; a module name does not imply them.

For a small example, read `examples/designs/minimal-leaf-spine/design.v`.
For hierarchical composition, read `examples/designs/rack-to-chip/design.v`,
`libraries/topologies/rack.v` and `libraries/devices/rack_components.v`.
The latter keeps internal PCIe and memory connections distinct from removable
external fiber cables.

Keep unknown capacities and mechanical properties unknown. For real hardware,
record primary vendor documentation, revision, URL and retrieval date in the
specification evidence. An illustrative model is not a vendor reference design.

See the [repository language conventions](https://github.com/CompuTwin/computwin/blob/main/docs/contracts/verilog-design-conventions.md)
for the admitted syntax and interface rules, and [Tcl constraints](constraints.md)
for requirements on the composed design.
