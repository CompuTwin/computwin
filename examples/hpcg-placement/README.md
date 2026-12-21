# Improve an existing HPC kernel using the machine model

This experiment uses the **unchanged upstream HPCG `ComputeSPMV_ref.cpp`** and
the CompuTwin dual-socket, eight-domain configured NUMA machine. It improves
placement of an existing sparse workload, rather than claiming a faster
replacement for a vendor-tuned kernel.

For a 2×2×2 partition grid with local dimensions 64×8×8, model-guided placement
reduces cross-socket packed halo payload from **37,440 to 5,184 bytes per SpMV**:
**86.15% less**. Total halo data and work per partition stay unchanged.

The selected socket assignment is optimal for this specific communication
objective: all 70 balanced assignments of four partitions per socket are
enumerated. Actual upstream SpMV outputs are bitwise equal before and after,
and match an independent stencil oracle. The local harness independently
derives unique halo dependencies from the assembled matrix and checks every
sender/receiver payload against the planner.

## Why this existing problem

[HPCG](https://github.com/hpcg-benchmark/hpcg) represents sparse iterative
workloads. Its [generator](https://github.com/hpcg-benchmark/hpcg/blob/114602d458d1034faa52b71e4c15aba9b3a17698/src/GenerateProblem_ref.cpp)
uses a 27-point 3D stencil, and its
[geometry](https://github.com/hpcg-benchmark/hpcg/blob/114602d458d1034faa52b71e4c15aba9b3a17698/src/GenerateGeometry.cpp)
numbers process coordinates with x varying fastest.

Our explicit baseline pairs those logical ranks with sorted modeled NUMA
domains: partitions 0–3 on socket A and 4–7 on socket B. That contiguous
rank-to-domain binding is an experiment assumption, not a discovered upstream
launch setting. For an elongated x dimension, it cuts the large z-normal halo
faces. The model-aware mapping assigns even partitions to socket A and odd
partitions to socket B, cutting smaller x-normal faces instead.

```text
Logical partition:     0 1 2 3 4 5 6 7
Baseline socket:       A A A A B B B B
Model-guided socket:   A B A B A B A B
```

Each partition still occupies one modeled domain, with that domain's explicit
CPU and memory component membership. The mapping is a usable configured
placement plan. It is not an OS affinity claim: CPU IDs, OS node IDs and actual
page placement remain unknown.

## Reproduce

Requirements: Python 3, Git, a C++17 compiler and the existing CompuTwin capture
workflow. There are no new Python packages or global installations.

Fetch the pinned upstream source into a private working directory. Its BSD
license remains in `COPYING`; the reference kernel is compiled unchanged.

```sh
HPCG_WORK=$(mktemp -d)
git clone https://github.com/hpcg-benchmark/hpcg.git "$HPCG_WORK/upstream"
git -C "$HPCG_WORK/upstream" checkout 114602d458d1034faa52b71e4c15aba9b3a17698
```

Capture the current native NUMA model. Build the Node client with
`npm run build:core`, put the pinned HDL tools on `PATH`, and set
`COMPUTWIN_NATIVE_BUNDLE` to the native toolkit containing `bin/computwin`.
The HPCG runner retains the capture's snapshot identity and configured
domain facts.

```sh
computwin build examples/designs/numa/design.v -o "$HPCG_WORK/numa.graph"
node scripts/capture_machine.mjs --bundle "$COMPUTWIN_NATIVE_BUNDLE" \
  --root "$HPCG_WORK/numa.graph" --machine "$HPCG_WORK/numa.graph/model.sqlite" \
  --owner host --scratch "$HPCG_WORK/scratch" --out "$HPCG_WORK/numa-capture.json"

python3 -B examples/hpcg-placement/run.py \
  --capture "$HPCG_WORK/numa-capture.json" --upstream "$HPCG_WORK/upstream"
```

The runner records the actual upstream revision/status and compiler version,
builds the unchanged SpMV with MPI/OpenMP disabled, checks six geometries and
18 numerical cases, and records alternating paired local timing samples after
warmup. Each invocation creates a fresh directory under
`build/experiments/hpcg-placement`. No Kubernetes or remote-machine access occurs.
Savings are computed for the supplied capture. Changing its socket membership
can change which geometries improve; an already optimal baseline reports zero
savings and remains a successful result when the numerical and traffic checks pass.

Generate just a placement plan from an existing capture:

```sh
python3 -B examples/hpcg-placement/placement.py "$HPCG_WORK/numa-capture.json" \
  --shape 64 8 8

python3 -B -m unittest discover -s tests/acceptance/hpcg-placement -v
```

## Exact cost and proof

For each directed pair of neighboring partitions, send each required owned
FP64 vector value once to that receiving partition. The stencil needs one layer
in every differing coordinate. Thus a face contributes the product of its two
local dimensions, an edge its remaining local dimension, and a corner one
value. Multiply by eight bytes; sum only edges whose sender and receiver are
assigned to different sockets.

This per-neighbor deduplication matches the upstream
[halo setup](https://github.com/hpcg-benchmark/hpcg/blob/114602d458d1034faa52b71e4c15aba9b3a17698/src/SetupHalo_ref.cpp),
which uses sets of global vector indices for each sending/receiving neighbor.

The process grid and the socket labels come from the plan. On the reference
eight-domain machine the planner examines all `C(8,4) = 70` balanced socket
cuts, minimizes this sum, then assigns each partition to one distinct configured
domain on its selected socket. Permuting domains within a socket does not change
this objective.
This proves optimality for the defined cost and balance requirement, not for
arbitrary workload or performance objectives.

The harness reads the plan's process grid and assembles one block per partition.
It deduplicates remote column dependencies and does not use the planner's
closed-form counts. It executes explicit halo copies and calls the real upstream kernel in both
placement schedules. Matrix rows, column values and each row's accumulation
order are unchanged. Gathered outputs are compared bitwise and against an
independent global stencil calculation for constant, deterministic varied and
impulse inputs.

| Local shape | Baseline cross-socket bytes | Optimized bytes | Reduction |
|---|---:|---:|---:|
| 64×8×8 | 37,440 | 5,184 | 86.15% |
| 8×64×8 | 37,440 | 5,184 | 86.15% |
| 8×8×64 | 5,184 | 5,184 | 0% |
| 8×8×8 | 5,184 | 5,184 | 0% |
| 65×7×9 | 33,792 | 5,120 | 84.85% |
| 1×1×1 | 256 | 256 | 0% |

## Limits of the result

Cross-socket payload is a modeled communication cost, not measured memory-bus
traffic. Cache reuse, coherence, first-touch policy, routing, synchronization
and overlap can change physical costs. This experiment does not infer socket
bandwidth or OS placement from the configured machine.

Local serial timings are control measurements, not simulated EPYC timings.
For 64×8×8 they were approximately 0.526 ms baseline and 0.524 ms optimized;
this does not establish a runtime speedup. The meaningful improvement is the
exact reduction in required cross-socket halo payload if the modeled binding
is applied. Three already-optimal controls explicitly report zero improvement.

This is a separate placement experiment, not an official HPCG score, full CG
solver validation or benchmark-conformance claim. We do not modify the reference
routine, which upstream requires to remain unchanged for benchmark purposes.
MPI launch/binding and actual NUMA allocation are follow-up implementations.

## Responsibility boundaries

CLI entry points parse inputs and translate outcomes. The execution process
coordinates compilation, planning, checks and evidence. Placement and halo
controllers implement domain operations; captures, assignments and traffic
records are passive models. Storage owns file/subprocess I/O. Constructors
have no hidden I/O, and lower layers do not call workflow behavior.
