# Expected-invalid enterprise air structural source

This complete authored counterpart preserves the original 20 computers, 6 switches,
27 racks, 29 panels and 156 physical cable instances. It deliberately retains the
source contradiction: leaf panels declare LC duplex adapters, yet 16 uplink cables
per leaf rack demand MPO12 faces. Native physical admission must reject it.

Correcting the source requires an explicit compatible panel/adapter inventory
and continuity model. No particular replacement part or adapter is inferred.
The source's global compute-to-leaf routing is preserved despite row-local prose.
Exact cable part references omitted by legacy expansion are retained as authored
opaque IDs. Vendor models, prices, lane mappings and geometry remain unknown.

The independent negative regression is in
`crates/fabric-engine/tests/verilog_edge_enterprise_structures.rs`; this fixture
is not a positive public example or a deployable design.
