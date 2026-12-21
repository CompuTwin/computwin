# Raw materialized validation

> **Retired / Historical Note:** `crates/fabric-mcp`, `packages/mcp-client`, and
> `computwin-mcp` were removed in commit `e621fbffa` in favor of `computwin target session`
> (see `docs/agent-cli-guide.md`). This document is retained as a historical record linked
> from `racktwin-development-v1.md` and the `2026-10-05` planning artifacts (`RT-ARCH-999`).

N02 implements the approved D03 policy in
`/private/tmp/memdev-native-uri-e1uikn8m/racktwin`. `SnapshotValidation` now runs
the native checks supported by retained raw records. It keeps diagnostic
authority and explicitly identifies the unavailable validation scope.
The production MCP service remains a separate integration task.

| Executed check | Input and coverage |
| --- | --- |
| `materialized.identities` | The native `validate_materialized_identities` checks unique identities, present internal topology, geometry and geometry owners in the retained view |
| `materialized.transceiver_physical_model` | One check per transceiver through native `validate_physical_model`, using the native standard connector catalog; checks face metadata, lane groups and capacity geometry |

The identity check runs once, followed by each transceiver in source order.
The ledger therefore has exactly `1 + transceivers.len()` rows, including passes.
Native error messages survive unchanged. An unknown connector profile fails the
explicitly selected standard-catalog check; no custom catalog is inferred.
These check identities belong to the context facade and do not change the CLI's
production check registry.

Every raw page includes additive `validation_scope` metadata naming the enabled
check families and standard catalog. It lists intent, source-design, graph,
checked-lineage and runtime validation as unavailable. Producer constraint
results are not replayed as executed checks. This scope is deliberately limited:
passing these checks does not certify all physical references, routing,
authored constraints or the relationship to an absent original design.

The canonical loader rejects top-level `authority` and `provenance` claims as
unknown fields. Allowed producer-authored `constraint_results` remain input data;
neither their success nor failure messages affect the executed-check ledger.
The implementation creates no substitute `FabricDef`, graph or proof chain.

Diagnostic review returns `valid` or `invalid` according to the executed native
checks. `require_checked` always returns `unsupported` for raw materialized
input, retaining the same findings and totals, with `policy_satisfied: false`.
Both policies report `diagnostic_only` evidence and a scope reason.

Transceiver findings carry an exact source URI, captured content hash and
`transceivers` record index. The additive typed location identifies that same
record. The global identity check has no invented line or record reference.
All findings use the existing bounded store, complete-ledger digest and
authenticated pager. No row or evidence is clipped to meet limits. Freshness
and cancellation still guard construction and page publication.

Evidence is under `build/delegation/N02/run-dsk7cb0l/`. After correcting a fixture
enum spelling, all three new regressions compiled and failed on the baseline's
`UnsupportedInput` result. An initial focused run also exposed the loader's
existing rejection of proof fields; the regression was corrected to preserve
that rejection, without changing input parsing. The final 17 focused tests and
198 context/MCP tests pass, as do strict Clippy and formatting checks.
Tests cover a clean first page with three later native failures, exact totals,
complete paging, cursor replay and policy binding, source selectors, producer
claims, byte/count limits, cancellation and stale inputs. Existing expanded
validation and captured-helper checks continue to pass.

```sh
cargo test --offline --locked -p fabric-dev-context --test integration validation::
cargo test --offline --locked -p fabric-dev-context
cargo clippy --offline --locked --no-deps -p fabric-dev-context --all-targets -- -D warnings
cargo fmt -p fabric-dev-context -- --check
```

Use the offline Cargo/Z3 environment recorded with each command. The
cumulative patch
and manifest supersede the
`native-owner-filter` bundle. All 86 before/after entries and both read-only
application checks pass. Only three native files changed from N01; the complete
1,254-path main and 1,316-path candidate inventories were checked. Native schemas,
manifests and lockfiles are unchanged by this packet. The patch targets the
existing main working tree above `6672636b13a003bef999c2c0def24fb5c2a3ea57`,
including its uncommitted scaffolding, rather than a clean checkout of that commit.

The canonical `make test-k8s` gate was not rerun: previous admission failed on
`parallac-1` DNS, and local TLC had a socket-access restriction. Full release Rust,
TLA+, diagnostic corpus, guided round-trip and generated-bug lanes remain unrun
on this candidate. Main-tree integration, Linux containment, production-server
dogfooding and real VS Code-host acceptance also remain pending. The current MCP
query fixture does not expose this validator; its earlier query transcripts are
not evidence of raw-validation transport integration. N03 is next: define the
approved resident-worker ownership and accounting interfaces.
