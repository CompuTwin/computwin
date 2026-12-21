# CompuTwin development interface contract

- Date: 2026-10-05
- Status: version 1 semantics, with F01 partially encoded as schemas
- Implementation status: machine/application schemas, generated Rust/TypeScript shapes and production payload decoders exist; service interfaces and live APIs remain pending

This contract connects the design
to independently implementable work packages.
F01 produces machine-readable JSON Schemas, golden messages, generated types,
and compatibility tests before dependent agents start. That task resolves only
mechanical schema details; changing these semantics requires a documented
contract revision and updated consumer fixtures.

The [executable machine schemas](../../contracts/development/v1/README.md)
cover eight tools with 21 schemas and 246 synthetic validation cases, with a
vendored copy in this repository. The linked
[payload semantics](../../contracts/development/v1/semantics.md)
define pagination, scoped relations, source spans and validation-ledger rules.
The TypeScript decoder agrees with all 246 machine and 136 application cases,
including their specified rejection stages. Rust matches the same 246 machine
cases and round-trips all 101 valid ones through its typed decoder.
SDK compatibility checks for the retired server and client
exercised the eight self-contained tool schemas over stdio using explicitly
synthetic responses. Native MCP behavior and lifecycle checks were superseded by
CLI target sessions.
F01 remains in progress; the prose below describes the complete target contract.

The current `@memdev/contracts` API selects a generated return type by its exact
schema URI. `decodeContract(uri, rawJson, context?)` checks bounded strict JSON,
embedded 2020-12 schemas and message invariants. `validateContract(uri, value,
context?)` accepts only finite plain JSON data and performs the same checks,
but cannot recover raw-token information lost before the call. Optional
`context.request` must match the selected response's request schema; use the
specific tool response URI when checking an error against its request.
`context.limits` is also schema/semantically validated before use. Neither API
loads schemas from the filesystem or network. The root README documents limits,
failure stages and remaining service-level checks.

## Contract ownership and versions

RackTwin owns `contracts/development/v1/`. Native and editor code now consume
this same in-tree schema bundle. Generated TypeScript types are reproduced
from it with `npm run contracts:generate` and checked with
`npm run contracts:check`; agents do not edit generated types directly.
Earlier receipts retain the pre-consolidation vendored bundle provenance.

Memdev owns `contracts/memdev/v1/` for project manifests and code context. It owns
`contracts/memdev/observations-v1/` for the optional-capability observation
protocol shared by C and Python. These are application contracts, not extensions
to RackTwin's materialized schema.

Application `contract_version: 1` identifies the payload schema version. Unknown contract major versions fail with `CONTRACT_UNSUPPORTED`.
Unknown fields in input objects fail validation. Additive output fields may be
ignored within the supported major version; clients still validate required
fields, tagged unions, references, and semantic invariants. A new entity or
observation kind requires advertised support and a safe unsupported-kind path.

## Scalar and source conventions

- URIs are absolute file URIs at the process boundary; manifest paths are
  relative to that manifest's directory. Server launch configuration defines
  allowed roots.
- SHA-256 digests use lowercase hexadecimal with an explicit `sha256:` prefix.
- Counts bounded below `2^53` use JSON integers. Hardware sizes, addresses, and
  other unsigned 64-bit values use decimal strings; addresses may instead use a
  tagged hexadecimal address object. Clients must not round them through a
  JavaScript `number`.
- Units are explicit. `capacity_bytes_per_second` cannot fill a `capacity_bytes`
  field. Floating values must be finite.
- Code spans use zero-based, half-open UTF-16 code-unit offsets. Each span is tied
  to a source URI and content hash; unsaved buffers also carry a document version.
  Parsers must convert their native coordinates. CRLF is preserved.
- A RackTwin source reference contains URI, source digest, and a structured
  record selector such as `{collection: "internal_topology.instances", index: 0}`.
  It may include a span only when the loader has exact source mapping. Generated
  entities may reference a generated materialized artifact plus its input
  provenance; clients must not invent source line numbers.

## Entity references

Entity references are structured values. Display labels never determine
ownership, role, identity, or port bank.

| `kind` | Required identity fields | Resolution rule |
| --- | --- | --- |
| `device` | `path` | Exact materialized device path |
| `fabric_port` | `device_path`, `bank`, `path` | Exact owner and port membership; bank is `ports` or `nvlink_ports` |
| `internal_component` | `owner_path`, `component_id` | Exact component within the owner's internal topology instance |
| `internal_port` | `owner_path`, `component_id`, `port` | Exact declared port within that component |
| `cable` | `id` | Exact materialized cable identity |
| `service_resource` | `scope`, `id` | `scope` is `{kind: "internal", owner_path}` or `{kind: "fabric"}` |

The same component ID in two owners is two entities. The same port index in the
NIC and NVLink banks is two ports. Missing ancestry or membership cannot be
replaced by splitting a dotted path. The canonical internal-topology validator
already scopes instances by owner; adapters retain that rule.

Properties are represented as either `{state: "known", value, unit?, evidence}`
or `{state: "unknown", reason}`. Common reasons include `not_modeled`,
`not_observed`, and `unsupported`. A known zero remains a known zero. An unknown
property has no fabricated numeric value.

## Snapshot identity and provenance

`SnapshotRef` contains `session_id`, `snapshot_id`, and `fingerprint`. IDs are
opaque, process-scoped handles. The fingerprint is computed from normalized
semantic options, engine/build identity, built-in catalog identity, and a sorted
manifest of the exact captured inputs and relevant directory memberships.

A successful resolve returns this conceptual shape:

```json
{
  "contract_version": 1,
  "status": "ok",
  "snapshot": {
    "session_id": "opaque-session",
    "snapshot_id": "opaque-snapshot",
    "fingerprint": "sha256:<digest>"
  },
  "source": {
    "uri": "file:///project/machine.graph/model.sqlite",
    "sha256": "sha256:<digest>",
    "kind": "system_model",
    "version": "1"
  },
  "engine": {"version": "<release>", "build_id": "<build-identity>"},
  "validation": {
    "decode": "passed",
    "identities": "passed",
    "full_report": "not_run"
  },
  "authority": {
    "policy": "diagnostic_review",
    "evidence_level": "diagnostic_only"
  },
  "coverage": {"internal_topology": "modeled", "runtime": "not_observed"},
  "summary": {"devices": 3, "internal_components": 14},
  "dependencies": {"count": 2, "query_tool": "computwin_list_dependencies"}
}
```

Angle-bracket digest values above are documentation placeholders, not valid
golden fixtures. F01 supplies actual well-formed synthetic hashes.

`validation` describes the checks actually run. `authority` preserves the
RackTwin evidence level; successful decoding or expansion does not constitute a
complete checked intent-to-graph chain. Coverage is independent of both.

All query replies carry the same `SnapshotRef`, source provenance, applicable
authority, and coverage. A client must reject a mismatching returned snapshot.
Cross-process consumers compare fingerprints, never exchange handles.

## Service boundary

The implemented Rust
[MachineService interface](../../crates/fabric-dev-context/src/service.rs)
uses the generated request/response unions for these operations:

```text
capabilities(RtCapabilitiesRequest) -> RtCapabilitiesResponse
resolve(RtResolveRequest, Cancellation) -> ServiceFuture<RtResolveResponse>
list_entities(RtListComponentsRequest, Cancellation) -> ServiceFuture<RtListComponentsResponse>
list_dependencies(RtListDependenciesRequest, Cancellation) -> ServiceFuture<RtListDependenciesResponse>
inspect(RtInspectRequest, Cancellation) -> ServiceFuture<RtInspectResponse>
connections(RtConnectionsRequest, Cancellation) -> ServiceFuture<RtConnectionsResponse>
validate(RtValidateRequest, Cancellation) -> ServiceFuture<RtValidateResponse>
release(RtReleaseRequest, Cancellation) -> ServiceFuture<RtReleaseResponse>
```

The interface is object-safe and `ServiceFuture` is executor-independent. It
does not import MCP transport types or VS Code concepts. Every response includes
the typed domain-error arm. Boundary adapters must validate requests and replies;
native membership, freshness and execution limits remain service obligations.

`Cancellation` is cooperative; worker owners must also stop and reap native
processes before reporting cancellation. `Clock` supplies injectable monotonic
time. The captured input reader already integrates with
the native catalog parser. The concrete service and snapshot store remain to be
implemented; they must own immutable canonical data and derived indices, with
no editable parallel topology.

## Machine query schemas

The v1 catalog names the request and response schemas for these eight operations.
The public query entry point is `computwin target`.

| Tool | Inputs beyond common versioning | Output and behavior |
| --- | --- | --- |
| `computwin_capabilities` | None | Engine/build identity, contract/protocol support, input formats, entity kinds, limits and enabled features |
| `computwin_resolve_machine` | `source_uri`, optional `expected_source_sha256` | Captures dependencies, resolves canonical input, returns a new or reusable immutable snapshot |
| `computwin_list_components` | `snapshot`, optional `owner_path`, `kinds`, `cursor`, `page_size` | Deterministically ordered entity summaries; default kind is device; owner matching is exact |
| `computwin_list_dependencies` | `snapshot`, `cursor`, `page_size` | Captured source URIs/hashes and resolution-relevant directory memberships |
| `computwin_inspect_component` | `snapshot`, `entity` | One entity's compact properties, coverage, source refs and related counts |
| `computwin_query_connections` | `snapshot`, `entity`, `direction`, `cursor`, `page_size` | Explicit adjacent relations; direction is incoming, outgoing or both |
| `computwin_validate_machine` | `snapshot`, `policy`, `cursor`, `page_size` | Exact verdict/totals plus a bounded findings page; policy is diagnostic review or require checked |
| `computwin_release_machine` | `snapshot` | Idempotently releases the caller's handle; eviction can still expire unused handles |

The [owner-filter contract](native-owner-filter.md) defines exact ownership for
each entity kind. An owner filter does not include descendants or dotted-name
prefixes; it is part of the pagination cursor's query identity.

`computwin_validate_machine` operates on the captured snapshot. Invalid source
syntax is returned by resolve as diagnostics without a usable snapshot. A valid
snapshot can have a failed later validation report. Diagnostic findings can be
returned successfully even when the verdict is invalid; callers inspect the
verdict in the response.

The executable catalog is `contracts/development/v1/tools.json` in this repository.
It references strict request schemas and success/error response schemas. Domain
errors preserve known request provenance; stale snapshots include changed-source
records, unsupported capabilities name the missing capability, and oversized
results include an actionable suggestion. The catalog links each operation to its request and response schemas.

`require_checked` follows RackTwin's supported checked boundaries. A raw
materialized input cannot gain a checked certificate from its own claims.
Unsupported proof scope yields an explicit unsupported verdict and reason. A
failed applicable checked validation yields an invalid verdict with findings.

The [native raw-input facade](native-raw-validation.md) runs identity/topology
and standard-catalog transceiver checks with explicit limited coverage. Authored
constraint results are not executed-check evidence. The original query fixture did not expose this validator.

Tools are described as model-reading operations with no edits to user sources.
Resolution can evaluate supported model helpers and create private scratch
artifacts; `readOnlyHint` is descriptive metadata, not a security boundary.
Initialization does not execute a project, start a viewer, or launch a program.

## Pagination and limits

Version 1 defaults are proposed operational ceilings, not measured performance
claims. F01 encodes them and R06 makes them configurable at server launch:

| Limit | Default |
| --- | --- |
| Page size | 100 records; maximum requested size 500 |
| Serialized tool payload | 256 KiB including metadata |
| Captured input bytes | 64 MiB across the resolution closure |
| Indexed entities plus relations | 1 million |
| Cached snapshots | 4, with a 512 MiB accounted cache budget |
| Idle snapshot expiry | 15 minutes |
| Native worker processes | 1 active with a queue of at most 4 |
| Resolution or validation deadline | 60 seconds, configurable explicitly |
| Explicit native sample | 64 KiB of described storage per sample |

Pagination cursors bind the snapshot, operation, filter, stable sort order and
next offset. Reusing a cursor with different arguments returns `INVALID_CURSOR`.
Stable ordering is by canonical serialized entity/relation identity. A reply has
`items`, `next_cursor`, and `returned_count`; `total_count` is included only when
exactly available. Byte limits can reduce a page below the requested count.
If a single item cannot fit, return `RESULT_TOO_LARGE` with an actionable narrower
projection suggestion. Silent truncation and clipped JSON are prohibited.

Cached memory accounting covers retained representations and indices. Expansion
workers also need an operating-system memory ceiling where supported. If that
ceiling cannot be enforced on a supported platform, report that capability and
test bounded inputs; never claim that the post-expansion entity limit alone
bounds peak solver memory. A killed worker yields `RESOURCE_LIMIT` or
`RESOLUTION_FAILED` with no partial snapshot.

## Explicit connection semantics

`Relation` is a tagged union:

| Kind | Source record | Meaning |
| --- | --- | --- |
| `internal_link` | `TopologyLink` | Directed or explicitly bidirectional connection between internal endpoints |
| `fabric_binding` | `FabricBinding` | Identity association between an internal endpoint and a fabric port; not a bandwidth-bearing hop |
| `fabric_link` | `InternalFabricLink` | Explicit logical fabric connection, with recorded cable provenance when present |
| `fabric_transit` | `FabricTransit` | Explicit modeled forwarding relation between fabric ports |
| `physical_cable` | `MvCable` | Physical connector pair; exposed with connector IDs and available port associations |

A relation includes its scoped identity, endpoints, direction semantics,
resource references, evidence category, and source references. Internal links
and transits retain authored direction; fabric links use RackTwin's canonical
relation semantics; physical cables are physical associations, not forwarding
claims. F01 must encode each variant explicitly rather than inventing one
generic directed-edge assumption.

Querying a component returns its declared incident relations. It does not add
edges between every pair of component ports. Legacy endpoints with no port keep
that granularity. A physical cable with no established logical port association
retains connector endpoints; it is not silently promoted to a fabric route.
`direction` filters directed relations; association relations appear for either
direction and are labeled as associations.

No version 1 response claims a shortest path, measured bandwidth, latency,
hardware NUMA distance, or observed packet route. Later tools must use a distinct
contract and declare their method and coverage.

## Errors and cancellation

The retired protocol adapter mapped malformed envelopes and unknown tool names
to protocol errors. The machine payload carries failures in a
structured error object with `code`, `message`, `retryable`, diagnostics, and
request provenance when known. Error output is a branch of every tool schema.

| Code | Required behavior |
| --- | --- |
| `INVALID_ARGUMENT` | Reject schema, range or unsupported enum errors |
| `ROOT_DENIED` | Reject an input or resolved dependency outside configured roots |
| `SOURCE_NOT_FOUND` | Name the missing input; no replacement empty machine |
| `DECODE_FAILED` | Preserve codec findings, source hash and exact location when available |
| `DEPENDENCY_UNTRACKED` | Refuse a current snapshot when the complete read closure cannot be captured |
| `INPUT_CHANGED` | Resolution could not capture stable inputs after one retry |
| `CAPABILITY_UNSUPPORTED` | Identify the unavailable input path, feature or entity operation |
| `ENTITY_NOT_FOUND` | Exact identity is absent in the snapshot |
| `BINDING_INVALID` | Entity kind, bank, owner or role correspondence is wrong |
| `STALE_SNAPSHOT` | Inputs changed; return changed-source references and require resolve |
| `SNAPSHOT_EXPIRED` | Handle/session is gone or evicted; require resolve |
| `INVALID_CURSOR` | Cursor does not match its operation, arguments or snapshot |
| `RESULT_TOO_LARGE` | A bounded result cannot represent the requested item |
| `RESOURCE_LIMIT` | Inputs, queue, memory, entities or output exceeded a configured limit |
| `CANCELLED` | Stop/dispose the worker and publish no snapshot or validation result |
| `TIMEOUT` | Kill the worker after its deadline and free its queue slot |
| `RESOLUTION_FAILED` | Preserve the underlying native failure; no heuristic fallback |
| `CONTRACT_UNSUPPORTED` | Client/server major versions cannot interoperate |

EOF and host disconnect cancel outstanding worker jobs. A disconnected caller
does not leave orphan processes. Repeated read queries cannot mutate model state.

## Query process lifecycle

Clients open a saved model with `computwin target session <model>` and exchange
JSON messages over standard input and output. The session's ready message
identifies the model. The [agent CLI guide](../agent-cli-guide.md) describes
source verification, frozen sessions, supported queries and pagination.

## Application binding manifest

This illustrative `memdev.json` uses the identity shapes above:

```json
{
  "version": 1,
  "default_profile": "local",
  "profiles": {
    "local": {
      "machine": "./machine.graph/model.sqlite",
      "roles": {
        "worker": {"kind": "device", "path": "DC.A.machine.host"},
        "host_memory": {
          "kind": "internal_component",
          "owner_path": "DC.A.machine.host",
          "component_id": "dram"
        }
      }
    }
  },
  "bindings": [
    {
      "id": "pipeline",
      "source": {"file": "src/pipeline.py"},
      "intent": {"target_role": "worker", "access": "sequential", "objective": "throughput"}
    },
    {
      "id": "packet_demo",
      "source": {"file": "src/packet.c"},
      "intent": {"target_role": "worker"}
    }
  ]
}
```

Required checks include strict JSON decoding with duplicate-key rejection,
supported version, existing default profile, unique binding IDs, and exact
relative source paths. Missing role names or incompatible entity kinds are
binding diagnostics under the selected profile; they do not discard an otherwise
valid manifest. Paths are literal, with no glob expansion or automatic source
discovery in version 1. Symbol bindings may add
`language` and `symbol` to `source`; only an installed adapter can resolve them.
Symbols use lexical qualified names within their explicit file, not line numbers.

`target_role` requires a device with native kind `compute` or an internal component whose kind is
`cpu` or `gpu`. `PreferMemory` requires an internal component of kind `memory`.
Unknown internal coverage produces an unresolved binding, not a fabricated
component. Source files may exist without a language adapter and still receive
file-level context.

## Normalized code intent and editor tool

`CodeContext` contains `workspace_uri`, manifest URI/hash, profile, `SnapshotRef`,
source URI/hash/document version, buffer origin (`disk` or `editor`), source
spans, normalized declarations, effective bindings, and diagnostics. Every
declaration preserves its origin and specificity.

Version 1 intent fields are `target_role`, `memory_role`, `access` and
`objective`. Access is `sequential`, `random`, or `unspecified`. Objective is
`throughput`, `latency`, or `unspecified`. They express user intent; they are not
validated workload behavior. A future hard requirement uses a distinct field
and must have an enforcing consumer.

`memdev_get_code_context` takes an explicit source URI, optional profile,
optional UTF-16 range, optional expected source hash, page size and cursor.
Without a profile it uses the selected profile for that file's workspace root,
returning that choice explicitly. Each page repeats complete file context and
paginates whole symbol/parameter scope bundles. A bundle carries its applicable
normalized declarations, effective intent, field provenance, role bindings and
diagnostics, so the page can be interpreted independently. Without a range all
relevant scopes are eligible; with a range only intersecting/enclosing scopes
are eligible. Empty supported intent is a valid result. Unsupported language
returns file context with symbol capability unavailable. An indivisible bundle
that exceeds the payload limit produces an explicit error.

At the same specificity, conflicting values are diagnostics and omit the
affected effective field. More-specific scopes override defaults. Dynamic or
unresolved annotations retain their diagnostic source span but contribute no
inferred role. Parse errors do not cause stale declarations to be presented as
current. Request generation, source hashes, profile identity and machine
fingerprint are rechecked immediately before returning AI context.

The executable [application bundle](../../contracts/memdev/v1/README.md) and
[payload semantics](../../contracts/memdev/v1/semantics.md) define the exact
manifest, normalized scope and editor tool fields. Their Python corpus checks
payload consistency; native role membership, source extraction and publication
freshness require the later runtime gates.

## Python extraction and metadata helpers

The extractor recognizes `typing.Annotated`, imported aliases, and the proposed
`memdev_hints.workload` and `memdev_hints.PreferMemory` names. It supports literal
strings and a fixed keyword vocabulary. Imported names shadowed or rebound in
the relevant scope become unresolved. Star imports, computed strings, calls that
produce metadata, and inferred hardware from ordinary variable names are not
supported. Static extraction does not import the application or call
`get_type_hints`.

`workload` returns the original function, preserving signature, identity, async
behavior and results. It may attach immutable metadata under a namespaced
attribute. `PreferMemory` is an immutable metadata value. Neither helper reads
machine files or changes execution. Duplicate invalid decorator metadata has
the same specified error semantics in the static extractor and helper tests.

## Shared observation envelope

O01 encodes the following envelope before C and optional NumPy adapters consume
it. The [implemented C record contract](observation-records.md) currently covers
the envelope, CLayout and CFieldBytes. The [core ingestion/history implementation](observation-store.md)
consumes those records; trusted runtime-binding verification, editor/tool
presentation and the optional NumPy variant remain pending:

```text
ObservationEnvelope {
  version: 1,
  run_id, sequence, timestamp,
  adapter: {name, version},
  subject: {source_uri, source_sha256, binding_id?, symbol?, label},
  build: {fingerprint, compiler?, target_triple?} | null,
  machine_fingerprint: string | null,
  process: {pid, host_observation_id?},
  runtime_binding: {entity, evidence_kind, evidence_ref} | null,
  payload: CLayout | CFieldBytes | NumpyArrayMetadata
}
```

All subjects, build inputs, and runtime bindings carry evidence sufficient to
interpret their scope. A role association can be declared; an observed hardware
binding requires independent observation evidence. A process ID or host label is
not itself a hardware binding. Sequence numbers are monotonic within one run.

The transport is a versioned UTF-8 JSON Lines file under the run's output
directory, selected explicitly by the user or runner. The writer appends complete
records and the reader buffers an incomplete final line until completion. Reject
malformed completed records, duplicate/reversed sequences, oversized records,
unsupported payload versions, and impossible references. Observation records have their own output stream. Version 1 stores metadata and explicitly selected native field bytes;
it does not offer arbitrary memory reads.

### C layout and captured fields

`CLayout` includes a layout ID, tagged struct name, byte size, alignment,
`CHAR_BIT`, endianness, build fingerprint, and field descriptors. Descriptors
include name, offset, byte width, scalar signedness/bit width, and source
reference when exact. Padding gaps are computed from these compiler-reported
ranges. The C helper uses `sizeof`, `_Alignof`, and `offsetof` in the same compiled
program that emits the sample.

`CFieldBytes` references a layout ID and contains an object label, optional
process-virtual address, and sorted captured ranges with hexadecimal bytes.
Ranges are in bounds, nonoverlapping, limited to registered live initialized
fields, and validated before copying. Uncaptured storage is unavailable.
Decoding requires all bytes of the scalar, its actual endianness, and a matching
layout/build ID. No padding initialization claim is made. The first fixture
uses fixed-width integers, so exact scalar widths can be asserted at compile time.

Byte samples never outlive an object by reading its address later: the program
copies them during the explicit capture call. The viewer reads the captured
record. Allocation lifetime, pointer chasing, and arbitrary debugger attachment
are future capabilities.

### NumPy metadata

`NumpyArrayMetadata` includes shape, dtype descriptor, strides, element byte
count, and adapter-local object/view identity when available. Integers use exact
serialization. Dtype object references and unsupported layouts are explicitly
marked. These values do not establish unique allocated bytes, RSS, physical
residency, or a GPU ordinal's RackTwin identity.

### Observation freshness

The store indexes records by run, source hash and build/layout identity. Source
or machine edits keep old runs available as historical data but prevent them
from appearing current. A missing machine binding does not discard valid logical
observations. The UI labels unbound, declared, observed and historical states.
Observation import never executes the program or recompiles its source.

`memdev_get_observations` takes an explicit source URI, optional run ID,
`include_historical` (default false), cursor and page size. Without a run ID it
selects the latest run matching the current source and selected machine
fingerprint; an unbound run may be returned with its binding state explicit.
Historical records require `include_historical: true` and retain their original
provenance. The reply contains bounded records, adapter capabilities and
`next_cursor`. A run selector in the UI follows the same rules. The ordinary
code-context tool may link to this tool but does not silently attach all run data.
