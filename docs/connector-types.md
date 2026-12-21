# Connector Type Catalog

This catalog separates a connector shell's physical position capacity from the canonical active
Tx/Rx profile used for transceiver lane and rate derivation. Physical positions and cable strands
are inventory facts; they are not active-lane evidence.

## Connector Types

| Type | Physical positions | Canonical active Tx/Rx pairs | Unused positions | Profile notes |
|------|-------------------:|-----------------------------:|------------------|---------------|
| **Simplex** | 1 | 0 | `[0]` | Physical-only shell; it does not imply an optical pair |
| **LC Duplex** | 2 | 1 | `[]` | Positions `(0,1)` form one active pair |
| **CS** | 2 | 1 | `[]` | Positions `(0,1)` form one active pair |
| **MDC** | 2 | 1 | `[]` | Positions `(0,1)` form one active pair |
| **SN** | 2 | 1 | `[]` | Duplex positions `(0,1)` form one active pair ([SENKO SN Series](https://www.senko.com/sn-series/)) |
| **MPO-8** | 8 | 4 | `[]` | Pairs `(0,4)`, `(1,5)`, `(2,6)`, and `(3,7)` |
| **MPO-12** | 12 | 4 | `[4,5,6,7]` | Pairs `(0,8)`, `(1,9)`, `(2,10)`, and `(3,11)` |
| **MPO-16** | 16 | 8 | `[]` | Eight ordered pairs across the two eight-position halves |
| **MMC-16** | 16 | 8 | `[]` | Eight ordered pairs across the two eight-position halves |
| **MPO-24** | 24 | 12 | `[]` | Twelve ordered pairs across the two 12-position halves |
| **MPO-32** | 32 | 16 | `[]` | Sixteen ordered pairs across the two 16-position halves |
| **Osfp** | 16 | 8 | `[]` | Electrical cage; lane `i` is positions `(i, 8+i)` (OSFP Module Specification 5.22, 2025-08-09) |
| **Qsfp** | 8 | 4 | `[]` | Electrical cage (SFF-8679 1.9, 2025-04-21) |
| **QsfpDd** | 16 | 8 | `[]` | Electrical cage (QSFP-DD/QSFP-DD800/QSFP-DD1600 Hardware Specification 7.1, 2024-06-25) |
| **Sfp** | 2 | 1 | `[]` | Electrical cage (SFF-8419 2.0a, 2026-07-10) |
| **Custom(N)** | N | None | Not classified | Physical capacity only until a distinct active profile is defined |

The built-in catalog holds the optical shells and the four sourced electrical
cage profiles from `crates/fabric-model/src/electrical_contacts.rs`, where each
entry carries its citation; the electrical position convention (transmit
contacts first, then receive) is CompuTwin's. OSFP-XD is a citation gap and is
not in the catalog. Electrical profiles serve copper cables, harnesses and
bare cages; an installed transceiver's faces and fiber cables never use them.

A design extends this catalog with its own entries (a header, a power inlet, a USB plug and its
receptacle) in a `connectors` array of a specification file; see
[Design connector catalog](contracts/verilog-design-conventions.md#design-connector-catalog). An
authored entry's positions that are not part of an `active_pairs` signaling pair are classified as
unused, so a power or ground contact is not an active lane. An entry may not redefine a built-in
name differently.

These are CompuTwin's canonical profiles, not claims about every product that uses the same physical
shell. The connector catalog intentionally contains no maximum-speed oracle. For an installed
transceiver in the checked source/resolved-contract slice, CompuTwin derives the authoritative exact
rate as aggregate capacity in bit/s divided by the sum of the committed canonical active pairs
across all ordered faces, an exact reduced rational (`ExactBpsRate`, RT-ARCH-766), so 2.5 Gb/s over
one pair or 400 Gb/s over twelve pairs stays exact. Installed transceivers persist that aggregate as
exact `capacity_bps` in `computwin.fabric-def.v1` and the materialized view (RT-ARCH-766). A raw FabricDef/materialized connector spelling has no such authority, and
GraphIR cannot yet reproduce this query until RT-ARCH-089 persists the profile commitment.

## Specification JSON Usage

Connector types are specified in `computwin.specifications.v1` JSON files on
terminal and cable entries. Authored `connector` spellings resolve strictly to
built-in or authored `connectors` catalog keys during lowering (exact spelling
and case matter—for example `"Simplex"`, `"LcDuplex"`, `"Cs"`, `"Mdc"`, `"Sn"`,
`"Mpo8"`, `"Mpo12"`, `"Mpo16"`, `"Mmc16"`, `"Mpo24"`, `"Mpo32"` for built-in
optical shells, and `"Osfp"`, `"Qsfp"`, `"QsfpDd"`, `"Sfp"` for built-in
electrical cages):

```json
{
  "terminals": [
    { "id": "uplink0", "modes": ["eth400"], "connector": "Mpo12" },
    { "id": "uplink1", "modes": ["eth400"], "connector": "Mpo12" },
    { "id": "uplink2", "modes": ["eth800"], "connector": "Mmc16" },
    { "id": "port0",   "modes": ["eth100"], "connector": "LcDuplex" },
    { "id": "port1",   "modes": ["eth100"], "connector": "Sn" }
  ]
}
```

Custom connectors (such as headers, USB-C plugs/receptacles, or power inlets)
are added in a top-level `connectors` array in a `computwin.specifications.v1`
file; see `examples/designs/site-to-die/connectors.json` and
[Design connector catalog](contracts/verilog-design-conventions.md#design-connector-catalog).

## Illustrative Transceiver ↔ Connector Mapping

These rows illustrate how aggregate capacity combines with the CompuTwin profile. They are not
vendor compatibility or orderable-SKU claims; serious designs must supply product-specific
evidence.

| Transceiver example | Aggregate capacity | Connector profile(s) | Active pairs |
|---------------------|-------------------:|----------------------|-------------:|
| SFP+ | 10G | LC Duplex | 1 |
| SFP28 | 25G | LC Duplex | 1 |
| QSFP+ | 40G | MPO-12 | 4 |
| QSFP28 | 100G | MPO-12 | 4 |
| QSFP-DD | 400G | MPO-12 | 4 |
| OSFP | 400G | MPO-12 or MPO-16 | 4 or 8 |
| OSFP-XD | 800G | MPO-16 or MMC-16 | 8 |
| OSFP-XD | 1.6T | MPO-32 or 2×MMC-16 | 16 |

## Canonical Active-Pair Breakouts

### MPO-12 active profile → 4× LC Duplex

```
MPO-12 (positions 0-11)
  ├─ Positions 0,8  → LC Duplex #1
  ├─ Positions 1,9  → LC Duplex #2
  ├─ Positions 2,10 → LC Duplex #3
  ├─ Positions 3,11 → LC Duplex #4
  └─ Positions 4-7  → unused/reserved
```

### MPO-8 active profile → 4× LC Duplex

```
MPO-8 (positions 0-7)
  ├─ Positions 0,4 → LC Duplex #1
  ├─ Positions 1,5 → LC Duplex #2
  ├─ Positions 2,6 → LC Duplex #3
  └─ Positions 3,7 → LC Duplex #4
```

## Passive Position Breakouts

A passive position mapping may route all 12 physical MPO-12 positions to six duplex connectors.
That is not evidence that an installed transceiver has six active pairs. If a transceiver uses an
alternate active population, it needs a distinct profile identity that survives every persisted
layer.

CompuTwin represents fanout routing in two distinct ways. A typed panel/cassette crossing joins
separate two-ended cable segments. A typed multi-ended cable assembly (RT-ARCH-105,
`FabricDef.cable_assemblies`) is one BOM item, route and failure domain with explicit terminals
and an exact, capacity-conserving strand map; native Verilog cable specifications with
`breakouts` and an authored `cable.assembly.strands` map lower to it. An assembly owns no mate
key, and its logical legs come only from catalogued active pairs that the strand map carries
position for position, never from strand count. The examples below describe shell geometry
only.

The following examples describe passive shell capacity only:

### MPO-24 shell → 2× MPO-12 shells

```
MPO-24 (positions 0-23)
  ├─ Positions 0-11  → MPO-12 #1
  └─ Positions 12-23 → MPO-12 #2
```

### MPO-32 shell → 2× MPO-16 shells

```
MPO-32 (positions 0-31)
  ├─ Positions 0-15  → MPO-16 #1
  └─ Positions 16-31 → MPO-16 #2
```

## Example: Panel Specification in `computwin.specifications.v1`

```json
{
  "format": "computwin.specifications.v1",
  "components": [
    {
      "id": "example.panel.mpo12-2pos.v1",
      "revision": "1",
      "kind": "panel",
      "source": {
        "title": "Configured illustrative 2-position MPO-12 patch panel; not a vendor fact",
        "reference": "docs/connector-types.md",
        "revision": "1"
      },
      "interfaces": {
        "front": {
          "direction": "inout",
          "granularity": "link",
          "binding": { "kind": "fixed", "terminals": ["f0", "f1"] },
          "required": false
        },
        "back": {
          "direction": "inout",
          "granularity": "link",
          "binding": { "kind": "fixed", "terminals": ["b0", "b1"] },
          "required": false
        }
      },
      "terminals": [
        { "id": "f0", "modes": ["eth400"], "logical_index": 0, "connector": "Mpo12" },
        { "id": "f1", "modes": ["eth400"], "logical_index": 1, "connector": "Mpo12" },
        { "id": "b0", "modes": ["eth400"], "logical_index": 2, "connector": "Mpo12" },
        { "id": "b1", "modes": ["eth400"], "logical_index": 3, "connector": "Mpo12" }
      ],
      "modes": [
        { "id": "eth400", "protocol": "ethernet", "rate_bps": { "literal": 400000000000 }, "lanes": { "literal": 4 } }
      ],
      "panel": {
        "front": ["f0", "f1"],
        "back": ["b0", "b1"],
        "wiring": "straight_through",
        "strand_continuity": "identity"
      }
    }
  ]
}
```

This snippet declares a `computwin.specifications.v1` panel component with
explicit front and back `Mpo12` terminals and straight-through strand continuity.
A runnable topology must also instantiate the panel from a Verilog design
(`design.v` + `design.json`) and connect its interfaces; connector names alone do
not create cables.

## Internal Connectivity

The model has two cable media, `fiber` and `copper`. The medium is the
physical substance only; it never carries a protocol role.

| Medium | Connector facts |
|--------|-----------------|
| `fiber` | Optical connectors such as MPO, LC and MMC |
| `copper` | The electrical cage profiles of the built-in catalog (`Osfp`, `Qsfp`, `QsfpDd`, `Sfp`), cited in `crates/fabric-model/src/electrical_contacts.rs` |

The NVLink role comes from declared NVLink terminals: a compute's
`nvlink_ports` and every port of an NVSwitch or GPU auxiliary switch
(`FabricDef::nvlink_port_paths`). A link has the NVLink role when both of its
ends are declared terminals, whatever its medium. The default external
reconcile scope skips exactly those links, so copper network cables are
reconciled like fiber ones. The R1/R2 cable-length checks apply to every
medium.

Physical NVLink refinement reads the cable, not constants: both ends must
be typed NVLink terminals (GPU-to-NVSwitch links and GPU-to-GPU bridges are
both accepted), the connection's position count must equal the capacity of
the mated connectors, and the connectors' medium must equal the
connection's (or materialized cable's) medium. Compute detail lists a
bridge under each joined GPU with `peer_kind: "gpu"`.
