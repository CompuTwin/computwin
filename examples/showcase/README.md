# Public machines and programming targets

For a guided first session, [give your coding agent a machine and a task](../../docs/site/cli/docs/learning/coding-agent.md).
Use the [CLI from the same checkout](../../docs/site/cli/docs/learning/setup.md) as the examples below.

Start with a question a program has to answer. Each example builds the
same kind of sealed system model from Verilog and an adjacent manifest.
Its README separates published specifications, derived counts, configured
choices and unknowns. Public documentation was consulted on 2026-12-13.
Architecture guides describe particular revisions and configurations.
A real installation or scheduler allocation can differ.

## Choose a model

| Question | Runnable example | What to inspect |
| --- | --- | --- |
| How many accelerators, memory pools and CPU cores belong to one node? | [Eight supercomputer nodes](../designs/hpc-node-comparison/README.md) | Frontier, LUMI-G, Aurora, El Capitan, Alps, Summit, Jaguar, CM-5 |
| How many chassis could hold a 15-node job? | [Cray EX cabinets](../designs/cray-ex-cabinets/README.md) | Four sites, node locality, shared Rabbit storage and a Python placement example |
| Do neighboring nodes share a switch? | [LUMI-G group](../designs/lumi-g-group/README.md) | 124 or 126 nodes, 32 switches, two ways to bind four interfaces and a query from a GPU module to its fabric port |
| Can I reuse a binary or a memory estimate on another VM? | [Cloud accelerators](../designs/cloud-accelerator-nodes/README.md) | Six EC2 P-series profiles and Azure ND H100 v5, with provider units and unresolved capacity |
| Does a GPU position select the same leaf across hosts? | [DGX B200 SuperPOD](../designs/nvidia-dgx-b200-superpod/README.md) | 31 workers, two support endpoints, UFM links, OSFP-to-GPU ordering |
| Does a rack-local collective follow the same path as an Ethernet message? | [Vera Rubin NVL72](../designs/vera-rubin-nvl72/README.md) | 216 GPUs, 7,776 NVLink attachments and two independent Ethernet planes |
| Can a 405B decoder fit on two GPUs per replica? | [Rubin inference plan](../llm-topology/README.md#plan-inference-on-a-vera-rubin-nvl72-rack) | Node capture, Python rank assignment and per-GPU balances for four tensor-parallel widths |
| Does changing the remote neighbor require more fiber? | [Meta Prometheus BAG](../designs/meta-prometheus-bag/README.md) | A Catalina pair, one Clemente rack and two permutations of 16 regional circuits |
| What changes when an allocation no longer spans a cube? | [Google TPU7x Ironwood](../designs/ironwood-tpu7x/README.md) | 4–64 chips, two addressable chiplets per package and conditional optical wraps |
| What is a direct peer across racks? | [AWS Trainium3](../designs/trainium3-ultraserver/README.md) | 64-chip and 144-chip UltraServers, local switches and paired cross-rack links |
| Why pad a leading dimension? | [CRAY-1](../designs/cray-1-vector/README.md) | Eight or sixteen memory banks, check bits, vector registers and a Node client for strides |
| Which address bit changes across a link? | [Connection Machine CM-2](../designs/cm-2-subcube/README.md) | Six-dimensional subcube, 16 data processors per router |
| Can a distant array index be a one-step neighbor? | [Cray T3E](../designs/cray-t3e-torus/README.md) | Wrapped three-dimensional processor grid |
| Does rank order keep a stencil's six neighbors close? | [Map a periodic stencil](#map-a-periodic-stencil) | Compare Cray T3E and Ironwood from the actual links in each saved model |
| How do ASICs map to a midplane? | [IBM Blue Gene/L](../designs/blue-gene-l-midplane/README.md) | 512 compute ASICs, two cores apiece and an 8 × 8 × 8 partition |
| What disappears in a three-dimensional projection? | [Fugaku Tofu D](../designs/fugaku-tofu/README.md) | 192 nodes in six dimensions, two open axes and four wrapped axes |
| Can two radial fabrics serve a spherical payload? | [2 GW space datacenter](../designs/space-datacenter-2gw/README.md) | 32 oriented pods, two central fabrics, power and latency checks, per-face heat balance |

## Ask the same question in the CLI and SDK

Run the examples from the checkout or development toolkit root. Use
Python 3.11 or newer for the client examples. A saved graph can be
queried without running the Verilog toolchain again.

- In a checkout, install the [pinned authoring tools](../../tools/verilog/README.md),
  run `cargo build --locked -p fabric-cli` and prepend `$PWD/target/debug` to `PATH`.
- In a [development toolkit](../../docs/install.md), prepend `$PWD/producer/bin`
  to `PATH`. In a virtual environment run
  `python3 -m pip install --no-index wheels/computwin_topology-*.whl`.
  Omit the `PYTHONPATH` prefixes below. The wheel and client examples
  ship in the toolkit. The native CLI package alone includes the designs
  under `share/computwin/examples/designs`.

```sh
d=examples/designs/hpc-node-comparison
g=/tmp/compute-nodes.graph
computwin build "$d/design.v" -o "$g"
computwin validate "$g" --sources "$d/design.v" --format json
computwin target brief "$g" --json
computwin target guide "$g" --json
computwin target query "$g" --operation list --arguments \
  '{"kinds":["internal_component"],"owner_path":"frontier","include_properties":true,"page_size":100}' --json
computwin target inspect "$g" --entity \
  '{"kind":"internal_component","owner_path":"el_capitan","component_id":"sockets[2]/shared_memory"}' --json
PYTHONPATH=python/computwin_topology/src python3 examples/showcase/node_resources.py \
  "$g" frontier lumi_g el_capitan
```

- **Use the owner.** The Frontier list has 28 rows, including four GPU
  packages, eight dies and eight L3 groups. [Match each package to its
  CPU domain](../designs/hpc-node-comparison/README.md#which-cpu-should-feed-a-gcd).
  The El Capitan query gives 137,438,953,472
  bytes and configured NUMA domain `d2`. Equal part IDs in two owners
  do not make them the same installed part.
- **Use the snapshot.** [node_resources.py](node_resources.py) uses
  Python 3.11+ and the [Python SDK](../../python/computwin_topology/).
  It follows cursors in one session and joins groups by specification
  digest. It keeps the fingerprint, source revision, owner-local IDs,
  units and reasons for unknowns. With `--executable` or `COMPUTWIN_BINARY`
  it can use a development CLI directly. [placement.py](../designs/cray-ex-cabinets/placement.py)
  uses typed ancestors to group compute nodes by chassis. For the Node client see
  [stride.mjs](../designs/cray-1-vector/stride.mjs).
- **Use the right evidence.** The examples provide diagnostic hardware
  evidence. Installed capacity differs from available capacity. An absent
  runtime contract leaves rank placement, accelerator ordinals and
  allocations unknown. A configured path can guide a measurement plan.
  Keep results from the actual allocation separate. See the
  [target CLI guide](../../docs/agent-cli-guide.md#query-a-target-for-code-development).
- **Read the findings.** A passing validation can include warnings and
  unassessed properties. Check `summary` and `checks` in the JSON.
  `authored_replay.unsupported_clauses` lists constraints outside the
  separate clause replay. A reachability or placement rule can appear
  there even when its engineering check ran. Keep the manifest and its
  dependencies for `--sources`.

## Compare variants without editing the design

Hold the node count and endpoints fixed. The [LUMI-G example](../designs/lumi-g-group/README.md)
uses two published descriptions of how a blade connects to its switches.
The default `PAIRED=1` sends the first interface on each node to a
different switch. Try `PAIRED=0` with the same pair of ports.

```sh
scratch=$(mktemp -d /tmp/lumi.XXXXXX)
python3 - "$scratch" <<'PY'
import json, os, sys
from pathlib import Path

source = Path("examples/designs/lumi-g-group/design.json").resolve()
out = Path(sys.argv[1]).resolve() / "design.json"
model = json.loads(source.read_text())
model["parameters"]["PAIRED"] = 0
for key in ("sources", "specifications", "constraints"):
    model[key] = [os.path.relpath(source.parent / name, out.parent) for name in model[key]]
out.write_text(json.dumps(model, indent=2) + "\n")
PY
blade='rack/chassis[0]/assembly/blades[0]'
for input in examples/designs/lumi-g-group/design.json "$scratch/design.json"; do
  g="$scratch/$(basename "$(dirname "$input")").graph"
  computwin build "$input" -o "$g"
  computwin validate "$g" --sources "$input" --format json
  computwin reach "$g" "$blade/positions[0]/node/nic0" "$blade/positions[1]/node/nic0"
done
```

Look for seven edges through two switches on the first run and four
through a shared switch on the second. Keep the manifest with each
graph for source checks. The example above rewrites the three lists of
relative file paths used by these designs. [Trainium3](../designs/trainium3-ultraserver/README.md)
also needs shared sources when changing `GEN`. The examples with `SPREAD`,
`BANKS` and `COLUMNS` can be copied as whole directories.

## Reading a logical path

`computwin reach GRAPH FROM TO` returns installed edges in order.
Pass terminal paths to it, quoting brackets in the shell. A `satisfied`
answer is one witness. An `unknown` answer alone cannot establish
disconnection, redundancy or a particular application route.

The CM-2, T3E, Blue Gene/L, Fugaku, Ironwood and Trainium3 models use
[shared adapters](../../libraries/devices/parallel_machine.v). Each
processor site has an injection point and a forwarding vertex. Between
two distinct processors with `d` network links on the route, count
two injections, `d` network links and two internal steps at each of
`d + 1` forwarding vertices. That gives **`3d + 4` witness edges**.
A one-step neighbor has seven. For Trainium3 count the intervening
NeuronSwitch traversals too. A shortest witness cannot predict adaptive
routing, collective schedules or effective bandwidth.

[Logical connector and cable records](../../specifications/configured/parallel-machines.json)
use 1 mm optical stock and LC duplex ends as stand-ins. Those names let
the model check connectivity and leave rates unknown. Disregard their
length, material and optics for procurement or timing. A single injection
can appear as an attachment bridge. Missing physical port geometry can
leave cable reach unassessed. The separate DGX, Rubin, BAG and space
examples use their own cable assumptions.

## Map a periodic stencil

Both [Cray T3E](../designs/cray-t3e-torus/README.md) and
[Ironwood](../designs/ironwood-tpu7x/README.md) have a 4 × 4 × 4 example
with six neighbors per processor. Give each network endpoint one rank and
each rank one grid block. A seven-point stencil sends a face to each of its
six neighbors, including across the periodic boundaries. That gives 384
directed messages per exchange. Does numbering the processors in order put
each message on a single network link?

```sh
scratch=$(mktemp -d /tmp/stencil.XXXXXX)
for machine in cray-t3e-torus ironwood-tpu7x; do
  g="$scratch/$machine.graph"
  computwin build "examples/designs/$machine/design.v" -o "$g"
  PYTHONPATH=python/computwin_topology/src python3 examples/showcase/torus_halo.py \
    "$g" > "$scratch/$machine.json"
  python3 -c 'import json, sys; print(json.load(sys.stdin)["messages_by_hops"])' \
    < "$scratch/$machine.json"
done
```

| Mapping | One hop | Two hops | Four hops | Total link traversals |
| --- | ---: | ---: | ---: | ---: |
| Cray T3E, processing element order | 384 | 0 | 0 | 384 |
| Ironwood, host then chip order | 192 | 128 | 64 | 704 |
| Either machine, coordinates from the links | 384 | 0 | 0 | 384 |

Look at ranks 4 and 8, a positive Y step in X-fastest order. With four
chips per host, numbering by host puts them at (2,0,0) and (0,2,0).
The recovered coordinates put them at (0,1,0) and (0,2,0). Compare the
two witnesses on Ironwood. They have 16 and seven graph edges respectively.

```sh
g="$scratch/ironwood-tpu7x.graph"
computwin reach "$g" 'hosts[1]/chips[0]/node/local' 'hosts[2]/chips[0]/node/local'
computwin reach "$g" 'hosts[0]/chips[2]/node/local' 'hosts[2]/chips[0]/node/local'
```

[torus_halo.py](torus_halo.py) uses a frozen Python target session,
follows the device and connection cursors and verifies the snapshot
before printing. It pairs the signed ports in the [shared lattice](../../libraries/topologies/torus_lattice.v),
walks the three rings and checks every grid neighbor against the recorded
links. A smaller Ironwood mesh has open boundaries and fails this test.
For a larger case use the [Blue Gene/L midplane](../designs/blue-gene-l-midplane/README.md)
on the cluster.

The JSON gives a candidate `device` and `xyz` for each rank. An Ironwood
rank represents a package here. Its two chiplets share an endpoint.
The comparison counts shortest inter-router paths for equal-sized messages.
It excludes local injections, contention, runtime placement and timing.
For numerical execution with a different stencil and memory model, see
the [portable 27-point stencil](../portable-stencil/README.md).

## Large configured comparisons

Run these on the cluster as described in
the [repository guidelines](../../AGENTS.md). Pass a `design-population.json`
manifest directly to `computwin build`. The classic examples expand
the teaching partitions to the published processor counts. The four
Dragonfly examples retain the configured patching, optical stock and
rack layout rules. The default `design.json` files remain available
for comparison.

| Alternative manifest | What changes | What stays configured |
| --- | --- | --- |
| [CM-2](../designs/cm-2-subcube/design-population.json) | All 12 router address bits, 65,536 bit-serial processors | One injection per 16 processors |
| [Cray T3E](../designs/cray-t3e-torus/design-population.json) | 8 × 32 × 8, with the long axis on Y and a 76-edge bound | X-fastest enumeration, logical connections |
| [Aurora](../designs/showcase-aurora/design-population.json) | 166 compute groups of 64 nodes, two global links per pair | Compute fabric only, generic fiber even for local links |
| [Frontier](../designs/showcase-frontier/design-population.json) | 77 groups of 128 nodes | Extends the earlier global link rule to 77 cabinets |
| [El Capitan](../designs/showcase-el-capitan/design-population.json) | 90 groups of 128 nodes | One group per cabinet assumed, four links per pair |
| [LUMI-G](../designs/showcase-lumi/design-population.json) | 23 groups of 124 nodes and one of 126 | Four links per pair, no CPU-only partition |

The [cabinet study](../designs/cray-ex-cabinets/README.md) answers a
different question about physical packing and shared storage. Its
paths and the network studies' paths belong to separate snapshots.
The guides below give the source links and scope of each reconstruction.

| Network family | Configured projects |
| --- | --- |
| Dragonfly | [Alps](../designs/showcase-alps/README.md), [Aurora](../designs/showcase-aurora/README.md), [El Capitan](../designs/showcase-el-capitan/README.md), [Frontier](../designs/showcase-frontier/README.md), [LUMI-G](../designs/showcase-lumi/README.md) |
| Grids and hypercubes | [Blue Gene/L](../designs/showcase-blue-gene-l/README.md), [CM-2](../designs/showcase-cm-2/README.md), [Cray T3E](../designs/showcase-cray-t3e/README.md), [Fugaku](../designs/showcase-fugaku/README.md), [Jaguar](../designs/showcase-jaguar/README.md) |
| Trees and planes | [CM-5](../designs/showcase-cm-5/README.md), [Colossus](../designs/showcase-colossus/README.md), [Summit](../designs/showcase-summit/README.md) |
| Datacenter design studies | [AWS EFA](../designs/aws-efa-inspired/README.md), [Azure AI](../designs/azure-ai-inspired/README.md), [Google Jupiter](../designs/jupiter-source/README.md), [Meta F16](../designs/meta-f16-inspired/README.md), [Meta DSF](../designs/meta-dsf-inspired/README.md), [DGX H100](../designs/nvidia-dgx-h100-superpod/README.md), [GB200](../designs/gb200-16rack/README.md), [GB300](../designs/nvidia-gb300-ai-factory-2su/README.md) |
