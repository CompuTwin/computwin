# Immutable-resolution fixture

The `host-topology` sealed system model is hand-authored input. It contains
one compute device, one fabric port, three internal components, one internal
link, one binding, and two service resources. The memory service has a declared
capacity of 800,000,000 bytes/second. The NIC service deliberately has no capacity,
despite explicit PCIe generation and lane labels.

`expectations.json` records these independent facts and the authored input hash.
Do not regenerate expectations from resolver output. Resolution tests also reuse
the original three structure fixtures and their hand-authored oracle, plus the
scoped intent/catalog fixture. All mutation tests write temporary copies.

Run `cargo test --locked -p fabric-dev-context --test integration resolution::` and
`cargo test --locked -p fabric-dev-context --lib resolve::tests` from the
RackTwin root. These check native data and snapshot publication, not a running
MCP server or a checked physical/intent certificate.
