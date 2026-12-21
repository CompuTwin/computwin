# Read the minimal leaf-spine design

The runnable source is `examples/designs/minimal-leaf-spine/design.v`.
Its `design.json` selects top module `design`, the device and topology libraries,
`specifications/illustrative.json` and `constraints.tcl`.

The top instantiates two `rt_leaf16` modules and one `rt_spine16`. A generate
loop creates eight `rt_server` instances. The first four connect to the first
leaf, and the remaining four connect to the second. Each server has one
2,000 mm `rt_fiber` cable. These lengths are authored example facts.

A concatenation selects ports 8 through 11 on each leaf. The
`rt_leaf_spine_links` instance connects these to eight spine ports, with two
leaves, one spine and four links per pair. Those eight cables are 8,000 mm long.
The resulting design has 16 external physical cables.

The Tcl file requires `nic0` on the first server's uplink. It does not create
an extra port or provide endpoint geometry. Cable reach remains unassessed
when the required physical facts are absent.

Run the complete [quickstart](../learning/getting-started.md) to inspect these
objects in JSON and in the Godot desktop viewer. When changing a design, keep
module widths, specification interfaces and connection counts consistent;
validate before building the new result.
