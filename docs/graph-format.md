# GraphIR on-disk format

CompuTwin graphs are directory artifacts opened by `fabric_graph::FabricGraph`. The format is
versioned by `version` in `meta.json`; readers accept only version 1. Binary side tables use
fixed-width rows so large relations can be memory mapped. Human-readable paths and labels are
retained for display and lookup, but they are never evidence for ownership, hierarchy, order, or
reachability scope.

## Format

The format is `version: 1` in `meta.json`. It is the only version: a reader accepts it and rejects
every other value with `unsupported graph format: found <found>, accepted 1` before any strict
decode. A schema change edits this format in place and updates every in-repo user in the same
commit; there is no upgrade path, and a graph written by another build is rebuilt from its design
(`computwin build -o` refuses to replace an existing graph directory, so delete the old output
first).

The layout, in brief: `meta.json` rejects unknown keys and requires every field; tier membership is
derived per vertex (RT-ARCH-763, see below). There is no `indexes/` ID map and no
`topology/reverse.*` CSR copy: readers rebuild both ID maps from `vertices/ids.bin` and
`edges/ids.bin`, rejecting a repeated ID with both rows (RT-ARCH-779). One byte per vertex in
`vertices/kinds.bin` and a sparse `edges/cable_attrs.bin` (one row per `PhysicalCable` edge) carry
the kinds and cable attributes, and vertex and hierarchy kind bytes index the per-graph
`identity/kinds.json` table (RT-ARCH-779). Each `edges/cable_attrs.bin` row is 32 bytes and carries
the exact length as `u64` nanometers (RT-ARCH-797); byte 26 is a `length_unknown` flag (RT-ARCH-794):
`1` means the authored length is explicitly unknown and the length field must be zero, `0` means the
length field is the exact length, and any other value is rejected. The internal topology is lowered
into the graph (RT-ARCH-799, see "Internal topology rows" below): component hierarchy nodes of
custom kinds, `terminal` and `net` vertices, and `InternalLink` edges between any two terminals
inside their owner. The `nic`, `transceiver` and `connector` hierarchy kinds carry `owns_ports`. A
`hierarchy/` or `physical/` directory is rejected as unbound evidence. `fabric_graph::is_graph_format_entry`
lists every entry.

`meta.json.id_derivation_version` records the independent vertex/edge identity byte contract.
New artifacts write `1` for the domain-separated SHA-256 derivation below. Readers reject a missing or any other derivation version.

`meta.json.physical_id_derivation_version` independently identifies the cable, connector, bundle,
and strand identity contract. The format requires `1`. Cable,
connector, and bundle IDs are the first eight SHA-256 bytes over the respective domains
`computwin.physical.cable-id.v1\0`, `computwin.physical.connector-id.v1\0`, and
`computwin.physical.bundle-id.v1\0`, followed by the canonical source identity bytes. Strand IDs
use `computwin.physical.strand-id.v1\0`, the canonical cable identity, and the big-endian in-cable
position. These IDs serialize to fixed 16-digit hex
strings, never JSON numbers.

`GraphBuilder` writes version 1 and refuses to finish without typed identity and scope.
A `hierarchy/` directory is rejected as unbound evidence, like `physical/`. There is no upgrade
path: graphs, lower receipts and native certificates minted by another build must be rebuilt.

### File set

`fabric_graph::GRAPH_FORMAT_FILES` and `GRAPH_FORMAT_DIRECTORIES` list exactly these entries
(plus `trust/` and `lower.receipt.json`, which the CLI adds):

- `meta.json`.
- `vertices/`: `ids.bin`, `paths.txt`, `kinds.bin` (one kind index per vertex).
- `edges/`: `ids.bin`, `endpoints.bin`, `relations.bin`, `logical_names.txt`, `cable_attrs.bin`
  (one row per `PhysicalCable` edge, addressed by the relation row's ordinal), `cable_ids.bin`,
  `cable_names.txt`, `cable_public_flags.bin`, `cable_segment_members.bin`.
- `topology/`: the forward CSR only (`forward.offsets`, `forward.neighbors`, `forward.edge_idx`);
  the reverse CSR was a byte-identical copy and is gone.
- `identity/`: `kinds.json` (the kind registry), `hierarchy.bin`, `hierarchy_labels.txt`,
  `logical_plane_ordinals.bin`, the `switch_tier_*` tables, the optional `connector_*` profile
  evidence, `vertex_parents.bin`, the containment tables and the reachability tables.

There is no `indexes/` directory: the vertex and edge ID maps are rebuilt at open from the
`ids.bin` tables, so their bytes no longer depend on hash-table iteration order. The logical topology-scope (RT-ARCH-099)
hierarchy kinds `dragonfly_group`, `hypercube_node`, `torus_node` and `torus_group` beside the
physical `row` (see "Kind registry" below); an artifact that encodes a topology container as `row`
simply has no typed scope, so group-dependent checks fail closed on it.

## Identity directory

The persisted relations are deliberately redundant so they support efficient queries in both
directions and can be checked for contradictions:

```text
hierarchy row --parent--> hierarchy row
      ^                       |
      | vertex_parents        | containment_offsets/members
      |                       v
   graph vertex <--------- owned graph vertices

reachability domain --offsets/members--> compute vertices
          ^                              |
          +--------- vertex_domains -----+
```

All `u32` hierarchy and vertex references below are artifact-local row indices, not stable IDs.
`HierarchyNodeId` is the opaque, persisted `u64` identity used to find the corresponding hierarchy
row after reopen. It is the first eight bytes, interpreted as big-endian, of SHA-256 over the
domain `computwin.hierarchy-node-id.v1\0` followed by the authoritative expanded identity bytes;
this derivation is fixed independently of the Rust toolchain. Layout offsets below describe the
current fixed-width little-endian representation. Readers map the tables and use them as native
integers, so fabric-graph refuses to compile for a big-endian target.

Graph vertex and edge identities use the same fixed persistence rule with separate domains.
`VertexId` is the first eight SHA-256 bytes over `computwin.vertex-id.v1\0` plus the exact port
identity bytes. Path-based `EdgeId` values hash the `computwin.edge-path-id.v1\0` domain, two
canonicalized length-prefixed endpoint identities, and the big-endian strand ordinal. Edge IDs
constructed from already-resolved vertex IDs use the distinct `computwin.edge-vertex-id.v1\0`
domain followed by the canonicalized big-endian IDs and strand ordinal. Logical-link IDs use
`computwin.logical-link-id.v1\0` followed by the length-prefixed authored identity. These domains and byte
encodings prevent runtime hash implementation changes from silently changing persisted identity.

### Vertex kinds

`vertices/kinds.bin` contains one `u8` per vertex, in vertex row order: the index of the vertex's
kind in the `vertex_kinds` table of `identity/kinds.json`. Open rejects an index outside the table
and any row count other than `num_vertices`. There is no `vertices/attrs.bin` (RT-ARCH-779).

### Kind registry (`identity/kinds.json`, RT-ARCH-779)

Vertex and hierarchy kind bytes are indexes into a per-graph table, not fixed enum codes. The
table is compact JSON with the schema `computwin.graphir.kinds.v1`:

```json
{"schema":"computwin.graphir.kinds.v1","vertex_kinds":[{"name":"compute_nic","flags":["endpoint"]}],"hierarchy_kinds":[{"name":"datacenter","flags":[]},{"name":"compute","flags":["forwarding_owner","owns_ports"]}]}
```

The writer interns each kind on first use: vertex kinds in vertex row order, hierarchy kinds in
hierarchy row order. Producers pass a built-in `NodeType` / `HierarchyKind` or a custom
`VertexKindDef::custom(name, flags)` / `HierarchyKindDef::custom(name, flags)` to
`VertexAttrs::new` and `HierarchyNodeSpec::new`; a new device class is a new name with flags, not a
format change. `GraphBuilder` (and the scratch planner) reject an invalid name, a built-in name with
other flags, one name with two flag sets, and a 257th kind on either axis. Open rejects the graph unless:

- the object has exactly the keys `schema`, `vertex_kinds` and `hierarchy_kinds` (each entry
  exactly `name` and `flags`), and its bytes equal the compact serialization in that key order;
- each axis lists at most 256 kinds, each name is 1-64 bytes of `[a-z0-9_]` and unique on its
  axis;
- each flag comes from the axis vocabulary (vertex: `endpoint`, `forwarding_hub`; hierarchy:
  `forwarding_owner`, `owns_ports`), listed in that order without duplicates;
- every built-in name below carries exactly its canonical flags. Any other valid name is a custom
  kind: it carries the flags it declares, and the reader rules below consult those flags
  (`NodeType::Other` / `HierarchyKind::Other` in memory, with the name in `kind_name()`);
- every kind byte is inside its table, every entry is used, and entries appear in the first-use
  order of the rows.

Built-in vertex kinds: `compute_nic` [`endpoint`], `crossbar_port` [`forwarding_hub`], and
`leaf_port`, `spine_port`, `core_port`, `patch_panel_port`, `transceiver`, `generic_port`,
`nvswitch_port` with no flags.

Built-in hierarchy kinds: `switch`, `compute` and `nvswitch` [`forwarding_owner`, `owns_ports`];
`patch_panel`, `gpu`, `nic`, `transceiver` and `connector` [`owns_ports`]; and `region`, `campus`,
`datacenter`, `floor`, `hall`, `plane`, `row`, `rack`, `tray`, `panel_frame`,
`rack_equipment`, `dragonfly_group`, `hypercube_node`, `torus_node`, `torus_group` with no flags.

### Hierarchy and ownership tables

`identity/hierarchy.bin` contains one 24-byte row per structural node:

| Byte offset | Type | Field |
| ---: | --- | --- |
| 0 | `u64` | Stable hierarchy-node ID. |
| 8 | `u32` | Parent hierarchy row, or `u32::MAX` for a root. |
| 12 | `u8` | Index of the node's kind in the `hierarchy_kinds` table of `identity/kinds.json`. |
| 13 | 3 bytes | Reserved; must be zero; open rejects other values. |
| 16 | `u32` | Canonical zero-based order among nodes with the same parent. |
| 20 | `u32` | Canonical zero-based pre-order traversal ordinal. |

Format 7 requires `identity/logical_plane_ordinals.bin`, exactly one 8-byte row per
hierarchy row in the same storage order. Each row is two explicitly little-endian
`u32` words: presence at byte 0 and ordinal at byte 4. Unknown is `(0, 0)`;
known values are `(1, n)`, including zero and `u32::MAX`. Other presence values,
nonzero absent payloads, wrong cardinality, trailing bytes, and known ordinals on
non-Plane nodes reject. The 24-byte hierarchy layout is unchanged. Ordinals are
never inferred from labels, sibling order or traversal order; independent scope
owners may reuse the same ordinal. The scratch capacity planner reserves eight
bytes per hierarchy node and shares the writer's kind validation.

A graph missing the sidecar rejects.

The retained artifact commitment includes the sidecar bytes. Before minting a
lowering receipt, `fabric-trust::lower::validate_lower` independently compares the
complete stable-ID hierarchy inventory, kinds, parents, optional ordinals and
sibling/traversal orders with the admitted FabricDef. Rehashing a wrong sidecar
cannot satisfy that unchanged model. This boundary does not extend native
captured-source refinement to previously unsupported Plane facts.

### Format-9 switch-tier identity (RT-ARCH-056)

Format 9 persists the exact resolved switch tier of every fabric switch. Tier names are display
labels only; no reader or writer parses them.

- `identity/switch_tier_ordinals.bin`: one 8-byte row per hierarchy row, in storage order, with
  the same `(presence, ordinal)` little-endian encoding as `logical_plane_ordinals.bin`. Only
  `Switch` hierarchy nodes may carry an ordinal.
- `identity/switch_tier_roles.bin`: one `u8` role per tier in resolved tier order:
  `0` leaf, `1` spine, `2` core, `3` generic. Roles come from the typed resolved tier table
  (`FabricDef.switch_tiers`), never from the tier's name.
- `identity/switch_tier_names.txt`: one unique, non-empty display name per tier, newline
  terminated, in the same order.

Open rejects: wrong row cardinality, noncanonical rows, an ordinal on a non-Switch node, an
ordinal outside the table, a tier with no switch, unknown role bytes, name/role cardinality
mismatch and duplicate names. Every `LeafPort`/`SpinePort`/`CorePort` vertex must be owned by a
tiered switch of that role, and every switch-port vertex of a tiered switch must have its role's
port type. An empty table therefore admits no role-typed vertex: a producer that supplies no typed
tier identity types every switch port `GenericPort` (RT-ARCH-763).

Before minting a lowering receipt, `fabric-trust::lower` compares the persisted tier table with
the FabricDef table and includes each Switch node's tier ordinal in the hierarchy relation.
`fabric_trust::check_graph_tier_identity` binds the graph table, the FabricDef table and
`certificate.tiers` in order, and requires every non-auxiliary switch's persisted ordinal to equal
its certified tier index.

### Tier membership (RT-ARCH-763)

The format stores no tier count and no tier index ranges: meta.json has neither `tiers` nor
`tier_ranges`, and it rejects unknown keys and missing fields. Readers decode `version` first and
report any other version as unsupported before the strict decode. Tier membership is derived for
each vertex from typed evidence:

- `ComputeNic` is Compute; `LeafPort`, `SpinePort` and `CorePort` are their role's tier.
- A `CrossbarPort` belongs to the role tier of the switch that owns it (via the persisted
  switch-tier ordinal and typed role); a crossbar of a generic-role switch, an NVSwitch, a GPU or a
  compute owner belongs to no tier.
- Every other vertex (NVSwitch ports, NVLink `GenericPort`s, patch-panel ports, transceivers)
  belongs to no tier.

Vertex order carries no tier meaning, so a tier may reappear after another one.

### Format-8 connector profile evidence (RT-ARCH-089)

Format 8 adds an optional, all-or-nothing table of exact connector active-pair profile evidence for
every installed optic face. It is written only by
`fabric_trust::lower_checked_connector_profile_evidence` from a `Validated` resolved-expansion
contract and the sealed connector-catalog binding that contract was checked against. Production
checked builds write it into the staged graph before the `lower.fabricdef_to_fabricgraph` receipt
is minted, so the GraphIR artifact digest binds every byte. Unchecked and diagnostic builds never
write it.

- `identity/connector_profiles.json` is the header: `schema`
  (`computwin.graphir.connector-profile-evidence/v1`).
  The header also carries `connector_catalog_digest`, the strictly
  sorted `profiles` identities, `cage_count`, `face_count` and `face_port_count`. Unknown fields
  reject.
- `identity/connector_catalog.json` holds the exact canonical connector-catalog JSON bytes. Their
  SHA-256 (`sha256:<hex>`) must equal the header digest, and each profile's physical positions must
  be classified exactly once as an active Tx/Rx position or an unused position.
- `identity/connector_face_profiles.bin` holds one 32-byte row per face: eight little-endian `u32`
  words for cage, face ordinal, profile index, active pairs, cage capacity in Gbps, port start,
  port count and a reserved zero word. Rows are dense in `(cage, face ordinal)` order. Every face
  of a cage records the same nonzero capacity. Each row's active-pair count must equal its
  committed profile's, and a zero-pair face rejects. A face's port slice holds one representative
  connector port or one port per active pair.
- `identity/connector_face_ports.bin` holds the contiguous `u64` vertex IDs of the face port
  slices. Every ID must name a graph vertex.

The exact per-pair lane rate of a cage is its capacity divided by the sum of its faces' persisted
active pairs, reduced. Physical cable strand counts are retained unchanged and are never
consulted. A canonical MPO12 face therefore reads 12 positions, 4 active pairs and 4 unused
positions, and a forged 6-pair MPO12 row rejects on open.

At the checked-design join, `check_connector_profile_graph_binding` re-derives the rows from the
joined resolved expansion and connector catalog, and requires exact equality. A table not derived
from that predecessor cannot become checked authority, even under a matching receipt. A graph
without the table is accepted, but it carries no lane evidence. The certificate's GraphIR digest
pins whether the table is present. `graph.oversubscription_match` and `graph.non_blocking`
consume the table. Without it they return `graphir_lane_evidence_unavailable`. With it, missing,
ambiguous, conflicting or overflowing evidence fails closed.

`identity/hierarchy_labels.txt` has one newline-delimited display label per hierarchy row. Labels
cannot contain line breaks. They are diagnostic strings only; parentage and type come exclusively
from `hierarchy.bin`.

`identity/vertex_parents.bin` is a `u32[num_vertices]` array. Entry `v` is the hierarchy-row index
of vertex `v`'s explicit owning device. The reader requires every graph vertex to have
exactly one owner. An owner's kind must carry `owns_ports` (built in: switch, compute, patch panel,
GPU, NVSwitch).

Containment is the reverse of `vertex_parents.bin`, encoded as a CSR-style relation:

- `identity/containment_offsets.bin` is `u64[hierarchy_nodes + 1]`.
- `identity/containment_members.bin` is `u32[num_vertices]`.
- The vertices owned by hierarchy row `h` are
  `members[offsets[h]..offsets[h + 1]]`.

Every vertex occurs exactly once in the containment members, and that occurrence must agree with
its `vertex_parents.bin` entry.

### Reachability-scope tables

`identity/reachability_header.bin` contains exactly one 8-byte row:

| Byte offset | Type | Field |
| ---: | --- | --- |
| 0 | `u8` | Scope kind: `0` for global or `1` for explicit domains. |
| 1 | 3 bytes | Reserved; must be zero; open rejects other values. |
| 4 | `u32` | Number of reachability domains. |

A global scope always has one domain containing every compute-NIC vertex. An explicit scope has at
least one non-empty domain. Domain membership is encoded as another CSR-style relation:

- `identity/reachability_offsets.bin` is `u64[domain_count + 1]`.
- `identity/reachability_members.bin` contains artifact-local `u32` vertex indices.
- Domain `d` is `members[offsets[d]..offsets[d + 1]]`.
- `identity/vertex_domains.bin` is `u32[num_vertices]`; an endpoint vertex stores its one domain
  index, while any other vertex stores `0xffffffff`.

Only endpoint vertices (kind flag `endpoint`; built in: `compute_nic`) may be members. Every
endpoint vertex must occur exactly once across the declared domains. These tables persist the authored obligation; readers do not
derive domains from connectivity or structural names.

### Metadata relationships

`meta.json` carries two required cardinality checks:

- `hierarchy_nodes` equals the row count of `hierarchy.bin`.
- `reachability_domains` equals the header's `domain_count`.

The existing `num_vertices` value also fixes the cardinality of `vertex_parents.bin`,
`containment_members.bin`, and `vertex_domains.bin`.

## Physical identity and cable registry

Stable global identity is kept separate from dense artifact-local ordinals.
`edges/cable_attrs.bin` holds one 32-byte row per `PhysicalCable` edge, in edge order,
and nothing for logical edges. The relation row's `ordinal` field names the cable row: the `k`-th
`PhysicalCable` edge must carry ordinal `k`, `InternalForwarding` carries 0, and the file holds
exactly as many rows as there are `PhysicalCable` edges (RT-ARCH-779). Each row is:

| Byte offset | Type | Field |
| ---: | --- | --- |
| 0 | `u64` | Stable logical cable failure-domain ID. |
| 8 | `u64` | Length in exact integer nanometers (RT-ARCH-797); zero when byte 26 is `1`. |
| 16 | `u32` | Cable ordinal: dense row in the cable registry. |
| 20 | `u16` | Strand position. |
| 22 | `u16` | Wavelength, or zero when absent. |
| 24 | `u8` | Strand status. |
| 25 | `u8` | Medium: `0` unknown, `1` fiber, `2` copper; other values are rejected. |
| 26 | `u8` | `length_unknown`: `1` for an explicitly unknown length (RT-ARCH-794), else `0`; other values are rejected. |
| 27 | 5 bytes | Zero padding; open rejects other values. |

The registry is an exact parallel relation:

- `edges/cable_ids.bin` contains stable `u64` IDs in ordinal order.
- `edges/cable_names.txt` retains the canonical collision witness for every ID.
- `edges/cable_failure_domains.bin` maps every exact segment ID to its stable logical failure
  domain; routed cables therefore retain all segment IDs rather than one representative.
- `edges/cable_public_flags.bin` is a `u8` per ordinal and distinguishes exact public physical
  segments from internal logical domains. Only values zero and one are valid.
- `meta.json.num_cables` equals the complete registry row count.

Readers verify canonical derivation, unique names and IDs, domain references, public flags, edge
ordinals, edge IDs, and statuses. Failure enumeration returns public stable `CableId` values; the
compact ordinal is never exposed as physical identity. Failing any exact segment resolves through
the persisted relation to the same logical edge set without prefix matching or first-segment
selection.

### Failure-domain canonical identity

Engine lowering treats non-empty `ConnectionDef.segment_cable_ids` as authoritative physical
failure evidence. Endpoint spelling, mate keys, authored display names, and producer iteration
order do not override that evidence:

- One exact segment uses the segment's UTF-8 identity itself as the failure-domain collision
  witness.
- Two or more exact segments are sorted in ascending UTF-8 byte order and encoded as
  `computwin.graph.failure-domain.segment-set.v1|<count>|<byte-length>:<segment>...`.
  `count` and each byte length are canonical unsigned decimal ASCII with no leading zeroes. Lengths count
  UTF-8 bytes, not Unicode scalar values. The length prefix makes delimiter characters inside a
  segment identity unambiguous.
- The physical cable-ID derivation hashes that complete witness. The synthetic
  set witness remains an internal registry row; public cable enumeration returns the constituent
  exact segment identities.

When no separate physical-segment membership exists, lowering treats the unsegmented connection
itself as one exact public physical cable and uses its canonical connection identity for both the
segment and failure domain. It does not infer a routed composition. Duplicate, empty, multiline,
or contradictory segment-to-domain declarations fail closed.

### Failure-domain segment membership

One physical segment can carry several logical routes: an MPO patch from an 800G optic face
to a breakout cassette carries four or eight lanes, and each lane continues on its own trunk.
`edges/cable_segment_members.bin` therefore records membership, not one failure domain per
registry row:

- Each row is a little-endian `[u32 domain_ordinal, u32 segment_ordinal]` pair of dense
  registry ordinals. Rows are unique and in strictly ascending order.
- The domain is the registry row an edge's `cable_ordinal` names; the segment row must be public.
  Every public segment belongs to at least one domain, and every physical edge's domain has at
  least one member.
- The builder records each domain's exact sorted segment set the first time the domain is
  declared. Redeclaring the same domain with a different set fails closed
  (`ContradictoryPhysicalDeclaration`, "failure-domain segment membership changed").
- Failing a public segment fails every edge whose domain lists it. A shared patch therefore
  fails all of its lanes, while a lane's private trunk fails only that lane.

### Multi-ended cable assemblies (RT-ARCH-105)

A passive multi-ended assembly (fanout or merge harness, pigtail, splice-terminated harness) is
not a mate group. Its identity is one public segment that every logical leg it carries
lists in `ConnectionDef.segment_cable_ids`, so failing that one segment fails every leg exactly
once, and connector-backed mate keys still contain exactly two equal-profile ends. No GraphIR
format change is involved. The assembly's typed terminals, terminations and
exact strand map live in `FabricDef.cable_assemblies` and `MaterializedView.cable_assemblies`
(schema version 1, `crates/fabric-model/src/cable_assembly.rs`). GraphIR itself retains only the
shared segment identity, not the terminal map; consumers that need terminals read the persisted
system model or materialized view.

No current format binds a `physical/` or `hierarchy/` index to the lower witness, so open rejects
either directory as `GraphError::UnboundEvidence` (RT-ARCH-368 for `physical/`, RT-ARCH-779 for
`hierarchy/`). A planted `physical/` index is parsed first so a malformed one keeps its exact
layout error; `hierarchy/` is rejected before anything in it is read.

### Edge relations

`edges/relations.bin` gives every edge exactly one relation. Readers validate the following
rules at open:

- `PhysicalCable` is the only relation that carries cable-registry, length, and status
  attributes. It must not touch a `forwarding_hub` vertex (built in: `crossbar_port`). A forwarding hub is never a cable
  endpoint, so it is never a public failure domain.
- `InternalForwarding { owner }` joins exactly one `forwarding_hub` vertex to one other port. The
  hub and the port must both be directly owned by `owner`, and the owner's kind must carry
  `forwarding_owner` (built in: `switch`, `compute`, `nvswitch`). The error always starts with
  `logical forwarding must connect one hub to a same-owner port` and names the failed rule after
  `: `. A GPU cannot own a hub, and a hub cannot forward for another device's port or a
  nested child's port. The edge carries no physical attributes, so it has no `CableId`.
- `InternalLink { owner, identity }` is an authored link between two distinct terminals. It has
  an exact identity (the edge ID is derived from it), `owner` is a hierarchy node, and both
  endpoints are inside the owner's subtree: each endpoint's owning device is the owner or below it.
  Which devices a link may join and by what protocol is a producer rule, checked where the link is
  authored; the reader no longer requires a rack owner or a GPU at one end and an NVSwitch at the
  other (RT-ARCH-799). The error is `internal link must retain exact identity and join two
  distinct terminals inside its owner`.

### Internal topology rows (RT-ARCH-799)

`FabricDef` keeps its computes, switches, panels and connections. Its internal topology (the
per-owner components, terminals, links and fabric bindings of boards, packages and dies) is lowered
into the same graph by `FabricDef::internal_graph`, a pure function of the persisted model that the
engine, the exact cardinality, the C1/C2 invariants and the trust re-derivation all read:

- **Hierarchy.** Every component with terminals, or carrying one that has, is a node whose custom
  hierarchy kind is its component kind (`board`, `cpu_package`, `die`, `internal_link`, ...), with
  `owns_ports`, parented by its `parent_component` chain up to its owner's node. A component whose
  path already is a node (a computer or switch the owner carries, an NVLink chip) keeps that node.
  An owner that is no node, a bare board or package, is its own root: the component with the
  reserved id `.` stands for the owner, and its kind names the root node. Traversal order is
  recomputed in canonical pre-order when nodes are added.
- **Vertices.** A terminal that a link ends or a fabric binding ties to a fabric port is a vertex.
  A bound terminal is that fabric port's existing vertex; an end on a computer or switch the owner
  carries is that device's fabric port. Any other terminal is a `terminal` vertex (not an endpoint,
  not a hub) owned by its component's node, with path `{component path}/{escaped terminal}`. A
  terminal that a reachability domain names is an `endpoint_terminal` vertex instead: the same
  terminal, with the `endpoint` flag, because an endpoint is a member of a domain whatever the
  part and the protocol. A terminal outside every domain stays a `terminal`.
- **Nets.** A component of kind `internal_link` or `shared_bus` joins all of its terminals: it owns
  one `net` vertex (a `forwarding_hub`, path `{component path}#net`) and an `InternalForwarding`
  edge from each of its terminals to it, the representation a switch crossbar already uses for a
  multi-terminal net. Such a component's node carries `forwarding_owner`. This is the only
  forwarding the internal topology adds; nothing joins the terminals of any other component.
- **Edges.** Every link of the topology is an `InternalLink` edge owned by the instance's owner,
  with identity `{owner}/{link id}`. A link is undirected in the graph.

- **One adjacency.** `FabricGraph::neighbors`, `neighbors_with_edges`, `degree` and `edges_of` are
  the adjacency of the whole graph: cables, internal links and forwarding spokes are edges alike,
  and every analysis (reachability, full mesh, failure simulation, N-1, bridges, partitions, hop
  bounds, `trace`) walks them. No analysis keeps a second adjacency or a list of vertices that
  count as "the network".
- **Forwarding is a property of the part.** A path passes through a part (enters on one terminal
  and leaves on another) only if the part's terminals are joined, and the graph joins terminals
  in exactly one way: the part owns a `forwarding_hub` vertex and each of its terminals has an
  `InternalForwarding` edge to it. A switch does (its crossbar), an NVLink ASIC or switch with
  `forwarding: all_ports` does, and so does an `internal_link` or `shared_bus` component (its
  `net` hub), which is what makes a trace, a bond, a connector or a bus a pass-through. Any
  other part whose specification says `forwarding: all_ports` (a connector cage, a PCIe switch,
  a USB hub, a bridge chip) owns one `net` hub over the terminals that a link, a cable or a
  binding ends on, and its hierarchy node has the custom kind `forwarding_` and its component
  kind's name (a kind's flags are by name, so a forwarding `component` and one that does not
  forward cannot share the name `component`); an NVLink chip keeps the crossbar of the NVLink
  projection and gets no `net` hub. A part
  that has no hub, such as a CPU package, a die, a NIC, a core or a computer without an NVLink
  crossbar, is an endpoint for signals: its terminals are separate vertices, so a host does not
  bridge its NICs. A part that forwards says so with the existing specification field or kind;
  the field is refused only on a computer, a switch, a link, a NIC, a transceiver and a
  connector, which have rules of their own or no hub.
- **Analyses are stated over reachability endpoints.** An endpoint is a member of a persisted
  reachability domain. A partition (`graph.no_partitions`) is a connected component that holds
  at least one endpoint; the number of components that hold none is in the check's details as
  `components_without_endpoints` and does not change pass or warn. When the design declares its
  domains (`create_network_domain`), a connected component that holds members of two or more
  declared domains is a short between them and fails with severity error, naming the domains
  joined, one member of each and the component's vertex count (RT-ARCH-812). The one exception is a
  short between domains that are all planes of one plane contract that judges disjointness
  (`RT_PLANE_FROM_DOMAIN` planes of a contract with `RT_CONTRACT_DISJOINT`, RT-ARCH-742): the
  sharing is then either covered by that contract's `RT_CONTRACT_ALLOW_SHARED` or listed in its
  findings at `RT_CONTRACT_SEVERITY warning` (a contract at `error` that finds sharing refuses the
  design before a graph exists). The row passes and says the short is accepted by that contract,
  and `verify.IsolationIndependence` still discloses any findings as warnings. Domains the tool
  inferred have no declaration to violate and keep the warning. A bridge
  (`graph.no_bridges`, `cable_bridges`) separates two parts that each hold an endpoint or a
  switch. Where a plane contract records a bridge cable or assembly as a single-element cut
  (RT-ARCH-742 slice B), `graph.no_bridges` judges it against the contract instead of the
  domain: it is degraded when it loses a plane for some pairs while every pair keeps its minimum
  planes (the row is information and says there is no single point of failure; the details carry
  `contract_degraded_bridges`, `contract_critical_bridges` and the pairs per bridge), and critical,
  a single point of failure, when some pair falls below the minimum. Bridges in no plane keep
  the per-domain judgement. A survivor is newly isolated (`simulate`) when it reached another endpoint before the
  failure and no live neighbor is still connected to it; a neighbor is live when the part of the
  graph it reaches without passing through the survivor holds an endpoint, or when the
  survivor's component holds none. Export stubs and terminals that lead nowhere are dead ends, so
  a port whose only cable fails is isolated although a stub hangs off it.
- **Wiring rules are checked on the built connections, not on the graph.** A wiring rule
  (`create_wiring_rule`, RT-ARCH-812) compares the far end of each from port with the port its
  pattern (`full_bipartite`, `one_to_one` or `explicit`) says it reaches, over the persisted
  end-to-end connections between device ports, so a crossed trunk leg that leaves every
  reachability analysis unchanged is a `wiring_mismatch` (a from port with no link is
  `wiring_missing`). It runs when the model is built and again on reload from the persisted
  constraints and connections; no graph row reports it. At `RT_WIRING_SEVERITY warning` the
  findings are persisted with the plane contract findings (`isolation_constraints.findings`,
  `computwin.isolation-findings.v1`: kinds `wiring_mismatch` and `wiring_missing`, with
  `from_port`, `expected_port`, `actual_port`) and surface as `verify.IsolationIndependence`
  warnings like them.
- **Board facts ride on the topology component, not in the graph.** `RT_PLACEMENT` of a part
  (RT-ARCH-812) is stored as `placement` (`x_nm`, `y_nm`, `rotation_udeg`, `side`), and the
  terminals declared by `RT_NO_CONNECT` as the sorted list `no_connect`, on the internal topology
  component of that part; neither field is written for a part without them, so other models keep
  their bytes. Neither adds a vertex or an edge. The undeclared-unconnected-terminal check and the
  declared-but-connected check run when the model is built over the lowered connectivity and
  refuse the design; nothing is reported for a design that states no `package`.

A design without internal topology has none of these rows, so its vertices and edges are those of
a design with no internal topology.

Producers write hub incidence with `EdgeSink::add_forwarding_edge`. Native lowering does this
for every switch, compute, and NVLink forwarding hub.

## Validation and fail-closed behavior

The builder rejects typed identity that is configured late or more than once, empty hierarchy
evidence, duplicate or dangling hierarchy IDs, invalid parent relations, cycles, non-canonical
orders, newline-bearing labels, missing vertex owners, owners whose kind lacks `owns_ports`, and a vertex whose
stable ID is not `VertexId::from_path` of its path. A second vertex with a taken ID is reported
with both paths, as a duplicate declaration when the paths are equal and as a stable-ID collision
when they differ. A repeated edge ID is rejected at `finish` as `GraphError::DuplicateEdgeId`,
which names both rows (`a <-> b position N`, `forwarding a <-> b` or `logical link <identity>`)
and says whether the same edge was declared twice or distinct edges share the ID. At vertex
finalization it rejects unknown, duplicate, wrong-type, empty, or incomplete reachability
membership.

`FabricGraph::open` validates the evidence again rather than trusting the producer. It checks:

- fixed-width file lengths and all core table cardinalities against metadata;
- unique stable IDs and runtime indices in the graph ID maps, exact row mappings, vertex kind indexes inside `identity/kinds.json`,
  and valid edge endpoints;
- hierarchy/label cardinality, unique hierarchy IDs, kind indexes inside `identity/kinds.json`, parent bounds, acyclicity, and
  complete zero-based traversal and per-parent sibling orders;
- owner bounds and `owns_ports` owner kinds, monotonic containment offsets, exact-once containment, and
  agreement between forward and reverse ownership tables;
- recognized scope kind, domain cardinality, monotonic offsets, member bounds and types,
  exact-once endpoint membership, and agreement with `vertex_domains.bin`;
- that the forward CSR lists every edge exactly once under each endpoint, or twice under its
  vertex for a self-loop;
- that reserved bytes are zero: hierarchy row bytes 13-15 and reachability header bytes 1-3.
- that every vertex ID is re-derived from its row in `vertices/paths.txt`; a mismatch fails as a
  vertex `PhysicalIdentityMismatch`. `vertex_by_path` also compares the stored path, so a 64-bit
  collision cannot resolve to another vertex.

An unsupported version or any missing, malformed, dangling, duplicate, cyclic, or contradictory
relation fails the open. No legacy upgrade is guessed from `vertices/paths.txt`.

## Construction and scale properties

Typed hierarchy and the `ReachabilityScopeContract` must be supplied before the first vertex.
Lowering assigns every `VertexAttrs` an explicit parent stable ID; it does not recover a parent
from the vertex's display path. The runtime scope contract names compute vertices by stable
`VertexId`, which the builder resolves to local indices while finalizing vertices.

Vertex owners are streamed directly to `vertex_parents.bin`. Reverse containment is built with
hierarchy-sized counts and cursors plus a writable mmap for the member table, avoiding an in-memory
copy of all containment members. Reachability members are streamed and the reverse domain table is
filled through a writable mmap. On read, fixed-width identity tables are mmap-backed; display
labels and the stable-ID lookup index remain in memory. Construction memory therefore scales with
hierarchy data, the supplied reachability contract/compute membership, and the graph builder's
resident vertex ID map, rather than requiring another in-memory copy of the per-vertex side tables.

## Consumer API

Consumers should use graph-owned typed queries and treat returned runtime indices as local to the
opened artifact:

- `FabricGraph::hierarchy_node(HierarchyNodeId)` finds a node by stable identity.
- `VertexRef::parent_device()` returns the explicit owning `HierarchyNodeRef`.
- `HierarchyNodeRef` exposes `id`, `kind`, `label`, `parent`, `ancestor_of_kind`,
  `sibling_order`, `traversal_order`, and `owned_vertices`.
- `FabricGraph::reachability_scope()` returns a borrowed `ReachabilityScopeView`.
- `ReachabilityScopeView` exposes `is_global`, `domain_count`, `domain`, and `domain_of`.

Checks should propagate missing-evidence or format errors. They must not fall back to parsing the
display label or path when one of these queries is unavailable.

Consumers that lower an expanded fabric into a temporary GraphIR must also carry the producer's
exact `ReachabilityScopeContract`. In particular, viewer `LazyGraph` construction is unavailable
when a materialized input has no retained scope; absence is never reinterpreted as
`Global`. Native Verilog builds derive the contract from the authored fabric and retain it for
consumers that need to lower the fabric again.

## Saved term model

The term build writes `model.sqlite` in `computwin.model.v1` format, with SQLite
application ID `0x43574D31`. The database holds the elaborated terms, cell hierarchy,
bound specifications, source digests, and derived graph tables. Its
`trust/model.sqlite.json` companion uses `computwin.model-integrity.v1` and binds
the database bytes by SHA-256. Keep the pair together to reopen the saved model
without its HDL or elaborator. GraphIR, when emitted, is a companion artifact
used by graph-dependent commands.

The SQL relation `tg_chain` exposes the unit and lane addresses, endpoint paths
and pins, and affine steps of each closed run. A writer can store the coordinate
strings and the affine shapes in dictionaries and project the same columns
through a SQLite view. Repeated origins of the same affine shape can share
one run of signed address steps. Each origin in that run projects one
complete logical row with its original lane axes. Verification checks
the dictionary references and hashes the projected rows in logical key
order. Files with a directly stored `tg_chain` table reopen through the
same SQL relation.

The SQL relation `tg_name` exposes the same logical name rows whether the file
holds them in a table or derives cable names by joining their coordinates to
`cell`. The derived form preserves link unit addresses and affine steps.
Cable origins can share mixed-radix coordinate ranges by term and path depth
when the exact integer encoding saves space. Pin names and other non-cable
entries are stored directly. Verification checks that each cable path resolves
and hashes the resulting name rows.

For a supported checked build, `trust/native-design.json` uses
`computwin.native-design-certificate.v1`. The term certificate binds
`computwin.model-id.v1` identity and the `computwin.term-graph-digest.v1` digest
of the stored graph rows. Source-free verification checks the seal and
rederives the supported checked slices from the saved facts. Source admission
is a separate check against a fresh elaboration.

## Expanded-model trust evidence

A build using the flat path writes `system-model.json` and its byte-integrity
companion `trust/system-model.json`. The expanded model uses
`computwin.system-model.v1` for binary cable position maps, stand-ins, omissions, rack
envelopes, unknown lengths); the reader accepts only it, and any other format is rejected with
`unsupported system model format: found <format>, accepted computwin.system-model.v1`. Component
references use the one encoding `computwin.component-references.v1`. A rack's sparse `envelope_mm`
(`width_mm`, `depth_mm`, `height_mm`) records the authored outer rack
dimensions, present only when all three are known hardware facts; it implies no
orientation. The embedded FabricDef format is `computwin.fabric-def.v1`, also written for
every design; any other token is rejected naming the format found and the format accepted
(RT-ARCH-799). The FabricDef carries, beside its connections and internal topology, the facts a
check over the built model reads (`power_network`: every part with a power terminal and every
power conductor, with each terminal's direction, modes, export and wiring, each part's `power` fact
and each conductor's `current_rating`; `end_faces`: the conductor ends whose connector spelling
differs from the face they meet). An installed transceiver records its exact
aggregate capacity as `capacity_bps` (a positive integer in bit/s), so 100 Mb/s
and 2.5 Gb/s modules persist exactly; the materialized view's transceivers carry
the same field, and its validated receipts bind it under
`computwin.materialized-view-policy-binding.v1`, and the development
projection artifact that embeds the view is
`computwin-development-materialized-v1`. These identifiers are checked together; regenerate a
model from its design rather than relabeling its contents.

The integrity companion uses `computwin.system-model-integrity.v1` and binds the
exact model bytes by SHA-256. Its evidence level is `diagnostic_only`: the seal
is a byte-integrity check, not proof that the authored source was admitted. The
source-binding anchor uses `computwin.binding-anchor.v1` and binds both captured
source evidence and complete component bindings. Its bindings digest hashes each
persisted binding section as canonical JSON (keys sorted by UTF-8 bytes, compact,
repeated keys and non-finite numbers rejected).
A model can be inspected without
its authoring sources, but source admission requires a separate re-elaboration
and comparison with that anchor.

Ordinary builds remain diagnostic-only. A supported design built with
`computwin build ... --require-checked` must pass a second source elaboration and
an independent native checker before publishing `trust/native-design.json`.
The file uses `computwin.native-design-certificate.v1` and the
`computwin.native-checked-slice.v1` contract. A certificate accepts only a
`computwin.binding-anchor.v1` anchor and a `computwin.fabric-def-digest.v1`
FabricDef identity; any other format is rejected. It binds the anchor, elaboration
identity, semantic FabricDef identity, and GraphIR artifact digest. The checker compares the certificate anchor with the persisted model, recomputes
the FabricDef and GraphIR identities, and verifies the declared checked and
diagnostic slices. Checked publication also compares the anchor with source
re-elaboration. The checked slices are anchor, auxiliary and tier identity,
FabricDef identity, lowering and reachability, and panel structure. Unsupported
authored slices fail closed; other listed facts remain diagnostic.

The GraphIR digest covers a canonical sorted manifest of relative artifact
paths, byte lengths, and per-file SHA-256 values. It excludes the `trust/` subtree
and `lower.receipt.json` to avoid self-reference. Reopening a saved native
certificate checks it against the persisted model and graph without requiring
the original source. That source-free check verifies the persisted evidence; it
does not repeat or claim source admission.

Production trust receipts use schema 1 and `computwin.trust-receipt.v1`.
Their typed FabricDef identity is `computwin.fabric-def-digest.v1:sha256:<hex>`:
the SHA-256 of the canonical JSON (keys sorted by UTF-8 bytes, compact,
`serde_json` string and number spelling, repeated keys and non-finite numbers
rejected) of the persisted FabricDef with `"$digest_domain":
"computwin.fabric-def-digest"` and `"schema_version": 1` added. Runtime caches
(`hierarchy_node_kinds`, the component lookup) are excluded. Known-answer
vectors live in `crates/fabric-trust/tests/fixtures/fabric-def-v1/`; a schema change edits the
format in place and updates those vectors in the same commit. Parsers accept only the
`computwin.fabric-def-digest.v1` schema, with the common message naming the schema found and the
schema accepted for any other. A bare digest cannot be parsed as a self-describing FabricDef identity.
