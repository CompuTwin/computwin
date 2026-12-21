# Evaluate a native design

Begin with a concrete question: inventory, physical connectivity, a failure,
or differences between desired cabling and observed cabling.

1. Read the project's `design.v`, `design.json`, referenced specifications and
   Tcl constraints. Identify illustrative facts and unknowns.
2. Validate and build the model using the pinned toolchain. Keep warnings with
   the result, even if validation exits successfully.
3. Inspect the JSON model and review the hierarchy in the Godot desktop viewer.
4. Analyze the relevant graph connections. Preserve exact endpoint identities
   when tracing a path or selecting a failure.
5. Save desired state in a workspace. Gather observations and review a plan
   when the question involves installed cabling.
6. Export schedules or BOMs for review and verify the exported set's integrity.

Record exact inputs, commands and outcomes. A diagnostic example is not a
vendor conformance claim, construction approval or measurement of application
performance. Unknown geometry and capacities must remain visible.

Start with the [native walkthrough](../learning/getting-started.md), then use
[observations](cutsheets.md) for desired/observed comparison.
