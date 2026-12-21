# Structural fat tree with missing hardware rate facts

This complete native fixture preserves the separately authored
structural reference:
16 computers, 20 switches, 28 racks, 16 unused passive panels and 48 direct
duplex fiber cables. It uses the reusable rotating-tier port mapper.

The source declares 100 Gb/s computer NICs but supplies no supported rate for
switches or cables. The engine fails with `authoring_error` and a missing
compatible physical protocol mode diagnostic. It produces no system model and
does not claim infeasibility. This is an expected failure fixture, not a positive
release example. Actual supported rates must be supplied by correcting hardware
specifications with authored configuration or exact-product evidence.

```sh
cargo run -p fabric-cli -- validate tests/fixtures/verilog/fat-tree-source-incomplete/design.v --format json
cargo test -p fabric-engine --test integration_6 verilog_fat_tree_source::
cargo test -p fabric-cli --test integration_5 verilog_fat_tree_source::
```

The first command intentionally fails. The tests retain that failure, then use a
private, explicitly configured 100G control to compare all remaining original
inventory, endpoint pairs, lengths, hierarchy and rack placement. That control
is test data, not a claim about the source hardware or a substitute vendor spec.
It also exercises actual build and source-free persisted validation.

There are no installed optics. Electrical lane counts, vendor identities, chip
inventory and connector XYZ remain unknown. Direct cable lengths are 2 m, 5 m
and 10 m. Tcl preserves authored rack spacing and explicit top-down elevation
slots as bottom-based RackU positions. Unused panels retain their authored two-
or four-position faces and straight-through continuity; legacy materialization
omitted unattached face lists. No cables or installed adapters are added.

The independent engine oracle passes for both the expected failure and the
configured control. Actual CLI qualification is in progress.
Final public
qualification remains pending.
