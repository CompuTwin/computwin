# memdev_observe

C observation capture and layout library for clients (`include/memdev_observe.h`,
`src/capture.c`, `src/layout.c`, `src/writer.c`). It is a client implementation,
not an engine copy; `scripts/check_c_capture.py` and `scripts/check_c_layout.py`
exercise it.

See the [repository layout](../../AGENTS.md#layout) for owners.

The ordinary C11 demo lives in `examples/workloads/c-layout`. Capture does not
require a hardware model:

```sh
python3 scripts/check_c_layout.py --variant baseline --output /tmp/c-layout-baseline
python3 scripts/check_c_layout.py --variant reordered --output /tmp/c-layout-reordered
python3 scripts/check_c_capture.py --output /tmp/c-capture
python3 scripts/check_c_capture.py --sanitizers --output /tmp/c-capture-sanitized
python3 scripts/run_c_demo.py --unbound --output /tmp/c-demo-unbound
```

For declared file bindings, copy the workload into scratch and build the current
Verilog design using the pinned toolchain. The runner captures the sealed SQLite model. It never launches authoring tools
or asserts measured hardware placement.

```sh
cp -R examples/workloads/c-layout /tmp/c-demo-project
computwin build examples/designs/c-layout-machine/design.v -o /tmp/c-demo-project/machine.graph
python3 scripts/run_c_demo.py --project /tmp/c-demo-project --output /tmp/c-demo-bound
python3 scripts/check_c_demo_machine.py --computwin /path/to/computwin --output /tmp/c-machine-check
python3 scripts/check_c_demo_runner.py --computwin /path/to/computwin \
  --machine-report /tmp/c-machine-check/report.json --output /tmp/c-runner-check
```

The synthetic target retains unknown NIC service capacity and unknown physical
cable reach. The machine checker requires the exact unknown-reach diagnostic,
checks device/component identities and known memory service against independent
expectations, and rejects a duplicate Verilog instance. The Rust
service-resources test re-seals a model with a memory-to-CPU identity
collision and checks the native semantic diagnostic.
