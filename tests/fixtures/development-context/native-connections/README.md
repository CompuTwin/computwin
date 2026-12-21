# Explicit relation fixture

`explicit-relations.materialized.yaml` and `expectations.json` are hand-authored.
The independent oracle contains all 14 relation facts and identities plus 24
incident-entity cases, each specifying incoming, outgoing and both directions.
Do not regenerate these expectations from the query implementation.

The five relation kinds remain distinct. Directed and bidirectional internal
links retain port or legacy component-only endpoints. A container owns the NIC
template, while explicit hierarchy makes the differently spelled compute path
its child. Same-named links/resources under another root retain their own scope.
Bindings associate NIC ports with two exact fabric banks. There is one declared
switch transit and no all-to-all forwarding. Unknown capacities stay absent.

Physical cable endpoints include actual bound connectors, missing connectors
and an unbound connector whose name equals a fabric port. Only `bind_port`
membership establishes a port association. Logical segment provenance can name
an unmaterialized cable, which must not become an invented cable entity. This
fixture tests canonical record projection, not full checked wiring authority.

Run `cargo test --offline --locked -p fabric-dev-context --test integration connections::`.
The tests verify the source hash and use temporary copies for mutations.
