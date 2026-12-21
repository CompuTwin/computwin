# Build and inspect a native design

[Set up the CLI](site/cli/docs/learning/setup.md) from the same checkout as
these examples. Run the commands below from the repository root in that
shell. For an [older prerelease](install.md#development-prereleases-from-github-releases),
stay with the examples shipped in that package.

For a coding exercise, [give your agent a machine and check its answer](site/cli/docs/learning/coding-agent.md).
You can also [connect an existing saved model](site/cli/docs/learning/coding-agent.md#use-your-own-target).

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
```

`validate` reports the design checks. The minimal example publishes one normalized
model, `model.sqlite`, its integrity seal, `trust/model.sqlite.json`, and its
authority record, `trust/authority.json`. This ordinary build has diagnostic
authority. `inspect` prints inventory and build evidence as JSON.
`analyze --reachability` uses the saved connections to evaluate reachability
between compute nodes. All 28 required pairs among the eight compute nodes
are reachable. The design leaves endpoint geometry unspecified, so cable
reach is unassessed.

Copy the entire build directory to retain the model, seal and authority for
source-free queries. Both `inspect` and `target` also accept the explicit
`model.sqlite` path with its seal in the same relative location. The
[agent CLI guide](agent-cli-guide.md#build-and-inspect) describes the supported
readers.

## First use by a coding agent

This session needs only the binary and `--help`. It builds the minimal design, reads the model
the way an agent chooses its next command, finds a device's ports, traces a path, queries one
device and asks for a guide with what the caller knows. Every line runs as written from the
repository root; the paths it prints are the paths the next command takes.

```sh
computwin build examples/designs/minimal-leaf-spine/design.v -o /tmp/computwin-first.graph
computwin target describe /tmp/computwin-first.graph
computwin ports /tmp/computwin-first.graph 'hosts[0]/server'
computwin trace /tmp/computwin-first.graph --from 'hosts[0]/server/nic0' --to 'hosts[7]/server/nic0'
cat > /tmp/computwin-first-context.json <<'EOF'
{"format":"computwin.caller-context.v1","isa":"rv32i","os":"bare metal","toolchain":"clang 17",
 "memory_interface":"memory-mapped, 32-bit","communication":"message passing"}
EOF
computwin target query /tmp/computwin-first.graph --operation inspect --arguments '{"entity":{"kind":"device","path":"hosts[0]/server"}}' --json
computwin target guide /tmp/computwin-first.graph --context /tmp/computwin-first-context.json
```

`describe` lists the hardware by path (`hosts[0]/server`); `ports` lists that device's port,
`hosts[0]/server/nic0`, with the Verilog port it comes from (`uplink`); `trace` takes those
paths. A path that does not exist lists the parts whose path ends with or contains what you
typed. `target query --help` prints each operation's arguments with an example.

The guide prints the context under its own heading, marked as supplied by the caller and
unverified, with its digest. The model still reports its runtime as unknown: a caller's claim is
never a model fact, and where it contradicts one the guide says so and the model fact stands.

A design outside the repository names the bundled libraries and specifications with the
`bundled:` prefix instead of a `../../..` path:
`"library_dirs": ["bundled:libraries/devices", "bundled:libraries/topologies"]` and
`"specifications": ["bundled:specifications/illustrative.json"]`.

## Power as connections, and what loses power

Power is authored like data: a source has power-out terminals, a load has power-in
terminals and a cord joins one to the other. The bundled parts are in `computwin library list
power` (a feed, a PDU with a current limit, a server PSU, a server and a switch with power
inputs, a cord and a rack). `computwin init --template dual-rack-power` writes a worked
example: two racks of dual-homed servers, each with two power inputs from two independent
feeds. Run from the repository root:

```sh
computwin init /tmp/computwin-power --template dual-rack-power
computwin validate /tmp/computwin-power/design.v
computwin build /tmp/computwin-power/design.v -o /tmp/computwin-power.graph
computwin library show rt_powered_server
computwin simulate /tmp/computwin-power.graph --fail-vertex feed_a
computwin simulate /tmp/computwin-power.graph --fail-vertex 'racks[0]/rack/pdu_a'
```

`validate` adds the power rows (`P1:DownstreamPowerBudget`, `P2:PowerLinkCompatibility`,
`P3:PowerLoadSourced`). Every server and ToR has two power inputs, one cord to each feed, so
`validate` shows no cord single-point-of-failure warning. `simulate --fail-vertex feed_a` lists
no loads that lost every source and, apart from them, the servers and ToRs that lost one
input and kept power through the other feed (lost redundancy, still connected). `computwin validate --help` explains how power
and the reachability domain that asks the question are authored; the template's
`design.v` and `constraints.tcl` show each step.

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

`examples/designs/site-to-die/design.json` is the one model at every scale: a site, a hall,
two racks, each node a chassis with a PSU and a board, the board's package, and the die, whose
terminals are the ports of its own RTL module (`rtl/st_core.v`). Containment is the module
hierarchy, cables, cords and board traces are two-port modules between terminals, and power
is a medium on those connections. Its manifest is `design.json`:

```sh
computwin validate examples/designs/site-to-die/design.json
computwin build examples/designs/site-to-die/design.json --require-checked -o /tmp/computwin-s2d.graph
computwin validate /tmp/computwin-s2d.graph/model.sqlite --require-checked --format json
computwin ports /tmp/computwin-s2d.graph 'SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die'
computwin trace /tmp/computwin-s2d.graph \
  --from 'SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die/tx' \
  --to 'SITE/hall/row/racks[1]/rack/nodes[0]/node/board/pkg/die/rx'
```

`validate` passes with three warnings (power cords and the rack-to-rack cable are single points
of failure, cable reach and rack placement are partly unassessed). `trace` runs from one die,
across board conductors and fiber cables, to the die in the other rack.

To hand the model to another agent, copy the output directory with its
SQLite model, seal, and any graph files recorded in the seal. The saved-model
validation command works without the design source or authoring tools.
Its JSON reports `authority.evidence_level` as `checked` and
`authority.policy_satisfied` as `true` when the release example passes.
The same workflow applies to
[Fursoy](../examples/designs/site-to-die-fursoy/README.md),
[XIAO UART](../examples/designs/xiao-uart-cluster/README.md), and
[NanoDC mixed-media](../examples/designs/nanodc-mixed-media/README.md).

## Check a routed board

CompuTwin checks routing; it does not bundle a router. The site-to-die example carries a
Specctra DSN board for the node. Write a route job from it, then check the board's own
copper against the job:

```sh
computwin route job examples/designs/site-to-die/board/st-board.dsn -o /tmp/computwin-st-job.json
computwin route check /tmp/computwin-st-job.json examples/designs/site-to-die/board/st-board.dsn \
  --design /tmp/computwin-s2d.graph/model.sqlite
```

The job lists the nets that must connect and binds the board by its SHA-256; `check`
prints `Links: 4 passed, 0 failed, 0 unassessed` and names what it could not assess.
`--design` also compares the routed copper with the board links in the saved model.
`computwin route run JOB BOARD --freerouting-jar PATH -o DIR` runs a Freerouting jar you installed
and checks each attempt the same way. The job, result and check formats are in the
[routing harness contract](contracts/routing-harness.md).

## Open the desktop viewer

Install the desktop bundle or configure Godot 4 as described in
[desktop setup](../apps/desktop/README.md). For source development,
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

Continue with the [agent CLI guide](agent-cli-guide.md) for saved workspaces,
observations and review artifacts.
