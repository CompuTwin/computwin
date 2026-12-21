# Use CompuTwin with your coding agent

Give your agent a path to the machine model. It can look up a device, follow
its connections and use those facts in code. You can check its answer against
the same snapshot. Any coding agent with permission to run local commands can
do this through the CLI. An editor extension is optional.

**Have a model already?** [Use your own target](#use-your-own-target).
Start with a [circuit board](#trace-a-byte-on-a-circuit-board), a
[server pair](#try-one-prompt) or a [simulation on the Ironwood network](rank-placement.md).

## Trace a byte on a circuit board

Two XIAO ESP32-S3 boards plug into the same carrier. The host needs a reply
from the board in socket 1. A scan of the host alone can miss which serial
channel reaches that socket. Give your agent this task.

> Build the XIAO UART carrier. Check whether host channel 0 can reach
> socket 1. Find the channel that does, trace the reply and tell me which
> receive and transmit pins to use in firmware. Show the evidence for each
> choice. Leave unmodeled details unknown.

If you [installed the Homebrew preview](setup.md#install-the-apple-silicon-preview),
use these commands to select the installed CLI and its examples. The
commands below write their output to a temporary directory.

```sh
export PATH="$(brew --prefix computwin)/bin:$PATH"
cd "$(brew --prefix computwin)/share/computwin"
```

If you [built from source](setup.md#build-the-current-cli), stay at the
repository root instead. The first trace follows the host’s request. The second
follows the reply. Quote the paths so the shell leaves the brackets intact.

```sh
graph="$(mktemp -d)/carrier.graph"
computwin build examples/designs/xiao-uart-cluster/design.v --require-checked -o "$graph"
computwin trace "$graph" --from carrier/host/tx1 --to 'carrier/sockets[1]/node/D7'
computwin trace "$graph" --from 'carrier/sockets[1]/node/D6' --to carrier/host/rx1
computwin ports "$graph" 'carrier/sockets[1]/node'
```

Look for the `rx_trace` and `tx_trace` conductors. Host channel 1 reaches D7
on socket 1. D6 carries the reply back to the host. The length is unknown.
The CLI excludes unknown lengths from its total, so a zero subtotal does
not establish a physical distance.

Now try the other channel against the same pin. This check expects the
specific “no path” diagnostic. A missing model or a typo must fail the check.

```sh
if computwin trace "$graph" --from carrier/host/tx0 --to 'carrier/sockets[1]/node/D7' > "$graph.control" 2>&1
then
    echo "Unexpected connection from channel 0" >&2
    false
else
    grep -F 'no path between carrier/host/tx0 and carrier/sockets[1]/node/D7' "$graph.control"
fi
```

For an overview of the same model, run `computwin target brief "$graph"`.
Expect six hardware groups and an unknown runtime. The model describes
wiring. It supplies no runtime contract or baud rate.

The [Seeed pin map](https://wiki.seeedstudio.com/xiao_esp32s3_getting_started/#hardware-overview)
identifies D7 as GPIO44 and D6 as GPIO43.

For example, if both ends use 115200 baud and 8N1, an Arduino ESP32 sketch
can initialize the serial port in `setup()` with the receive pin first, as
specified by the [Espressif serial API](https://docs.espressif.com/projects/arduino-esp32/en/latest/libraries/serial.html).

```cpp
constexpr int rxPin = 44;
constexpr int txPin = 43;
Serial1.begin(115200, SERIAL_8N1, rxPin, txPin);
```

The hardware model establishes connectivity. This example chooses the baud
rate and framing. The trace length, power delivery and behavior of a physical
board still need independent evidence.

## Try one prompt

[Set up the CLI](setup.md) and open your CompuTwin checkout in your agent.
Give it the path from `command -v computwin` if it runs in a different shell.
Paste this request.

```text
I need to place two workers that exchange data often. One is on host 0.
Would you put its peer on host 1 or host 7 to cross fewer cables?

Use the local computwin CLI from this checkout. Build
examples/designs/minimal-leaf-spine/design.v into a new temporary directory
under /tmp. Use target describe and target brief to identify the machine.
Use ports and trace to compare the two paths. Leave the checkout unchanged.

Show the graph directory, snapshot fingerprint, endpoints and number of
cable segments on each path. Explain which worker placement you would test
first and one thing you cannot infer about application performance.
```

## Check the answer

Your agent should choose **host 1** for this criterion. Both workers attach
to `leaf_a`. Host 7 attaches to `leaf_b`, so the path also crosses the spine.
The topology alone cannot tell you which worker finishes first.

| From host 0 to | Switches on the path | Cable segments | Modeled cable length |
| --- | --- | ---: | ---: |
| Host 1 | `leaf_a` | 2 | 4 m |
| Host 7 | `leaf_a`, `spine`, `leaf_b` | 4 | 20 m |

Replace the path below with the graph directory the agent returned. Check
the fingerprint in the first line of `target describe`. The trace reports
internal hops separately. Count the cables for this question.

```sh
model=/path/from/your/agent.graph
computwin target describe "$model"
computwin ports "$model" 'hosts[0]/server'
computwin trace "$model" --from 'hosts[0]/server/nic0' --to 'hosts[1]/server/nic0'
computwin trace "$model" --from 'hosts[0]/server/nic0' --to 'hosts[7]/server/nic0'
```

## Ask for code

[Have your agent write a rank lookup](rank-placement.md). The next exercise
uses the Python client to read the links between 64 compute packages, then
checks the agent's placement against the same snapshot. Run it on a second
machine to see when the original ordering is already good.

## Use your own target

Keep the [saved model](../dsl/system-model.md) together, including
`model.sqlite` and `trust/model.sqlite.json`. Give the agent read access to
the directory and the matching CLI. From your application repository, point
`model` at that directory. Start with a small query.

```sh
model=/absolute/path/to/your.graph
computwin target describe "$model"
computwin target brief "$model"
```

Pick an example device path from the output and use it with `target inspect`
as in the [rank check](rank-placement.md#check-the-result). A one-shot `target query` must fit on one page.
For larger results, narrow the query or use `target session` to follow the
cursor. Put a short instruction like this in your project's agent instructions,
replacing the path and adding your normal test command. Share only the
queries and results your agent is authorized to see.

```text
Use /absolute/path/to/your.graph as the target. Start with computwin target
describe and target brief. Query only the devices and connections relevant
to the change. Cite the fingerprint, paths and facts behind your decision.
Keep configured values, stand-ins and runtime observations separate. If a
required fact is missing, say what to measure or choose a safe fallback.
Test the change with the project's tests. Recheck the fingerprint before
reporting results. If it changed, repeat the queries and revisit the code.
```

For repeated queries, use [the Python client](https://github.com/CompuTwin/computwin/blob/main/python/computwin_topology/README.md)
or [a CLI session](https://github.com/CompuTwin/computwin/blob/main/docs/agent-cli-guide.md#query-a-target-for-code-development).
The [editor workflow](https://github.com/CompuTwin/computwin/blob/main/docs/agent-workflow.md)
also connects source code to a target. For other tasks, try
[assigning decoder replicas or checking memory access patterns](https://github.com/CompuTwin/computwin/blob/main/examples/showcase/README.md).
