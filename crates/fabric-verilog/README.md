# fabric-verilog

Structural Verilog authoring frontend: project manifest admission
(`project.rs`), elaboration by the native structural front end (`native.rs`, the default),
with the pinned Yosys toolchain as the reference oracle and the whole-design fallback for a
module outside the native subset or when `COMPUTWIN_FRONTEND=yosys` forces it
(`elaborate.rs`), typed component specifications and pinouts
(`specification.rs`), and the restricted Tcl constraint evaluator
(`constraints.rs`, `tcl_tool.rs`). The language conventions are in
[verilog-design-conventions.md](../../docs/contracts/verilog-design-conventions.md);
install the toolchain from [tools/verilog](../../tools/verilog/README.md).

Yosys is the independent oracle where it can elaborate. For the 2GW hyperscale fixture
(`tests/fixtures/verilog/hyperscale-2gw`) that is REDUCED builds only: the native reader elaborates the
full size, Yosys does not within its budgets (see the fixture README, "Which front end reads it").

See the [repository layout](../../AGENTS.md#layout) for owners.
