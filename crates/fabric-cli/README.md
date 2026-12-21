# fabric-cli

Builds the `computwin` executable. `src/cli.rs` declares every subcommand and
`src/cmd.rs` implements them over the shared engine: validate, build, inspect and
view native Verilog projects; analyze, simulate and trace graphs; gather CSV cut
sheets; and the desired/observed workspace lifecycle (design, gather, plan,
artifacts, change, capture). The [agent CLI guide](../../docs/agent-cli-guide.md)
lists the supported command forms.

See the [repository layout](../../AGENTS.md#layout) for owners.
