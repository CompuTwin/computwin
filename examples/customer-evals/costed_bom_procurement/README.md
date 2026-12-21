# Native costed BOM and procurement demo

This demo uses `examples/designs/procurement-fabric/design.v` and the adjacent native manifest, hardware specifications and Tcl constraints. `sample_prices.json` retains the illustrative price catalog. No hardware facts or prices are inferred.

Run with an already-built native CLI:

```sh
COMPUTWIN_BIN=/path/to/computwin bash examples/customer-evals/costed_bom_procurement/run_demo.sh
```

Outputs go to a fresh directory under `/tmp`. The script builds the native graph, saves a workspace, generates and verifies manifest-bound procurement artifacts, and asserts that rows without authored part identities remain unpriced.
