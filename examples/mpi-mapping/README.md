# Consume a CompuTwin mapping in C/MPI

This example reads the JSON emitted by `python3 -m examples.workloads plan --mapping` or
`python3 -m examples.workloads infer --launch-map`. It uses the configured identities and
relationships directly. It does not call the Python planner internally.

Build with a C11 compiler and Open MPI development tools on PATH:

```sh
mkdir -p build
mpicc -O2 -std=c11 -Wall -Werror -o build/mapping-program \
  examples/mpi-mapping/main.c examples/mpi-mapping/vendor/yyjson/yyjson.c
```

The vendored [yyjson 0.13.0](vendor/yyjson/README.racktwin.md) reader/writer is
MIT-licensed. Its sources and license are included; no global JSON library
installation or download is needed during this build.

## Stencil execution

From an installed Python toolkit or the source package:

```sh
python3 -m examples.workloads plan examples/portable-stencil/machines/numa.json \
  --shape 64 8 8 --mapping build/stencil-mapping.json &&
mpirun --oversubscribe --bind-to none -n 8 \
  build/mapping-program build/stencil-mapping.json
```

The process count must equal the mapping's rank count. Each MPI rank applies
its partition and halo partners, performs actual exchanges, and computes
three numerical cases. The report contains numerical summaries and defined
baseline/optimized halo payload. Tests compare those results with the Python
reference. Configured domain/socket membership is retained; OS NUMA binding
and target speedup remain unperformed/unmeasured.

A launch mapping follows a separate path: the program validates rank and
NVLink-domain membership and reports the full mapped rows. It does not assign
CUDA devices or start an inference server.

## Inspect a large mapping with one process

```sh
build/mapping-program --inspect build/stencil-mapping.json
```

`--inspect` validates mapping structure and relationships without requiring
one process per mapped rank. Its result is `status: inspected`, with
`execution: not_performed`, the rank count and original rank records. It is
not a numerical run. This path also reads launch mappings.

Rank/peer arrays are sized from the document. Strings retain their complete
UTF-8/JSON representation, including escaped characters; no fixed hostname,
domain or socket buffer is used. Invalid references, malformed JSON,
nonintegral rank fields, unrepresentable numeric/MPI counts, and actual
allocation failures produce explicit errors. These are data/API requirements,
not configurable resource admission limits.

## Inspect a Rubin rack

Use the [Rubin capture and inference walkthrough](../llm-topology/README.md#plan-inference-on-a-vera-rubin-nvl72-rack)
to create `/tmp/rubin-launch.json`. With Open MPI and a C11 compiler
on `PATH`, run from the checkout root.

```sh
mpicc -O2 -std=c11 -Wall -Werror -o /tmp/mapping-program \
  examples/mpi-mapping/main.c examples/mpi-mapping/vendor/yyjson/yyjson.c
/tmp/mapping-program --inspect /tmp/rubin-launch.json > /tmp/rubin-inspected.json
```

For `--tp 8`, expect 72 ranks in nine replicas, all in one NVLink
domain. Compare the `ranks` array with the input. Each component ID
is local to its owner. For example, `gpus[0]/chip` occurs on each of
18 compute trays. Reusing the same owner and component together
for a second rank fails validation. The reader preserves null host
and CUDA ordinal fields and reports `execution: not_performed`.

## Verify

The reader regressions need the local compiler and Open MPI, but no native
CompuTwin bundle or target GPU.

```sh
python3 -m unittest tests.acceptance.native_consumers.test_mapping_consumer -v
```

For real native capture plus small MPI numerical comparisons, follow the
[toolkit verification in the install guide](../../docs/install.md#from-a-prepared-local-release-bundle).
Set `COMPUTWIN_EVIDENCE_DIR` to collect generated mappings, compile commands
and program output under a chosen directory. Tests otherwise retain a fresh
temporary evidence directory and report assertion failures normally.
