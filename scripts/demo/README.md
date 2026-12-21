# Local Demo Scripts

These scripts are generic public demos. They use the CLI for build, import,
analysis, simulation, and local viewing. The viewer is only used as a read-only
explorer launched through `computwin view`.

For the packaged CLI, start with the [user quickstart](../../docs/quickstart.md).
It uses the native minimal leaf/spine project and normal `validate`, `build`,
and `inspect` commands. The scripts below are contributor demos that use Cargo;
`tests/onboarding/test_verilog_demos.py` checks how they route their work.

## Prep

```bash
scripts/demo/prep.sh
```

Install the [pinned HDL tools](../../tools/verilog/README.md) first. This builds
the CLI and runs a native validation smoke test. Viewing requires the Godot app
or a configured development runtime, as described in
[desktop setup](../../apps/desktop/README.md).

## Build An Example

```bash
scripts/demo/build-example.sh
```

Defaults:

```bash
INPUT=examples/designs/minimal-leaf-spine/design.v
OUTDIR=/tmp/computwin-demo
GRAPH_PATH=/tmp/computwin-demo/example.graph
```

The script writes:

- `/tmp/computwin-demo/example.graph`
- `/tmp/computwin-demo/example.graph/system-model.json`
- `/tmp/computwin-demo/example.graph/trust/system-model.json`
- `/tmp/computwin-demo/example.graph/elaboration-evidence.json`

The demo leaves output publication to the CLI; it does not delete a previous
result before validation. Its default example reports unassessed cable reach
because endpoint geometry is absent. An authored stock length is not evidence
of geometric reach.

## CSV Import

```bash
scripts/demo/csv-import/cli-flow.sh
```

Imports a sample cut sheet with the local CLI, emits intermediate artifacts,
runs reachability and cable-failure analysis, and prints a `computwin view`
command for `/tmp/computwin-demo/csv-import/imported.materialized.yaml`.

## Read-Only Viewer

```bash
scripts/demo/viewer-readonly.sh
```

By default this runs `computwin view` for
`examples/designs/minimal-leaf-spine/design.v`. The engine starts a loopback API
on port 3001 and opens the native Godot desktop app. The API does not serve an
HTML frontend; closing the app stops its owned backend.

Override the input or port:

```bash
INPUT=examples/designs/rack-to-chip/design.v \
PORT=3002 \
  scripts/demo/viewer-readonly.sh
```
