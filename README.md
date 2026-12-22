# CompuTwin

**Your coding agent knows the code. Show it the hardware.**

CompuTwin gives coding agents a model of your machine that they can query from
the command line: which cores share a cache, which pin a trace reaches, which
GPUs share a network. It works with any agent that can run shell commands, and
the same kind of model covers a circuit board, a workstation or a data center.

[Try it in your browser](https://computwin.org/examples/#board) ·
[Watch the overview (1:30)](https://youtu.be/-j7nF7nXoC0) ·
[Read the docs](https://computwin.org/computwin/)

[![Illustration of a carrier board with a host chip wired to two XIAO ESP32-S3 boards](docs/assets/uart-carrier.jpg)](https://computwin.org/examples/#board)

## Get started

On an Apple silicon Mac with macOS 14 or later, run this in your project folder.

```sh
brew install computwin/tap/computwin
computwin import local
```

This saves a model of your computer in `my-computer/`. Now give your coding
agent a task.

```text
Find a performance bottleneck in this project.
Run computwin target brief my-computer/host.graph and use a hardware fact to
guide an optimization.
Benchmark before and after. Verify that the results still match.
```

Watch an agent [find false sharing on a Mac (1:00)](https://youtu.be/Fktzgq_a0Jo).

**On Linux,** [build the CLI from source](docs/site/cli/docs/learning/setup.md#build-the-current-cli),
then use the same `import` command. You can also
[import Kubernetes nodes or a cable sheet](docs/site/cli/docs/learning/hardware.md).

## Follow one byte

The board above has a host with two serial channels and two identical boards.
Your firmware runs on the second board. Which channel reaches it, and which
pins should the code use? The source code can't tell your agent. The wiring can.

With the Homebrew install and Python 3.9 or later, run

```sh
ct="$(brew --prefix computwin)"
python3 "$ct/share/computwin/examples/quickstart/run.py" board --socket 1
```

Channel 1 reaches the second board on pin D7, and the reply leaves on D6.
Channel 0 has no path to it.

<details>
<summary>Trace it yourself from a source checkout</summary>

[Build the CLI](docs/site/cli/docs/learning/setup.md#build-the-current-cli)
and put it on your `PATH`, then run this from the repository root.

```sh
graph="$(mktemp -d)/carrier.graph"
computwin build examples/designs/xiao-uart-cluster/design.v --require-checked -o "$graph"
computwin trace "$graph" --from carrier/host/tx1 --to 'carrier/sockets[1]/node/D7'
computwin trace "$graph" --from 'carrier/sockets[1]/node/D6' --to carrier/host/rx1
```

Look for `rx_trace` and `tx_trace` in the output.

</details>

[Rule out channel 0 and write the firmware](docs/site/cli/docs/learning/coding-agent.md#trace-a-byte-on-a-circuit-board).

## More questions to ask

Each example has a browser demo, a local command and a prompt for your agent.

| Hardware | Question | Answer from the model |
| --- | --- | --- |
| [CPU sockets](https://computwin.org/examples/#numa) | Which tasks should share a socket? | The best of 70 placements cuts cross-socket traffic from 37,440 to 5,184 bytes per step |
| [RISC-V chip](https://computwin.org/examples/#mesh) | Can a core keep this write local? | Bank 65 is five hops from core 0; its own bank is zero |
| [GPU kernel](https://computwin.org/examples/#kernel) | How can one extra column help 32 threads? | A stride of 33 words instead of 32 takes an estimated 1 round of bank accesses instead of 32 |
| [LLM inference](https://computwin.org/examples/#inference) | Will a 405B model fit on two GPUs? | No. Four is the smallest tested configuration that fits |
| [Power delivery](https://computwin.org/examples/#signal) | Which chips lose power when a part fails? | A rack power strip takes out two dies; one regulator takes out one |
| [Rack failure](https://computwin.org/examples/#outage) | Where can a 64-GPU job run if a rack fails? | On two other racks, four intact groups of eight on each |

These are calculated from modeled hardware, not measured speedups.
[Run all nine examples](docs/site/cli/docs/learning/runnable-examples.md).

## How it works

1. **Describe the hardware.** Import it, or write it as
   [structural Verilog](docs/contracts/verilog-design-conventions.md) with JSON
   specifications and Tcl constraints.
2. **Build a model.** CompuTwin checks the design and saves it as a queryable
   `model.sqlite`.
3. **Let your agent query it.** `computwin target brief` gives an overview.
   Other queries inspect a device, follow a connection or
   [simulate a failure](docs/site/cli/docs/learning/runnable-examples.md#inspect-a-rack-failure-as-json).

Facts that nobody supplied stay unknown, so your agent can see what it still
needs to measure. A model describes hardware; it doesn't predict how fast your
code will run. Benchmark on the real machine before you keep a change.

## Project status

CompuTwin is an early preview, and commands and file formats can still change.
Prebuilt binaries are available for Apple silicon; Linux x86-64 builds from
source. See the [releases](https://github.com/CompuTwin/computwin/releases)
and [known limitations](docs/known-limitations.md).

Tried it on your own hardware? Tell us what your agent got right or wrong in
[Discussions](https://github.com/CompuTwin/computwin/discussions).
Report reproducible bugs in [Issues](https://github.com/CompuTwin/computwin/issues).

## Learn more

- [Use CompuTwin with your coding agent](docs/site/cli/docs/learning/coding-agent.md)
- [Design your own system](docs/quickstart.md)
- [Browse the example designs](examples/README.md)
- [Read the agent CLI guide](docs/agent-cli-guide.md)
- [Understand the architecture](ARCHITECTURE.md)
- [Contributing](CONTRIBUTING.md) and [reporting a security issue](SECURITY.md)

## License

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option. Some
components keep their own terms; see [third-party attribution](THIRD_PARTY.md).
