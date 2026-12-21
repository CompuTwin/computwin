# Build and inspect a native design

[Set up the CLI](setup.md) from the same checkout as these examples.
Run the commands below from the repository root in that shell.
Already have a built model? [Give it to your coding agent](coding-agent.md#use-your-own-target).

## Read the minimal fabric

Open `examples/designs/minimal-leaf-spine/design.v` and its adjacent
`design.json` and `constraints.tcl`. The manifest names the top module `design`,
the source file, `libraries/devices`, `libraries/topologies`, and
`specifications/illustrative.json`. Paths in the manifest are relative to it.

This example has eight single-port computers, two 16-port leaves and one
16-port spine. Each leaf serves four computers and has four parallel links to
the spine. The source specifies eight 2,000 mm server cables and eight 8,000 mm
fabric cables: 16 external physical cables in total. The Tcl constraint binds
the first server's uplink to its specification's `nic0` physical port.

The specifications describe configured illustrative hardware, not a vendor
product. Their port modes, connector types and dimensions are authored example
facts. Do not use them as procurement specifications.

## Validate, build, inspect and analyze

```sh
computwin validate examples/designs/minimal-leaf-spine/design.v
computwin build examples/designs/minimal-leaf-spine/design.v -o /tmp/computwin-minimal.graph
computwin inspect /tmp/computwin-minimal.graph
computwin analyze /tmp/computwin-minimal.graph --reachability
computwin target brief /tmp/computwin-minimal.graph
```

`validate` reports checks. `build` writes the normalized `model.sqlite` in the
output directory. `inspect` prints the same model summary as JSON from the
project, output directory, or SQLite file. `analyze` evaluates compute reachability in the built graph. Review warnings even
when a command succeeds: the minimal example does not author endpoint geometry
sufficient to assess cable reach.
The brief shows the machine facts an agent can read. A successful build here
provides diagnostic evidence. Construction approval requires further checks.

Keep the graph directory together, including `trust/model.sqlite.json`, which
binds the persisted model's bytes. Inspecting a built model does not require
its HDL sources or the authoring tools.

## Follow the rack down to its chips

Read `examples/designs/rack-to-chip/design.v`, `design.json` and
`constraints.tcl`. This manifest uses the same libraries and illustrative
specifications as the minimal example. The `rt_computer_rack` module in
`libraries/topologies/rack.v` composes eight computers and two ToR switches.
Two spines are outside the rack. Each computer has two fabric connections;
each ToR has two links to each spine, giving 24 external cables.

The default four GPU-equipped computers each contain two GPU packages.
`libraries/devices/rack_components.v` models sockets, CPU packages and cores,
DIMMs and DRAM packages, NICs, storage and internal connections. GPU and DRAM
package capacities remain unknown where the specifications say so.

The Tcl file places the eight 2U computers at U1, U3, U5, U7, U9, U11, U13 and
U15, and the two 1U ToR switches at U39 and U40 in the illustrative 42U rack.
It also pins the first computer's first uplink to `nic0`. These are explicit
placements, not a packing result.

```sh
computwin validate examples/designs/rack-to-chip/design.v
computwin build examples/designs/rack-to-chip/design.v -o /tmp/computwin-rack.graph
computwin inspect /tmp/computwin-rack.graph
computwin analyze /tmp/computwin-rack.graph --reachability
```

## Follow it from the site down to the die

`examples/designs/site-to-die/design.json` is one physical model at every scale:
a site, a hall, two racks, each node a chassis with a PSU and a board, the
board's package, and the die, whose terminals are the ports of its own RTL
module (`rtl/st_core.v`). Containment is the module hierarchy, cables, cords,
and board traces are two-port modules between terminals, and power is a medium
on those connections.

```sh
computwin validate examples/designs/site-to-die/design.json
computwin build examples/designs/site-to-die/design.json --require-checked -o /tmp/computwin-s2d.graph
computwin validate /tmp/computwin-s2d.graph/model.sqlite --require-checked --format json
computwin ports /tmp/computwin-s2d.graph 'SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die'
computwin trace /tmp/computwin-s2d.graph \
  --from 'SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die/tx' \
  --to 'SITE/hall/row/racks[1]/rack/nodes[0]/node/board/pkg/die/rx'
computwin target describe /tmp/computwin-s2d.graph/model.sqlite
computwin target session /tmp/computwin-s2d.graph
```

`target session` prints a `ready` record and waits for JSON requests.
Press Ctrl+D on an empty line to end the session before continuing.

`validate` passes with three warnings. Power cords and the rack-to-rack cable
are single points of failure. Cable reach and rack placement are partly
unassessed. The die-to-die trace crosses three cable segments and 28
internal hops. The checked validation command reports the evidence level
for that validation. The default `target describe` reports diagnostic
authority and an unknown runtime for the programming view.

[Use this same model with your agent](coding-agent.md#use-your-own-target)
or try
[Fursoy](https://github.com/CompuTwin/computwin/blob/main/examples/designs/site-to-die-fursoy/README.md),
[XIAO UART](https://github.com/CompuTwin/computwin/blob/main/examples/designs/xiao-uart-cluster/README.md),
and [NanoDC mixed-media](https://github.com/CompuTwin/computwin/blob/main/examples/designs/nanodc-mixed-media/README.md).

## Check a routed board

CompuTwin checks routing; it does not bundle a router. The `site-to-die`
example carries a Specctra DSN board for the node. Write a route job from it,
then check the board's own copper against the job and the built system model:

```sh
computwin route job examples/designs/site-to-die/board/st-board.dsn -o /tmp/computwin-st-job.json
computwin route check /tmp/computwin-st-job.json examples/designs/site-to-die/board/st-board.dsn \
  --design /tmp/computwin-s2d.graph/model.sqlite
```

Expect four matched links. Also read the `Not assessed` lines. The board
file omits drill sizes, a clearance rule and width rules for four nets.
Check those constraints in the board design tool before relying on the
physical layout.

`computwin route run JOB BOARD --freerouting-jar PATH -o DIR` invokes a user-installed
Freerouting jar as a separate process and checks its output the same way; see the
[routing harness contract](https://github.com/CompuTwin/computwin/blob/main/docs/contracts/routing-harness.md).

## Open the desktop viewer

Install the desktop bundle or configure Godot 4 as described in
[desktop setup](https://github.com/CompuTwin/computwin/blob/main/apps/desktop/README.md). For source development,
`COMPUTWIN_GODOT` selects the Godot executable and `COMPUTWIN_DESKTOP_PROJECT`
selects this checkout's `apps/desktop` directory.

```sh
computwin view examples/designs/minimal-leaf-spine/design.v
computwin view examples/designs/rack-to-chip/design.v
```

Run one viewer session at a time and close it before starting the next.
`view` starts a loopback backend and launches the Godot desktop viewer.
Closing the app stops its backend. To run only the API for another client:

```sh
computwin view /tmp/computwin-minimal.graph --no-open --port 3001
```

Stop an API-only session with Ctrl-C. Edit Verilog, specifications or Tcl in
an external editor, validate again, and choose **Open design…** to rebuild from
disk. **Refresh** reloads the current session; it does not rebuild edited HDL.

Continue with the [agent CLI guide](https://github.com/CompuTwin/computwin/blob/main/docs/agent-cli-guide.md) for saved workspaces,
observations and review artifacts.
