# Saved system model

For a hands-on use of a saved model, [give your coding agent a target](../learning/coding-agent.md#use-your-own-target).

A native build writes `model.sqlite` (`computwin.model.v1`) inside its output
directory with an integrity companion at `trust/model.sqlite.json`
(`computwin.model-integrity.v1`). Keep the output directory together for graph
analysis and target queries. Integrity binds the captured bytes; checked source
authority requires separate verification.

`inspect` prints the same normalized model summary from a source project,
its built directory, or its SQLite file. A saved model opens without
recompiling HDL. The retired archive writer used `system-model.json` and
`trust/system-model.json`. Inspection still supports that retired publication format.
Use `computwin target` (`target describe`, `target brief`, `target guide`,
`target query`, and `target session`), `ports`, and `trace` on the sealed
`model.sqlite` for detailed placement, interface, reachability, and connection
records. Internal chip and board connections are distinct from external physical
cables. Unspecified capacities or dimensions stay unknown.

The Godot viewer accepts a native project, a built graph directory, or an
explicit saved model with its integrity companion. A graph directory requires
model/graph consistency; opening a saved model does not reread its original
source paths.

`design` saves the complete desired model in a workspace with `workspace.json`
metadata. History tracks full desired revisions. `gather` stores observations
separately; `plan` and `delta` compare their external cable projections.
`artifacts` exports review schedules and BOMs from the saved state. JSON or CSV
parts lists can supply prices; missing prices remain unpriced.

See the [CLI guide](https://github.com/CompuTwin/computwin/blob/main/docs/agent-cli-guide.md)
for workspace lifecycle and export limitations.
