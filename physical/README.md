# CompuTwin physical engine

The installed `computwin build` elaborates Verilog, evaluates Tcl, selects the installed hardware and writes a sealed `model.sqlite` in the output directory. Repeated definitions share storage. Each placement retains its identity, context and facts. The physical model uses the fixed format identifier `computwin.physical-snapshot.v1`.

Use the CLI built from this checkout and the project's pinned Verilog toolchain.

```sh
cargo build -p fabric-cli --bin computwin
export COMPUTWIN_BIN="$PWD/target/debug/computwin"
"$COMPUTWIN_BIN" build examples/designs/mesh/design.json -o /tmp/mesh.graph
physical/computwin inspect /tmp/mesh.graph 'design/routers[0].router:p[0]'
physical/computwin component /tmp/mesh.graph 'design/routers[0].router'
physical/computwin validate examples/designs/minimal-leaf-spine/design.v
```

The mesh has seven 2 m cables. The eastern terminal on router 0 connects to the western terminal on router 1. `inspect` includes the hardware terminal ID, connector, modes, rates and source. `component` returns the full bound specification, including quantities and units. Repeated placements share a definition. The viewer and Python client use the same snapshot queries after source removal.

The snapshot stores each distinct sequence of relative wire runs once. Each module port or child connection records its sequence, base net and declared pin direction. A lookup follows the run at the requested index through the placement hierarchy. Placement-specific changes use context edges and overrides. Rebuild snapshots produced by earlier experimental layouts from their original design.

`validate SNAPSHOT` resolves each supported `RT_PHYSICAL_PORT` obligation to its placement and pin and checks the installed binding. A missing or mismatched binding returns `violated` and a nonzero exit status. Other authored rules return `unsupported` when the saved validator has no evaluator for them. The compiler enforces fixed port assignments and resolves permitted physical ports, rack units, routes and cable stock in the declared objective order. The saved model carries the installed components, port bindings, physical facts, validation findings and authored obligations. `report` prints the design and electrical check results, including warnings. `selection` prints every candidate, its feasibility or rejection, its objective ranks and the selected parameters. `device-choice SNAPSHOT PLACEMENT` gives the selected specification, rank and authored clause origins at that device. `assessments` reads optical budgets, isolation findings and domain proofs from the saved model. For example, `assessments model.sqlite hop_bounds --definition design` shows the root module’s hop bounds with their domains and evidence. `physical` resolves the rows for one placement, including placement-specific designators and rack units.

```sh
"$COMPUTWIN_BIN" build examples/designs/site-to-die/design.v -o /tmp/site.graph
physical/computwin report /tmp/site.graph
physical/computwin physical /tmp/site.graph 'design/SITE/hall/row/racks[0]/rack/nodes[0]/node' --collection reference_designators
"$COMPUTWIN_BIN" trace /tmp/site.graph --verbose \
  --from 'SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die/tx' \
  --to 'SITE/hall/row/racks[1]/rack/nodes[0]/node/board/pkg/die/rx'
```

`trace` follows the saved hardware bindings, manufactured cable lanes, panel maps and internal conductors. Use `--verbose` to see each forwarding step and the physical conductor between terminals. Unknown lengths retain their authored reason. `simulate --fail-vertex` disables the named placement in the same topology and reports lost terminals, devices that retain a supply or network attachment, and devices that lose their last one. `route check --design SNAPSHOT` reconciles routed copper against the selected board's placed reference designators using the shared routing harness.

## Regression tests

The generated-design tests use the Z3 version pinned in `deploy/diag/requirements.txt`.

```sh
python3 -B -m unittest discover -s physical/tests
```

The suite checks the original ten-hop composite-switch trace, a disconnected internal link, the loss of four single-homed servers, and the distinction between losing one feed and losing all power. A deleted uplink binding must fail public validation while the ten saved-fact comparisons still agree. The suite runs the original site-to-die and Fursoy case commands and checks their existing exit codes and diagnostics. It also checks the ranked rack design, lane maps, fabrication facts, physical answers and inventory queries. The fixed-project checks trace device links through panels and compare the inventory and switch degrees with the original expectations. The ranked installation checks verify selected hardware and rejected alternatives against the original choice oracles, then reopen the saved model with the source removed. Negative controls operate on temporary copies.

The full HDL gate runs `python3 -B physical/tests/corpus.py --compare` for authored examples and `python3 -B physical/tests/corpus.py --fixtures --compare` for manifests under `tests/fixtures/verilog`. Authored-design rejections are specified in `examples/designs/validation-outcomes.json`. Fixture expectations come from the reference build. Both comparisons require matching rejection diagnostics, including reported NIC paths, agreement between source validation and build, and no published model on rejection. Both runs compare successful saved models and public validation results. Each JSON output line records one design, and a discrepancy fails the gate. The main lane runs the fixture corpus serially after workspace tests because it includes hyperscale-2gw. The gate builds the reference revision pinned in `deploy/diag/physical-reference.rev`. For local comparisons, set `COMPUTWIN_REFERENCE_BIN` to that revision’s executable. `COMPUTWIN_BIN` supplies the frontend for the physical engine.

The same gate runs `python3 -B physical/tests/generated_designs.py --matrix --jobs 4 --compare` for the 81-case matrix. Omitting `--matrix` runs all 3,454 parameter combinations. Both runs compare saved facts, public reports and rejection diagnostics with the native CLI. They also check physical port pairs, cables, tiers and degrees against the original six topology generators. Invalid combinations must trigger their library guard and leave no snapshot.

### Datacenter scaling

Run `python3 -B physical/tests/datacenter_scale.py --repeats 3` on one cluster node with the release CLI in `COMPUTWIN_BIN`. Each trial measures the original minimal leaf-spine and full hyperscale-2gw projects. Source validation includes compilation and engineering checks. Saved validation reopens the snapshot and checks supported obligations against the current bindings. The report includes wall time and peak process RSS for each operation. A separate instrumented build counts placed cells, cells in shared definitions, and actual fact computations by type. Use `--baseline PATH` with the prior three-trial JSONL report from the same node class and release profile to reject an increase in any median 2 GW minus tiny gap. On a development machine, `--design tiny` exercises the same procedure locally.

## Reviewed inventory

Both CLIs use the import kit's renderer, record format and review transaction. Provider filters come from the caller. Preview a provider or a saved observation, then apply its preview digest.

```sh
physical/computwin import --from-inventory examples/import-kit/hosts.json --design /tmp/hosts
physical/computwin import --from-inventory examples/import-kit/hosts.json --design /tmp/hosts --apply DIGEST --select all
"$COMPUTWIN_BIN" build /tmp/hosts/design.v -o /tmp/hosts.graph
physical/computwin select-pair /tmp/hosts.graph --min-bps 100000000000
```

The query returns the evidence for each endpoint and cable. An eligible pair needs a direct connection, supported rates at both ends and on the cable, and matching negotiated endpoint speeds. Reported cables awaiting specification facts stay unresolved. Use `--disable PLACEMENT` with `select-pair` or `check-peer` to simulate a failed link on the saved model.
