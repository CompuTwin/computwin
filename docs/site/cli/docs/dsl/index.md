# Project files and formats

A native project consists of a Verilog top module (which may contain site,
hall, rack, board, package, and RTL blackbox die modules) and an adjacent
`design.json` manifest. The manifest explicitly selects dependencies; there is
no implicit global hardware library.

| File | Format / Role |
| --- | --- |
| `design.v` | Structural composition, module instances, parameters, and wiring (including RTL blackbox die modules such as `rtl/st_core.v` in `site-to-die`). |
| `design.json` | `computwin.design.v1`: top module, source files, library roots, specifications, and constraints. |
| JSON specifications | `computwin.specifications.v1`: hardware kinds, interfaces, terminals, modes, dimensions, custom `connectors`, and source provenance. |
| `constraints.tcl` | Restricted Tcl requirements on named cells, pins, domains, power budgets, and isolation contracts. |
| Built graph directory | Persisted native system model `model.sqlite` (`computwin.model.v1`) and integrity seal `trust/model.sqlite.json` (`computwin.model-integrity.v1`). |
| `workspace.json` | Workspace metadata for desired state, observations, and history. |
| JSON field map | Explicit mapping from CSV headers to canonical observation fields. |
| JSON or CSV parts list | Explicit part identities and prices for BOM review. |

Paths inside `design.json` are relative to the manifest. Starter projects such
as `minimal-leaf-spine` and `rack-to-chip` reference
`specifications/illustrative.json`, while `examples/designs/site-to-die` pairs
`design.json` (`computwin.design.v1`) with local `computwin.specifications.v1`
files and an RTL core module; specifications need not be copied into each
project. Keep manifest format identifiers exactly as authored in the repository
rather than substituting an example version string.

Follow the [walkthrough](walkthrough.md), then read
[composition](verilog.md), [constraints](constraints.md) and the
[saved model](system-model.md).
