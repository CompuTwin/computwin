# Topology-informed LLM training and inference

This example uses **CompuTwin target sessions** to generate
parallel rank plans, then runs a small PyTorch causal transformer to validate
training and autoregressive inference. No model weights are downloaded.

| Example | Configured model | Hardware plan | Communication |
|---|---|---|---|
| Training | 70B-class GQA decoder, 68.98B calculated parameters | Two NVL72 compute racks; requires exact GPU components and explicit forwarding; TP stays inside each connected domain | TP within each NVLink-connected domain; DP gradient collectives span the external fabric when replicas do |
| Inference | 405B-class GQA decoder, 405.85B calculated parameters | One NVL72 compute rack; replicas are the connected domain's placement units divided by the tensor-parallel degree | TP stays within the rack's connected domain; replicas have no gradient synchronization |

The plan consumes exact internal GPU components, captured fabric bindings,
logical NVLink links and explicit ASIC forwarding. `configured_gpu_count` checks
component completeness. It never creates GPU slots. GPU capacity is unknown on
the baseline NVL72 projects. The [Rubin example](#plan-inference-on-a-vera-rubin-nvl72-rack)
provides it per package. The illustrative GPU capture under `contracts/topology/examples`
separately authors capacities and runtime identifiers. Missing components or
forwarding facts return `unsupported` with the required field; CUDA UUIDs,
hostnames and ordinals remain unknown unless actually provided.

Training shards Q/K/V projections, attention output, SwiGLU projections and the
output head with PyTorch tensor parallelism. Embeddings and RMSNorm parameters
remain replicated within TP groups. Data-parallel replicas average gradients.
The example does not claim FSDP or optimizer-state sharding. Inference performs
causal prefill and cached token decoding with grouped-query attention and rotary
positions. KV caches are local to the tensor-parallel KV heads.

For a smaller inference planning walkthrough, `model-8b-inference.json` supplies
illustrative dense GQA shapes with one concurrent sequence. It is metadata, not
a checkpoint, and its activation/workspace values are estimate inputs. The
[wiki inference guide](../../docs/wiki/inference-optimization.html) uses it to
generate vLLM and llama.cpp recipes and compare connected and independent GPUs.

## Capture the configured topology and generate plans

From the repository root, build the Node client with `npm run build:core`.
Put the pinned HDL toolchain on `PATH` for the model build and set
`COMPUTWIN_CLI_BIN` to the absolute path of the `computwin` executable.
The capture opens the saved `model.sqlite` through that executable.

```sh
"$COMPUTWIN_CLI_BIN" build examples/designs/nvl72-two-racks/design.v \
  -o /tmp/llm-training.graph
node examples/llm-topology/capture.mjs \
  --executable "$COMPUTWIN_CLI_BIN" \
  --root /tmp/llm-training.graph \
  --machine /tmp/llm-training.graph/model.sqlite \
  --owner DC/HALL/ROW_0 --scratch /tmp/llm-training-scratch \
  --out /tmp/llm-training-topology.json

python3 -B examples/llm-topology/planner.py /tmp/llm-training-topology.json \
  --mode training > /tmp/llm-training-plan.json
```

The source client implements the same plan. From a checkout with the facts package installed:

```sh
python3 -m examples.workloads infer /tmp/llm-training-topology.json \
  --mode training \
  --model examples/llm-topology/model-70b.json \
  --assumptions examples/llm-topology/configured-gpus.json \
  --launch-map /tmp/llm-training-launch.json
```

`--launch-map` writes `computwin-launch-mapping-v1` when the status is `planned`.
Each rank retains `owner_path`, `component_id`, `rack_id`, and `capacity_bytes`
alongside logical rank coordinates. `host` and `cuda_ordinal` stay null until
captured explicitly; ordinal facts belong to the GPU component. Missing
`connections` is unsupported; an explicitly empty set leaves every exact GPU
independent. Two-rack scope membership follows captured parent references.

For inference, build `examples/designs/nvl72-one-rack/design.v`, capture its
`model.sqlite` with owner `DC/HALL/ROW_0/RACK_0`, then use `--mode inference`.
The default models are `model-70b.json` for training and `model-405b.json` for
inference.

In a prepared development toolkit, `node capture_machine.mjs --bundle
"$PWD/producer" --kind nvl --include-components` captures the same facts.
Pass `--machine`, `--root`, `--owner`, `--scratch` and `--out` as in the
Rubin example below. In a source checkout the helper lives under `scripts/`.
`--kind rack` omits connections and is for inventory. `--kind numa`
and `--numa-facts` retain the independent stencil workflow.

Capture traverses inventory and incident-connection cursors, retains source
evidence and exact requests/responses, releases its snapshot and closes the
owned server. Cable IDs deduplicate incident records from opposite endpoints.

The plan includes each logical rank's exact owner/GPU component, TP groups, DP groups,
external tray cable attachments, source/snapshot and explicit assumptions.
`--tp` can select another head-compatible degree. The default picks the largest
degree that fits the largest connected domain and divides the attention
dimensions. This is an example grouping policy. Throughput is a hardware-run
measurement. GPUs without declared NVLink reachability stay in separate domains;
sharing a device owner does not establish connectivity. With no declared links,
the automatic degree is 1 and each exact GPU is its own replica. Pipeline
parallelism stays 1.
The planner does not place a tensor-parallel group across domains and does not
manufacture connectivity.

## Plan inference on a Vera Rubin NVL72 rack

Use the [three-rack scalable unit](../designs/vera-rubin-nvl72/README.md)
to answer a narrower question. How many independent replicas of the
[405B decoder](model-405b.json) could share one rack while keeping each
tensor-parallel group on NVLink and its memory estimate within capacity?

Use the Node build and HDL setup above. Run the full build and capture
on the cluster. The subsequent Python
commands also work offline with a copy of `rubin.json`.

```sh
g=/tmp/rubin.graph
"$COMPUTWIN_CLI_BIN" build examples/designs/vera-rubin-nvl72/design.v -o "$g"
node examples/llm-topology/capture.mjs \
  --executable "$COMPUTWIN_CLI_BIN" --root "$g" --machine "$g/model.sqlite" \
  --owner 'unit/compute[0]/rack' --scratch /tmp/rubin-scratch \
  --out /tmp/rubin.json

export PYTHONPATH=python/computwin_topology/src
python3 -B -m examples.workloads infer /tmp/rubin.json \
  --mode inference --model examples/llm-topology/model-405b.json --tp 8 \
  --launch-map /tmp/rubin-launch.json > /tmp/rubin-plan.json
python3 -B examples/llm-topology/validate.py /tmp/rubin.json \
  --plan /tmp/rubin-plan.json
```

For the [development toolkit](../showcase/README.md#ask-the-same-question-in-the-cli-and-sdk),
use the following build and capture commands from the toolkit root.
Then run the same Python commands with the installed wheel and omit
the `PYTHONPATH` export. The capture also writes `rubin.json.capture.json`
with the session transcript.

```sh
g=/tmp/rubin.graph
"$PWD/producer/bin/computwin" build examples/designs/vera-rubin-nvl72/design.v -o "$g"
node capture_machine.mjs --bundle "$PWD/producer" --root "$g" \
  --machine "$g/model.sqlite" --owner 'unit/compute[0]/rack' \
  --kind nvl --include-components --scratch /tmp/rubin-scratch --out /tmp/rubin.json
```

The 27 captured devices include 18 compute trays and nine switch trays.
The planner groups the 72 GPU packages into one NVLink domain. Each rank
has an `owner_path` and a `component_id`, such as `gpus[0]/chip` within
`unit/compute[0]/rack/hosts[0]/node`. Each GPU contributes 288,000,000,000
bytes of configured capacity. Leave out `--assumptions` to see the balances
against these component facts alone.

Repeat with each `--tp` below. The decoder uses eight concurrent sequences
of 8,192 tokens each, two bytes per weight and two bytes per cache element.
All sizes are decimal GB per GPU, rounded to two places.

| GPUs per replica | Replicas in rack | Estimated use | Remaining |
| ---: | ---: | ---: | ---: |
| 1 | 72 | 851.53 | −563.53 |
| 2 | 36 | 430.87 | −142.87 |
| 4 | 18 | 220.54 | +67.46 |
| 8 | 9 | 115.38 | +172.62 |

All four plans pass the structural validator. An agent should also check
`memory.devices[].configured_remaining_bytes` for **every rank**. A negative
value rules out the plan under these estimates. A null value needs more
evidence. Four GPUs per replica gives the most replicas here with a
nonnegative balance. Eight leaves more headroom. The launch map still has
null `host` and `cuda_ordinal` fields. Runtime placement, peak allocations
and tokens per second require measurements.

To check that boundary, ask the recipe generator what it can launch.
Expect `unsupported` and exit code 2. Each of the nine replicas is
missing both runtime fields for each of its eight ranks.

```sh
python3 -B -m examples.workloads launch /tmp/rubin-launch.json --model example-405b
```

The [C/MPI reader](../mpi-mapping/README.md#inspect-a-rubin-rack)
can independently inspect all 72 assignments using one process.

## Run actual distributed PyTorch locally

Existing PyTorch 2.10.0 on Ada supplies the CPU/Gloo runtime used here. From the
repository root:

```sh
GLOO_SOCKET_IFNAME=lo0 PYTHONDONTWRITEBYTECODE=1 python3 -m torch.distributed.run \
  --standalone --nnodes=1 --nproc-per-node=4 \
  examples/llm-topology/run.py training --plan /tmp/llm-training-plan.json
```

Use `inference --plan /tmp/llm-inference-plan.json` for cached inference.
On Linux, use its loopback interface name instead of macOS `lo0`.

These are four **real local processes**, using two tensor-parallel ranks and
two data-parallel/inference replicas. They project selected planned groups onto
a tiny two-layer decoder (32 hidden dimensions, four query heads, two KV heads,
64-token vocabulary). Training selects a group from each configured NVLink
domain before selecting further replicas, so its two-rack projection preserves
the cross-domain DP arrangement. They do not instantiate the 70B/405B weights or execute
on the modeled GPUs. Training checks averaged loss and every parameter after
AdamW against the unpartitioned reference. Both modes compare prefill logits
and three cached decode steps against full-prefix reference inference.

The actual adapter in `decoder.py` uses `parallelize_module` with Colwise and
Rowwise styles and a `DeviceMesh`; it is not an arithmetic-only simulation.
The PyTorch [2.10 TP API](https://docs.pytorch.org/docs/2.10/distributed.tensor.parallel.html)
documents these styles and its experimental status. No target checkpoint loader,
NCCL launcher, pipeline parallel engine or inference serving scheduler is claimed.

## Memory and network information for a coding agent

The training plan estimates weights, gradients, Adam states, master weights,
activations and workspace separately. With the supplied assumptions it totals
**169.64 GB per GPU** when the selected tensor-parallel degree is 8. It does not
divide optimizer memory by the data-parallel degree, because the example uses
replicated optimizer state across data-parallel replicas.

Inference estimates **105.15 GB weights + 4.23 GB KV cache + 6 GB
activation/workspace per GPU**, totaling **115.38 GB**. The cache calculation is:

```text
2 (K,V) × layers × local KV heads × head dimension
× bytes per element × context tokens × concurrent sequences
```

The **180 GB** figure is the `gpu_memory_bytes` estimate input in
`configured-gpus.json`. The plan records it as `estimate_capacity_bytes`.
`memory.devices` records each selected rank's configured capacity and balance,
with unknown values left null. The shared `configured_capacity_bytes` and
`configured_remaining_bytes` summaries stay null unless all selected ranks
report the same known capacity. Each exported launch rank retains its own
`capacity_bytes`; heterogeneous capacities remain usable.
A known capacity that the estimate exceeds is a reported negative balance, and
the plan stays `planned`. Activation and workspace figures are authored
estimates. These estimates do not establish that a framework or checkpoint fits
during peak allocation.

The native transcript identifies logical NVLink links and external tray attachments.
It does not supply effective bandwidth, congestion, end-to-end external routing
or NIC-to-OS mappings. A coding agent can therefore keep TP groups local,
identify cross-rack gradient traffic, and request the specific missing facts
before predicting performance or constructing an actual deployment.

The [NVIDIA NVL72 reference](https://www.nvidia.com/en-us/data-center/gb200-nvl72/)
describes a 72-GPU NVLink domain. Our copied machine definitions retain the
existing authored Aria 800G/four-plane fabric configuration; those external
network values are not claims about every vendor NVL72 rack. Aggregate vendor
bandwidth is not substituted for an individual link or observed collective rate.

## Validate code against a machine we do not own

Use three complementary checks: inspect the proposed plan against the captured
configured topology, execute the actual full-size decoder on metadata-only
tensors, and compare the parallel implementation numerically with a reference
on a small CPU problem. These establish specific properties without requiring
the modeled GPUs.

```sh
python3 -B examples/llm-topology/validate.py /tmp/llm-training-topology.json \
  --plan /tmp/llm-training-plan.json --code-shapes
```

The plan checker verifies GPU accounting, rank identities, domain-local TP,
tensor divisibility, mesh/group consistency and corresponding-shard DP groups.
It checks a supplied plan directly; it does not regenerate a plan and compare
it with itself. Failures are offline test results, not new runtime admission
rules. Memory balances remain reports, including negative values.

`--code-shapes` requires PyTorch. It constructs the actual decoder at the
declared 70B/405B dimensions using the
[PyTorch meta device](https://docs.pytorch.org/docs/2.10/meta.html), which stores
tensor metadata without tensor data. Training exercises forward/backward and
gradient shapes; inference exercises prefill and three cached decode steps.
This trace is unpartitioned. It does not claim full-size TP execution or
numerical equivalence from metadata alone.

Run the repeatable offline suite with explicit existing captures:

```sh
node tests/acceptance/llm-topology/model-validation.mjs \
  --training-capture /tmp/llm-training-topology.json \
  --inference-capture /tmp/llm-inference-topology.json
```

For a supplied capture it validates every head-compatible tensor-parallel degree
that fits the resolved domains, one full-size metadata trace per mode at the
degree the capture selects, and real CPU comparisons at TP=1 and TP=2. The CPU
world is four processes when the plan has that many ranks, and fewer when it
does not. It also runs tests that corrupt assignments and change topology to
confirm that contradictions are detected. Degrees above 2 are structural checks
in this suite; their numerical execution is not claimed. Custom model
inputs can be supplied to `planner.py --model`; individual validation uses the
model embedded in the resulting plan. The tiny numerical runner remains a
specific reference problem, not an adapter for arbitrary application code.

Each suite creates fresh evidence under `build/milestones/M3.1/model-validation`.
It runs locally from existing captures. Changing
a machine definition calls for a new capture; no source-hash admission gate is
introduced. External forwarding, effective bandwidth, full-scale numerics,
actual placement, peak memory and throughput remain outside these checks.

## Structure and verification

CLI services parse requests and serialize results. `plan_from_files`, `plan`
and `execute_from_file`/`execute` are sequential processes. `topology`,
`parameter_counts` and `apply_tensor_parallel` implement domain operations.
Passive configuration/rank/cache data and `Decoder` modules represent models.
`storage.py` owns JSON reads. The Node target client reads model facts through
`computwin target session`.
Constructors do not read checkpoints or perform hidden network I/O.

```sh
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover \
  -s tests/acceptance/llm-topology -v
```

The tests cover domain changes, TP/DP membership, GQA cache scaling, cable
deduplication, exact parameter accounting, unknown capacity and report-only
negative memory balance. Actual distributed execution is verified separately.
Evidence is under `build/milestones/M3.1/20261011/`.

Run the complete acceptance workflow after `npm run build:core`, with the
facts package and CPU PyTorch available to the selected Python interpreter:

```sh
npm run test:acceptance -- llm-topology
```

The runner defaults to `target/release/computwin` and `python3`. Set
`COMPUTWIN_CLI_BIN` and `MEMDEV_PYTHON_EXECUTABLE` to select other executables.
Each run prints the temporary directory containing its captures, plans and
CPU/Gloo comparison results.
