# GB200 NVL72 merged core: structure counterpart

Native entrypoint for the independently pinned `examples/reference/nvidia/gb200-nvl72/nvl72_16plane_merged_core.structure.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/reference/nvidia/gb200-nvl72/nvl72_16plane_merged_core.structure.yaml` prints it).
It shares reusable HDL and hardware specifications with the
[intent counterpart](../gb200-merged-core/README.md). The manifests select separate
plane facts: the structure keeps unknown logical plane ordinals, while the intent
explicitly declares them. Names and hierarchy position do not supply absent facts.

The local [Verilog](design.v), [manifest](design.json) and
[constraints](constraints.tcl) are the runnable authoring inputs. From repository root:

```sh
computwin validate examples/designs/gb200-merged-core-structure/design.v
computwin build examples/designs/gb200-merged-core-structure/design.v -o /tmp/gb200-merged-core-structure.graph
computwin inspect /tmp/gb200-merged-core-structure.graph
```

All other original inventory, wiring, optics, placement, geometry and unknown-fact
boundaries remain those described by the intent counterpart. This is a configured
source comparison, not new vendor validation. Runtime compilation does not read
legacy YAML. Exact source tests independently expand each pinned original and
compare its counterpart, including plane facts, persistence and mutation controls:

```sh
cargo test --locked -p fabric-engine --test integration_2 verilog_nvidia_gb200_source:: -- --test-threads=1
```

RT-ARCH-178 records the source distinction and repair. New-counterpart source
qualification is running; final exact-candidate `make test-k8s` remains pending.
Static discovery checks do not establish runtime qualification.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Include roots: `libraries/topologies/`
- Specifications: `specifications/configured/gb200-merged-core.json`, `specifications/nvidia/nvl72.json`, `specifications/configured/gb200-merged-core-plane-structure.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/gb200-merged-core-structure/design.json` passes.
