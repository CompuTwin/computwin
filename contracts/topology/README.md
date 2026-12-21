# Machine facts and application mappings

These passive JSON contracts let a coding agent implement a consumer in any
language. CompuTwin owns the machine facts; consuming applications own workload
policy. Mapping producers below are source examples in `examples/workloads`,
not APIs shipped in the facts wheel. They do not require a shared Python optimizer. The
[agent workflow](../../docs/agent-workflow.md) describes live MCP queries;
[Chapel and Julia](../../examples/portable-stencil/README.md) independently
plan from facts, while [C/MPI](../../examples/mpi-mapping/README.md) consumes
an already selected mapping.

## Identity and knowledge

Configured facts describe an authored machine. They do not assert that the
runtime has discovered that machine or applied its placement. Native
properties carry `state: known` with a value and units, or `state: unknown`.
Missing/unknown capacity, host identity and ordinal remain null in derived
outputs. Missing exact GPU components, count completeness, or required forwarding facts
are unsupported for GPU planning. Unknown capacities remain usable as unknown.
Correct the machine definition and exporter; do not fill gaps with a sidecar.
Zero is a value, never a substitute for unknown.

Keep a component's owner together with its ID. In a selected NUMA owner,
domain/socket IDs are opaque strings; do not infer membership from their
names. A GPU placement unit is `(owner_path, component_id)`, with its rack retained.
The executable device identity is `(host, cuda_ordinal)`: ordinal 0 on two
hosts identifies two devices. Ordinals refer to the device numbering visible
to the chosen server process; runtime remapping is the caller's configuration.
Strings are JSON strings, including escaped Unicode. Preserve their length
and value when reading and writing them.

`source` and `snapshot` retain producer provenance. Saved snapshot fields are
not live handles that can be reused in another MCP session. Resolve your own
definition when querying native tools. File consumption requires no source
fingerprint match or hash admission check.

## `computwin-numa-facts-v1`

The [schema](numa-facts-v1.schema.json) and
[configured example](../../examples/portable-stencil/machines/numa.json)
describe a workload-independent membership view.

| Field | Meaning |
| --- | --- |
| `format` | Literal `computwin-numa-facts-v1` |
| `source_uri` | Definition provenance; may be a relative reference in a saved example |
| `runtime_observed` | `false`; this contract contains configured membership |
| `domains[].id`, `.socket`, `.owner` | Nonempty configured identities; select one owner |
| `domains[].cpus`, `.memory` | Lists of nonempty component IDs in that owner |

A component has one membership and domain IDs are unique in the selected
owner. The stencil requires CPU and memory membership in every domain.
Missing membership is unsupported, conflicting membership is invalid.
OS NUMA IDs, distance matrices and physical affinity remain unobserved.

## `computwin-stencil-mapping-v1`

[Example output](examples/stencil-mapping-v1.json) comes from this command,
run at the source or prepared bundle root with the Python package installed:

```sh
python3 -m examples.workloads plan examples/portable-stencil/machines/numa.json \
  --shape 64 8 8 --mapping /tmp/stencil-mapping.json
```

| Field | Meaning |
| --- | --- |
| `format` | Literal `computwin-stencil-mapping-v1` |
| `source`, `snapshot` | Input provenance, retained from the planner |
| `local_shape` | Three positive integers: owned x/y/z cells per partition |
| `process_grid` | Three positive integers: partition counts in x/y/z; x varies fastest |
| `baseline.socket_assignment` | Socket index for each rank in the baseline |
| `optimized.socket_assignment` | Selected socket index for each rank |
| `baseline.cross_socket_bytes`, `optimized.cross_socket_bytes` | Directed packed FP64 halo bytes per stencil multiply, counting each owned value once per receiver |
| `ranks[].rank` | Every integer from 0 through the partition count minus one, exactly once |
| `ranks[].configured_domain`, `.configured_socket` | Requested configured placement |
| `ranks[].halo_partners` | Other rank IDs required by the 27-point stencil geometry |
| `ranks[].shares_socket_with` | Other rank IDs with the same configured socket |

Socket indices refer to sorted configured socket IDs. Domain placement is
one-to-one; socket populations are preserved between baseline and optimized
assignments. Peer lists contain unique valid other ranks. The C/MPI consumer
checks geometry, membership and the stated cost, then runs the numerical
kernel using the mapping. It does not call the Python planner.

For 64×8×8 and the eight-domain example, the selected mapping changes defined
cross-socket payload from 37,440 to 5,184 bytes. The
[interleaved definition](../../examples/portable-stencil/machines/numa-interleaved.json)
changes the domain assignment and already has a 5,184-byte baseline. A 4×4×4
block also has no improvement. Numerical outputs remain equal in all cases.

The mapping requests placement. Python/C/MPI execution and Chapel/Julia reports
describe actual logical workers/locales consuming that placement. None of
these backends establishes physical CPU/memory affinity or target speedup.
The C program's `--inspect` mode reports `execution: not_performed`; it only
validates and returns the mapping.

## `computwin-launch-mapping-v1`

The [small GPU capture](examples/gpu-capture.json) is a clearly authored
demonstration of the capture fields used by the planner, not a live hardware
observation. It has two connected placement units on one host, capacities
80 GB and 40 GB (decimal), and host-local ordinals 0 and 1.

```sh
python3 -m examples.workloads infer contracts/topology/examples/gpu-capture.json \
  --mode inference --model examples/llm-topology/model-70b.json \
  --launch-map /tmp/launch-mapping-v1.json &&
python3 -m examples.workloads launch /tmp/launch-mapping-v1.json --model example-model
```

The producer writes [this mapping](examples/launch-mapping-v1.json). The same
mapping format describes rank placement for training; the separate plan
describes training synchronization. Server recipes below serve inference and
are not a training launcher.

| Rank field | Meaning |
| --- | --- |
| `rank`, `replica`, `tensor_rank` | Nonnegative logical IDs; tensor ranks are 0 through TP−1 within a replica |
| `rack_id`, `owner_path`, `component_id` | Exact configured rack, owning device and GPU component identity |
| `nvlink_domain` | Domain index derived from exact fabric bindings, logical NVLink links and authored ASIC forwarding |
| `shares_nvlink_domain_with` | Other mapped rank IDs in that connected domain, potentially in other replicas |
| `host`, `cuda_ordinal` | Configured execution identity, or null when unknown |
| `capacity_bytes` | Positive integer capacity of this unit in bytes, or null |

The outer object has `format: computwin-launch-mapping-v1` and `ranks`.
Ranks are unique and contiguous. A replica stays in one connected domain;
declared connectivity does not establish measured bandwidth or a runtime route.
Every GPU comes from an exact internal component. Counts check completeness and
never create synthetic slots. GPUs cannot forward between ports; overlapping
nonidentical forwarding domains are unsupported. CUDA ordinals must be supplied
for the exact GPU component; device-level ordinals do not identify its chips.

The plan's `memory.devices` preserves each selected rank's known capacity and
estimated remaining bytes. Shared capacity summaries are populated only when
all selected units have the same known value. `assumptions.gpu_memory_bytes`
is a separate estimate input. Heterogeneous/unknown capacity and negative
estimated balances do not reject a plan. Capacity-weighted llama.cpp splitting
is a recipe choice; the equal-TP estimate is not a measured backend allocation.

## `computwin-launch-commands-v1`

[Ready example](examples/launch-commands-v1.json). The root has `format`,
`status`, `executed: false`, the original `mapping`, and `replicas`.
`status` is `ready` only when every replica has supported execution wiring;
otherwise it is `unsupported` with a reason. No server is executed.

| Replica field | Meaning |
| --- | --- |
| `replica`, `hosts` | Replica ID and each tensor rank's host, in tensor-rank order |
| `execution_host` | Shared known host, or null if unresolved/multiple |
| `status`, `reason`, `missing_inputs` | Ready or explicit unsupported outcome; missing inputs identify rank and field |
| `llama_cpp`, `vllm` | Alternative argument arrays for a ready replica, otherwise null |
| `endpoint.host`, `.port` | Configured host and chosen TCP port |
| `endpoint.selection` | `base_port` allocation or explicit `override` |
| `endpoint.availability` | `not_checked`; no port reservation or bind test |

A single-host replica needs a known host and ordinal for each rank. Repeated
identities within a tensor group are invalid. Multi-host execution is
unsupported; its per-host mapping remains useful. An
[unsupported example](examples/launch-unsupported-v1.json), produced from the
[two-host input](examples/gpu-multihost-capture.json), shows this outcome.
Do not execute a missing command or interpret a listed host as remote-launch
wiring. Run a ready recipe on its execution host, using a model supported by
the selected server. The two recipe arrays are alternatives.

Ports start at 8000 per host by default. `--base-port N` changes the starting
port; repeated `--port REPLICA=PORT` overrides are reserved first. Automatic
allocation skips those ports. Distinct known hosts can reuse a port; duplicate
overrides on the same host are invalid. Unknown hosts cannot establish a
shared namespace. These are generated endpoints, not observed availability.
Server argument references and execution qualification are recorded in the
[Python package guide](../../python/computwin_topology/README.md).

## Outcomes and file replacement

CLI success exits 0. Unsupported operations return structured JSON on stdout
and exit 2. Invalid input, I/O and execution failures return an `unavailable`
outcome on stderr and exit 1. Parser usage errors exit 2 with usage text.
Consumers distinguish outcomes by type/status rather than words in messages.

`--mapping` and `--launch-map` replace their destination atomically after
successful work. Failed/unsupported work retains the previous successful
file as historical output. Always check producer success before reading it;
the `&&` example above stops on failure. A successful replacement is complete,
and a failed write does not publish partial JSON. Passing an explicit
unsupported/unavailable outcome to the recipe generator is diagnosed.

## Compatibility and conformance

Each `*-v1` format has exactly one accepted version. A consumer rejects any other
format name with `unsupported {what} format: found {found}, accepted {accepted}`.
A format change edits the format and its producers, examples and consumers in the
same commit; there are no migrations or older readers. Consumers must honor
`status` and `executed` and accept null commands for an unsupported launch, and may
ignore unrelated added metadata.

Reproduction checks live in
[test_public_contracts.py](../../python/computwin_topology/tests/test_public_contracts.py)
and [the real C consumer tests](../../tests/acceptance/native_consumers/test_mapping_consumer.py).
The [language comparison](../../scripts/verify_portable_stencil.py) exercises
independent plans, numerical output, model/shape sensitivity and invalid facts.
JSON shape alone does not establish that an executor applied a plan.
