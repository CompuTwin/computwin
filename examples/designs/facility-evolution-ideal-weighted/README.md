# Diagnostic ideal weighted hall

Native Verilog/Tcl counterpart of the diagnostic `02-ideal-weighted` case: 32
computers, four leaf switches, one spine, twelve patch panels and thirteen racks.
Compute-to-leaf panel trunks and spine uplinks use the source's 6 m stock; patch
cables use 1 m stock. The two straight corridors retain their mass and fill
limits. There is no column, bypass, or assigned cable route.

`source-notes.json` preserves the original source and validator checks verbatim,
with Git blob identities. The JSON specifications contain configured source
values, not independently verified vendor hardware claims. Connector locations,
power consumption and other absent hardware facts remain unknown.

The source's `trunk.*` cable override selects the only compatible cable class,
without supplying a mass override. Native class inference preserves the effective
class, 0.38 kg/m mass, and `cable_class` weight source. The original selector and
its provenance are retained in the notes; the native context does not represent
that selector. The source's descriptive power domain is also retained only in the
notes because this port has no native representation for it.

The source uplink extends outside the room bounds; that diagnostic is retained.

Run `cargo test --locked -p fabric-engine --test integration_7 verilog_facility_ideal_weighted::`
with native Yosys configured. The test also restores a persisted native design
after removing its temporary source files.
