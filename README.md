# CompuTwin

**Model the hardware. Optimize the code.**

Start with the hardware your code runs on. A circuit board, a RISC-V chip,
a workstation and a data center can each be the target. CompuTwin gives
engineers and coding agents a shared description of the parts, their
connections and the limits of what’s known.

[Try a board in your browser](https://computwin.org/examples/#board) ·
[Explore the examples](https://computwin.org/#examples) ·
[Read the CLI guide](docs/site/cli/docs/index.md)

## Import this computer

On an Apple silicon Mac running macOS 14 or later, use Homebrew.

```sh
brew install computwin/tap/computwin
computwin import local
```

The CLI saves the observations and checked model in `my-computer/`.
Ask your agent to find a bottleneck in your project, use
`computwin target brief my-computer/host.graph` to guide a change,
benchmark before and after, and verify the results.

[Import a machine, Kubernetes node pool or cable sheet](docs/site/cli/docs/learning/hardware.md)
· [Build from source](docs/site/cli/docs/learning/setup.md#build-the-current-cli)
· [Explore the examples](https://computwin.org/examples/)

## Follow one byte

Two identical boards plug into a carrier. Which host channel reaches the
second board, and which pin carries its reply?

Check the [build prerequisites](docs/site/cli/docs/learning/setup.md), then
run this from the repository root. The CLI includes the tools for this design.

```sh
cargo build --locked -p fabric-cli --bin computwin
export PATH="${CARGO_TARGET_DIR:-$PWD/target}/debug:$PATH"
command -v computwin
graph="$(mktemp -d)/carrier.graph"
computwin build examples/designs/xiao-uart-cluster/design.v --require-checked -o "$graph"
computwin trace "$graph" --from carrier/host/tx1 --to 'carrier/sockets[1]/node/D7'
computwin trace "$graph" --from 'carrier/sockets[1]/node/D6' --to carrier/host/rx1
```

Look for `rx_trace` and `tx_trace`. The board receives on D7 and replies on
D6 over channel 1. [Rule out channel 0 and choose firmware pins](docs/site/cli/docs/learning/coding-agent.md#trace-a-byte-on-a-circuit-board).
For a hardware overview, run `computwin target brief "$graph"`.

Already have a compatible CLI and a saved model?
[Query your own target](docs/site/cli/docs/learning/coding-agent.md#use-your-own-target)
without rebuilding the design.

## Choose a target

| Target | Question to explore |
| --- | --- |
| [RISC-V chip](specifications/riscv/README.md) | How does firmware on 128 cores use local memory and send requests across a chip? |
| [GPU kernel](examples/case_studies/) | How does the stride of a shared array change which memory banks the threads use? |
| [Two CPU sockets](examples/workloads/README.md) | Which workers should be neighbors to reduce traffic between sockets? |
| [Language model](examples/llm-topology/README.md) | How much GPU memory does a serving plan require? Which GPUs should train together? |
| [Site to die](examples/designs/site-to-die/README.md) | Which chips lose power when a regulator fails? What if the whole rack loses power? |

## From design to code

Write the [structural Verilog](docs/contracts/verilog-design-conventions.md)
that describes your components and connections. Supply sourced facts in JSON
and placement or connectivity constraints in Tcl. CompuTwin checks the
design and writes a queryable `model.sqlite` in the output directory.

Open a design with [the viewer](apps/desktop/), explore the
[Unreal viewer](apps/unreal/README.md) or query the saved model through
`computwin target`. The [VS Code extension](packages/extension/README.md),
Node and Python clients, [contracts](contracts/) and
[native observation library](native/memdev_observe/) support code
development against a particular target.

A model describes the facts and assumptions supplied to it. Check a
placement against the current inventory and measure performance on the
target before you rely on a performance estimate.

## Work with the source

Read the [contribution guide](CONTRIBUTING.md), [code of conduct](CODE_OF_CONDUCT.md)
and [security policy](SECURITY.md). CompuTwin is available under
[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option.
Individual components retain their own terms in [Third-party attribution](THIRD_PARTY.md).
