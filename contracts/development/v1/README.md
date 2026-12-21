# Development contract v1 — machine-tool payloads

This bundle defines the eight machine-tool request and response shapes, their
cross-field semantics, and the independent fixture corpus. Development payloads
use `contract_version: 1`; any other value is rejected at the contract boundary.
A schema change edits this bundle in place, so there is exactly one accepted
version. The CLI session envelope has its own version.

Schema IDs under `https://computwin.invalid/contracts/development/v1/` are
reserved logical identifiers. Validators resolve them from the local registry;
they do not fetch these URLs. The memdev and observation schemas reference this
bundle's common values through the same registry.

## Shape notes

- `CableMedium` is `fiber | copper`, the fabric-design specification media.
  `copper` covers any copper-conductor cable or assembly and implies no protocol
  or role; NVLink is identified by the `nvlink_ports` bank or a
  `logical_internal_link` mode (RT-ARCH-753).
- Protocols and connector types are open identifiers, never enums of this contract. An
  inspected `fabric_port` or `internal_port` states its terminal's `connector` (the connector
  spelling, such as `Jst3`, `IecC13` or `LcDuplex`) and its `modes` (`TerminalModesProperty`:
  each mode's `name` and `protocol` as its specification states them, such as `uart`, `i2c`,
  `spi`, `i2s`, `sd`, `jtag`, `usb`, `power`, `pcie`, `ethernet`); an inspected `cable` states
  `connector_a` and `connector_b`, the connector of each end (RT-ARCH-974). Each is `unknown`
  where nothing is stated. `internal_link.medium` carries the link's protocol (or
  `interface_export`) as an `Identifier`, a separate word from the `CableMedium` of a physical
  conductor. The only vocabulary guard for a protocol or a port bank is the inventory test
  `crates/fabric-dev-context/tests/vocabulary_served.rs`;
  `scripts/check_native_vocabularies.py` guards the enums (RT-ARCH-740, RT-ARCH-744).
- A cable, cord or fabric link can end on a terminal of any part, not only on a device
  port: `FabricEndRef` is a `fabric_port` or the `internal_port` that names the terminal.
  It is the end of a `fabric_binding`, a `fabric_link`, a `physical_cable` connector and a
  `cable_assembly` terminal. A terminal has the locale of the nearest rack above its owner,
  else of its owner, as a device port does (RT-ARCH-803).
- An entity detail carries its evidence once. `EntityDetail.evidence` is a list of
  `Evidence` entries; entry 0 is the record's own evidence (the same source reference
  its summary carries). A property and `producer_origin` name an entry by
  `evidence_index` instead of embedding the evidence, so an artifact URI appears once
  per entry, not once per property. Out-of-range indexes are a semantic error.
- `ErrorResult` includes `INTERNAL`: CompuTwin produced output that violates this
  contract. It is a CompuTwin defect, not an input problem, and is not
  retryable. The CLI target-error and session envelopes carry these error codes
  under their own envelope versions.
- A `SourceReference` names either a file (`uri`) or, with
  `"evidence": "materialized"` and no `uri`, the snapshot's materialized
  evidence by its `sha256` alone. One-shot CLI reads and exported records use
  that form, because the session copy they were read from is deleted when the
  command or session ends; an export's receipt names the published copy with
  the same digest.
- Target documents are part of the bundle: `target-description.schema.json`
  (`computwin.target-description.v1`, `target describe`),
  `target-brief.schema.json` (`computwin.target-programming-brief.v1`,
  `target brief`), `target-export-receipt.schema.json`
  (`computwin.target-export-jsonl.v1`) and
  `target-evidence-receipt.schema.json` (`computwin.target-evidence.v1`).
  Each carries `version: 1`. They are closed: an unlisted field is rejected, and
  a new field is a schema edit in place. The CLI and
  sessions check each document against its schema before returning or
  publishing it; a mismatch is an `INTERNAL` error. They carry no cross-field
  rules beyond the schemas. The export receipt's own `sha256` is bare hex (as
  `sha256sum` prints it); evidence digests carry the `sha256:` prefix.

The schemas use JSON Schema Draft 2020-12. [semantics.md](semantics.md) describes
the additional request, response, and identity checks. A validated payload alone
does not prove model authority, hardware execution, or deployment readiness.

Run the independent bundle checker and generator drift checks from the root:

```sh
python3 scripts/check_development_contracts.py
python3 scripts/generate_development_types.py --check
node scripts/generate_contract_types.mjs --check
```

After reviewing an intentional schema or fixture change, run the bundle checker
with `--update-manifest`, then regenerate the Rust and TypeScript bindings. The manifest fingerprints the exact bundle bytes; it is not a
signature. Run the native and client integration tests separately.
