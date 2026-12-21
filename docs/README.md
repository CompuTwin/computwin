# Documentation

- [Use CompuTwin with your coding agent](site/cli/docs/learning/coding-agent.md) to compare two paths, [write a placement lookup](site/cli/docs/learning/rank-placement.md) or [bring your own target](site/cli/docs/learning/coding-agent.md#use-your-own-target).
- [Set up the CLI](site/cli/docs/learning/setup.md) and [build a system](quickstart.md).
- [Browse the documentation site](site/cli/docs/index.md) or [preview it locally](site/cli/README.md).

Product, architecture and agent documentation for both halves of CompuTwin.
The v1 target is one physical model from site to die;
its definition of done heads the prioritized list.
Build the system model from Verilog, Tcl and JSON specifications with the
`computwin` CLI. Start with the [quickstart](quickstart.md).
Coding agents can query the saved model with `computwin target`, the Python
SDK or the VS Code extension. The [agent CLI guide](agent-cli-guide.md)
covers these queries. Their shared types and evidence rules are in the
[development contract](../contracts/development/v1/README.md) and its
[semantics](../contracts/development/v1/semantics.md).

The [CompuTwin learning path](wiki/learning-path.html) walks from a first design
through machines, racks and a programmable RISC-V datacenter. The
[agent workflow](agent-workflow.md) explains scoped model discovery and how
humans and coding agents work together.

The [routing harness contract](contracts/routing-harness.md) states the job, capabilities, result, check and
provenance every router (Freerouting, CompuTwin's pathway router) works behind.

See the [repository layout](../AGENTS.md#layout) for owners.
