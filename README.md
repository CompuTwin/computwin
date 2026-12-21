# CompuTwin

**Model the hardware. Optimize the code.**

Start with the hardware your code runs on. A circuit board, a RISC-V chip,
a workstation and a data center can each be the target. CompuTwin gives
engineers and coding agents a shared description of the parts, their
connections and the limits of what’s known.

[Try a board in your browser](https://computwin.org/examples/#board) ·
[Explore the examples](https://computwin.org/#examples) ·
[Read the CLI guide](docs/site/cli/docs/index.md)

## Follow one byte

Two identical boards plug into a carrier. Before writing firmware, ask which
serial channel reaches the second board. You can check the answer directly
from the saved hardware model.

[Set up the toolchain](docs/site/cli/docs/learning/setup.md), then run these
commands from the project root with a fresh output directory.

```sh
cargo build --locked -p fabric-cli --bin computwin
export PATH="${CARGO_TARGET_DIR:-$PWD/target}/debug:$PATH"
computwin build examples/designs/xiao-uart-cluster/design.v --require-checked -o /tmp/carrier.graph
computwin target brief /tmp/carrier.graph
computwin trace /tmp/carrier.graph --from carrier/host/tx1 --to 'carrier/sockets[1]/node/D7'
```

Try changing `tx1` to `tx0`. Only channel 1 reaches the second board.
[Trace the reply and select the firmware pins](docs/site/cli/docs/learning/coding-agent.md#trace-a-byte-on-a-circuit-board).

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
