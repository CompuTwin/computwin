# Development host configuration

These are inert H01 examples. The production executable and its allowed-root
arguments belong to R07 and are not implemented yet. Fill in the examples from
that executable's actual launch contract before registering it. Keep the
terminal SDK client available for reproducible
calls and transcripts, even when a host also exposes the tools to an assistant.

## Choose a host format

| Example | Destination after substitution | Purpose |
| --- | --- | --- |
| [Codex TOML](codex.config.toml.example) | Project `.codex/config.toml`, or user `~/.codex/config.toml` | Local Codex host; disabled until prepared |
| [Portable JSON](portable.mcp.json.example) | Workspace root `.mcp.json` | Current VS Code portable configuration |
| [VS Code JSON](vscode.mcp.json.example) | Workspace `.vscode/mcp.json` | Compatibility format with explicit `cwd` |

Choose one destination per host and merge only the `racktwin_dev` entry into
existing configuration. Project Codex configuration requires a trusted project.
Codex's CLI can inspect configuration with `codex mcp get racktwin_dev --json`;
its interactive `/mcp` view shows active servers. Restart the relevant host or
extension after registration and check the new session's tools. A file edit
alone does not establish discovery. See the [Codex MCP guide](https://learn.chatgpt.com/docs/extend/mcp?surface=cli).

Codex's template uses a tool allowlist and explicit startup/call timeouts.
`enabled = false` keeps it disabled until substitution is complete. These are
host settings; the native server still enforces its own deadlines and limits.
See the [Codex configuration reference](https://learn.chatgpt.com/docs/config-file/config-reference).

VS Code currently recommends the portable format for new configurations and
retains `.vscode/mcp.json` for compatibility. Use **MCP: List Servers** to manage
the server and inspect output. Enablement is stored outside the JSON, so the
examples do not invent an `enabled` field. See [VS Code server management](https://code.visualstudio.com/docs/agent-customization/mcp-servers)
and its [configuration reference](https://code.visualstudio.com/docs/agents/reference/mcp-configuration).

The portable example deliberately omits `cwd`: inspection of the installed
VS Code 1.135.0 workspace-file importer found that it takes the working directory
from its workspace context. Use absolute paths in the argument vector and pass
R07's unrelated-working-directory launch check. The compatibility example
provides an explicit directory for hosts that support that field. Neither
working-directory behavior nor advertised MCP roots establish server confinement.

## Replace the placeholders

| Placeholder | Required replacement |
| --- | --- |
| `/REPLACE_WITH_COMPUTWIN_MCP_BINARY` | Absolute path to the built, pinned native executable |
| `REPLACE_WITH_R07_ARGUMENTS_INCLUDING_ALLOWED_ROOTS` | Replace the **entire array** with actual arguments, one token per element, including explicit canonical allowed roots |
| `/REPLACE_WITH_PROJECT_OR_FIXTURE_ROOT` | Absolute existing project or fixture directory used as the working directory |

The argument placeholder is not a RackTwin flag. Consult R07's executable help
and launch tests; do not guess flag names or substitute a single shell command
string. Include any required catalog roots explicitly. Native shared-library or
solver configuration, if needed, must match the tested local build. The examples
launch the executable directly without a shell or package downloader.

After preparing Codex's entry, set `enabled = true`. Place a prepared VS Code
entry in its destination only when ready to launch it. The `.example` files in
this directory are not active host configuration. No host configuration is
changed by the terminal dogfooding client.

## Discovery and first native-call checklist

1. Record the R07 executable's absolute path, file digest, source revision plus
   candidate changes, launch arguments, allowed roots and contract bundle digest.
   Pick an independent F03 fixture and its hand-authored expected facts. Use a
   scratch copy for the stale-input scenario.
2. Run the terminal client against that exact executable. Confirm initialization,
   schema validation, fresh resolution, independent assertions and child cleanup.
   Save the native-candidate transcript. The generic `machine-basics` scenario
   alone does not establish all G01 oracle facts.
3. Register the prepared entry in one host scope, then start or restart the
   server. Record the host version and effective command, arguments and roots.
   Confirm that the host is using the intended executable and workspace.
4. Inspect the **current conversation's callable tool inventory**. Allow for
   host-added namespace prefixes, but require these eight operation names:

   ```text
   computwin_capabilities
   computwin_resolve_machine
   computwin_list_components
   computwin_list_dependencies
   computwin_inspect_component
   computwin_query_connections
   computwin_validate_machine
   computwin_release_machine
   ```

5. Call `computwin_capabilities` with `{"contract_version": 1}` through the host.
   Compare the reported engine/build and supported contract version with the measured
   candidate. Fixture/synthetic identities are only fixture evidence. A server
   appearing in a configuration list has not yet passed this step.
6. Resolve the selected machine with its current entry-file hash, and use the
   returned handle in that same session for a components or inspection query.
   Compare identities and at least one known or explicitly unknown property
   against the independent fixture. Preserve evidence, authority and unknown
   reasons. Release the handle; resolve again after reconnecting or expiration.
7. Record the actual calls and structured replies, host version, measured build
   and input identities, returned fingerprint and comparison results. Distinguish
   assistant-host evidence from the terminal transcript. Keep full paginated,
   stale-input and lifecycle acceptance in G01's deterministic SDK checks.
8. If the host cannot expose the tools, record the exact failure and continue
   through the terminal client. Report assistant discovery as unverified. Saved
   transcripts describe past runs; use a fresh call for current machine answers.

Local Codex configuration is not universal host configuration. In particular,
hosted ChatGPT web does not read it; check the capabilities of the actual client
in use. See the [host-specific MCP guidance](https://learn.chatgpt.com/docs/extend/mcp?surface=cli).

## Verification scope

H01 verifies these files' TOML/JSON syntax, matching launch placeholders, and the
eight-tool Codex allowlist. Codex CLI 0.160.0 parsed a disabled entry using
an inline configuration override without registering or launching it. VS Code
format support is checked against official documentation and the installed
importer. Neither check proves live host discovery or native RackTwin behavior.

R07 must replace the launch placeholders with tested native arguments; G01 must
record the real-server transcript, independent oracle comparisons and actual
host-discovery outcome. No native tools are exposed to the implementation
conversation as of this H01 check.
