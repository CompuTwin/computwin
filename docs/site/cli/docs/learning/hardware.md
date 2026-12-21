# Import your hardware

[Install CompuTwin](setup.md) and open a terminal in your project folder.
These commands are built into the Rust CLI starting with 0.2.0-preview.3.
If your shell does not recognize `import` or `local`,
[check which CLI is on your path](setup.md#check-which-cli-runs).

## This computer

On Apple silicon or Linux, run this once in your project folder.

```sh
computwin import local
```

If you already have `my-computer/host.graph`, reuse it. Keep the whole
`my-computer/` directory together. To capture a later snapshot, give it
a new name with `computwin import local after-upgrade`.

### Ask your coding agent

```text
Find a performance bottleneck in this project.
Run computwin target brief my-computer/host.graph and use a hardware fact to
guide an optimization.
Benchmark before and after. Verify that the results still match.
```

Start with a representative input and a correctness check. For example,
a loop that visits a matrix by column may skip most of each cache line.
Measure the same workload with a row traversal before keeping the change.
The model describes hardware. A benchmark measures how your code uses it.

### Inspect the model

```sh
computwin target brief my-computer/host.graph
```

Preview 4 includes cache capacity, line size and sharing when available.
Different cache sizes appear separately. Add `--json` for the detailed
specifications and CPU membership. An unknown runtime means the model
does not confirm which resources this process may use.

The raw operating system observations stay in `my-computer/design/host.json`.
Review the files before sharing them, especially machine names and
allocation details on Linux.

## Kubernetes

Check your current kubectl context. You need access to read the kube-system
namespace and list nodes. Replace the selector with the labels for your pool.

```sh
computwin import kubernetes -l kubernetes.io/os=linux
```

Review the names, changes and conflicts. The preview writes no files. To
accept all nonconflicting changes locally, replace `DIGEST` with the value of
`preview` from the review. You can also replace `all` with selected numeric
review IDs separated by commas.

```sh
computwin import kubernetes -l kubernetes.io/os=linux --apply DIGEST --select all
```

A changed inventory or design requires a new preview. CompuTwin reads from
Kubernetes and never changes cluster resources.

The design in `cluster/` identifies hosts. Use the preview to identify new nodes. Missing nodes are not automatically
removed from the design. Neither a Kubernetes label nor a shared node pool proves two machines
share a physical switch. Use a cable survey for that question.

## Cable sheet

Download [links.csv](https://computwin.org/hardware/links.csv) and
[devices.json](https://computwin.org/hardware/devices.json) into one directory.
Replace the sample rows with one row per physical cable. Match device names
exactly and specify each role, including the tier for a switch.

```sh
computwin import sheet links.csv --devices devices.json
```

Review `network/TODO.md`. A stand-in device records surveyed connections and
does not establish vendor capabilities. Use
`RJ45` with copper and eight positions where verified. A blank or omitted
`length_m` stays unknown. Supply positive lengths in metres to whole millimetres
when measured. Never fill gaps with guessed values.

### Rehearse switch maintenance

With the sample files, ask your agent which server loses both uplinks during
maintenance. Check each switch separately.

```sh
computwin build network/design.v --require-checked -o network.graph
computwin simulate network.graph --fail-scope tor-a --json
computwin simulate network.graph --fail-scope tor-b --json
```

The sample builds successfully. When tor-a fails, both ports on api-02 appear
under `survivors.cut_off`. Check that `survivors.complete` is true before
interpreting an empty result. Inspect `degraded` for lost redundancy.

For a proposed repair, move the switch end of B02 to tor-b port E3 in a copy
of the sample. Import into a new directory with `--design proposed` and build
a fresh graph. Either switch can now fail without isolating a server. This
checks connectivity only. Service health and capacity still need measurement.

## Custom inventory tool

If your team already tracks hardware in another system, you can supply an
executable that prints one [inventory JSON document](https://github.com/CompuTwin/computwin/blob/main/crates/fabric-cli/src/inventory/inventory.schema.json).
Only use a tool you trust. CompuTwin runs it with your permissions when you
explicitly pass `--plugin`. Arguments after `--` go to that tool.

```sh
computwin import --plugin ./my-inventory --check
computwin import --plugin ./my-inventory --design lab -- --site west
```

To preview a saved observation without running a tool, use
`computwin import --from-inventory inventory.json --design lab`.
The [provider guide](https://github.com/CompuTwin/computwin/tree/main/examples/import-kit)
covers stable IDs, evidence, conflicts and applying reviewed changes.
