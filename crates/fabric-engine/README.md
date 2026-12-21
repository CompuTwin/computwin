# fabric-engine

Shared local engine helpers used by the CompuTwin CLI and the embedded read-only
viewer.

This crate is a library, not a standalone server. It owns code that both the CLI
and viewer need, currently:

- `expand_from_path` for native Verilog (`.v`) designs and their `design.json` manifests.
- Entity-detail helpers for switches, compute nodes, panels, connectors, and
  physical traces.

Run its tests with:

```bash
cargo test -p fabric-engine
```
