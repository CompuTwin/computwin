# Machine-informed case studies

Seven runnable studies apply configured NUMA, NVL72 and datacenter models to
existing HPC/ML workloads. They separate three claims:

1. A defined architecture/algorithm cost decreases under explicit assumptions.
2. Actual code produces the required numerical results.
3. A local benchmark measures an improvement under recorded conditions.

These claims are independently recorded. None substitutes for measured target
placement or throughput. Some controls deliberately show no benefit or worse
performance.

## Run the portfolio

From the repository root, use Python with the existing PyTorch and NumPy
runtime, Git and a C++17 compiler. Report generation additionally needs
Matplotlib. The qualified environment is recorded in each run; no new global
installation is required by these commands.

Fetch the reviewed upstream sources explicitly:

```sh
python3 -m examples.case_studies.fetch_sources
```

The command prints a `sources.json` path in a fresh private working directory.
It downloads sparse source checkouts, retains upstream licenses, checks out
the documented revisions and records all commands. It does not change an
existing checkout. The source runner and report generator do not download code.

```sh
python3 -m examples.case_studies.run --sources /absolute/path/to/sources.json
```

The runner compiles the unmodified HPCG reference routines, executes the
changes and their controls, and writes fresh evidence under
`build/experiments/case-studies`. Eight local Gloo processes execute the ring
example for the default fixture. This is a reduced CPU validation scale, not
an execution limit on the modeled machine.

Run one case:

```sh
python3 -m examples.case_studies.run --sources /absolute/path/to/sources.json \
  --cases cached-inference
```

`rack-aggregation` needs only Python and can run without fetching sources:

```sh
python3 -m examples.case_studies.run --cases rack-aggregation
```

The default model inputs, `fixtures/{numa,nvl,datacenter}.json`, are frozen
historical captures. They were taken from YAML definitions that are no longer
in the tree, so their `source.uri` values name retired files and their owner
paths use the old dotted form (`Lab.A.machine.host`); native builds name the
same targets with `/` paths (`host`). They are not live snapshots, OS
observations or complete native response contracts. Source/property identity is retained; volatile session
handles, local paths and unrelated evidence are omitted. The NVL fixture is a
connectivity projection: one representative cable per medium/device pair,
with parallel links omitted. Its connected tray domains match the full capture.

Supply new captures with `--numa`, `--nvl` and `--datacenter`. Build the edited
Verilog design first, then use `scripts/capture_machine.mjs` against its saved
system model. For example, with the pinned HDL tools, built Node client
(`npm run build:core`) and `COMPUTWIN_NATIVE_BUNDLE` pointing to a native toolkit
containing `bin/computwin`:

```sh
CASE_WORK=$(mktemp -d)
computwin build examples/designs/numa/design.v -o "$CASE_WORK/numa.graph"
node scripts/capture_machine.mjs --bundle "$COMPUTWIN_NATIVE_BUNDLE" \
  --root "$CASE_WORK/numa.graph" --machine "$CASE_WORK/numa.graph/model.sqlite" \
  --owner host --scratch "$CASE_WORK/scratch" --out "$CASE_WORK/numa-capture.json"
```

Pass that full capture with `--numa "$CASE_WORK/numa-capture.json"`. For NVL and
datacenter captures, the same helper supports `--kind nvl` or `--kind rack` with
an explicit owner and `--include-components`; see the current
[LLM topology capture guide](../llm-topology/README.md). The runner records the
supplied facts without a source-hash admission gate. A historical fixture should
not be presented as a live measurement.

## Cases and what actually runs

| Case | Existing baseline | Change | Default cost result | Actual execution |
|---|---|---|---|---|
| `hpcg-placement` | HPCG reference SpMV | Balanced domain/socket placement | 86.15% less cross-socket halo payload | Unchanged C++ kernel, six geometries, 18 numerical cases |
| `fused-norm` | HPCG WAXPBY and DOT | Domain-local residual/norm fusion | 25% fewer logical vector-pass bytes | Unchanged baseline plus fused C++; bitwise comparisons and timings |
| `block-spmv` | Repeated HPCG SpMV | Register-block eight RHSs sharing one matrix | 87.5% fewer logical coefficient/index requests | Actual upstream matrix generator, setup and kernel; six cases and timings |
| `ring-reduce` | PyTorch tutorial full-buffer ring | Domain ordering and optional chunked reduce-scatter/all-gather | Ordering alone: 75% less cross-domain payload in the recorded `run-r6k63uum` slot-major fixture | That run used eight Gloo processes. The current runner starts one local process per planned placement unit. Exact send traces, even/uneven buckets |
| `cached-inference` | minGPT full-prefix generation | Incremental KV reuse and window rebuilds | 96.27% fewer projected positions for prompt 64 / generation 32 / batch two | Actual upstream weights, logits and tokens; local CPU timings |
| `rack-aggregation` | Counter map-side combining | Add rack-local combining | 87.5% less encoded cross-rack payload for repeated keys | Exact integer reference workflow including serialization/decode in both stages |
| `transpose` | NVIDIA transpose variants | Select coalescing and shared stride | Modeled column-read rounds 32→1; store sectors 32→4 | CPU address-mapping adapter and analysis; CUDA execution is unfinished |

These metrics have different units. Percentages are not a ranking of target
speedups. In particular, ring chunking improves an educational full-buffer
implementation; this is not a comparison against NCCL's production algorithms.
The CUDA study selects variants NVIDIA already provides rather than claiming
a newly invented kernel or a GPU benchmark.

### HPCG placement

The eight-domain model provides four domain memberships per socket. A 2×2×2
stencil decomposition has exact face/edge/corner halo dependencies. Enumerating
all 70 balanced socket cuts proves the selected minimum for packed halo bytes.
The explicit baseline binds upstream x-fastest ranks to sorted model domains.
For the default membership, elongated x/y geometry improves; elongated z and
cube controls are already optimal. Interleaved membership makes elongated x
already optimal and elongated z improve. The real-kernel regression checks both
correct output and traffic for that alternate membership; it accepts zero savings
when the supplied model makes the baseline optimal. Local serial timings do not
establish NUMA performance.

### Fused residual/norm

For each modeled domain's contiguous range, the existing update writes the
new residual and a subsequent self-dot reads it. Fusion computes the same
ordered norm while writing. Logical read/write bytes drop from 32 to 24 per
element. The original routines remain unchanged, and both variants use the
same domain reduction order with FP contraction disabled. No norm request
delegates to the original update rather than adding unnecessary work.

### Block SpMV

Eight RHSs sharing one domain-local matrix can load each coefficient/index
once and maintain independent accumulators in registers. Every RHS retains
the original nonzero accumulation order. The upstream generator and halo
setup create the actual matrix; the independent stencil count cross-checks
its nonzeros. Input packing is timed as a separate combined operation.

One RHS delegates to the unchanged kernel. Two/four/eight RHSs have fixed-size
specializations. The generic three-RHS path is a performance counterexample:
lower modeled coefficient traffic can still produce slower code. Output
unpacking is not included in timings. This demonstrates why source-level
byte models do not prove wall-clock improvement.

### Ring reduction

Configured tray connectivity defines domains. Placement units are
`configured_gpu_count` when known. A missing count is unsupported; the
checked-in native replay lacks these counts. The recorded GPU-dependent studies
need complete authored GPU facts and a fresh qualification run before they can
be reported as rerun. Native projection of those facts is supported.
Slot-major rank allocation is an authored baseline,
not an observed CUDA rank map. Grouping ranks by domain minimizes cycle
boundary edges for equal per-edge payload. Chunking additionally avoids
circulating entire buffers at every step; the CPU run records actual sends
and checks them against the explicit algorithm, including uneven chunks.

The unchanged upstream tutorial function runs through a transport adapter
that changes neighbor mapping. The CPU run starts one process per planned
placement unit. Those ranks are not physical GPU observations. Exactly
representable toy inputs match, and a real cancellation counterexample records different floating-point
results after reordering. Arbitrary gradient equivalence is not claimed.

### Cached minGPT inference

The actual upstream model supplies all embeddings, projections, norms and
weights. New positions reuse existing K/V tensors. Learned-position windows
require a full rebuild when the window shifts; the implementation does that
and tests it against actual upstream generation. The no-work/one-token/window
controls do not manufacture savings.

The model defines cache-head placement within connected domains. CPU head
views reconstruct the exact cache and report per-rank logical storage; they
do not claim distributed minGPT execution. This is a tiny MHA model, not a
large GQA checkpoint. Dropout/training cache semantics are explicitly unsupported.

### Rack-local aggregation

The selected datacenter row has 24 racks with eight compute nodes each. One
logical worker per node is explicit. The baseline already combines words at
each worker using the actual Counter implementation. The extra stage combines
partials within each rack before a stable key-to-reducer mapping.

Both stages encode UTF-8 keys and unsigned 64-bit counts and decode received
records. Rack-stage bytes and computation are retained. Repeated keys shift
payload from cross-rack to intra-rack communication; total work is not assumed
free. Unique keys save no cross-rack bytes and can add CPU overhead. No Spark,
Hadoop, recovery or network-routing deployment is claimed.

### Transpose access patterns

The native model supplies configured GPU domains. A separate declared CUDA
memory supplement supplies warp width, bank count/width and sector size.
The address analysis counts unique sectors and distinct words per bank;
same-word reads count as broadcast, not conflict. A hypothetical 33-bank
sensitivity chooses the unpadded variant, showing that padding is not universal.

The CPU adapter follows the reviewed NVIDIA tile/block indexing and checks
rectangular transposes. This is not CUDA compilation or verification of
arbitrary source changes. Target occupancy, traffic and speedup remain unverified.

## Use these sources in VS Code

Open a copy of `examples/case_studies` as the workspace and set the extension's
`memdev.computwin.executable` to the absolute path of your installed `computwin`.
`memdev.json` binds the case sources to `worker` under the NUMA, NVL72
and datacenter profiles. Each profile's machine is
`machines/<profile>.graph/model.sqlite`, built from the native design named
for it in `tests/integration/native-scenarios.mjs`. Copy the
workspace outside the checkout, as the walkthrough below does, and build each
machine into it before opening it:

```sh
CASE_WS=$(mktemp -d)
cp -R examples/case_studies/. "$CASE_WS"
computwin build examples/designs/numa/design.v -o "$CASE_WS/machines/numa.graph"
computwin build examples/designs/nvl72-one-rack/design.v -o "$CASE_WS/machines/nvl72.graph"
computwin build examples/designs/datacenter/design.v -o "$CASE_WS/machines/datacenter.graph"
```

The roles name the native targets: `host` (memory `hardware/memory_a`) for
NUMA, `DC/HALL/ROW_0/RACK_0/gb200_tray_s0_0` for NVL72, and the first and
second computers of `DC/HALL/compute_budget/rows[0]/row/computes[0]/unit` for
the datacenter worker and `kv_peer`. `machines/provenance.json` records the
retired definitions the frozen fixtures came from.

Select a target and resolve it, then request `memdev_get_code_context` for a
case source. Ask the coding agent to explain the code change using the exact
model facts and to distinguish configured cost from local/target measurements.
The new actual-host walkthrough verifies these three file-context bindings;
it does not execute application Python inside the extension.

```sh
node tests/acceptance/case-studies/editor.mjs
```

## Tests, reports and evidence

```sh
MEMDEV_CASE_STUDY_SOURCES=/absolute/path/to/sources.json \
  python3 -m unittest discover -s tests/acceptance/case-studies -v

python3 -m examples.case_studies.report /absolute/path/to/completed/run \
  --site docs/wiki
```

The report reads actual completed results. It produces static case pages and
an SVG plot; no publication occurs. Retain failures, timing samples, source
revisions, numerical tolerances and environment details. Run-to-run timing
variation belongs in the interpretation rather than being replaced by a
predicted speedup from hardware specifications.

The architecture remains Services → Processes → Controllers → Models → Storage.
CLI services parse/serialize; processes coordinate use cases; controllers own
the cohesive operations; models/captures carry passive state; I/O owns reads,
serialization and subprocess execution. Shared configured-topology operations
live in `python/computwin_topology`; `examples/machine_models` provides compatibility
imports for the earlier examples, with no hidden I/O or upward behavior.
