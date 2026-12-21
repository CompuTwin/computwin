# Place work on Ironwood with your coding agent

[Set up the CLI](setup.md) and open the repository root in your agent.
You need Python 3.12+ and the Python client from this checkout.
For a shorter exercise, [start with a pair of servers](coding-agent.md).

Imagine dividing a simulation into 64 blocks. Each worker, or *rank*, sends
data to its six neighbors on every step. Opposite faces of the grid meet.
Should you number the workers in host order? The answer depends on the links.

Build the example [Ironwood slice](https://github.com/CompuTwin/computwin/blob/main/examples/designs/ironwood-tpu7x/README.md).
Keep this shell open for the checks below.

```sh
work=$(mktemp -d /tmp/computwin-agent.XXXXXX)
model="$work/ironwood.graph"
computwin build examples/designs/ironwood-tpu7x/design.v -o "$model"
computwin target describe "$model"
computwin target brief "$model" --json > "$work/brief.json"
printf 'Work directory: %s\nCLI: %s\n' "$work" "$(command -v computwin)"
```

Look for `diagnostic_only`, an unknown runtime and a list of stand-ins.
The model has 64 compute packages and 64 logical routers. The two chiplets
in each package share a network endpoint. We will assign one rank per
package. This is a choice for the simulation, independent of how many
devices a runtime might expose.

## Ask for code

Paste the two printed paths into your agent's chat, then copy this prompt.
The agent can work entirely in the temporary directory. Keep private models
and raw outputs within your approved environment.

```text
Use the work directory and CLI I supplied. Run from the CompuTwin repo root.
Treat ironwood.graph in the work directory as the target. Read its target
brief and describe output. Report the snapshot fingerprint and one unknown.

For a periodic seven-point stencil, compare host order with placement derived
from the links. Set PYTHONPATH=python/computwin_topology/src and run python3
examples/showcase/torus_halo.py on the graph with --executable pointing to
the supplied CLI. Save stdout as placement.json in the work directory.

Write lookup.py beside placement.json. Take a rank argument and print only
its device path. Read the ranks from placement.json, check its snapshot
against brief.json's snapshot.fingerprint and fail for a mismatch or a
missing rank. Test it. Keep the checkout and the model unchanged.

Which placement would you use and why? Show the send counts by hop count,
total link traversals and the evidence for your choice. Do not predict speed.
```

## Check the result

You can reproduce the agent's input independently. The
[placement example](https://github.com/CompuTwin/computwin/blob/main/examples/showcase/torus_halo.py)
opens a frozen target session, follows the links and verifies the neighboring
pairs. Save a separate copy for comparison.

```sh
PYTHONPATH=python/computwin_topology/src python3 examples/showcase/torus_halo.py \
  "$model" --executable "$(command -v computwin)" > "$work/check.json"
python3 - "$work" <<'PY'
import json, pathlib, sys
root = pathlib.Path(sys.argv[1])
def read(name):
    return json.loads((root / name).read_text())
plan = read("check.json")
assert plan["snapshot"] == read("brief.json")["snapshot"]["fingerprint"]
assert plan == read("placement.json")
assert len({r["device"] for r in plan["ranks"]}) == 64
print(plan["snapshot"])
for order, counts in plan["messages_by_hops"].items():
    print(order, counts, sum(int(h) * n for h, n in counts.items()))
PY
```

| Rank order | One hop | Two hops | Four hops | Total link traversals |
| --- | ---: | ---: | ---: | ---: |
| Host then chip (`numeric_order`) | 192 | 128 | 64 | 704 |
| From the links (`torus_order`) | 384 | 0 | 0 | 384 |

Both placements send 64 × 6 = 384 messages. The second keeps every message
one hop away. The totals count shortest paths between routers. Timing also
depends on contention, scheduling and other facts outside this model.

Review the agent's code before running it. Check one assignment against the
CLI and try a rank outside the grid.

```sh
python3 "$work/lookup.py" 4
computwin target inspect "$model" --entity '{"kind":"device","path":"hosts[0]/chips[2]/node"}'
python3 "$work/lookup.py" 64
```

Rank 4 should print `hosts[0]/chips[2]/node`. The last command **should fail**
because ranks run from 0 to 63. Ask the agent to test a mismatched
fingerprint on copies of the two JSON files as well.

**Try a second machine.** Repeat the build and placement steps in a fresh
directory with `examples/designs/cray-t3e-torus/design.v`. Both orders now
take 384 traversals. The [worked comparison](https://github.com/CompuTwin/computwin/blob/main/examples/showcase/README.md#map-a-periodic-stencil)
shows why the same numbering rule has different consequences.
