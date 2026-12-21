# Run the nine examples

Each [browser demo](https://computwin.org/examples/) has a matching local
exercise and a prompt you can give a coding agent. The page shows saved results.
The commands below build checked hardware models in new temporary directories,
query them and print the paths. They do not contact a scheduler or a live device.

## Choose an installation

- **Apple Silicon** — [install or upgrade with Homebrew](setup.md#install-the-apple-silicon-preview).
  Use `computwin` 0.2.0-preview.2 or newer and Python 3.9 or later. Copy any
  command below into Terminal. The examples use only the Python standard library.
- **Linux or a source checkout** — [build the CLI](setup.md#build-the-current-cli).
  At the checkout root use `python3 examples/quickstart/run.py outage`.
  Replace `outage` with any case and its options below. Give your agent that
  command and the path to your CLI.
- **Already have a matching CLI?** [Download the examples ZIP](https://github.com/CompuTwin/computwin/releases/download/v0.2.0-preview.3/computwin-examples-0.2.0-preview.3.zip).
  Unzip it, enter `computwin-examples` and put `computwin` on your PATH
  or set `COMPUTWIN_BIN` to the executable. Use the same commands as a source
  checkout. The ZIP contains the designs, libraries and Python code.

Add `--json` after the case for the evidence and model IDs. The helper
keeps each graph for [follow-up queries](coding-agent.md#share-a-model-across-agents).
Remove the temporary directory once you are done. A failed check stops the
example. [Read the example code](https://github.com/CompuTwin/computwin/tree/v0.2.0-preview.3/examples/quickstart).

## Circuit board

[Open the demo](https://computwin.org/examples/#board) · Design `xiao-uart-cluster`

```sh
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" board \
  --socket 1
```

Host TX1 reaches D7. The reply travels from D6 to RX1. Channel 0 has no path to this socket. Try --socket 0 to move the firmware to the other board.

**Give this to your coding agent**

```text
Choose UART pins for firmware on the second board. Trace the request and reply, name both conductors and show why channel 0 fails. Try socket 0 as a control. Which settings still need a datasheet or a measurement?

Use the installed CompuTwin example on this Mac.
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" board \
  --socket 1 --json

Use "$ct/bin/computwin" for follow-up queries. Cite the checked model ID, graph path and any warnings. If a check fails, explain it and stop. Leave installed files unchanged.
```

## RISC-V mesh

[Open the demo](https://computwin.org/examples/#mesh) · Design `riscv-datacenter`

```sh
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" mesh \
  --bank 65
```

Core 0 reaches bank 65 in five mesh hops. The same word offset in its own bank takes zero hops. Try --bank 0 to check the local address.

**Give this to your coding agent**

```text
Place a private word for core 0. Compare bank 65 with bank 0 at the same offset. Show both addresses, the bank size and every hop. Explain when moving the word would be unsafe. Do not infer latency from hop count.

Use the installed CompuTwin example on this Mac.
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" mesh \
  --bank 65 --json

Use "$ct/bin/computwin" for follow-up queries. Cite the checked model ID, graph path and any warnings. If a check fails, explain it and stop. Leave installed files unchanged.
```

The exercise selects one chip and checks the modeled links along the route.
The browser illustrates an RTL request. The local test checks connectivity
and makes no claim about cycles.

## GPU kernel

[Open the demo](https://computwin.org/examples/#kernel) · Design `rack-to-chip-illustrative-gpu`

```sh
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" kernel \
  --stride 34
```

For 32 lanes, strides of 32, 33 and 34 words need an estimated 32, 1 and 2 rounds of bank accesses. Try --stride 64 to check another multiple of the bank count.

**Give this to your coding agent**

```text
Choose a row stride for a GPU tile read down a column. Compare strides of 32, 33, 34 and 64 words. Show the bank mapping and extra storage per row. Identify assumptions from gpu_memory_model.json and propose a benchmark before claiming a speedup.

Use the installed CompuTwin example on this Mac.
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" kernel \
  --stride 34 --json

Use "$ct/bin/computwin" for follow-up queries. Cite the checked model ID, graph path and any warnings. If a check fails, explain it and stop. Leave installed files unchanged.
```

The bank geometry comes from `examples/case_studies/gpu_memory_model.json`.
The calculation estimates bank contention for the configured access pattern.

## CPU sockets

[Open the demo](https://computwin.org/examples/#numa) · Design `numa`

```sh
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" numa
```

Of 70 balanced placements, the best cuts modeled cross-socket traffic from 37,440 to 5,184 bytes per step. Add --interleaved to test a different ordering of the memory domains.

**Give this to your coding agent**

```text
Place eight simulation blocks on two CPU sockets. Keep four blocks per socket. Compare directed bytes per step before and after, then repeat with --interleaved. Explain how you mapped memory domains to sockets and how you would check runtime affinity.

Use the installed CompuTwin example on this Mac.
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" numa --json

Use "$ct/bin/computwin" for follow-up queries. Cite the checked model ID, graph path and any warnings. If a check fails, explain it and stop. Leave installed files unchanged.
```

The alternative design is `numa-interleaved`. Byte counts describe the
modeled exchange per step. CPU pinning and measured latency require a runtime.

## Power delivery

[Open the demo](https://computwin.org/examples/#signal) · Design `site-to-die`

```sh
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" signal
```

A rack power strip failure takes two dies offline. Losing one voltage regulator affects just one die. Compare the two failure paths and choose a backup outside their shared power supply.

**Give this to your coding agent**

```text
Choose a backup for the first board. Compare the power strip and regulator failures as independent events. Name the power paths and affected dies. Justify the backup location and identify any remaining common power dependencies.

Use the installed CompuTwin example on this Mac.
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" signal --json

Use "$ct/bin/computwin" for follow-up queries. Cite the checked model ID, graph path and any warnings. If a check fails, explain it and stop. Leave installed files unchanged.
```

## Shared model

[Open the demo](https://computwin.org/examples/#shared) · Design `site-to-die`

```sh
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" shared \
  --cable-mm 7000
```

Changing a 6 m cable to 7 m makes the fiber path 10 m instead of 9 m. The receive pin and power failure results stay the same. Try --cable-mm 8000 to test a second edit in a temporary copy.

**Give this to your coding agent**

```text
Report what a firmware developer, network engineer and reliability engineer need to know after one cable edit. Compare the two model IDs, receive pin, total fiber length and unpowered dies. Identify the complete graph directory to share with another agent.

Use the installed CompuTwin example on this Mac.
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" shared \
  --cable-mm 7000 --json

Use "$ct/bin/computwin" for follow-up queries. Cite the checked model ID, graph path and any warnings. If a check fails, explain it and stop. Leave installed files unchanged.
```

## LLM inference

[Open the demo](https://computwin.org/examples/#inference) · Design `vera-rubin-nvl72`

```sh
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" inference \
  --tokens 8192
```

For this 405B workload, four GPUs are the smallest tested configuration that fits. Each needs about 221 GB of the modeled 288 GB. Try --tokens 32768 to see how a longer context changes memory use.

**Give this to your coding agent**

```text
Size a 405B inference workload for eight concurrent sequences. Compare 8,192 and 32,768 tokens at 1, 2, 4 and 8 GPUs. Report bytes per GPU, modeled capacity and the smallest tested configuration that fits. Distinguish GPU packages from dies and list the live checks needed before launch.

Use the installed CompuTwin example on this Mac.
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" inference \
  --tokens 8192 --json

Use "$ct/bin/computwin" for follow-up queries. Cite the checked model ID, graph path and any warnings. If a check fails, explain it and stop. Leave installed files unchanged.
```

The estimate uses `examples/llm-topology/model-405b.json` and the capacity of
GPU packages on one modeled rack. Some reachability checks for this design
require the original sources. The runner replays them against the graph and
reports `checked source replay`. Free memory and serving overhead still need
to be checked on the target.

## LLM training

[Open the demo](https://computwin.org/examples/#training) · Design `nvl72-two-racks`

```sh
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" training \
  --group-size 8
```

Each rack has 72 GPUs in its own NVLink domain. Nine groups of eight fit per rack, for 18 groups across both racks. Try --group-size 16 and count the unused GPUs in each rack.

**Give this to your coding agent**

```text
Place tensor-parallel training groups within rack-scale NVLink domains. Compare groups of 8 and 16. Show the logical GPU-to-switch connections checked per rack, intact groups and unused GPUs. Explain which traffic could still cross racks.

Use the installed CompuTwin example on this Mac.
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" training \
  --group-size 8 --json

Use "$ct/bin/computwin" for follow-up queries. Cite the checked model ID, graph path and any warnings. If a check fails, explain it and stop. Leave installed files unchanged.
```

## Rack failure

[Open the demo](https://computwin.org/examples/#outage) · Design `gb200-16rack`

```sh
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" outage \
  --row 0 --free03 32 --free05 32
```

Rack 04 in row 0 is DC/HALL/rows[0]/row/racks[3]/unit. The failure takes 72 GPUs offline. Racks 03 and 05 each take four intact groups of eight. Change the free counts to 31 and 33. Only seven whole groups fit, so the planner declines to assign the job.

**Give this to your coding agent**

```text
Replan a 64-GPU job after Rack 04 in row 0 fails. Verify the physical scope and affected trays against the graph. Keep each group of eight in one NVLink domain and assign ranks 0 through 63 once each. Show why 31 and 33 free slots cannot fit all eight groups. Separate supplied availability from inventory. Do not reserve or migrate anything.

Use the installed CompuTwin example on this Mac.
ct="$(brew --prefix computwin)"
ex="$ct/share/computwin/examples"
demo="$ex/quickstart/run.py"
python3 "$demo" outage \
  --row 0 --free03 32 --free05 32 --json

Use "$ct/bin/computwin" for follow-up queries. Cite the checked model ID, graph path and any warnings. If a check fails, explain it and stop. Leave installed files unchanged.
```

## Inspect a rack failure as JSON

The GB200 example models 16 compute racks. For Rack 04, the display counts
from one and the design counts from zero.
Row 0 and row 1 each have a fourth compute rack. Use the complete scope to
select one. You can use the graph printed above or build the same model
directly with the installed CLI.

```sh
ct="$(brew --prefix computwin)"
cli="$ct/bin/computwin"
design="$ct/share/computwin/examples/designs/gb200-16rack/design.v"
graph="$(mktemp -d)/gb200.graph"
"$cli" build "$design" --require-checked -o "$graph"
"$cli" simulate "$graph" --fail-scope 'DC/HALL/rows[0]/row/racks[3]/unit' --json
```

Read `format` (`computwin.simulation.v1`), compare `model_id` with the
`source.sha256` from `target describe --json` and inspect each entry in
`scenarios`. For this rack, check these fields.

| Field | What to look for |
| --- | --- |
| `scopes[0].owners_by_kind` | 72 GPUs, 18 compute owners and 18 switch ASICs. These 108 owners include internal components. |
| `failed_parts` | Paths and kinds of the 27 directly failed trays, 18 compute and nine switch trays. |
| `survivors.complete` | Require `true` before treating the impact on surviving devices as complete. |
| `survivors.cut_off` and `survivors.degraded` | Inspect the disconnected pins and the lost and retained paths on surviving devices. Empty lists of affected survivors can coexist with direct failures. |

Named cable, scope and vertex failures support `--json` on sealed models.
Repeated scopes or cables form a union within that action. Different actions
produce separate scenarios against the original model. Pair counts are
decimal strings so a client can preserve large values. Check the exit status
before parsing. Use text mode for workspace observations or criticality rankings.

To check the rack inventory independently, use `target query --operation list`
with `hierarchy_scope` for devices, panels, racks or rack equipment. Query
`internal_component` or `internal_port` with each device's `owner_path`.
Use `target session` for paged results. The example verifies all 1,296 logical
GPU-to-switch associations per rack. Free slots are a scenario input. They
do not establish available runtime device IDs or guarantee a reservation.
