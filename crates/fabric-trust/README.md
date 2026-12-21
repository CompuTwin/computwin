# fabric-trust

Trust witnesses for the native pipeline. An untrusted stage produces a value
wrapped in `fabric_model::Unverified<T>`; a validator in this crate checks one
obligation against it; only a successful validator mints a `Validated<S>`.
The crate decides whether a `FabricDef`, its lowered `FabricGraph` and its
`MaterializedView` are what their predecessor says they are. It does not
decide whether a design is a good idea.

See the [repository layout](../../AGENTS.md#layout) for owners.

## Witnesses and receipts

`Validated<S>` holds the trusted value and a `ValidationReceipt`. Its fields
are private and it does not implement `Deserialize`, so code outside the crate
can neither construct nor decode one; the `compile_fail` doctests in
`src/lib.rs` keep that true.

A receipt is an ordered chain of `CertLink`s. Each link names its obligation,
the validator text, and the input and output `TrustHash`; a link's input hash
must equal the previous link's output hash (`TrustError::ChainBroken`). The
receipt also records `schema_version`, `semantics_version` and the tool
version. `RECEIPT_SCHEMA_VERSION` is 1, which binds every FabricDef
link to the self-describing `computwin.fabric-def-digest.v1` identity
(RT-ARCH-775); there is one receipt schema.

The obligations minted today are:

| Obligation | Entry point | Checks |
| --- | --- | --- |
| `root.fabricdef` | `validate_fabricdef_root` | The intrinsic FabricDef obligations below |
| `lower.fabricdef_to_fabricgraph` | `validate_lower_graph` | The GraphIR lower contract |
| `materialize.fabricdef_to_materialized_view` | `validate_materialized_view`, `validate_materialized_view_with_policy` | The materialized-view refinement |

`FabricDef` crosses the minting validators only through the sealed
`StableFabricDefCarrier` trait (an owned `FabricDef` or `&FabricDef`), so a
wrapper cannot substitute a computed view.

## FabricDef root sources

`validate_fabricdef_root` takes a `FabricDefRootSource`, the class of the
stage that produced the value. The class token is recorded in the receipt's
validator text (`source=<token>`). Every authoritative class discharges the
same intrinsic obligation set, because none carries a predecessor witness that
would discharge one on its behalf:

`validation-scope`, `binary-cable-position-maps`, `nvlink-ownership`,
`source-origins`, `unique-identities`, `explicit-port-banks`,
`connection-endpoints`, `mated-connector-pairs`, `device-geometry`,
`physical-row-topology-scope` and `cable-lengths`.

The non-authoritative `DiagnosticSubject` class discharges only the
lowering-representability subset (scope, binary maps, NVLink ownership,
source origins, port banks and endpoints); its other defects are the findings
the diagnostic oracles report. `tests/root_semantic_obligations.rs` checks
that no production source names it.

## FabricDef to MaterializedView refinement

`src/materialized.rs` builds a `MaterializedContract` independently from the
`FabricDef` (`fabric_materialized_contract`) and from the view
(`materialized_view_contract`) and compares the two. The contract
covers racks, standalone and implicit logical bundles with their exact
membership and weights, ports, positions, parts, connectors, panels, cables and
strands, transceivers, the facility families, and the BOM and catalog rows.
Each difference is a typed `MaterializedUnmet`; `validate_materialized`
reports them and mints nothing, and only the `validate_materialized_view*`
entry points, which need a `Validated` FabricDef root, mint a witness.

The minting entry points accept only policies that emit connectors, cables,
strands and the BOM; the receipt's output hash covers both the view digest and
every `MaterializeDefaults` field, so two policies stay distinct even when
their views are byte-identical. Forgery tests delete, add, duplicate or mutate
one fact at a time and require rejection through both the diagnostic
validator and witness minting:

- `tests/materialized_rack_bundle_refinement.rs`: racks and bundles.
- `tests/materialized_transceiver_facility_refinement.rs`: transceivers and the
  facility, pathway, power-domain and route-policy families.
- `tests/materialized_bom_catalog_refinement.rs`: BOM, cable media and weight
  catalog, overrides, assemblies and device geometry.
- `tests/materialized_panel_projection.rs`: panel projection through the
  in-memory and base-only materializers and after reopen.
- `tests/fabric_def_production.rs`: production evidence mints the current
  FabricDef identity under a receipt of the one schema.

## GraphIR lower contract

`src/lower.rs` compares the `FabricDef` and the lowered `FabricGraph` through a
`LowerContract`: the multiset of non-crossbar endpoint pairs and the exact
representable lower facts each must preserve (`graph_lower_contract`,
`validate_lower`). Parallel same-endpoint rows with
distinct cable identities still fail closed as ambiguous source connections;
that and the rest of the complete lower contract are
RT-ARCH-058.

## Native design certificate

`src/native_certificate.rs` is the RT-ARCH-379 checked certificate for native
Verilog designs (`computwin.native-design-certificate.v1`). It binds an
anchored source elaboration, the lowered `FabricDef` and the exact GraphIR
artifact, and its checker re-derives every claim from persisted evidence.
Source admission (the second elaboration) lives in `fabric-engine` and is
passed in as an `AnchorAdmission`.
