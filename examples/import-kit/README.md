# Write an inventory provider

A provider emits a single JSON document describing observations from one source. CompuTwin previews what those observations would change, then builds the selected changes before writing an editable design. This walkthrough uses synthetic data and runs offline on macOS or Linux with Python 3.8+, Git, and the normal CompuTwin build toolchain. [Toolchain installation](../../tools/verilog/README.md)

For common hardware, start with [the built-in imports](../../docs/site/cli/docs/learning/hardware.md).
A provider is optional. Only the example scripts in this walkthrough require Python.

## Emit an observation

From the repository root, build the CLI and run the sample executable. These commands use a fresh temporary directory.

```sh
cargo build -p fabric-cli
ct="$PWD/target/debug/computwin"
kit="$PWD/examples/import-kit"
work=$(mktemp -d /tmp/computwin-import.XXXXXX)
"$kit/computwin-probe-example" > "$work/hosts.json"
```

The sample emits two hosts and their Ethernet interfaces. Both NICs advertise 100,000,000,000 bits per second. Each interface has a source-local ID, a host reference and a provenance string. The shared subnet is an operating-system observation.

To write your own provider, give an executable the name `computwin-probe-<name>`. It receives any caller-supplied arguments following `--`, inherits the environment and working directory, and writes one UTF-8 JSON document to stdout. Write diagnostics to stderr and exit nonzero on failure. Use stable IDs across runs and a stable source name for each independent inventory. IDs are unique across object kinds within a source. Each document includes all three arrays. Include the hosts and interfaces referenced by its rows. Omit an unknown field. Use positive integral bits per second for rates. The schema lists the supported fields. [Inventory schema](../../crates/fabric-cli/src/inventory/inventory.schema.json) · [Example provider](computwin-probe-example) · [Host fixture](hosts.json)

## Check the plugin and preview the design

```sh
"$ct" import --plugin "$kit/computwin-probe-example" --check
"$ct" import --from-inventory "$work/hosts.json" --check
"$ct" import --from-inventory "$work/hosts.json" --design "$work/design" > "$work/review.json"
cat "$work/review.json"
```

The review lists four new objects. Each interface still has an unknown negotiated speed, transceiver, cable and far-end port. The preview digest identifies the inventory, identity map, destination and current managed files. The file and executable forms are interchangeable. Save a live provider's output to review and apply a fixed observation.

Read the review before selecting its changes. For this fixture, select all four objects. To take only particular changes, replace `all` with their comma-separated numeric review IDs. Select the host along with a new interface that references it.

```sh
token() { python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["preview"])' "$1"; }
"$ct" import --plugin "$kit/computwin-probe-example" --design "$work/design" \
  --apply "$(token "$work/review.json")" --select all
"$ct" build "$work/design/design.v" -o "$work/hosts.graph"
```

Open `design.v` to see both host instances with open ports. The supported modes are in `specifications.json`. The accepted evidence, operating state, identity aliases and remaining gaps live beside the design in `import-record.json`. Keep this record with the four editable project files.

## Fill the gap from a second source

The installation fixture identifies a physical cable, both endpoints, the connector and the cable's supported mode. The identity map binds the installation record's device and port IDs to the accepted inventory IDs. Inspect the fixture and mapping before using them. [Installation fixture](cabling.json) · [Identity map](identity-map.json)

```sh
enrich() {
  "$ct" import --from-inventory "$kit/cabling.json" --design "$work/design" \
    --identity-map "$kit/identity-map.json" "$@"
}
enrich > "$work/enrichment.json"
cat "$work/enrichment.json"
enrich --apply "$(token "$work/enrichment.json")" --select all
"$ct" build "$work/design/design.v" -o "$work/wired.graph"
enrich
```

The built model at `$work/wired.graph/model.sqlite` now contains one cable. Its length remains explicitly unknown. The transceiver and negotiated speed remain open questions on each interface. Repeating the preview yields empty change lists.

## Explore a Kubernetes node group

For node names and identities, the CLI reads the current kubectl context directly.

```sh
computwin import kubernetes -l pool=example
```

The optional provider below also supports Node Feature Discovery filters.
Pass a selector to the provider after `--`.

```sh
ct="$PWD/target/debug/computwin"
probe="$PWD/examples/import-kit/computwin-probe-kubernetes"
work=$(mktemp -d /tmp/computwin-nodes.XXXXXX)
"$ct" import --plugin "$probe" --design "$work/design" -- --selector 'pool=example'
```

For repeatable discovery, save your selection in a local JSON file, for example `nodes.json`:

```json
{"selector": "pool=example"}
```

`selector` is required. Optional keys are `context`, `expect_nodes` (positive integer), and `link_mbps` (positive integer). Explicit provider flags override the corresponding file values. The provider lists Nodes and reads the UID of the `kube-system` namespace. A speed filter additionally reads Node Feature Discovery observations and includes each matching interface with its observed negotiated speed.

```sh
"$ct" import --plugin "$probe" --check -- --config nodes.json
"$probe" --config nodes.json > "$work/inventory.json"
"$ct" import --from-inventory "$work/inventory.json" --design "$work/design" > "$work/review.json"
cat "$work/review.json"
```

After reviewing the snapshot, apply the selected changes and build the design as in the worked example above. A Node UID identifies the host within its cluster, so repeating discovery with the same filter preserves accepted identities.

## Review rules

- A source-local ID always resolves to its accepted object. To propose a cross-source match, preview without a map and inspect the candidates under `conflicts`. Supply an explicit map and preview again to bind identities. Selecting a new object's conflicting review ID explicitly accepts it as distinct. Port mappings must agree with their host mappings.
- Re-observing the same fact from another source adds evidence. A disagreement shows the accepted and incoming values with their sources. Select an individual conflict ID to replace an accepted fact. `--select all` takes only nonconflicting changes. Missing observations preserve accepted facts.
- Cable endpoints identify a physical connection. For native cable generation, supply protocol and supported rates on both interfaces and the cable, the endpoint and cable connectors, the medium, and the populated position count. The v1 cable fields describe a symmetric fully populated cable. Incomplete evidence stays in the record until those facts are available.
- Manual edits appear against the last accepted generated files. On apply, CompuTwin merges independent edits, builds the candidate design, and stops on an overlapping edit or a stale preview. The review includes the accepted, editable and incoming versions of a conflicting file. Reconcile the edit and preview again, or apply a smaller selection.
