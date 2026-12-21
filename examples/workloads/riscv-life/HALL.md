# Life across a multi-row RISC-V hall

This runbook extends the [small datacenter demo](README.md) with row-local
leaves and hall-end spines. Every chip remains the source-bound **128-core,
16×8 mesh128** design. These commands describe reproduction; they are not a
claim that full qualification or the browser journey has passed.

| Profile | Compute rows | Compute racks | Leaf racks | Spine racks | Chips | Cores |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Full | 4 | 32 | 8 | 2 | 256 | 32,768 |
| Changed rows | 3 | 24 | 6 | 2 | 192 | 24,576 |
| Developer | 2 | 16 | 2 | 1 | 16 | 2,048 |

There are eight compute racks in every compute row. Leaf racks are additional
racks in those rows; spine racks occupy a separate network row at the hall end.
The full profile has 42 racks total. Each board has one NIC attached directly
to a row leaf. Every leaf connects to every spine. There is no rack switch tier.
See the [hall contract](../../../docs/contracts/riscv-hall.md) for admitted
parameter values, exact ports, ownership and population formulas.

## Prepare and build

Run from the repository root. Install the pinned
[Verilog/Tcl tools](../../../tools/verilog/README.md), and satisfy the firmware
and Python prerequisites in the [existing runbook](README.md#prerequisites).
Use native host binaries; the RISC-V target is interpreted by the workload.
Use fresh output names for every invocation. Preserve each graph's `trust/`
companion when copying models.

```sh
cargo build -p fabric-cli --bin computwin
python3 examples/workloads/riscv-life/build_firmware.py \
  --output /tmp/life-hall-firmware
cargo run -p fabric-cli -- build examples/designs/riscv-hall/design.v \
  -o /tmp/life-hall.graph
cargo run -p fabric-cli -- inspect /tmp/life-hall.graph
```

For a smaller development loop, create an isolated authoring copy with the
six normal parameters changed; do not edit the repository design:

```sh
python3 - <<'PYTHON'
import sys
from pathlib import Path
sys.path.insert(0, 'examples/workloads/riscv-life')
from build_hall_models import copy_inputs
root = Path('/tmp/life-hall-developer-authoring')
root.mkdir(exist_ok=False)
design, inputs = copy_inputs(root, (2, 1, 1, 1, 1, 1))
print(design)
PYTHON
cargo run -p fabric-cli -- build \
  /tmp/life-hall-developer-authoring/examples/designs/riscv-hall/design.v \
  -o /tmp/life-hall-developer.graph
PYTHONPATH=python/computwin_topology/src python3 examples/workloads/riscv-life/cli_capture.py \
  --model /tmp/life-hall-developer.graph/model.sqlite \
  --computwin target/debug/computwin --output /tmp/life-hall-developer-capture.json
python3 examples/workloads/riscv-life/run.py \
  --capture /tmp/life-hall-developer-capture.json --firmware /tmp/life-hall-firmware \
  --width 65 --height 33 --generations 3 --output /tmp/life-hall-developer-result.json
```

The developer run uses all 2,048 cores, uneven toroidal tiles, and the runner's
deterministic `(x*17 + y*31) % 13 < 4` initial grid. It is a smoke test, not a
substitute for full-hall qualification. Its single spine cannot demonstrate
alternate-spine selection.

## Source-hidden full, changed-row and actual-cut qualification

First run the narrow workload checks. The helper below then builds three sealed
models from exclusive copies of all nine authoring inputs. The cut model removes
row 0 / leaf 0's cable to spine 0 in Verilog before rebuilding. The helper removes
only its owned authoring tree and reopens all models with HDL tools disabled.
The original repository remains intact. Captures and execution use those sealed
models, not the removed inputs.

```sh
make test-riscv-life-unit
python3 examples/workloads/riscv-life/build_hall_models.py \
  --cli "$PWD/target/debug/computwin" --output /tmp/life-hall-hidden
python3 examples/workloads/riscv-life/check_hall.py \
  --full-model /tmp/life-hall-hidden/full \
  --changed-model /tmp/life-hall-hidden/changed \
  --cut-model /tmp/life-hall-hidden/cut \
  --source-hidden-proof /tmp/life-hall-hidden/source-hidden-proof.json \
  --firmware /tmp/life-hall-firmware \
  --computwin "$PWD/target/debug/computwin" \
  --output /tmp/life-hall-qualification
```

The builder and qualifier report sampled memory and artifact size without default
resource limits. A caller may supply `--timeout`, `--rss-gib` or
`--artifact-gib` when a specific environment requires a bound. Native Verilog
elaboration and constraint evaluation have their own tool safeguards. Use adequate scratch storage;
full captures can exceed 1 GiB. Do not change pinned tools, modules, profiles,
firmware or models while qualification runs.

The qualifier runs full, changed-row and cut cases serially. Each executes
boundary-crossing gliders and random seed **507**, for three generations on every
core: 513×257 cells for full/cut and 385×257 for changed rows. Independent checks
compare every generation with scalar Life and verify halo coverage, captured
edges, row crossings and leaf → spine → leaf routing. The cut must remove a
baseline-used cable and cause a fresh execution to choose another spine for the
same endpoint pair. This is static recapture and replanning, not live failover.

`/tmp/life-hall-hidden/source-hidden-proof.json` records removed inputs, model
hashes and reopen commands. `/tmp/life-hall-qualification/evidence.json` records
successful qualification, exact identities, commands, bounds and controls;
`incomplete.json` records a failed or interrupted qualification. Each
`{full,changed,cut}/` directory retains its capture, declared cuts, input grids,
logs, `gliders-result.json` and `seed-507-result.json`. A result or screenshot
alone does not establish the complete qualification. The repository gate
`make test-k8s` is separate and must also pass before closing the implementation.

## Inspect the hall and replay recorded communication

```sh
cargo run -p fabric-cli -- view /tmp/life-hall-hidden/full
python3 -m http.server 8765 --bind 127.0.0.1 \
  --directory examples/workloads/riscv-life
```

In the physical viewer, inspect all four compute rows, eight compute racks and
two leaf racks per row, and two spine racks in the hall-end network row. Select
racks and equipment to inspect their actual model identities and containment.
Compare the changed model by opening `view /tmp/life-hall-hidden/changed` after
stopping the previous viewer process.

Open `http://127.0.0.1:8765/view.html` and load
`/tmp/life-hall-qualification/full/gliders-result.json`. Select a generation and
a tile whose recorded halo route crosses rows. Ownership includes core, chip,
board, tray, rack, row and hall; the route display labels leaf/spine identities
and their rows. Follow source leaf → spine → destination leaf. Use Start, Step,
Play replay, Stop and the generation slider. Load the changed-row recording and
confirm selection and generation reset; load the cut recording to compare the
new route. The developer result can be used for a smaller UI smoke check.
Record observed counts, identities, routes and control behavior, plus screenshots
where available; do not report scripted schema checks as browser observations.

Replay displays recorded execution and performs no Life computation. It admits
`computwin.riscv-life-run.v1` and rejects any other recording format with
`unsupported recording format: found <x>, accepted <y>`. The original small
datacenter remains supported by fresh execution.

## Assumptions and defined failures

Rack positions are authored millimeter coordinates: compute rack k in row r is
`(800*k, 0, 3000*r)`, leaf l is `(800*(8+l), 0, 3000*r)`, and spine s is
`(800*s, 0, 3000*ROWS)`. Rack envelopes are 600×1000×2000 mm, 42U; computers use
2U and switches 1U. Cable lengths are configured demo envelopes. These are not
vendor measurements or a manufacturable floor plan. Bandwidth, latency, reach,
power, thermal behavior and cooling remain unknown. Switch forwarding and
stopped-chip PCIe adapters are functional abstractions, not network timing,
coherent memory or a physical PCIe endpoint implementation.

Missing/extra links, incorrect tier or row ownership, unsupported specifications,
invalid port assignments and foreign transit reject discovery or route checking.
Cuts require exact declarations matching the rebuilt capture; an absent common
spine path rejects affected traffic. Corrupt firmware/model identities, incomplete
halo evidence, wrong Life results and escaped negative controls fail qualification.
Budget exhaustion produces incomplete evidence; reducing the population does not
satisfy the full case. Start a fresh invocation after a failure and preserve its
receipt. No efficiency, manufacturing or physical deployment claim follows from
successful functional qualification.
