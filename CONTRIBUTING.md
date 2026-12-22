# Contributing

## Questions and feedback

- **Questions, ideas and things you built** go in [Discussions](https://github.com/CompuTwin/computwin/discussions).
- **Bugs you can reproduce** go in [Issues](https://github.com/CompuTwin/computwin/issues).
- **Security concerns** go in a [private report](https://github.com/CompuTwin/computwin/security/advisories/new).

If you aren't sure whether something is a bug, start a discussion. Maintainers
handle the code changes. We won't accept external pull requests during this
initial phase.

For a reproducible report, include the CompuTwin revision, platform, a small
public example, the command you ran and the expected and actual results.
For a coding-agent question, include the decision the agent was trying to
make and which target query gave an unexpected answer. A brief, redacted
excerpt is enough.

Keep credentials, private hostnames, customer models, survey data and agent
transcripts out of public posts. Report security concerns privately under
the [security policy](SECURITY.md). The rest of this guide is for local
development and maintainer checks.

Author systems with structural Verilog, a `design.json` project manifest,
JSON hardware specifications and restricted Tcl constraints. Start with the
[quickstart](docs/quickstart.md) and
[design conventions](docs/contracts/verilog-design-conventions.md).

## Build and test

Follow the [CLI setup](docs/site/cli/docs/learning/setup.md). For the Node
clients, install dependencies from the lockfile with npm ci.

Run the smallest relevant test first. Use cargo test for Rust tests,
npm test for clients and the documented test commands for each Python,
native or hardware example. Keep generated artifacts outside the source tree.
Use make guide to build the [CLI documentation](docs/site/cli/README.md).

## Generated output and pull requests

Write generated graphs, workspaces, exports and documentation builds under
`/tmp`. Do not commit graph directories, local Godot imports or editor state.
Keep changes focused. Describe the problem, resulting behavior, validation and
remaining limitations. Use short imperative commit subjects. Contributions
must be available under MIT OR Apache-2.0, retaining third-party attribution.
