# Machine-tool payload semantics

This document, the schemas, and the fixture verdicts define the machine-facing
part of the native-only development contract. They define the payload semantics;
the MCP server and clients implement separate transport and runtime behavior.

## Tool inventory and framing

`tools.json` maps all eight names to their request/response schema files and
descriptive MCP annotations. The schemas describe tool arguments and
`structuredContent`, not JSON-RPC framing. R05 must map `status: error` to
`isError: true`, and supply self-contained schemas to the host. Validation can
return `status: ok` with `verdict: invalid`; that is a completed validation
operation reporting an invalid machine.

| Tool | Successful payload beyond its envelope |
| --- | --- |
| `computwin_capabilities` | Engine identity, the supported contract version and protocol versions, canonical input formats, entity kinds, all eight tool names, feature flags, worker memory-ceiling support and actual limits |
| `computwin_resolve_machine` | New/reused snapshot, entry source, engine, decode/identity checks, diagnostic authority, coverage, indexed-record summary and captured dependency count |
| `computwin_list_components` | A page of entity identities, labels and source references; default kind is `device` |
| `computwin_list_dependencies` | A page of captured files, directory summaries and directory-entry records |
| `computwin_inspect_component` | Exact entity detail, typed known/stand_in/unknown properties, source references and related-record counts |
| `computwin_query_connections` | Exact subject and a page of explicit incident relations |
| `computwin_validate_machine` | Exact verdict, authority, full logical-check totals and a bounded findings page |
| `computwin_release_machine` | `released` or `already_released`, while the session-owned handle/tombstone remains live |

Every snapshot operation returns its snapshot, source, authority and coverage.
Consumers compare all three snapshot identity fields with the request. Equal
fingerprints do not authorize exchanging handles between processes. Output
identity records permit additive fields; a client constructs a subsequent strict
input identity from its known fields, rather than forwarding unknown fields.

Release tombstones retain enough provenance to repeat the successful response.
Their retention remains bounded by the session/handle lifetime and eviction
policy; expired or foreign-session handles return `SNAPSHOT_EXPIRED`. This does
not require retaining the released machine's full data.

## Scalars, sources and evidence

JSON decoding rejects duplicate members, non-finite constants and floating
overflow. Integer fields are validated without first rounding a decimal
fraction into an integer. Hardware u64 values use canonical decimal strings;
safe record counts use JSON integers. Source spans are half-open UTF-16 offsets
with `end >= start`, attached to an exact source URI and content digest.

Entity source references include a record selector. A codec diagnostic can
instead provide an exact span when a malformed document has no usable record
selector. Missing source mapping is omitted, not reconstructed from a label.

A source reference names exactly one of a file `uri` or
`"evidence": "materialized"`. The second form cites the snapshot's
materialized evidence by `sha256` and a `materialized.*` selector without a
location. It is used where the only copy the reply was read from is deleted
when the command or session ends (one-shot CLI reads and exported records);
the evidence is reproduced by `target ... --evidence-output`, an export
receipt's `evidence` or a session evidence export, each of which carries the
same digest. A consumer resolves it only against a copy whose digest matches.

A saved term-model reference uses the verified model file's URI and digest.
Its `term.*` selector gives a table, the row key within the owning term, and
the owning placement's path. The owning placement may differ from the entity
shown in the result. A single sealed term row may support a fact that cites
several rows in a materialized snapshot.

An entity detail states each Evidence once, in its `evidence` array (entry 0 is
the record's own evidence). A property and `producer_origin` carry an
`evidence_index` into that array rather than the evidence itself; an index at or
beyond the array length is a semantic error. Every evidence rule below applies
to the entries of `evidence`.

Known properties have a value and an `evidence_index` naming modeled/derived evidence. Derived evidence
names its method. Unknown properties have a reason and no value, unit or
evidence index. `stand_in` properties have the value, unit rule and
evidence index of the known form plus a `stand_in` object (authored `selector`,
expanded `fact` pointer, the `actual` real part and the `reason`): the value
is the authored substitute for a part CompuTwin cannot express and is never a
known hardware fact. Every property whose specification source a stand-in
pointer covers is `stand_in` (the whole-component pointer `""` covers all of
them); properties that identify the model's own record (rack, placement,
hierarchy and specification identity) stay known.
`common.schema.json` property schemas reject `stand_in` on a known value. The typed `capacity_bytes` and
`capacity_bytes_per_second` fields enforce different units. A known byte
capacity of zero is distinct from unknown; native service capacities cannot be
zero. PCIe lane/generation facts remain separate from throughput. This machine
API does not mint runtime observation evidence.

Property and entity record validation cannot prove the underlying hardware
facts. Native R01–R04 checks must establish exact membership, source capture,
supported proof scope and actual evidence. The Python checker is an independent
message-consistency oracle, not a substitute for that work.

## Explicit relations

| Kind | Scoped identity | Endpoints and direction |
| --- | --- | --- |
| `internal_link` | Kind, owner path, native link ID | Internal component or port endpoints within that owner; directed or explicitly bidirectional |
| `fabric_binding` | Kind, owner path, exact internal port and fabric-port identities | An explicit NIC port associated with a fabric end (a device's fabric port, or the terminal of another part as an `internal_port`); no service resources |
| `fabric_link` | Kind, native logical connection ID | Exact pair of fabric ends, each a device's fabric port or the terminal of another part (an `internal_port`), bidirectional in CompuTwin's canonical connectivity model, retaining physical segment IDs |
| `fabric_transit` | Kind, native transit ID | Distinct ports on one switch; directed or explicitly bidirectional |
| `physical_cable` | Kind, native cable ID | Distinct connector IDs, with nullable established associations, each a device's fabric port, a panel port, or the terminal of another part (a UPS, PDU, power inlet, board, package or die) as an `internal_port`; an association with no inferred forwarding |
| `logical_internal_link` | Kind, native link ID | Two distinct fabric ports of the owner's devices (never a self-loop), bidirectional, with a logical mode such as NVLink and an unknown physical realization |
| `cable_assembly` | Kind, native assembly cable ID | One multi-ended cable with uniquely identified terminals: `mated` terminals keep their authored bind port path and ordered lane port paths (at least one), and name the port entity for each path; `bind_port` or a `lane_ports` entry is null when its path is not exactly one port or terminal entity (for example a panel face), and the authored path still says where the terminal lands, `spliced` terminals name a segment cable, and `unmated`, `unterminated` or `grouped` terminals name no port; an association with no service resources. The relation is incident on every resolved terminal port, the owners of those ports, the assembly cable, and its member and segment cables |

Internal service-resource references use the link's owner. Fabric services use
fabric scope. Bindings require an explicit internal NIC port, while legacy
internal links may retain component-level endpoints with no fabricated port.
A binding instance may own a tray whose fabric device is a descendant; only the
native explicit hierarchy establishes that relationship. Do not equate or split
dotted labels to establish ownership.

Component queries include their explicit incident ports. A query for a specific
port does not assign a legacy component-only edge to that port. Directed
relations honor the incoming/outgoing filter; bidirectional relations and
associations appear from either side. Cable/service-resource queries select
their explicit association or resource-use relations, without assigning them a
traffic direction. No query adds all-to-all switch edges, shortest paths or
measured bandwidth.

## Connections of a device

A `connections` request for a `device` entity returns the relations at the device's fabric
ports by default: the cables and links that reach it from outside. Its internal ports and
components (a board, package or die inside it) are returned only with
`include_internal_ports: true`. The argument is ignored for every other entity kind, which
always returns its own relations.

## Caller context

A `list`, `inspect`, `connections` or `dependencies` request may carry `context`: one
`computwin.caller-context.v1` document of runtime facts the caller knows (`isa`, `os`, `toolchain`,
`memory_interface`, `communication`). Unknown fields and any other format are rejected. A success
response to such a request carries `caller_context`: the document under `document`, marked
`supplied_by: caller` and `verified: false`, with the `sha256` of its JSON (keys sorted, no
whitespace) and `contradictions`, the claims that disagree with a model fact, each naming the
model fact and `resolution: model_fact_stands`. The document is never merged into model facts: no
model field, count or digest depends on it. A request without `context` has no `caller_context`.

## Dependency records and pagination

A file dependency carries its URI, captured digest, exact byte count and the
roles in which it was read. Each relevant directory has a membership digest and
entry count. Its individual entries are separate page items, identified by
directory URI and entry name; this avoids embedding an unbounded directory list
inside one item. Each entry repeats the captured membership digest. A resolve's
dependency count is the number of pageable dependency records, including the
entry file itself, and is therefore at least one.

These are records of what the loader consumed. Schema validation does not
establish complete dependency capture, membership-digest construction or
freshness. R01/R06 retain those responsibilities. The extension can watch the
returned file and directory URIs while the server remains authoritative.

Requests accept positive safe page counts. `defaults.json` records the initial
100-record default and 500-record ceiling; launch configuration may change the
operational limits. An advertised page ceiling binds requests only when the
server enforces it: MCP capabilities state this in
`runtime_policies.public_adapter_page_and_payload_limits`, and under
`report_only` the ceiling is advisory and larger requests are served. The
Rust, Node and Python validators take that policy as trusted context (default
`enforced`) and check requests and replies against the ceiling only when it
is enforced. Target sessions advertise no ceiling. A reply
cannot exceed the requested/effective page size, although the serialized-byte
budget can make it smaller. Single items that cannot fit return
`RESULT_TOO_LARGE` with an actionable suggestion.

`returned_count` equals the page length; an optional exact `total_count` is at
least that length. A continuation cursor requires progress and remaining data.
A first terminal page cannot omit records from a known total. Cursors remain
opaque and must be bound by R06 to the snapshot, operation and all query
arguments. Fixtures can check response consistency with a supplied request, but
cannot prove cursor authenticity or exercise a real process.

`hierarchy_scope` names a captured facility or rack node. It selects devices
below it through typed parent links, racks whose captured ancestry contains it,
and panels and rack equipment in those racks. Requests for any other kind with a
scope fail; containment is not a relation, so connections are unchanged.

`no_connect: true` on a list request selects the terminals declared intentionally
unconnected (`RT_NO_CONNECT`), as `internal_port` entities in canonical order, in
one request instead of one `inspect` per terminal. Without `kinds` the list is
`internal_port`; any other kind fails. `false` is the same as omitting it.

`include_properties: true` on a list request (any kind) makes each item also carry
`properties` and `evidence`: the properties object `inspect` serves for that entity,
each entry equal to inspect's, and an `evidence` array trimmed to the entries those
returned properties reference. Entries keep the order of first use in inspect's array
and each property's `evidence_index` is renumbered to its place in the item's trimmed
array, so it resolves to the same evidence record inspect's index resolves to; the
index values themselves differ from inspect's. A property's own `evidence_index` is the
only reference a list item carries (`producer_origin` is detail-only). When no returned
property references evidence (all are unknown, or the filter matches none), `evidence`
is omitted, because the schema requires at least one entry; `inspect` is unchanged and
serves the whole array. The one difference is the full specification
JSON (`specification`), which is left out unless named, since many parts share one
specification; `specification_id` and `specification_sha256` are always in. The
optional `properties` array lists the names to keep (only those keys, where an entity
serves them); a name no listed entity serves is absent, not an error, and `properties`
without `include_properties: true` fails. Order and paging are unchanged, and the page
byte budget counts the added bytes, so a page holds fewer items.

A reachability domain is identified by `(kind: reachability_domain, name)`,
where `name` is the declared domain name (`create_network_domain`). Only declared
domains are entities: a model with no declared domain has none, and the implicit
global scope has no name. A list summary carries `member_count`; `inspect` returns
`members` (every terminal path of the domain, sorted) and the `member_count`
property. On a board each net with two or more pads is one such domain; a net is not
a separate kind. A domain has no incident relations.

A rack is identified by `(kind, path)`, where `path` is its rack ID. Rack
details carry the rack's own `stand_ins` and `omissions`, like devices, panels
and cables; a rack's specification properties are reported only when its rack
type names a specification.

Entities sort by kind (its UTF-8 bytes), then by the identity's address fields
in natural path order (`fabric_model::path_order`: segments split at `/`, a base
name then its `[digits]` groups compared numerically, so `racks[2]` comes before
`racks[10]` and a parent before its children), then by the canonical JSON of the
identity as a tie. Relations sort by the exact identity fields in sorted field-name
order, each string compared in natural path order (so `link[2]` comes before
`link[10]`) and each nested identity field by field the same way, then by the canonical
JSON of the identity (keys sorted, unescaped Unicode encoded as UTF-8 bytes) as a
tie. Additive fields,
labels, evidence and property values do not participate in identity. File and
directory identities are `(kind, uri)`; directory-entry identities are
`(kind, directory_uri, name)`. A page cannot repeat an identity. Validation
findings instead sort by their unique numeric ledger `sequence`.

## Validation and errors

Authority retains native policy semantics: `diagnostic_review` accepts any
native evidence level, while `require_checked` is satisfied only by `checked`.
Policy satisfaction is independent of check severity. Retired authoring inputs are rejected at the schema boundary.
Even a schema-valid system-model/checked response requires actual native proof
verification; the fixture containing that shape is not proof evidence.

Validation totals include `total`, `passed`, `failed_errors`, `failed_warnings`
and `failed_informational`. The classified totals add to `total`. Each displayed
finding carries its native check name, stage, severity, pass state, positive
occurrence count and logical ledger sequence. Grouped occurrences remain
accounted for even when their presentation rows are omitted. A displayed page
cannot claim more occurrences than the full exact ledger. Optional `total_count`
counts pageable presentation rows, whereas `totals` counts logical checks.

A valid verdict has no error findings and satisfies the requested authority
policy. An invalid verdict retains failed checks or failed policy, including
when its current page contains no failing rows. Warnings alone are non-blocking
under diagnostic review. Unsupported scope has a reason; an applicable failed
proof is invalid rather than silently treated as unsupported.
`require_checked` without native checked authority has an unsupported proof
scope, even if the report also carries ordinary diagnostic findings.

Every response has a structured domain-error branch without a usable snapshot.
Known request provenance can include a source, a snapshot and an entity.
`STALE_SNAPSHOT` requires changed-source records; `RESULT_TOO_LARGE` requires a
suggestion; `CAPABILITY_UNSUPPORTED` identifies the missing capability. Decode
errors retain available source digests and exact diagnostic locations. `INTERNAL`
means the server's own output failed this contract (for example, a projected
record outside a closed vocabulary); it reports a CompuTwin defect, not a bad
input, and is never retryable. `RESOLUTION_FAILED` remains the code for other
unclassified failures, including input read failures. Transport
errors, worker cancellation/termination, payload byte limits and disconnect
cleanup still require the real MCP implementation and its integration gates.
