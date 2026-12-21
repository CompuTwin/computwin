# Desktop viewer acceptance and checks

The desktop client reads the existing CompuTwin API. The engine remains the source
of topology, positions, identities, drift, port connectivity, and failure impact.
Verilog and Tcl authoring uses an external text editor; reopen the saved design to rebuild.

Before implementation, the desktop application does not exist. The durable
baseline check is `test -f apps/desktop/project.godot`; it fails because the
requested native application is absent.

Acceptance criteria:

- Godot imports and parses the actual application, its scripts, and Blender GLBs:
  `"$GODOT" --headless --path apps/desktop --editor --import --quit`.
- Model ingestion preserves opaque identities, Y-up meter coordinates, variable
  rack/panel heights, exact cable endpoints, and missing-data errors. Selection
  chooses the nearest visible bounding box, including overlapping rack/device
  boxes. Run `"$GODOT" --headless --path apps/desktop --script tests/test_desktop.gd`.
- The same test exercises navigation state, camera focus bounds, filtering,
  unavailable analysis, and API contract validation without inventing graph data.
- Against a real viewer server, all five original data lanes load and switch
  details/cable endpoint resolution/cable failure analysis use the engine API:
  `"$GODOT" --headless --path apps/desktop -- --api "$API" --smoke-test`.
- Native rendering, clear loading/error/retry UI, navigation, search, selection,
  inspector, drift and logical views are reviewable from the real scene:
  `"$GODOT" --path apps/desktop -- --api "$API" --capture /tmp/computwin-desktop.png`.
- A native file dialog can start an owned engine process with the versioned
  session-file contract; exiting terminates only that child. Standalone opening
  requires the CLI supplied through `--backend`, `COMPUTWIN_BIN`, a bundled binary,
  or PATH. An external `--api` process must never be terminated by the app.

The full diagnostic corpus is deferred by user instruction. This client cannot
claim proof of engine correctness or release parity beyond the recorded checks.

## Candidate evidence (2026-09-27)

- Baseline: `test -f apps/desktop/project.godot` returned exit 1 before the
  application was added. The missing application was the requested behavior.
- Godot 4.7.2 `--headless --editor --import --quit` completed with no script or
  resource errors on the final app tree.
- Actual Godot tests passed: 51 model/API/geometry assertions, 80 asynchronous UI
  assertions, 22 catalog-faceplate and overview assertions, and 51 cable-breakdown
  assertions. The test runner checked both pass markers and absence of Godot
  error output, since a Godot script error can otherwise leave exit status zero.
- The delayed-API test rejects a mutation that removes refresh invalidation;
  stale logical/failure responses, scope changes during endpoint loads, and
  shared cable inventory consumers are exercised against the real main script.
- Live minimal fixture smoke loaded 5 racks, 11 devices, 16 cables, exact cable
  endpoints, switch detail, logical topology, drift availability and engine
  failure analysis. The app used all 16 imported hardware models without fallback.
- Live CM5 smoke loaded 176 racks, 1,072 devices, 160 panels and 4,096 cables;
  all 1,408 entities were represented, with 1,248 imported hardware models and
  procedural panel geometry. This is functional scale evidence, not a performance
  benchmark or proof of hyperscale capacity.
- An owned CLI child opened an absolute topology path, returned its versioned
  session manifest, served real APIs, and was shut down on app exit. External API
  smoke returned an ownership receipt with PID -1 and left that service running.
- Native Metal Forward+ images were inspected for overview with connection
  guides, selected rack, and a real engine-backed ARIA 4×16 catalog faceplate.
  Exact port geometry came from the API; authored switch port illustrations were
  excluded from the 3D scene.

The parent composition gate also covers CLI startup, package relocation,
owned/external process lifecycle and invalid-input behavior. Its final results
belong in the repository migration record. The full diagnostic corpus remains
explicitly deferred by the user.

Final bounded overview acceptance: pending drift must say loading, invalid or
failed drift must say unavailable with the engine/client reason, and only an
explicit `available: false` response may claim no observation report. A loaded
logical response reports its actual node count; absent node data stays unknown.
The physical scope may count rows only from exact rack row and hall metadata,
without deriving a floor/building hierarchy from names. These UI states are
exercised in `tests/test_faceplate.gd` against the actual application inspector;
all four listed Godot suites are rerun on the final candidate.

The final overview regression was baseline-red with seven violated UI assertions
(`/tmp/racktwin-overview-red.log`) and focused-green with all 22 assertions passing
(`/tmp/racktwin-overview-green.log`).

## Follow-up viewer fixes (2026-09-27)

Acceptance criteria and executable checks:

- Clearing selection or choosing a device, logical path or drift entry removes
  the previous cable highlight. Enabled connection guides remain visible with
  their ordinary material. Refresh clears old cable geometry before awaiting
  the replacement model. Run
  `godot --headless --path apps/desktop --script tests/test_async.gd`.
- The Drift explorer distinguishes a pending response, a failed response, an
  explicitly absent report and an attached report with no differences. Run
  `godot --headless --path apps/desktop --script tests/test_faceplate.gd`.
- A source-built CLI can open a real native design from an unrelated workspace without
  `COMPUTWIN_LIB` or a runtime `CARGO_MANIFEST_DIR`. A foreign `Cargo.lock` must
  not be treated as the CompuTwin library. Run
  `cargo test -p fabric-cli --test desktop_viewer_cli app_owned_backend_finds_stdlib_from_an_unrelated_workspace`.
- The README explains editing, validation, reopening the source and the cached
  nature of Refresh. Its relative documentation links must resolve; the public
  switch-detail route must match the documented request.

The regression baseline failed seven selection assertions, one drift explorer
assertion, and the CLI launch because it searched the unrelated workspace for
`lib/mate_keys/clos.star`. Focused runs after the fixes passed 98 asynchronous
assertions, 26 faceplate/overview assertions and the new CLI launch test. Logs
are under `/tmp/racktwin-desktop-fixes-20260927` on the implementation host.

Composition checks for this change are `make test-desktop GODOT=godot`,
`make test-docs-evidence` and the full public `make test-k8s` gate. Their outcomes
and any infrastructure blockers are recorded in the task handoff.

## Window sizing and camera input (2026-09-27)

Acceptance criteria, exercised by `godot --headless --path apps/desktop --script
tests/test_navigation.gd` through the actual root window and input dispatch:

- At 1440×900, 2560×1440, 1100×700 and 1100×1400, the viewport fills the window,
  controls scale uniformly within pixel rounding, side panels stay separated,
  and header controls remain reachable.
- Wheel, fractional wheel, precise scroll gestures and pinch zoom change camera
  distance while preserving its pivot and orbit angles. Zoom remains bounded.
  Plain dragging rotates; Shift-drag translates. Releasing over the sidebar
  ends a scene drag. Unconsumed scrolling over a control cannot move the camera.
- Single clicks select without reframing. Double clicks select and focus exact
  rack, device and panel geometry. Empty-space and Shift-double-clicks do not
  focus a previous selection. Inventory activation still focuses.

The regression failed 10 of 59 assertions before the fixes and passed all 59
afterward. Logs and native rendering evidence are recorded under
`/tmp/racktwin-desktop-navigation-20260927` on the implementation host. The
composition checks are `make test-desktop GODOT=/opt/homebrew/bin/godot` and
`make test-docs-evidence`; this presentation change does not alter generated
graph behavior.

## Engine-guided cable runs (2026-09-27)

- `cargo test -p fabric-viewer cable_render_route_tests` checks the real native
  design pipeline and serialized API: preserved endpoints, orthogonal layout guidance,
  exact assigned detours, and unavailable blocked/missing/unassigned routes.
- `cargo test -p fabric-viewer-core cable_paths` checks exact packed crossing
  coordinates, tall/elevated rack clearance, local patches on either connector
  face, endpoint reversal, missing row evidence and disconnected pathway chains.
- `godot --headless --path apps/desktop --script tests/test_cable_routes.gd`
  checks that Godot preserves the engine points, renders the full selected run,
  frames its bends, identifies the route source, and omits invalid or absent
  geometry without drawing an endpoint diagonal.
- The existing async regressions use routed responses and retain checks for
  stale selection, refresh, filtering and pending endpoint requests. Native
  smoke requires an explicit routing result from the real API.

Before implementation, the API regression failed all three tests because route
data was absent. The Godot regression failed 14 of its initial 23 assertions
because it discarded route points, drew endpoint diagonals and framed only
endpoints. Commands, logs, final gates and native captures are retained under
`/tmp/racktwin-cable-routes-20260927` on the implementation host.

Composition: `make test-desktop GODOT=/opt/homebrew/bin/godot`,
`cargo test -p fabric-viewer-core`, `cargo test -p fabric-viewer`,
`make test-docs-evidence` and the full candidate `make test-k8s` gate. Layout
guidance is presentation geometry and does not certify physical installation
constraints or modify authored cable lengths.

## Three-panel workspace (2026-09-27)

Acceptance was recorded before implementation in the task handoff. The durable
regression is `godot --headless --path apps/desktop --script tests/test_workspace.gd`:

- Explorer, the actual 3D SubViewport, and Inspector occupy separate panes.
  Initial side widths are 240 and 280 UI pixels; both dividers resize them.
- Either sidebar can hide independently. The viewport reclaims its width,
  while query, exact selection, inspector content and camera pivot survive.
  Viewport-only mode restores the previous visibility pair. Reset layout remains
  available, and native restarts preserve saved side widths and visibility.
- Compact File/View/Camera menus contain secondary commands. Scope filters are
  collapsed initially. Default entity details omit duplicate type fields and
  raw coordinates; a disclosure retains exact identity and placement.
- Root-window mouse input still selects and focuses the exact object and zooms
  in all four visibility combinations. The existing navigation suite verifies
  orbit, Shift-drag, UI scroll isolation, resize and cross-panel drag release.
- Automated tests neither read nor overwrite native layout preferences; the
  persistence check uses and removes a uniquely named fixture.

The baseline failed because the three-pane workspace was absent. The focused
regression passed 48 assertions. Composition uses `make test-desktop
GODOT=/opt/homebrew/bin/godot` and `make test-docs-evidence`. This presentation
change does not alter engine responses or generated graph behavior. Native
walkthrough results and exact commands are retained in the task handoff under
`/tmp/racktwin-workspace-20260927` on the implementation host.

Layout references: [NVIDIA's Composer interface](https://docs.omniverse.nvidia.com/composer/latest/interface.html),
[panel controls](https://docs.omniverse.nvidia.com/composer/latest/menu_window.html),
and [adaptive viewport controls](https://docs.omniverse.nvidia.com/extensions/latest/ext_core/ext_viewport/controls.html).

## View menu and shortcuts (2026-09-27)

Acceptance was written before implementation in
`/tmp/racktwin-view-menu-20260927/ACCEPTANCE.md` on the implementation host.

- The scene reclaims the entire Camera/Cable runs row at four window sizes.
  View contains cable visibility and camera commands, with displayed shortcuts.
  Keyboard dispatch and the controls reference read the menu accelerators.
- Cmd/Ctrl+O opens a design, Cmd/Ctrl+R reloads engine data, Cmd/Ctrl+F reveals
  and focuses Explorer search, and C toggles cable runs. Existing camera/panel
  shortcuts remain available. F1 opens the controls reference.
- Scene keys remain text in search. Extra modifiers and key repeats cannot
  activate a different action. Modal dialogs block underlying scene shortcuts.
- Cable menu state follows actual visibility, inventory/route failures,
  cancellation during loading, scope changes and refresh.

`tests/test_workspace.gd` failed 19 assertions on the prior UI and passes 85
after the change. `tests/test_async.gd` passes 126 assertions including delayed
API responses, shortcut-triggered reload and cable visibility. Composition is
`make test-desktop GODOT=/opt/homebrew/bin/godot` and `make test-docs-evidence`.
Native verification and gate outcomes are retained in the task handoff.
This change does not alter engine responses or generated graph behavior.

## Selected device cable runs (2026-09-27)

Acceptance was written before implementation in
`/tmp/racktwin-device-cables-20260927/ACCEPTANCE.md` on the implementation host.

- Selecting a device/panel shows its connected external runs automatically;
  View → All cable runs (C) adds the background. Selected runs are amber, others
  dim, and selected connections remain included beyond the 2,000-run cap.
- Membership follows exact device ports, connector parents, transceiver owners
  and breakout lanes. Similar labels/prefixes and conflicting or ambiguous
  ownership cannot connect an unrelated device. Loopbacks are counted once.
- The Inspector distinguishes highlighted routes, unavailable geometry and
  unavailable inventory. Internal NVLink wiring remains outside this inventory.
- Changing/clearing selection, scope changes, refresh and delayed or failed
  requests cannot restore stale highlights. Resolved geometry is reused. The
  footer follows selection changes with background runs both on and off.

`tests/test_cable_routes.gd` failed five behavior assertions on the baseline;
the expanded suite passes 39. `tests/test_async.gd` passes 170 assertions,
including selection changes during inventory and endpoint loading. Composition
uses `make test-desktop GODOT=/opt/homebrew/bin/godot` and
`make test-docs-evidence`. Native UI verification and exact outcomes are retained
in the task handoff. The engine API and generated topology are unchanged.

## Spine patch panels (2026-09-27)

Acceptance and baseline API evidence are in
`/tmp/racktwin-spine-panels-20260927/ACCEPTANCE.md` on the implementation host.

- The panel envelope and connector grid share resolved engine geometry. Declared
  rows and custom physical dimensions persist through materialization and layout;
  sockets and chassis align with the cable endpoints. Cabinet roofs clear panels.
- Local patch runs use a nearby cabinet-side riser, with exact endpoints and
  reversible routes. Assigned pathways and inter-rack guidance remain distinct.
- The native row regression and local-route regression each fail on the baseline.
  The Godot desktop suite fails the envelope and socket checks on the baseline.
  Focused suites, final gates and native UI outcomes are recorded in the handoff.

## Engine-owned hardware surfaces (2026-09-27)

Acceptance and red/green evidence are recorded in
`/tmp/racktwin-port-geometry-20260927/ACCEPTANCE.md` on the implementation host.

- Aria 3D connector placement uses the same exact 4 × 16 physical cage grid as
  switch detail. Each MPO8 connector is nested within its declared transceiver.
- `/api/layout` supplies world bounds for chassis and all hardware surfaces.
  Godot copies them. Irregular supplied positions remain exact; capacity and
  RU values cannot create or reposition sockets in the client.
- Physical cage counts remain distinct from logical breakout endpoint counts.
  Empty sockets are visible without adding cable-side connectors to the graph.
- Resolved geometry, custom rack dimensions and face offsets persist through
  materialization and canonical identity. Missing geometry stays unavailable.
- Baseline regressions fail on the one-row Aria placement and the client-side
  chassis/surface heuristics. Final tests and native UI outcomes are in the handoff.

## Follow a path between two nodes (RT-ARCH-819 stage a, 2026-11-18)

- Selecting a device offers Path from here and Path to here with a port chooser.
  With both ends set the app asks `GET /api/path` and draws the answer; there is
  no path logic in GDScript. Alternative 0 is the path `computwin trace` prints
  for the same pair, routing and failed cables (a CLI test compares the hop
  lists, and the refusal wording).
- The Path panel lists every hop with kind, name, exact length, latency and
  optical loss and the totals. A figure the engine does not state is `unknown`
  with the fact it lacks, or `unavailable` with the reason; it is never zero.
  Per-hop latency and loss are `unavailable` for every design today: the sealed
  flat model carries the class figures of the assessments but neither the
  specification facts nor the link lowering they fold over.
- The path's cable runs are one highlighted run, its devices and panels are
  boxed, everything else dims; **F** frames the whole path; **Escape** clears the
  path, a second Escape clears the selection.
- ‹ › step through the minimum-hop paths in a fixed order (ascending edge index),
  "alternative k of n", n exact to 4,096 then "at least". Strands of one cable
  are one alternative.
- Fail selected (cable, device, panel, rack, or the hall filter with nothing
  selected) re-asks the engine; failed units are red; when the failures remove
  every path the panel shows the engine's words.
- Checks: `tests/test_path.gd` (38 assertions: rows, unknown shown as unknown,
  alternative stepping, failed state, scene marks and dimming); the smoke test
  requests a live path between the fixture's first and last compute devices;
  `cargo test -p fabric-viewer --lib path::` and
  `cargo test -p fabric-cli --test desktop_viewer_cli path_route`.
