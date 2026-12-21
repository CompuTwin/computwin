# Native engine pipeline

1. Load `design.json` and its explicitly declared sources, libraries,
   specifications and constraint scripts.
2. Admit and elaborate the structural Verilog using the pinned toolchain.
3. Bind component facts and physical interfaces, then evaluate Tcl requirements.
4. Lower and validate the native system model and its graph representation.
5. Persist the graph, complete model and integrity evidence for consumers.

`validate` reports checks. `build` writes the graph directory. `inspect` exposes
the complete model as JSON, while `analyze`, `simulate` and `trace` operate on
connectivity. `view` launches the Godot desktop app over a local backend.

Source requirements, selected resolutions and verification evidence are
separate. A model may be internally consistent while physical facts remain
unknown. Successful validation does not establish vendor conformance or
checked source-to-graph construction authority.

Workspace reconciliation compares external cables, so a cable-equal plan does
not imply equal chip populations, internal links or all model facts. See the
[saved model](system-model.md) and [observation workflow](../samples/cutsheets.md).
