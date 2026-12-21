# One machine model, three executable implementations

Python, Chapel and Julia independently choose placement for a 27-point stencil
from the same configured NUMA membership. Chapel and Julia use their own
implementations and standard language facilities; neither calls the Python
planner. All three compare every numerical output with a global reference.

For a network placement exercise, [map a periodic seven-point stencil](../showcase/README.md#map-a-periodic-stencil)
on Cray T3E and Ironwood. That example reads the modeled interconnect
through the Python target session and compares the number of links
traversed by face exchanges before running any numerical kernel.

The input is eight logical CPU/memory domains across two sockets. Each partition
owns one block of a 2×2×2 grid. The workload supplies the block dimensions;
the model supplies domain/socket membership. Each implementation enumerates
the 70 balanced socket assignments and chooses the minimum directed packed
FP64 halo payload, with a lexicographic tie break.

For local blocks of 64×8×8, the original model gives 37,440 baseline bytes and
5,184 optimized bytes per SpMV: 86.15% less defined cross-socket payload.
The interleaved-membership model already gives an optimal baseline, so savings
are zero. The implementations change their actual process/locale assignment
to match the chosen configured-domain mapping.

## Python

From the repository root, install into a local environment:

```sh
python3 -m venv .venv
.venv/bin/python -m pip install ./python/computwin_topology
.venv/bin/python -m examples.workloads run examples/portable-stencil/machines/numa.json --shape 64 8 8
.venv/bin/python -m examples.workloads run examples/portable-stencil/machines/numa-interleaved.json --shape 64 8 8
```

Eight local worker processes receive their assigned partition's owned and halo
values. The parent routes inputs and gathers outputs. Each worker represents a
configured domain; the operating system still controls its physical placement.

## Julia

Use Julia 1.13.1 for the recorded environment. The project includes its package
manifest. An optional `JULIA_DEPOT_PATH` can keep downloaded dependencies local.

```sh
julia --project=examples/portable-stencil/julia -e 'using Pkg; Pkg.instantiate()'
julia --project=examples/portable-stencil/julia examples/portable-stencil/julia/main.jl examples/portable-stencil/machines/numa.json 64 8 8
```

The example starts eight local `Distributed` workers, explicitly maps configured
domains to those worker IDs, sends each partition to its selected worker, and
removes the workers on completion. The driver and kernels are separate files.
JSON is the only external package; there is no RackTwin Julia package dependency.

## Chapel

Use a multi-locale Chapel build. The recorded build is Chapel 2.10.0 with
`CHPL_COMM=gasnet`, `CHPL_COMM_SUBSTRATE=udp` and `CHPL_GASNET_SEGMENT=everything`.
The [source build instructions](https://chapel-lang.org/docs/usingchapel/QUICKSTART.html)
explain compiler setup. The CI workflow shows the exact source-build configuration.
An existing Chapel installation with another working communication backend can
use its normal launcher instead.

```sh
mkdir -p build/portable-stencil
chpl examples/portable-stencil/chapel/main.chpl -o build/portable-stencil/chapel-stencil
GASNET_SPAWNFN=L CHPL_RT_NUM_THREADS_PER_LOCALE=1 build/portable-stencil/chapel-stencil -nl 8 --machine=examples/portable-stencil/machines/numa.json --nx=64 --ny=8 --nz=8
```

The example creates a three-dimensional target locale array from the selected
placement, then uses `StencilDist` and its ghost-cell update. The kernel checks
that each partition runs on its intended locale. The one-thread setting above
is a local demonstration configuration; eight locales correspond to the eight
modeled domains in this workload.

## Compare all three

```sh
python3 scripts/verify_portable_stencil.py \
  --python /absolute/path/to/.venv/bin/python \
  --julia /absolute/path/to/julia \
  --chapel /absolute/path/to/compiled/chapel-stencil
```

The driver runs five positive cases and six invalid-input cases in each
language. The invalid inputs cover missing and duplicate membership, malformed
component lists and identities, an unsupported format version, and observations
passed as configured facts.
It retains all stdout, stderr, commands and results in a new run directory.
It compares assignments, logical payloads and numerical summaries; each
implementation additionally checks every output. No timing threshold is used
to determine correctness.

## Machine facts and agent access

`machines/numa.json` and `machines/numa-interleaved.json` were projected from
native MCP queries of YAML definitions that are no longer in the tree;
`machines/provenance.json` pins each definition's sha256 and snapshot
fingerprint. They are frozen historical captures that the
`python/computwin_topology` and `tests/unit/topology-capture` tests read as
fixed inputs; `crates/fabric-engine/tests/verilog_machine_envelope_sources.rs`
compares the native NUMA designs with golden envelopes of the retired
definitions. The files keep the captured membership and source provenance in the
fact-view format; they are not fresh observations. The interleaved
file is an authored sensitivity variant with alternating domain labels across
sockets. Neither is an observation of the machine running the test.

To run Chapel from a fresh model, use the built MCP client, a native bundle
containing the MCP server and worker, and the multi-locale binary compiled above.
The model supplies the configured socket, domain, CPU and memory membership.
The Chapel program chooses the distribution.

```sh
stencil_work=$(mktemp -d)
for design in numa numa-interleaved; do
  graph="$stencil_work/$design.graph"
  computwin build "examples/designs/$design/design.v" -o "$graph"
  node scripts/capture_machine.mjs --bundle "$COMPUTWIN_NATIVE_BUNDLE" \
    --root "$graph" --machine "$graph/model.sqlite" --owner host \
    --scratch "$stencil_work/$design-scratch" --out "$stencil_work/$design.json" --numa-facts
  GASNET_SPAWNFN=L CHPL_RT_NUM_THREADS_PER_LOCALE=1 \
    build/portable-stencil/chapel-stencil -nl 8 \
    --machine="$stencil_work/$design.json" --nx=64 --ny=8 --nz=8
done
```

The [agent workflow](../../docs/agent-workflow.md) documents direct native queries
and a ready-to-run capture command. The fact view carries only membership, source
identity and coverage; it contains no chosen placement. Its
[schema](../../contracts/topology/numa-facts-v1.schema.json) is independent of
the native MCP response schemas.

Configured NUMA labels, Chapel locale IDs, and Julia/Python process IDs are
different identities. This local demonstration maps them explicitly but does
not bind physical CPU or memory placement. Its communication metric counts each
required FP64 halo value once per recipient per SpMV. Runtime framing, Chapel's
actual transport traffic and target-machine throughput remain separate measurements.

Primary language references:
[Chapel distributions](https://chapel-lang.org/docs/primers/distributions.html),
[StencilDist](https://chapel-lang.org/docs/modules/dists/StencilDist.html),
[Julia Distributed](https://docs.julialang.org/en/v1/stdlib/Distributed/).
