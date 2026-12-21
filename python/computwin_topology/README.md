# computwin-topology

Read, inspect and export configured machine facts. The package has no runtime
dependencies and makes no workload placement, sizing or execution decisions.

## Query a sealed target model

The Python target session uses the `computwin` executable to load a sealed
system model once and perform native queries. It does not require an MCP server.
Install this package in the host Python environment and install or build a
compatible `computwin` CLI. The target model is a graph directory containing
`model.sqlite` and its adjacent `trust/model.sqlite.json` integrity seal, or the model file itself.

Use an SDK and CLI built from the same checkout or a separately qualified
release pair. Equal package versions alone do not establish compatibility.
The current source baseline is `computwin-topology` 0.1.0 with `computwin` 0.1.0
from the same checkout. Their target session uses JSON-lines protocol version 1;
any other protocol version is rejected, with no fallback, as `unsupported target
protocol format: found {found}, accepted 1`. Native query
payloads use development contract version 1. Selected exports return a
`computwin.target-export-jsonl.v1` receipt with numeric version 1 and
`query_contract_version`, the development query contract that every exported
record follows, and `evidence`, the materialized evidence published beside the
export as `<output>.evidence.json`. Exported records cite that evidence by
digest (`"evidence": "materialized"` and the receipt's `evidence.sha256`, no
`uri`), so they are byte-identical whatever the output path; only the receipt
names the file.
An export never overwrites its output or that evidence file: a leftover
`<output>.evidence.json` from an earlier export makes the next export to the
same output fail with an error naming the file. The
SDK rejects a receipt of any other format or version and a receipt without `evidence`. Evidence exports return
`computwin.target-evidence.v1` receipts with numeric version 1. Both live and
offline SDK verification reject any other identity. The SDK checks the session protocol and supplies the query contract
version; it does not negotiate versions or compare CLI package versions. Upgrade the CLI and SDK together.

`TargetSession.describe()` returns `computwin.target-description.v1` with numeric
`version: 1` and `query_contract_version: 1`: grouped model-derived hardware facts,
representative evidence references, and explicit unknown runtime state. The SDK
rejects any other description format, version or query contract version. `TargetSession.brief()` returns `computwin.target-programming-brief.v1`
(numeric version 1) and rejects any other. In both, a hardware group whose
specification carries authored stand-ins reports `specification.state:
"stand_in"`, never `known`. Both also carry the optional `isolation_findings` (isolation
violations accepted with `RT_CONTRACT_SEVERITY warning`) and `power_budgets`
(used power, cap, headroom and the near-cap verdict per authored budget)
when the model has them.
Session-ready metadata remains the development resolve payload. Evidence
references owned by a session expire on close; export evidence explicitly when
it must survive the session. This description format is separate from the
session envelope and query contract.

Server failures carry `error.code` and `error.message`. The SDK raises
`TargetError` with the server code on `.code` and preserves the exception's
message. Locally detected transport failures and exceptions constructed without
a code have `.code is None`. This baseline makes no compatibility promise for
future protocol versions or arbitrary builds sharing a package version.

```python
from computwin_topology.target import TargetSession

with TargetSession('/tmp/rack.graph') as target:
    summary = target.describe()
    brief = target.brief()
    devices = target.query('list', page_size=100)
    print(summary['summary'])
    receipt = target.export(['device'], '/tmp/devices.jsonl')
    print(receipt['records'], receipt['sha256'])
```

A session pins its snapshot identity and checks inputs for changes when it
queries. `query` uses the native development contract v1 request fields and returns one
page; subsequent pages require the returned cursor. `TargetError` reports
query or transport failures. Exports stream complete selected details to a new file and return a snapshot-bound receipt; existing output files are not overwritten. An optional `timeout` applies per response. This
API analyzes a model on the host; it is not a runtime library for target chips.

For repeated local queries, opt in to a captured snapshot and verify it at a
freshness boundary:

```python
with TargetSession('/tmp/rack.graph', frozen=True) as target:
    brief = target.brief()
    target.verify()
```

Frozen queries use the captured snapshot without rechecking source files on
each call. Verification checks the original model, seal and materialized
evidence; a failed integrity check makes the session stale. Exports also verify
before publication. Evidence references do not establish current file bytes
without verification. Frozen sessions require native file identity support.
Each Python session is intended for one caller at a time; the default strict
mode retains per-query checks.

`target.guide()` returns grouped model facts and explicitly unknown runtime
semantics. A caller can request a named runtime contract with
`target.guide(runtime_contract='riscv-hall-life-v1')`; the hall contract is
admitted only after the CLI validates the selected snapshot against its pinned
profile, chip contract, per-chip topology and modeled connections. A matching
guide reports `runtime.state` as `model_validated` and supplies the functional
RV32I Life demo's memory, communication and existing build/run instructions.
This does not establish physical execution or timing. Firmware images are not
supplied to the guide; the Life runner validates their manifest and bytes before
execution. Unrelated or contradictory models reject the named contract. No
build or execution capabilities should be inferred from the no-contract guide.

Evidence references in the brief point to a session-owned file. To keep the
exact referenced bytes after closing the session, export them while that same
session is open and verify them against the brief:

```python
from computwin_topology.target import TargetSession, verify_evidence

with TargetSession('/tmp/rack.graph') as target:
    brief = target.brief()
    reference = brief['hardware_groups'][0]['example']['source_refs'][0]
    evidence = target.export_evidence('/tmp/target-evidence.json')

path = verify_evidence(evidence, reference, brief['snapshot']['fingerprint'])
```

The verifier streams the file and checks its version, snapshot, original URI,
length and digest. It returns a path for programmatic access; the caller owns
and removes the file. Reverify if it can change after the check. A receipt does
not authenticate an untrusted brief or reference.

```sh
python3 -m pip install ./python/computwin_topology
computwin-topology inspect examples/portable-stencil/machines/numa.json
computwin-topology export contracts/topology/examples/gpu-capture.json -o /tmp/machine.json
```

`inspect` prints the capture's facts. `export` atomically writes the same data.
Both accept native captures and the portable NUMA membership format; portable
NUMA input is normalized to component records. Source identity, evidence and
unknowns are retained. A saved snapshot is provenance, not a live MCP handle.
The native resolver consumes Verilog-authored system models; this adapter reads JSON
outputs. See `contracts/development/v1` for native records and
`contracts/topology/README.md` for portable facts.

```python
from computwin_topology import load_machine, known

machine = load_machine('machine.json')
for detail in machine['details']:
    print(detail['entity'], known(detail, 'configured_gpu_count'))
```

Missing properties return `None`. Zero is a value, never a replacement for
unknown. `placements` returns configured domain or rack membership;
`numa_facts` projects complete configured CPU/memory membership. `topology`
derives connected device domains from explicit NVLink connections and requires
an explicit GPU count for each compute device it expands. It reports the missing
property, entity and source when those facts are unavailable. It never assumes
one GPU per compute device, derives counts from names, or accepts a side file
as hardware evidence.

Correct missing details in the machine definition and regenerate the capture.
Native inspection preserves authored GPU counts and internal component capacities;
missing values remain unknown. Rack capture selects the exact authored `rack_id`,
independent of slash or dot spelling. The memdev capture helper's `--include-components`
option adds internal component details for each selected device while keeping the
device `details` collection separate. It consumes saved native system models
without authoring sources.

`gpu_facts(capture)` returns one record for each exact captured GPU component,
including its owner, component ID, configured socket/domain membership, capacity
and source references. Device counts check completeness; they never create GPU
identities. `gpu_facts(capture, require_capacity=True)` raises
`UnsupportedDefinition` if a capacity is unknown. It rejects contradictory counts,
ownership, duplicate identities and malformed byte values. Known zero produces
no GPU records. No hostname, CUDA ordinal or GPU slot is inferred.

```python
from computwin_topology import gpu_facts, load_machine

for gpu in gpu_facts(load_machine('capture.json'), require_capacity=True):
    print(gpu['owner_path'], gpu['component_id'], gpu['capacity_bytes'])
```

The example LLM planner consumes these exact component identities and capacities.
Its launch mapping retains `owner_path`, `component_id`, `rack_id` and
`capacity_bytes`. Domain grouping follows exact fabric bindings and declared
logical NVLink incidence through explicitly authored ASIC forwarding. GPU endpoints
never act as switches; overlapping nonidentical domains return `unsupported`.
Hostnames and component-specific CUDA ordinals remain null when not supplied.
Row captures retain exact `scope.members` rack IDs and captured hierarchy parent
rows; clients validate membership without parsing display paths.

## Example clients

The workload APIs live in `examples/workloads` in the source
checkout/toolkit. They are not included in this wheel:

```python
from computwin_topology import load_machine
from examples.workloads import plan_stencil, execute_stencil
```

Run an example from the repository or toolkit root:

```sh
python3 -m examples.workloads run examples/portable-stencil/machines/numa.json --shape 64 8 8
python3 -m examples.workloads infer contracts/topology/examples/gpu-capture.json \
  --mode inference --model examples/llm-topology/model-8b-inference.json
```

`plan_stencil`, `execute_stencil`, `plan_llm`, `launch_commands` and the
`plan`, `run`, `infer`, `launch` CLI operations belong to those example clients.
The examples demonstrate one policy; clients in any language may implement
another. Memory estimates and runtime commands are client responsibilities.

CLI success exits 0. Unsupported input exits 2 with a JSON reason; invalid input
and I/O failures exit 1 with a JSON error. An unsuccessful export leaves its
previous destination unchanged; callers must check the exit status.

Licensed MIT OR Apache-2.0.
