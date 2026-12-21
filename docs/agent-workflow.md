# Give an agent the machine facts it needs

For your first session, [give your coding agent a machine and a coding task](site/cli/docs/learning/coding-agent.md).
It includes a prompt, a reference result and a way to verify the code.
If your project already has a saved model, [use your own target](site/cli/docs/learning/coding-agent.md#use-your-own-target).

The [agent CLI guide](agent-cli-guide.md) covers how to build a native system
model, use `computwin target` for scoped facts, and use the Python
`computwin_topology` SDK when a task needs a persistent session or composed
queries. Keep large model artifacts on disk and pass only relevant results to
the agent. Implement the program and check its results independently.

Use the [CompuTwin learning path](wiki/learning-path.html) for step-by-step design
and programming examples, from hello world through the RISC-V hall and Life.

For [public datacenter and supercomputer designs](../examples/showcase/README.md),
start with one hardware question. For example, have the agent
[pack a 15-node job](../examples/designs/cray-ex-cabinets/README.md)
into the fewest chassis, excluding shared storage nodes. Or have it
[compare four decoder plans](../examples/llm-topology/README.md#plan-inference-on-a-vera-rubin-nvl72-rack)
and explain why a structural pass can coexist with a negative memory balance.

The capture workflow below uses a CLI target session to produce portable facts
for the Chapel and Julia examples. The editor uses its own CLI target session.

The [public fact and mapping contracts](../contracts/topology/README.md)
define identity scope, units, unknowns, outcomes and the fields a consumer
needs. Small committed examples are reproduced by the actual CLI and consumed
by the independent C reader. Start there when adding another language.

For editor-aware context, the VS Code extension additionally exposes
`memdev_get_code_context`. It returns source intent, resolved roles and machine
identity. Retrieve detailed topology with the target queries below. Each
session owns its snapshot and handles.

In VS Code, open a project with `memdev.json`, select its target profile and
resolve it using CompuTwin's commands. Open the source and use CompuTwin Code
Context, or call the extension's `memdev_get_code_context` tool with that file
and selection. The response includes current source, binding/intent and
explicit unavailable states. See the [M3 context contract](M3-architecture-and-capabilities.md)
for inputs and [`annotated_compute.py`](../examples/python-intent/annotated_compute.py)
for static Python annotations. After editing a machine, reload/resolve the
target; after editing code, request current code context. Source annotations
express intent and do not perform runtime placement.

## Run the capture command

Run `npm ci` and `npm run build:core` in the source checkout. Set
`COMPUTWIN_PRODUCER` to the directory containing `bin/computwin`, for
example the prepared toolkit's `producer` directory. Build the NUMA design
and capture its configured membership with the same executable.

```sh
"$COMPUTWIN_PRODUCER/bin/computwin" build examples/designs/numa/design.v -o /tmp/computwin-numa.graph
node scripts/capture_machine.mjs \
  --bundle "$COMPUTWIN_PRODUCER" \
  --machine /tmp/computwin-numa.graph/model.sqlite \
  --root /tmp/computwin-numa.graph \
  --owner host \
  --scratch /tmp/computwin-numa-capture-scratch \
  --out /tmp/computwin-numa-facts.json \
  --numa-facts
```

Keep `trust/model.sqlite.json` beside the database under the graph directory.
The command starts `computwin target session`, resolves the definition, walks every
component page, inspects the components and releases its session. It writes a
portable membership view plus a `.capture.json` transcript of native requests
and responses. The view selects known CPU/memory membership without planning
a workload. It runs in Node using the shared target client.

Omit `--numa-facts` for the full capture. Use `--kind rack` for compute/rack
membership or `--kind nvl` for devices and physical connections; set `--owner`
to the desired configured subtree. No physical route or measured bandwidth is
inferred from a cable. Unknowns and native authority remain visible in captures. For
an exact standalone device, use `--kind device --owner 'Lab/FillIn/node0/accelerator'`
and `--include-components` when GPU facts are needed. Device mode inspects the
explicit device and its connections while leaving absent rack/host facts unknown;
it never selects a hierarchy by splitting the owner path.

The prepared toolkit includes `capture_machine.mjs` at its root and supplies
its Node dependencies. Node 22.19 or later is required.

## Query the target directly

An agent can open `computwin target session /tmp/computwin-numa.graph` for a
sequence of paged queries. The ready response identifies the snapshot.
`computwin target session --help` gives the request envelope and a runnable example.

| Step | Session operation | Information used |
|---|---|---|
| Identify | `describe` | Source, snapshot identity and available machine facts |
| Enumerate | `list` | Snapshot, `kinds: ["internal_component"]` and exact `owner_path`. Follow `next_cursor`. |
| Inspect | `inspect` | Returned entity, property values, units, evidence and source references |
| Follow relations | `connections` | Explicit incident connections. Follow `next_cursor`. |
| Finish | `close` | Releases the session and its handles |

For the NUMA example, inspect `component_kind`, `configured_numa_domain_id`,
and `configured_numa_socket_id`. Group CPU and memory component references by
their explicit domain/socket membership. Keep the owner path with component
IDs. Do not derive membership by parsing display names.

Properties have a `state` of `known` or `unknown`. An unknown is not zero or an
inferred measurement. The stencil example needs known CPU/memory membership;
it does not need measured latency or bandwidth. The raw contracts are checked
in under `contracts/development/v1/`.

## A useful agent instruction

> Inspect this machine through the CLI, SDK or capture command.
> Implement the 27-point stencil in Chapel or Julia using its configured domain
> and socket membership. Use the workload dimensions to choose partition
> placement that minimizes directed packed halo payload. Keep the kernel's
> numerical behavior unchanged. Show the queried facts, chosen mapping and
> assumptions. Run the baseline and candidate, compare every result, and repeat
> with the interleaved-membership definition. Report actual physical placement
> only if it has been observed.

The runnable result is in `examples/portable-stencil`. Both implementations
read a documented JSON fact view and derive their own plans. No precomputed
Python placement is supplied. Workload dimensions are explicit inputs; the
machine model alone does not determine the best plan.

For example, the eight-domain machine has four domains on each socket. A
64×8×8 partition has smaller x-normal faces than z-normal faces. An agent can
therefore pair ranks with configured domains so the smaller halo crosses the
socket boundary, while preserving the domain populations and numerical
kernel. The example verifies 37,440 → 5,184 defined bytes per multiply, then
reports zero improvement for an already-optimal membership. Those facts
support the code's partition mapping; they do not assert a target speedup.

The recorded local workflow used a terminal-capable coding agent to inspect the
built model through `computwin target session` and implement the programs. VS
Code tool invocation is also verified independently. Direct tool discovery in
other named assistant hosts remains host-specific qualification, not implied by
these results.
