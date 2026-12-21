# Exact owner filtering

> **Retired / Historical Note:** `crates/fabric-mcp`, `packages/mcp-client`, and
> `computwin-mcp` were removed in commit `e621fbffa` in favor of `computwin target session`
> (see `docs/agent-cli-guide.md`). This document is retained as a historical record linked
> from `racktwin-development-v1.md` and the `2026-10-05` planning artifacts (`RT-ARCH-999`).

N01 implements the user's D02 choice in the writable native candidate
`/private/tmp/memdev-native-uri-e1uikn8m/racktwin`. D01 also approves supervised
resident workers, and D03 approves available raw-input diagnostics with limited
authority. [N02](native-raw-validation.md) implements the raw diagnostics and
supersedes this cumulative patch; resident-worker integration remains pending.

`computwin_list_components` intersects `owner_path` with the requested kinds.
Omitted kinds still select devices. Owner matching uses exact strings:

| Entity kind | Value matched against `owner_path` |
| --- | --- |
| Device | Its own `path` |
| Fabric port | Its explicit `device_path`, for either port bank |
| Internal component or port | Its declared `owner_path` |
| Internal service resource | Its scope's `owner_path` |
| Cable or fabric-scoped resource | No owner; excluded when an owner filter is supplied |

An unknown owner returns an empty terminal page. Matching does not trim text,
fold case, split dotted names, traverse hierarchy, or follow fabric bindings.
A container can therefore return its own internal topology without including a
child device or that child's ports. Unfiltered enumeration retains all six kinds.

Filtering precedes catalog admission and pagination. The complete selected
catalog must fit the existing count/key budgets. Canonical ordering, reply byte
limits, freshness, cancellation and authenticated cursor identity remain enforced.
Adding, removing or changing an owner filter invalidates an earlier cursor.
Even a filter that would return no entities must pass freshness and cancellation.
No wire schema or pinned contract-bundle bytes changed.

The native change touches four files: the identity-owner helper, query facade,
facade regressions, and removal of the obsolete unsupported-owner error mapping
from the test-only MCP service. The real production server remains unfinished.

Evidence is under `build/delegation/N01/run-qrmxnobu/`. The baseline compiles and
fails five relevant assertions; the implementation passes the 21 focused entity
and facade tests. The final native context/MCP suite passes 195 tests, with
strict Clippy and formatting checks. Independent cases cover the existing
21-entity oracle and the explicit container/child fixture. Dogfooding on Node
26.8.1 verifies six queries across 57 pages and 136 wire frames, comparing complete
identities and confirming cleanup of both processes. These runs use the native
test-only MCP service and remain `protocol_fixture` evidence. They do not establish
the unfinished production server's acceptance. The handoff retains transcripts,
commands, output hashes and input identities.

The cumulative patch
and manifest replace the earlier
`native-file-uris` bundle against the same main working tree at
`6672636b13a003bef999c2c0def24fb5c2a3ea57`. All 86 entries have checked before/after
hashes. The full 1,254-path main inventory is unchanged; the 1,316-path candidate
differs from B01 only in the four intended files. Do not apply this patch to a
clean checkout of the commit: the main baseline includes uncommitted scaffold work.

Reproduce native checks using the offline Cargo/Z3 environment in the recorded
command receipts:

```sh
cargo test --offline --locked -p fabric-dev-context --test integration query_facade::
cargo test --offline --locked -p fabric-dev-context
cargo clippy --offline --locked --no-deps -p fabric-dev-context --all-targets -- -D warnings
cargo fmt -p fabric-dev-context -- --check
```

The full public gate is still unavailable: the recorded Kubernetes admission
failure is cluster DNS, and local TLC requires denied socket access. Those
unchanged infrastructure failures were not retried for this packet. Full release
Rust, TLA+, diagnostic corpus, guided round-trip and generated-bug gates remain
pending under T02. Linux containment, main-tree integration, production-server
acceptance and actual VS Code-host assertions are also not established by N01.

## Current explicit hierarchy selection

The native list-components request additionally accepts `hierarchy_scope` for
devices, racks, panels and rack equipment. It resolves an exact captured Region,
Campus, Datacenter, Floor, Hall, Plane, Row or Rack identity and walks captured
`parent_path` links. Unknown or unsupported scope identities fail; they do not
return empty success. No dotted or slash-separated display path establishes
membership. A device is selected when its captured ancestry contains the scope,
and its rack property must agree with its typed rack ancestor. A rack is
selected when its own captured ancestry contains the scope (a Rack scope
selects that rack), and a panel or rack-equipment item when its rack is
selected. A rack, or any ancestor of a device or rack, that is not captured
fails the request as an invalid hierarchy.

This is independent of `owner_path`, which keeps the exact ownership semantics
above. Supplying both intersects the selections. Ports, cables and internal
components must use their exact owner filter rather than hierarchy_scope;
combining them with `hierarchy_scope` is rejected. Complete selected counts,
canonical ordering, page byte limits and source freshness remain enforced;
changing either filter invalidates a continuation cursor. Passive panels and
panel ports have separate exact identities in the current entity contract.
