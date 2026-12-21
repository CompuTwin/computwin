# Example workload clients

These consuming applications own stencil optimization, LLM placement and memory
estimation, local reference execution, and server recipe generation. They are
source examples, outside the installed CompuTwin machine-facts package.

For a desktop example, [Know your computer](know-your-computer/README.md)
uses the saved target's cache line width to lay out eight independent
counters and times both versions. It runs without the Python package.

Install `python/computwin_topology`, then run from the checkout or toolkit root:

```sh
python3 -m examples.workloads run examples/portable-stencil/machines/numa.json --shape 64 8 8
python3 -m examples.workloads infer contracts/topology/examples/gpu-capture.json \
  --mode inference --model examples/llm-topology/model-8b-inference.json \
  --launch-map /tmp/launch-mapping.json &&
python3 -m examples.workloads launch /tmp/launch-mapping.json --model example-model
```

For another working directory, invoke `examples/workloads/run.py` by its absolute
path. Copy this package and its parent `examples/__init__.py` into a new project
to adapt it. The core wheel supplies only the machine-facts dependency.

For a capture from a built Verilog design, follow the
[Rubin rack walkthrough](../llm-topology/README.md#plan-inference-on-a-vera-rubin-nvl72-rack).
Compare a 405B decoder at four tensor-parallel widths using each package's
configured capacity. Check every rank's memory balance even when the plan
passes structural validation. The [machine guide](../showcase/README.md)
also covers CPU locality, memory banks and interconnects.

A missing GPU count is unsupported, with its property, device and source in
the error. Correct the machine definition and recapture. Use exact GPU
components for placement and keep missing runtime bindings unknown.

Known GPU identities must be unique across the entire launch mapping. Workload
sizes must be finite and valid before memory estimation. Estimates are only
client calculations; no target allocation or performance is established.

The stencil's process assignment is logical. Physical NUMA affinity is unbound.
Launch recipes never execute GPU servers. Client mapping formats under
`contracts/topology` describe these examples, not core placement policy.
