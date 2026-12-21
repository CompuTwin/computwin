# Life on a custom RISC-V datacenter

This demo runs compiled RV32I Life firmware on every selected core. The default
model has 16 chips and 2,048 cores across two racks, four trays and eight boards.
Each chip is the source-bound 16×8 mesh128 variant. The host transports halos
between stopped-chip runs; a separate scalar oracle checks every cell after
every generation. This is functional simulation, not measured hardware timing.

For the multi-row configuration with eight compute racks per row, row-local leaf
racks and hall-end spine racks, use the [hall runbook](HALL.md). It retains the
same 128-core chip and extends to 32,768 cores.

## Prerequisites

Use the repository's pinned Verilog/Tcl tools for design builds. Firmware builds
require native LLVM clang with RISC-V support, llvm-objcopy, and ld.lld (the
Rust-distributed rust-lld also works). Set COMPUTWIN_RISCV_CLANG,
COMPUTWIN_RISCV_OBJCOPY and COMPUTWIN_RISCV_LD when automatic discovery is unsuitable.
Python 3 is required for the CLI/SDK workflow. Outputs below live under /tmp.
Run commands from the repository root.

```sh
cargo build -p fabric-cli --bin computwin
computwin build examples/designs/riscv-datacenter/design.v \
  -o /tmp/life-datacenter.graph
target/debug/computwin target brief /tmp/life-datacenter.graph --json
python3 examples/workloads/riscv-life/build_firmware.py \
  --output /tmp/life-firmware
PYTHONPATH=python/computwin_topology/src python3 examples/workloads/riscv-life/cli_capture.py \
  --model /tmp/life-datacenter.graph \
  --computwin target/debug/computwin --output /tmp/life-capture.json
python3 examples/workloads/riscv-life/run.py \
  --capture /tmp/life-capture.json --firmware /tmp/life-firmware \
  --generations 3 --output /tmp/life-result.json
```

Use fresh output paths for reruns. Passing the build directory selects the
published system model and its matching trust sidecar. Keep the pair when
copying a sealed model. Capture uses a CLI-backed
Python session to export device, component and relation records to temporary
files, validates their receipts and removes its scratch directory on success or
failure. Bulk records stay in files; the capture command prints only counts and
snapshot identity.
The workload checks each digest-only reference against its export receipt
and uses the sealed model's term address for hierarchy evidence.
The workload consumes the capture, never reparses design sources or sealed
model internals. Captured source identity is provenance, not authentication of
an arbitrary JSON file supplied by a user.

The firmware build manifest records this demo's RV32I/ILP32 flags, toolchain,
workload ABI and per-core memory layout. Those are the functional Life runtime's
contract, not a claim that every modeled target provides the same execution or
messaging interfaces. The host supplies halo transport between stopped-chip runs.
Firmware manifests use `computwin.riscv-life-firmware.v1` with workload
ABI `computwin.riscv-life-tile.v1`. Loading accepts exactly those two identifiers
and rejects any other with `found <x>, accepted <y>`.

Without explicit dimensions, the runner derives a rectangular software
placement from discovered cores and assigns a 3×3 tile to each core. Its initial
cell rule is `(x*17 + y*31) % 13 < 4`, so runs are deterministic. Supply both
`--width` and `--height` for uneven partitions, or `--grid /tmp/grid.json` for a
rectangular JSON array of zeroes and ones. Every core receives a nonempty tile
of at most 8×8 cells. The global boundary policy is toroidal, including all
corner neighbors. This software arrangement is independent of rack geometry.

## Inspect and replay

```sh
computwin view /tmp/life-datacenter.graph
python3 -m http.server 8765 --bind 127.0.0.1 \
  --directory examples/workloads/riscv-life
```

Open `http://127.0.0.1:8765/view.html` and select `/tmp/life-result.json`.
Start returns to the input grid; Step, Play replay and Stop navigate recorded
generations. Select a tile on the grid or a core in the selector to inspect its
exact model identities, placement and recorded transport paths. The replay
viewer performs no Life computation and launches no new firmware. Use the
runner for fresh execution; Ctrl-C stops an in-progress run without publishing
a completed result. The physical viewer shows the separate modeled hierarchy.

Geometry and PCIe adapters are authored assumptions. The core-zero ingress is
a discovery/transport anchor for the stopped-chip host bank-selection mux,
not a physical CPU host port. Unknown bandwidth, timing and power stay unknown.

## Change topology

The following builds both profiles from a fresh, owned temporary authoring tree,
then removes only that tree. Run after the prerequisites/build commands above,
with the pinned authoring tools on PATH. `/tmp/life-qualified-demo` must not
already exist; choose a new name for a repeat and update the later arguments.
The repository design stays unchanged.

The small-design qualification uses Node to read the sealed models through the
CompuTwin CLI. The [hall runbook](HALL.md) covers the full, changed and cut
workflow using the Python SDK. Use the same optimized CLI for building and
capturing both small designs. The qualifier allows 1,800 seconds per subprocess.

```sh
cargo build --locked --release -p fabric-cli --bin computwin
npm ci
npm run build:core
python3 - <<'PYTHON'
import hashlib, json, shutil, subprocess, sys
from pathlib import Path

repo = Path.cwd()
sys.path.insert(0, str(repo / 'examples/workloads/riscv-life'))
from check import sealed_model_paths

out = Path('/tmp/life-qualified-demo')
out.mkdir(exist_ok=False)
authoring = out / 'authoring'
authoring.mkdir()
files = [f'examples/designs/riscv-datacenter/{name}' for name in
         ('design.v', 'design.json', 'specifications.json', 'constraints.tcl')]
files += ['libraries/devices/riscv_datacenter.v',
          'libraries/topologies/riscv_mesh.v']
for name in files:
    target = authoring / name
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(repo / name, target)
project = authoring / 'examples/designs/riscv-datacenter'
models = []
for label, count in [('full', 2), ('changed', 1)]:
    manifest = json.loads((project / 'design.json').read_text())
    manifest['parameters'] = {key: count for key in ('RACKS', 'TRAYS', 'BOARDS', 'CHIPS')}
    (project / 'design.json').write_text(json.dumps(manifest))
    graph = out / (label + '.graph')
    with (out / (label + '-build.log')).open('w') as log:
        subprocess.run([str(repo / 'target/release/computwin'), 'build',
                        str(project / 'design.v'), '-o', str(graph)],
                       stdout=log, stderr=subprocess.STDOUT, check=True)
    model, _ = sealed_model_paths(graph)
    models.append({'path': str(model),
                   'sha256': 'sha256:' + hashlib.sha256(model.read_bytes()).hexdigest()})
# This fresh directory contains only the six files copied above.
assert sorted(str(p.relative_to(authoring)) for p in authoring.rglob('*') if p.is_file()) == sorted(files)
shutil.rmtree(authoring)
proof = {'format': 'computwin.riscv-hall-source-hidden.v1',
         'owned_authoring_root': str(authoring), 'root_absent': not authoring.exists(),
         'input_paths_absent': {str(authoring / name): not (authoring / name).exists() for name in files},
         'models': models}
(out / 'source-hidden-proof.json').write_text(json.dumps(proof, indent=2) + '\n')
PYTHON
python3 examples/workloads/riscv-life/build_firmware.py \
  --output /tmp/life-qualified-demo/firmware
proof=/tmp/life-qualified-demo/source-hidden-proof.json
model_path() {
  python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["models"][int(sys.argv[2])]["path"])' "$proof" "$1"
}
make qualify-riscv-life RISCV_LIFE_QUALIFY_ARGS="\
  --computwin target/release/computwin \
  --full-model $(model_path 0) --changed-model $(model_path 1) \
  --source-hidden-proof $proof \
  --firmware /tmp/life-qualified-demo/firmware \
  --output /tmp/life-qualified-demo/qualification"
```

Qualification uses CLI target session paging with model-only roots and disables the HDL
launchers for consumers. It stages a separate runtime containing Python and
pinned profiles, with no design/library sources. It runs boundary-crossing
gliders and deterministic random seed **507** on a 193×97 torus for four
generations using all 2,048 cores, then a 17×9 torus for three generations using
all 128 cores of the rebuilt single-chip profile. Uneven tiles, deterministic
replay and seven deliberate fault controls are checked. No workload identities
or replacement placement maps are edited.

`qualification/evidence.json` records commands, hashes and result summaries;
its format is `computwin.riscv-life-qualification.v1`. Both qualification paths
require `computwin.riscv-hall-source-hidden.v1` source-hidden proofs and reject
any other or missing proof identity.

`qualification/{full,changed}/` contains captures, input grids, logs and
`gliders-result.json` / `seed-507-result.json`. Load these results in the replay
viewer to compare changed placement. Build logs and source-deletion proof stay
beside the graphs. Qualification fails if its output directory already exists,
any required tool or integrity sidecar is missing, a control escapes, or a
runtime exceeds its bound. The repository-wide `make test-k8s` gate remains a
separate check.

## Checks and defined failures

```sh
python3 -m unittest discover -s tests/workloads/riscv_life -p 'test_*.py'
python3 examples/workloads/riscv-life/check_rtl.py --output /tmp/life-rtl
```

Use a fresh output directory. Install native Icarus Verilog (`iverilog` and
`vvp`) and the firmware tools above. By default the command verifies the
seven [bundled Verilog files](../../../specifications/riscv/README.md) against
the pinned contract, instantiates a 16×8 mesh and runs 128 PicoRV32 cores.
It checks Life and remote memory access, then verifies that a deliberately
incorrect expected cell fails. This is functional simulation. Synthesis,
the FPGA PCIe shell and physical hardware are outside its scope.

To check an independent upstream archive, add `--fpga-source /tmp/fpga-source`.
That option verifies all twelve files in the contract, including the upstream
build scripts and runtime, before compiling the Verilog from that archive.

Unsupported profiles, missing cores/banks/attachments, contradictory provenance,
wrong firmware version/hash/reset mapping and impossible grid dimensions reject
before execution. Missing, duplicated or stale halo deliveries prevent launch.
A trap, exhausted instruction budget, invalid completion or oracle mismatch
poisons the run and preserves the previous committed grid; no partial run is
published as a completed result. Errors include the failing generation or cell
where available. Start a fresh run after failure.

RT-ARCH-499 and its children are closed.
