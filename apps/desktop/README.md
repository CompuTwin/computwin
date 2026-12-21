# CompuTwin desktop

The native Godot application presents the existing CompuTwin engine APIs with
Forward+ rendering and original Blender hardware assets. The engine supplies
identities, layout, topology, connectivity, observed drift and failure results.

Open the desktop app and choose **File → Open design…** (Cmd/Ctrl+O), then select
a Verilog design (`.v`), a `design.json` project, or a built graph directory.
The packaged app starts its bundled CLI and closes that child when the window
closes. An externally supplied engine remains independently owned.

For development, use Godot 4.7.2 or newer and a built CompuTwin CLI:

```sh
export GODOT=/path/to/Godot
export COMPUTWIN_BIN=/absolute/path/to/computwin
"$GODOT" --headless --path apps/desktop --editor --import --quit
"$GODOT" --path apps/desktop
```

An existing engine can be attached with
`-- --api http://127.0.0.1:PORT`. For automated opening, use
`-- --input /absolute/path/to/design.v`.

## Inspect a PCB

Choose **File → Open PCB assembly…** and select a `*.pcb.json` viewer bundle. Choose a layout in the left Explorer. The center pane shows the board or assembly. Click a terminal, or search by reference or pin in the right Inspector to see the other terminals on its net. Click a destination to inspect it. A dock or loom contact opens the mating board with the same conductor selected. Use the face button to inspect the underside, drag to orbit, and scroll or pinch to zoom. Choose **File → Close PCB** to return to the fabric workspace.

A model adapter builds this portable drawing from the compiled electrical model and board-local placements. The NanoDC Cmod/S3 builder produces `computwin/nanodc.pcb.json` beside its topology export. The same file opens directly from a development checkout after the Godot import step above.

```sh
godot --path apps/desktop -- --pcb /absolute/path/to/nanodc.pcb.json
```

Append `--pcb-view ID` to start at a specific layout. Mechanical assemblies share the layout selector with individual boards. Pick a placed item to read its dimensions or isolate it. Double-click a linked board in the list to open its terminals. For KiCad-derived boards, select a copper layer to see its routed segments, vias and zone boundaries.

Component bodies, post heights and the paths drawn between contacts are illustrative. Package references, net members and planar pin coordinates come from the bundle. The native app reads the file locally. [PCB viewer bundle](../../docs/contracts/pcb-view.md)

## Interaction

- The workspace has three panes: Explorer, 3D viewport, and Inspector. Drag the
  dividers to resize the sidebars. The initial widths are 240 and 280 UI pixels.
  Resize the window to expand the workspace; controls scale uniformly without
  black margins, and sidebars never cover the rendered scene.
- Use the two sidebar icons at the top right, each panel's close button, or the
  **View** menu to hide and restore a panel. **Cmd/Ctrl+B** toggles Explorer;
  **Cmd/Ctrl+Alt+B** toggles Inspector. **Cmd/Ctrl+Shift+B** temporarily hides both
  and restores the previous visibility pair. **View → Reset layout** restores
  the default widths and both panels. Sidebar visibility and widths are saved
  locally; selection, search and camera state survive toggles.
- Explorer's mode menu selects Inventory, Cables, Logical or Drift. **Filter**
  reveals hall/rack controls; a dot remains on Filter when scope is restricted.
  The Inspector shows the selected object's essentials. **More properties**
  reveals exact identity, placement and a Copy ID action.
- **View** contains camera actions and cable visibility. There is no extra
  toolbar above the scene. Menu items show their shortcuts; **F1** opens the
  complete mouse and keyboard reference. **Cmd/Ctrl+F** reveals and focuses
  Explorer search; scene shortcuts remain ordinary letters while typing there.
- Drag to orbit, Shift-drag or middle-drag to pan, and scroll/pinch to zoom.
  Precise mouse and trackpad scrolling also zooms. Scrolling over a UI panel
  leaves the camera unchanged.
- Click a rack, device or panel to inspect it. Double-click a component in the
  scene or its inventory entry to select and focus it; **F** focuses the current
  selection (or the whole path while one is shown). **Home** resets, **1** shows
  the front, **2** shows the top, and **Escape** clears the path, then the
  selection.
- Hall and rack filters use the engine's exact metadata. Row counts use exact
  row/hall identities in the current physical scope; the app does not infer a
  building or floor hierarchy from naming conventions. Search uses displayed
  names, exact identities and tiers. A capped inventory list always displays its
  total count and invites a narrower search; the complete scene is rendered.
- **Ports / detail** loads engine connectivity. Switches show exact catalog
  faceplate positions and breakout cages where available, or an explicit missing
  geometry state. Physical cable IDs are clickable from port and logical details.
- Select a device or patch panel to show its connected cable runs automatically.
  They appear in amber; the Inspector reports how many routes are available.
  Changing selection replaces those highlights, and Escape clears them.
- **View → All cable runs** (**C**) adds the other runs in the current scope.
  While a device is selected, its runs stay amber and the others dim. Turning
  all runs off leaves the selected connections visible. Membership uses exact
  engine port/connector bindings, including transceiver breakout lanes.
  Internal NVLink wiring is outside the current external cable inventory.
  Select a cable to highlight its complete run, then press **F** to frame it.
  The inspector shows endpoints, strands, recorded cable length, run length and
  the route source. Cable failure analysis runs in the engine.
- **Follow a path.** Select a device: the Inspector offers **Path from here**
  and **Path to here** with a port chooser (the endpoint is a port, as in
  `computwin trace`). Choose the start on one device and the end on another; the
  engine answers with the path `computwin trace` gives, and the app draws it
  without computing anything. The Path panel lists each hop (kind, name, exact
  length, latency, optical loss) and the totals. Latency and loss are shown as
  `unknown (the fact it lacks)` or `unavailable`, never as zero; today the flat
  sealed model carries no per-hop figures, so they read `unavailable` with the
  engine's reason, and cable length is exact. The path's cable runs are one
  highlighted amber run, the devices and panels on it are boxed in green and the
  rest of the scene dims. **‹ ›** step through the equal-length paths ("alternative
  k of n"; a count over 4,096 reads "at least"). **Fail selected** toggles the
  selected cable, device, panel, rack or (with nothing selected) hall as failed
  and asks the engine again; failed units are red, and when the failures remove
  every path the panel shows the engine's words. **F** frames the whole path;
  **Escape** clears it. The route is `GET /api/path`.
- Logical paths show their engine-provided physical segments. Drift preserves the
  attached report's lens, summary and evidence; unavailable reports are explicit.

Common shortcuts:

| Action | Shortcut |
| --- | --- |
| Open design | Cmd/Ctrl+O |
| Reload engine data | Cmd/Ctrl+R |
| Search Explorer | Cmd/Ctrl+F |
| Toggle all cable runs | C |
| Focus selection or path / clear path, then selection | F / Escape |
| Reset view / front / top | Home / 1 / 2 |
| Toggle Explorer / Inspector | Cmd/Ctrl+B / Cmd/Ctrl+Alt+B |
| Toggle viewport-only mode | Cmd/Ctrl+Shift+B |
| Mouse and keyboard controls | F1 |

Outside an editor-controlled session, reload reads the current engine session.
Reopen the saved design to rebuild it.

## Rendering and limits

Coordinates are meters, with Y up. The engine's `/api/layout` supplies chassis
`bounds` and hardware `surfaces`, each with an explicit center and size. Godot
copies these transforms for port cages, transceivers, connector faces and panel
sockets. It does not calculate port rows, spacing, breakout placement or chassis
dimensions. Missing bounds are reported as unavailable.

The engine shares its physical cage grid with switch detail: Aria's exact part
uses 4 × 16 cages, with two MPO8 faces per declared transceiver. Logical breakout
endpoints do not become extra cages. Resolved device geometry survives materialized
exports and reloads; older artifacts without it need rebuilding to show port
surfaces. Panel sockets show declared capacity without adding graph connectors.

Authored Blender chassis meshes are illustrative and fit the engine's envelope.
Cage, transceiver and connector shapes are modeled envelopes; the catalog grid
does not establish manufacturer measurements for those shapes. Unknown catalog
parts retain the engine's generic layout. Decorative Blender sockets remain hidden.

Repeated asset meshes use MultiMesh instances. Every valid positioned entity is
rendered; malformed positions are omitted with a visible count and warnings.
The explorer shows at most 600 matching rows. The scene shows at most 2,000
background cable runs, with explicit total/shown counts; a selected device's
connected runs are included even when outside that limit.
Cable geometry is resolved in requests
of at most 512 exact IDs. Missing endpoints or routes remain unavailable.
This is an initial scale policy, not a hyperscale performance qualification.

### Cable routing

The Rust API supplies each cable's ordered points and route source. Godot draws
those points without selecting pathways or adding bends:

- **Assigned pathway** uses the cable's exact `cable_routes.pathway_segments`
  assignment and the referenced pathway polylines. Their bends are preserved;
  Rust adds connector access legs where the pathway stops short of a connector.
- **Layout guidance** is available when no pathways, routing policies or facility
  obstacles constrain the design. It uses exact rack ownership and row metadata,
  the engine's cross-row crossing position, cabinet exits, and overhead runs
  0.175 m above the taller row. Cabinet clearance is 0.3 m from the connector
  face. Same-rack patches follow a cabinet-side run. These are presentation
  clearances, not a checked installation plan or a change to cable stock length.
- **Routing unavailable** preserves cables in the inventory while omitting
  their run. Missing row/crossing evidence, inter-hall/floor runs without a
  pathway, and blocked, invalid or disconnected assignments have explicit reasons.
  Declared pathways require exact cable assignments; proximity never selects one.

Run length is shown separately from recorded cable length. A run longer than its
recorded cable is called out. Individual fiber strands, slack loops and bend
radii are not rendered.

The desktop app covers design inspection. Source editing uses an external text
editor. The VS Code webview embeds the shared scene; it does not embed a source editor or project-sharing service.

## Checks

```sh
"$GODOT" --headless --path apps/desktop --editor --import --quit
"$GODOT" --headless --path apps/desktop --script tests/test_desktop.gd
"$GODOT" --headless --path apps/desktop res://tests/pcb_view_test.tscn
"$GODOT" --headless --path apps/desktop --script tests/test_workspace.gd
"$GODOT" --headless --path apps/desktop --script tests/test_navigation.gd
"$GODOT" --headless --path apps/desktop --script tests/test_cable_routes.gd
"$GODOT" --headless --path apps/desktop --script tests/test_async.gd
"$GODOT" --headless --path apps/desktop --script tests/test_faceplate.gd
"$GODOT" --headless --path apps/desktop --script tests/test_path.gd
"$GODOT" --headless --path apps/desktop -- --api "$API" --smoke-test
"$GODOT" --path apps/desktop -- --api "$API" --smoke-test \
  --capture /tmp/computwin-desktop.png --capture-guides
```

`--capture-entity EXACT_ID` selects and frames one real object before capture.
Smoke mode prints a structured result and its engine ownership receipt, exits
nonzero on failure, and requires actual endpoint geometry and an explicit routing
result for the fixture's first cable. The package smoke also verifies process
ownership after exit.

## Editing and reviewing a design

The desktop viewer opens local native designs (Verilog, device specifications and Tcl constraints). Edit the source in your usual text
editor and validate it with the native CLI before reopening the saved design.
Fiddle and the legacy HTML viewer have been removed.

Use this loop for a local design:

1. Edit the Verilog source, device specifications and Tcl constraints. Keep the
   files named by `design.json` at their expected relative paths.
2. Run `computwin validate /absolute/path/design.v`. Address errors and
   review warnings before inspecting the new revision.
3. Run `computwin view /absolute/path/design.v`, or choose **Open design…**
   again in the existing window and select the saved file. Opening a file starts
   a new engine session that rebuilds the design from disk.
4. Inspect layout, switch ports, cable connectivity and failure impact. Repeat
   from the source, then commit the source and its referenced inputs.

**File → Reload engine data** in a standalone session fetches data from the current
engine session. It does not reread the source or rebuild a design after an edit.
For automatic saved-file updates, use either VS Code viewer command below. An externally attached `--api` session must
be rebuilt by its owner, or the file can be opened locally with **Open design…**.

Keep the generated system model and GraphIR in a separate output directory.
For example:

```sh
computwin build /absolute/path/design.v -o /tmp/design.graph
```

Edit the authored inputs so the next build preserves the change. Validation and build authority options are
explained in the [agent CLI guide](../../docs/agent-cli-guide.md).

Switch detail is already part of the public engine: the desktop uses
`GET /api/switch-detail?path=...`, including paths containing slashes, to load
ports, catalog faceplates and transceiver connectors. Other services connecting
to this client need the same API contract, including the `not_found` array in
cable-position responses.


## NVIDIA rack visuals

GB200 NVL72, GB300 NVL72 and Vera Rubin NVL72 have distinct Blender cabinet,
compute-tray and NVLink-tray assets. Profiles use explicit rack metadata or 18 recognized 1U
compute trays in the same rack. Generic network racks and ambiguous populations
keep generic hardware. More properties identifies the selected visual model.

The viewer preserves the engine's authored positions and connections. Complete
reference populations are available in the Blender review scenes; live topology
renders the engine's own inventory, including physical NVSwitch trays. Standard
GB200/GB300 reference designs place nine NVLink trays between the ten upper and
eight lower compute trays. [Reference diagrams, assumptions and build commands](../../graphics/blender/NVIDIA_REFERENCES.md)
describe the asset library and Vera Rubin's remaining dimensional approximations.

## Follow a machine definition from VS Code

Build the CLI and extension from the same checkout:

```sh
cargo build --locked -p fabric-cli
npm ci
npm run build:extension
```

Open a workspace containing a [target manifest](../../docs/wiki/vscode-project.html).
Set these workspace settings, replacing the example paths with your checkout and
Godot runtime paths (or use an installed desktop bundle from this revision):

```json
{
  "memdev.viewer.executable": "/absolute/path/to/computwin/target/debug/computwin",
  "memdev.viewer.environment": {
    "COMPUTWIN_GODOT": "/absolute/path/to/Godot"
  }
}
```

Launch VS Code with this checkout's extension:

```sh
code --extensionDevelopmentPath=/absolute/path/to/computwin/packages/extension /path/to/project
```

Run **CompuTwin: Select Target**, then **CompuTwin: Open Detached Machine Viewer**.
The native window follows that workspace's selected machine. Save an edit to
rebuild the engine and update the scene in the same window. Switching the
selected target also updates it. Editing a referenced input already tracked by
the native MCP dependency discovery follows the same path.

While inputs are unsaved or invalid, the window identifies any retained geometry
as the previous saved definition. Fix and save the input to resume. Reload in
this editor-controlled window rebuilds the current saved definition. Closing
the window, removing its workspace, or deactivating the extension closes the
owned viewer/backend session. Re-run the command to reopen a closed window.

The hardware tree and coding-agent MCP context use the same target selection,
with their own native sessions. The viewer does not share an opaque MCP handle.
This command opens the native window beside VS Code. For an embedded panel with
its own Pop Out button, use the next section. Selection synchronization with
editor hardware views and preserving camera position across rebuilds remain
follow-up work.

### Native editor session protocol

The extension process adapter starts
`computwin view SOURCE --editor-session SESSION.json`. It atomically replaces a
version-1 JSON file containing `generation` (increasing integer), `status`
(`ready`, `waiting`, `error`, or `closed`), absolute `source` for ready state,
and a human-readable `message`. The desktop polls this passive state and ignores
older/duplicate generations. Intermediate states may coalesce; this is current
state delivery, not a queue of edits.

A ready state starts a new owned backend. Waiting/error state stops the backend
and labels the retained scene stale. Closed state or removal of the session file
closes the window. Malformed state shows an explicit error; a later valid update
can recover. Normal shutdown waits for the viewer before removing session files.
Recovery after a forced extension-host or desktop crash is not implemented.

Responsibilities remain downward: editor command and target events coordinate
the open/update/close use case; the process adapter launches the CLI and writes
passive state; the desktop consumes that state and its existing engine API
provides the model. Neither the desktop nor storage calls back into editor
business logic.

## Embedded viewer and Pop Out

**CompuTwin: Open Machine Viewer** opens the machine inside VS Code. Its toolbar
contains **Reload** and **Pop Out**. Pop Out moves that same webview into a
detached VS Code window, keeping its existing engine session. VS Code may
re-create the renderer during the move; it reloads the current scene from that
engine and currently resets the camera. Edit and save the
definition in the main editor and the detached viewer updates too. Use VS Code's
tab/window controls to move the tab back or close it.

**CompuTwin: Open Detached Machine Viewer** opens the standalone Godot app instead.
It uses its own backend session. Neither command requires the other to be open.

The embedded view shares Godot scenes, hardware assets, model ingestion,
navigation and inspection with the native app. It uses the Compatibility
(WebGL 2) renderer and an official single-threaded web template; the native
Forward+ rendering configuration is unchanged. Engine requests travel over
VS Code messages to the extension's owned loopback backend. The webview only
loads packaged assets, with a restrictive content security policy, and has no
direct loopback access. No HTTP CORS rules are relaxed.

To build the embedded assets from this checkout, obtain Godot 4.7.2 and
`web_nothreads_release.zip` from the matching official
[export templates](https://github.com/godotengine/godot-builds/releases/tag/4.7.2-stable).
The `.tpz` archive is a ZIP; extract `templates/web_nothreads_release.zip`.
These tools can live in a project-local directory.

```sh
npm run build:extension
python3 scripts/desktop/export_web.py \
  --godot /absolute/path/to/Godot \
  --template /absolute/path/to/web_nothreads_release.zip
```

The exporter writes `packages/extension/build/viewer/`. It uses a temporary
project copy and leaves native rendering settings unchanged. The existing
extension packager includes those generated assets and the Godot license notices.
`npm run build:extension` refreshes the small panel scripts/styles; re-run the
exporter after changing shared Godot scripts or assets. Missing web assets produce
an explicit setup error with the standalone command as an alternative.

Set `memdev.viewer.executable` to your built CLI, launch the development
extension as above, select a target and open the viewer. Embedded viewing does
not require launching a local Godot executable; its renderer is bundled in the
extension. Current validation covers macOS desktop VS Code. Remote extension
hosts and other platforms still need their own integration runs.

| Capability | Status | Evidence / remaining scope |
| --- | --- | --- |
| Embedded 3D machine inspection | Operational | Actual VS Code WebGL rendering of real engine inventory |
| Saved definition changes | Operational | Real 11-device to 6-device reload and invalid-source recovery |
| Pop Out / detached updates | Operational | Visible button, actual second window, edits after detachment |
| Native standalone window | Operational | Existing Godot desktop suite and CLI tests |
| Close owned viewer/backend | Operational | Real close-tab path and real backend listener shutdown |
| Embedded/editor shared selection | Not implemented | Godot's own scene/explorer selection remains operational |
| Camera retained across rebuild/window move | Not implemented | Reload currently frames the current model |
| Forced-crash recovery | Not implemented | Normal close/deactivation is covered |

The embedded protocol carries current target state plus correlated API replies.
Target changes abort in-flight requests; the renderer discards results from older
scene generations. Renderer-instance IDs prevent replies crossing a re-created
webview. Intermediate target states may coalesce. Parse/engine errors are shown
explicitly, and retained geometry is identified as the previous saved model.
Pop Out changes presentation ownership only; it does not start another backend.
