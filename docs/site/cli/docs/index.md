# CompuTwin

Model the hardware your code runs on. Your target might be a circuit board,
a chip you designed in Verilog, a workstation or a data center. Engineers and
coding agents can query the same saved model to see which parts are present,
how they connect and what remains unknown.

## [Import your hardware](learning/hardware.md)

Start with [your computer](learning/hardware.md#this-computer), a
[Kubernetes node pool](learning/hardware.md#kubernetes) or a
[cable sheet](learning/hardware.md#cable-sheet). Give your agent the
observations and ask it to check one assumption in your project.

## [Run an example](learning/runnable-examples.md)

[Install the CLI with Homebrew](learning/setup.md#install-the-apple-silicon-preview)
and choose from nine projects with ready-to-copy agent prompts. Try
[reducing traffic between CPU sockets](learning/runnable-examples.md#cpu-sockets)
or [replanning a job after a rack failure](learning/runnable-examples.md#rack-failure).

## [Use CompuTwin with your coding agent](learning/coding-agent.md)

Ask your agent [which pin receives a byte](learning/coding-agent.md#trace-a-byte-on-a-circuit-board)
before it writes firmware, or have it [choose where a simulation runs](learning/rank-placement.md)
on a 64-processor network. If you already have a model,
[connect it to your project](learning/coding-agent.md#use-your-own-target).

## [Build your first system](learning/getting-started.md)

[Set up the CLI](learning/setup.md), then [pick a design](samples/index.md).
You can start with a single board or follow a signal through switches, fiber,
package pins and board traces in `site-to-die`. Each build writes a queryable
`model.sqlite`.

## [Compare a design with the installation](samples/cutsheets.md)

Bring in a CSV cable schedule or a NetBox observation. Compare it with the
planned connections and review any differences before updating the design.

## Explore the model

- [Project files and formats](dsl/index.md)
- [Read the first design](dsl/walkthrough.md)
- [Verilog composition](dsl/verilog.md)
- [Tcl constraints](dsl/constraints.md)
- [Engine pipeline](dsl/engine.md)
- [Saved system model](dsl/system-model.md)
- [Choose an example](samples/index.md)
- [Reference map](learning/reference-map.md)
- [Questions and feedback](https://github.com/CompuTwin/computwin/blob/main/CONTRIBUTING.md#questions-and-feedback)

Review validation warnings and the sources behind each specification.
Examples illustrate designs. Procurement, construction and runtime performance
each require their own evidence.
