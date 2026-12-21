# CLOS structure with missing hardware rates

This is the native translation of the separately authored
original structure.
Its known400G computer NICs connect to switches/cables with no authored rate facts.
Native authoring must reject the missing compatible physical mode rather than
borrow the intent's rate or invent installed optics.

```sh
cargo run -p fabric-cli -- validate tests/fixtures/verilog/clos-source-incomplete/design.v --format json
```

This command is expected to fail with `no compatible physical protocol mode`.
The dedicated `verilog_clos_source` engine regression supplies 400G only in an
explicit temporary control, which must then reject the original nested Hall
roles. The four scopes named `PLANE_0` through `PLANE_3` are explicitly authored
as Hall, beneath another Hall; their names do not override that fact.

A second private control changes exactly those four kinds to Plane and compares
all remaining original facts: physical Ethernet endpoints, 8m/20m lengths,
32-face spare panel capacity, zero installed optics, and 8192 logical GPU-to-tray
incidences. The hierarchy oracle records those four corrected kind fields as
explicit deltas while preserving every identity and parent. This test control
is not a positive qualification of the unchanged structure and is not hardware
evidence. Original fixture/specification bytes must remain unchanged.

Computer/tray U comes from the explicit elevation. Unspecified panel and Ethernet
switch U, panel row layout, endpoint geometry and vendor identity remain unknown.
Logical NVLink retains0.3m intent with unknown mechanics/rate/electrical width;
source synthetic physical NVLink cables are not materialized.
