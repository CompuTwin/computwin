# CompuTwin for Unreal Engine

Explore a checked system model in a native Unreal Engine 5.8 window. This
development client uses the same local service as the Godot desktop viewer.
Godot remains the default for `computwin view` and the VS Code integration.

## Run from the repository root

Use Python 3.10 or newer and an installed Unreal Engine 5.8 with its C++
toolchain, Python and Interchange plugins. On macOS the launcher looks in
`/Users/Shared/Epic Games/UE_5.8`. Set `UE_ROOT` for another installation.
The launcher has been tested on Apple silicon with Xcode. The Linux path
is unverified. Windows is unsupported.

Install the [pinned Verilog tools](../../tools/verilog/README.md) to open a
source design. A saved model can be opened without rebuilding the design.

```sh
cargo build --locked -p fabric-cli
apps/unreal/view examples/designs/rack-to-chip/design.v
```

The launcher looks for `COMPUTWIN_BIN`, then the checkout's debug and release
executables, then `computwin` on PATH. It asks the CLI to start a loopback
service on an available port. Closing the viewer ends that session. To attach
to an existing service, pass its exact URL with `--api http://127.0.0.1:PORT`.

The first launch builds the C++ module and imports the
[shared Blender assets](../desktop/assets/models/ORIGIN.md). The launcher
uses a private directory under `/tmp` for the project, binaries, logs and
generated Unreal assets. Run `apps/unreal/view --build` to prepare the
project and print its path without launching a viewer. Edit source files
in this checkout. The launcher updates the staged copy as inputs change.

## Explore a model

- Drag to orbit, Shift-drag or middle-drag to pan, and scroll to zoom.
  Press **F** to focus on the selection. **Home** frames the scene.
- Small teal markers keep distant cabinets selectable. Zoom in to see the
  equipment. Select a part and choose **Isolate** in Inspector to see it
  alone, then **Return to assembly** or **Backspace** to restore the view.
- Click to inspect a part. Double-click it in the scene, press **Enter**,
  click **Open inside** or use the **›** beside its Explorer entry to descend.
  Click an ancestor in the top bar to jump back to it. **Back** or
  **Backspace** returns to the previous scope or page. The filter searches
  the current page.
- **Child scopes** lists groups such as planes and rows above the hardware
  inventory when they have no body to click. Hover for the full model path.
  **Next children** advances through groups of 96 placements. **Next records**
  pages the current scope's inventory independently.
- In Inspector, pick **From** beside a port, select another device and choose
  **To**. Endpoints persist across scopes. Choose a hop to inspect it or
  **Play logical hops** to advance through the path. **Esc** clears the path,
  then the selection.

### From a rack to a CPU core

In `rack-to-chip`, open `rack/servers[4]/host` and follow **Hardware →
Socket 0 → CPU package → Die → Core 3**. The die view has eight selectable
cores. Each core is a leaf in this example. Select **Socket 0** in the top
bar to explore a DIMM, the GPU package, the NIC or the PCIe switch. Servers
0–3 in this design have no GPU packages.

Jump directly to that die with the following command.

```sh
apps/unreal/view examples/designs/rack-to-chip/design.v \
  --scope 'rack/servers[4]/host/hardware/sockets[0]/socket/cpu/die'
```

For a design with a distinct board, start at the site and open **Hall**,
a rack, a server, **Board**, **CPU package** and **Die**. Its die is a
[counter with a serial output](../../examples/designs/site-to-die/rtl/st_core.v).
The model exposes the die's terminals. The RTL inside it is outside the
scope of the 3D view.

```sh
apps/unreal/view examples/designs/site-to-die/design.v
```

The RISC-V hall has 32 compute racks with four 2U computers each. The
computers occupy the bottom eight rack units, with two computers in each
tray. Start on a populated rack and use **Open inside** on a computer.

```sh
apps/unreal/view examples/designs/riscv-hall/design.v \
  --scope 'DC/hall/rows[0]/row/racks[0]/p22/rack'
```

The RISC-V hall has ten levels below the root. Open a chip's mesh directly
and use **Next children** twice to find **Core 7,15**. The two numbers are
the generated row and column. **Back** restores the third page.

```sh
apps/unreal/view examples/designs/riscv-hall/design.v \
  --scope 'DC/hall/rows[0]/row/racks[0]/p22/rack/trays[0]/tray/boards[0]/computer/board/chips[0]/chip/mesh'
```

### Connectivity

Start a trace directly with the following command. Append
`--capture /tmp/rack.png` to save one offscreen frame and exit.

```sh
apps/unreal/view examples/designs/rack-to-chip/design.v \
  --select 'rack/servers[3]/host' \
  --from-port 'rack/servers[3]/host/nic0' \
  --to-port 'rack/servers[4]/host/nic0' --play
```

Open a populated rack from a larger scene with a placement address.

```sh
apps/unreal/view examples/designs/nvl72-two-racks/design.v \
  --scope DC/HALL/ROW_0/RACK_0 --select DC/HALL/ROW_0/RACK_0/gb200_tray_s0_0
```

## Model and rendering boundaries

The CLI owns the checked `model.sqlite`. The client reads scoped layout
records and repeated placement runs from `/api/layout`, with a window of 96
child placements and independent record cursors. Each item retains its model
address. Repeated bodies share instanced meshes. The importer strips sample
populations and illustrative ports. Meshes are visual aids fitted to the
model's bounds. Inspector uses `/api/detail` and `/api/fabric/base` for the
selected device and its actual ports.

The main layout request asks for `interior=true` to retrieve the exact
placement chain and scoped component and connection records. Rebuild
`fabric-cli` after updating this checkout. Older backends can display the
child hierarchy but lack these details. The server omits supplemental facts
above 512 components or 2,048 links per scope and flags the omission. Open a
smaller scope for details.

The layout includes equipment inside trays when showing up to 96 racks and
2,048 rack layout records. Larger overviews are labeled. Open a row or
cabinet for details. Extremely tall generated diagrams wrap into labeled
columns. The column arrangement has no physical dimensions.

Diagram placements are labeled. When no devices have placements, the viewer
arranges the inventory in an illustrative grid. In a mixed scene, select an
unplaced item in Explorer and choose **Isolate** to view it. In
**Illustrative layout**, the shapes, surface markings and line routes are
visual aids. They convey no physical dimensions, pin counts or silicon
floorplan. Complete, distinct board origins are projected together when
available. Otherwise the viewer arranges symbols automatically. The Inspector
shows model addresses, specified capacities, ports and connections when present.
Lines join visible representatives of connected terminals, so a link to
a die can appear at its enclosing CPU package.

The path panel follows `/api/path` in order, with illustrative timing. The scene
draws a cable only when `/api/packed/cables/positions` provides a route with
matching endpoints. A logical path can exist without any drawable cables.

This is an editor-hosted desktop client launched in game mode. It covers
hierarchy exploration and connectivity. Packaging, the dedicated PCB inspector, embedded
editor sessions and large-site performance qualification remain separate work.

## Verify

```sh
python3 apps/unreal/tests/check.py
python3 apps/unreal/tests/check.py --render
```

The first command runs Unreal automation tests with rendering disabled and
checks launcher validation. The second also requires a GPU, the CLI and the
Verilog toolchain. It walks from rack to core using projected 3D picks,
checks Back and breadcrumb navigation, picks the last core in the RISC-V
mesh, opens an NVL72 rack and a board in
`site-to-die`, exercises playback and protects previous captures on errors.

### Check the example suite

Record the scoped responses on the cluster. The job runner archives the
committed revision. For a small local check, pass names such as `rack-to-chip`
and `board-pads` to `corpus.py` and use `--cli target/debug/computwin`.

```sh
deploy/diag/run-k8s-job.sh --out /tmp/unreal-examples -- '
  cd "$SRC_1"
  cargo build --locked --release -p fabric-cli
  python3 apps/unreal/tests/corpus.py --jobs 8 --out "$OUT/pages"
'
python3 apps/unreal/tests/check.py --corpus /tmp/unreal-examples/pages
```

The recorder checks every example manifest, including nested designs, against
the model's descendant counts and placement chains. At each depth it follows
each distinct term and context, sampling the first and last copies of repeated
placements. It checks record cursors independently and omits leaf connections
from the child list. The replay runs the Unreal session with recorded HTTP
responses, including diagram lookups, and verifies descent and return.
It compares each visible cabinet with the equipment listed in the recorded
layout so that a frame alone cannot pass for a populated cabinet. Use
`--render` for the separate live GPU checks.

For image coverage, use an interpreter with Pillow and a new output directory
on the GPU host. The viewer captures every recorded window and each distinct
isolated appearance per design. Identical copies share a picture. Each batch's
`frames.tsv` maps design, assembly image number, isolated image number, scope,
child offset, role and model address to five-digit PNG filenames. The checks
reject missing images, empty floors, clipped or undersized isolated parts,
and blank or washed-out frames.

```sh
python3 apps/unreal/tests/check.py --corpus /tmp/unreal-examples/pages \
  --frames /tmp/unreal-frames
```
