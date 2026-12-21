# Use the RackTwin development extension

This local directory delivery provides language-neutral machine context for coding. M1 and local M2 are accepted. It was qualified on macOS arm64 with VS Code 1.139.1. The extension manifest declares VS Code 1.102 or later; that declaration does not qualify other host versions.

## Start a local development window

The delivery contains `extension/` and `receipt.json`. The extension includes compiled code and its runtime dependencies. Install the CompuTwin CLI on the extension host.

For an isolated Ada window, replace the absolute paths below with your actual delivery, project and private settings directories:

```sh
"/Applications/Visual Studio Code.app/Contents/MacOS/Code" \
  --extensionDevelopmentPath="/absolute/delivery/extension" \
  --user-data-dir="/absolute/private-code-data" \
  --extensions-dir="/absolute/private-code-extensions" \
  "/absolute/project"
```

Trust the project through VS Code's normal workspace UI when you intend to use it. The product is disabled in Restricted Mode. This is a development directory, not a published or globally installed VSIX.

## Configure the CLI

Set `memdev.computwin.executable` to the absolute path of your installed `computwin`
binary in the trusted workspace. The extension opens the selected saved model with
`computwin target session`. Model paths in the workspace manifest are relative to its root.

## Bind code to your machine design

Create `memdev.json` at the workspace root. To generate it for an engine
source file, capture the Linux host and build the saved model from the
CompuTwin checkout on the worker that runs the engine.

```sh
HOST_WS=$(mktemp -d)
python3 deploy/diag/model-linux-host.py --output "$HOST_WS" \
  --source crates/fabric-engine/src/term_graph/chains.rs
computwin build "$HOST_WS/design/design.v" -o "$HOST_WS/host.graph"
```

Open `$HOST_WS` as the project. On a host with an observed `memory_0`,
the generated manifest includes this host profile and file binding.

```json
{
  "version": 1,
  "default_profile": "host",
  "profiles": {
    "host": {
      "machine": "host.graph/model.sqlite",
      "roles": {
        "worker": { "kind": "device", "path": "host" },
        "memory": { "kind": "internal_component", "owner_path": "host", "component_id": "memory_0" }
      }
    }
  },
  "bindings": [
    {
      "id": "engine-source",
      "source": { "file": "crates/fabric-engine/src/term_graph/chains.rs" },
      "intent": { "target_role": "worker", "memory_role": "memory", "objective": "latency" }
    }
  ]
}
```

The generated CPU profiles select the logical CPUs visible to the process.
For another design, use its saved machine, source file and entity paths.
Ordinary relative paths use the manifest's directory. A symlinked manifest
uses its real directory by default. Core callers can explicitly override the
base within the allowed roots.

1. Run **RackTwin: Select Target**, choose the project/profile, then **RackTwin: Resolve Machine**.
2. Expand **RackTwin Hardware** and open details, explicit relations and source references. Unknown properties stay unknown; physical cables do not establish forwarding paths.
3. In an agent supporting VS Code language-model tools, enable **RackTwin Code Context** (`memdev_get_code_context`, prompt alias `computwinCodeContext`). Request context before writing code.

The explicit tool input can be:

```json
{"contract_version":1,"source_uri":"file:///absolute/project/crates/fabric-engine/src/term_graph/chains.rs","profile":"host"}
```

A useful instruction is: “Retrieve RackTwin context for this file. Use the configured hardware to inform the change; separate model facts, assumptions and measurements still needed.”

The result identifies the exact source revision and native snapshot. Unsaved code uses editor text/version metadata. Unsaved machine inputs make current machine context unavailable until saved and resolved. A different requested profile requires selecting and resolving it first (approved D08). Change machine files normally. Resolve the model again to refresh the target session.

## Supported behavior and remaining limits

- Local filesystem workspaces, independent roots, profile selection/persistence, hardware browsing, binding/native diagnostics and language-neutral file context are operational in actual host qualification.
- Source navigation opens the current referenced file within configured roots (approved D06). Changed or dirty text can open; provenance hashes are not admission gates. Source and retained-document byte/count caps have been removed. VS Code displays very large files without exposing their text to extensions; those files open without extension range selection.
- Diagnostics consume complete native findings without provisional page, finding or report-size rejection. Explicit unavailable outcomes remain for genuinely unsupported or failed native operations.
- M2 supports local filesystem VS Code with a local CompuTwin CLI. Remote placement is follow-up and remains unqualified. Browser and virtual workspaces are unsupported.
- Static Python annotations, annotation hover, exact hardware navigation and reverse references for open Python documents are operational. The source checkout includes ordinary compute, NumPy and PyTorch examples with three machine profiles. See the packaged `docs/M3-architecture-and-capabilities.md` for scope.
- Actual compiler and byte-capture qualification is M4. Target placement and performance remain unfinished; optional NumPy observations and a Rust runtime adapter remain deferred.
- No provisional resource admission caps or resource advisories are imposed by editor workflows. Confinement, request/snapshot validity, cancellation and owned cleanup remain required. Remaining transport timing and parser/schema checks are listed in the gate audit.

Use Problems and RackTwin output to diagnose invalid manifests, unavailable
saved machines and closed target sessions. The copied capability inventory
describes the scope of repository qualification.
