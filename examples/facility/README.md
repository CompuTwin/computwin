# Facility examples

This directory retains the shared [local DXF floorplan fixture](floorplans/README.md).
Runnable facility models now live under `examples/designs/` as structural Verilog,
JSON specifications, build manifests and Tcl constraints.

| Native project | Purpose |
| --- | --- |
| [Facility constraints](../designs/facility-constraints/README.md) | Rooms, obstacles, pathways, policies and trunk controls; unknown power remains unknown. |
| [Ideal](../designs/facility-evolution-01_ideal/README.md) | First facility evolution step. |
| [Column introduced](../designs/facility-evolution-02_column_introduced/README.md) | Second evolution step. |
| [Column bypass](../designs/facility-evolution-03_column_bypass/README.md) | Third evolution step. |
| [Weighted trunks](../designs/facility-evolution-04_weighted_trunks/README.md) | Fourth evolution step. |
| [Segment-limited split](../designs/facility-evolution-05_segment_limited_split/README.md) | Fifth evolution step. |

Run from the repository root with the pinned HDL toolchain:

```sh
computwin validate examples/designs/facility-constraints/design.v
computwin validate examples/designs/facility-evolution-01_ideal/design.v
```

Each native project's README records its configured assumptions, expected
validation outcome and remaining unknown physical facts. The removed intent
example directories are not current authoring inputs.
