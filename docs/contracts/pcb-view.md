# PCB viewer bundle

`computwin.pcb-view.v1` is a portable rendering projection for the native desktop client. The electrical source remains the CompuTwin system model. An adapter joins the compiled terminal identities to the design's physical placements and records the source revision. Both the offline browser view and the native client can use the same export.

| Field | Meaning |
|---|---|
| `format` | `computwin.pcb-view.v1` |
| `boards[]` | Layouts in display order, each with a unique `id`, a display `title`, and positive `widthMm`, `heightMm` and `pitchMm` |
| `holeField` | Optional `columns` and `rows` of a regular perfboard field, centered on the outline at the declared pitch. |
| `parts[]` | Board-local references with `id`, `label`, `kind`, top-left `xMm` and `yMm`, and the oriented bounding box `widthMm` and `heightMm` |
| `parts[].pins[]` | Terminal `name`, absolute board-local `xMm` and `yMm`, net identity or JSON null, and `termination` (`wrap`, `solder` or `unused`). Optional `carrier: false` describes a module-only contact. |
| `nets` | Board-scoped mapping from each electrical identity to an array of `[partId, pinName]` contacts. Each contact belongs to at most one electrical net. |
| `connections[]` | Optional assembly contacts. Endpoints `a` and `b` are `[boardId, partId, pinName]`. A `slot` and `label` identify the plug or loom. Alternate board placements set `layoutOf` to the common board ID. |
| `modelSha256`, `nativeSnapshot` | Producer provenance for the NanoDC adapter. The source builder checks the placement digest and native membership before publishing. |

Coordinates are in millimetres viewed from the component side with the origin at the upper left, X increasing to the right and Y increasing down the board. A face change transforms presentation only. The two ends of a resistor are distinct terminals and can belong to different nets. A board with multiple size variants gives each placement its own layout ID.

Package art is illustrative and uses the declared placement envelope. A view of a wire-wrapped carrier has no implied copper layer stack or measured Z dimensions. Fanout lines indicate membership. A model adapter must supply placed routes or measured wire lengths before a client can present either as a physical fact.

The checked-in native desktop test under `apps/desktop/tests/test_pcb_view.gd` includes a minimal example. Regenerate the illustrative GLB packages from the repository root with `blender -b --python graphics/blender/generate_pcb_packages.py`.

## Placed assemblies and copper

The desktop accepts `-- --pcb FILE --pcb-view ID` to open a named entry directly. IDs are unique across `boards` and `assemblies`. An assembly-only bundle can leave `boards` empty. The layout selector contains both kinds.

An assembly has an `id`, a `title`, a `note` describing its evidence, and non-empty `items`. Each item has a unique `id`, a label, a center and positive dimensions in millimetres, expressed as `centerMm` and `sizeMm` XYZ arrays. The world axes are X right, Y up and Z forward. An optional `rotationDeg` orients the box in degrees. An optional `trianglesMm` array contains consecutive XYZ triples in world coordinates, with three vertices per triangle. Supply an HTML hex `color` when available. An optional `boardId` enables opening the board from its list entry. Its optional `slot` selects the installed board’s mating context. The inspector presents item dimensions and the author’s note.

A board can declare `layoutMode: "logical"` when the source provides schematic coordinates. The panel identifies a schematic terminal and suppresses the physical underside control. A physical part can set `side: "bottom"`. A pin can set `side` to `top`, `bottom`, or `both`. Front-only and back-only surface contacts have a single pick target.

For a routed PCB, `copper.layers` names the ordered stack. Each `tracks` row is `[x1,y1,x2,y2,widthMm,layerIndex,net]`, each `vias` row is `[x,y,diameterMm,drillMm,net]`, and each `zones` entry contains `layer`, `net`, and polygon `pts`. The layer selector draws routed segments, via locations and zone boundaries in board-local coordinates. The KiCad adapter also retains `outline` segments in the bundle. Supply a simple closed perimeter as ordered XY vertices in `outlineMm` and the measured or CAD `thicknessMm` to extrude a board body. The rectangular envelope is the fallback. Footprint bodies and the view’s vertical scale are illustrative.
