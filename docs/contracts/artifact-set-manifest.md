# Construction artifact set manifest

Owner: `crates/fabric-artifacts` (`artifact_set.rs`, `bom.rs`). Tickets: RT-ARCH-037,
RT-ARCH-038, RT-ARCH-040, RT-ARCH-043, RT-ARCH-046, RT-ARCH-757.

Every artifact command (`artifacts`, `render-artifacts`, `costed-bom`) writes one
artifact set: the requested files plus `computwin-artifact-set.v1.json` at the root
of the output directory. `computwin verify-artifacts <dir> [--price-list <file>]
[--workspace <ws>]` checks a set before operational use. These are diagnostic review artifacts; a
verified set proves byte integrity and input binding, not field-work authority.

## Manifest format `computwin.artifact-set-manifest.v1`

```json
{
  "manifest_format": "computwin.artifact-set-manifest.v1",
  "producer": {"name": "fabric-artifacts", "version": "0.1.0"},
  "path_encoding": "computwin.artifact-relative-path.v1",
  "inputs": {"materialized_view": {"kind": "...", "digest": "sha256:..."}, "...": {}},
  "entries": [
    {"relative_path": "cable_schedule.csv",
     "schema_kind": "computwin.cable-schedule.projection.v1",
     "media_type": "text/csv", "exact_import": false,
     "size_bytes": 412, "digest": "sha256:...",
     "inputs": ["materialized_view", "artifact_options"]}
  ]
}
```

- `producer.version` is the version `computwin --version` prints: the release
  version in a release build (`COMPUTWIN_RELEASE_VERSION`), otherwise the
  crate version (`0.1.0` above).
- Every emitted file appears exactly once; entries are strictly ordered by
  `relative_path`. `digest`/`size_bytes` are computed from the final bytes that
  are written, never from a reserialized model.
- Unknown fields, formats, path encodings, input names and schema kinds are
  rejected. A schema kind is a closed registry entry that fixes its media type,
  `exact_import` value and path.
- Inputs: `materialized_view` (kind `computwin.validated-materialized-view-receipt.v1`,
  the canonical digest of the upstream validation receipt: semantics/schema/tool
  versions and every certificate link),
  `artifact_options` (kind `computwin.artifact-options.v1`, value plus digest),
  `reconcile_plan`
  (`computwin.reconcile-plan-document.v1`: digest of the exact canonical
  `computwin.reconcile-plan` v1 document, carrying the plan receipt and
  approval) and `drift_classification` (kind
  `computwin.drift-lifecycle-classification.canonical-json.v1`, the canonical
  JSON digest of `{change_id, classification}`: the HEAD-desired change id and
  the plan drift classified against its expected delta), when work orders are
  rendered,
  `pricing_catalog` (kind `computwin.price-catalog-bytes.v1`, digest of the exact
  price-list bytes),
  `currency_semantics` (kind `computwin.currency-semantics.v1`, currency registry,
  rounding policy and money text format),
  and `caller_metadata` (kind `computwin.caller-rendered-file.v1`, caller-rendered
  files such as `authority.json`). Each
  entry lists the inputs that affected its bytes; an input carrying a `value`
  must match its digest.

The set manifest does not contain the upstream materialized-view receipt, and
the verifier cannot reconstruct or independently validate it from the digest
alone. The verifier checks integrity first (manifest, paths, completeness,
exact bytes); a failure there is an integrity error. Only then does it compare
the bound inputs with the current inputs the caller supplies
(`ArtifactSetExpectations`), and it reports every input that differs together
as a typed `StaleArtifactSet` (RT-ARCH-767): the files are intact, but the set
was rendered from other inputs. `materialized_view` and `pricing_catalog` are
compared when supplied. For a set whose `artifact_options` requested work
orders, `reconcile_plan` and `drift_classification` must equal the supplied
`WorkOrderInputs` exactly, absence included: a set that bound a plan is stale
when there is no current plan, and a set rendered before a plan was approved is
stale once one exists.

| Path | Schema kind |
| --- | --- |
| `cable_schedule.csv` | `computwin.cable-schedule.projection.v1` |
| `cable_assembly_schedule.csv` | `computwin.cable-assembly-schedule.v1` |
| `bom.csv` | `computwin.bom.v1` |
| `validated_materialized_bom.csv` | `computwin.validated-materialized-bom.v1` |
| `validated_materialized_bom.receipt.json` | `computwin.artifact-receipt.v1` |
| `cable_labels.csv` | `computwin.cable-labels.v1` |
| `panels/panel-id-v1-sha256-<hex>.csv` | `computwin.panel-face-sheet.v1` (with `subject_id`) |
| `panels/manifest.v1.json` | `computwin.panel-face-sheet-manifest.v1` |
| `work_orders.csv` | `computwin.work-orders.v1` |
| `costed_bom.csv` | `computwin.costed-bom.v1` |
| `authority.json` | `computwin.egress-authority-metadata.v1` |

A directory written with another schema kind cannot be verified, and a new
set cannot replace it: the commit refuses to remove a manifest it cannot parse
("existing artifact set manifest is invalid; refusing to replace the set").
Remove the old directory, or write to a new `-o`, before regenerating.

## BOM contract (RT-ARCH-757)

`bom.csv` (`computwin.bom.v1`) and the costed and validated BOMs come from one
enumeration of purchasable components (`bom.rs`): devices, racks, rack
equipment, patch-panel chassis, panel modules and accessories, binary cables,
cable assemblies and transceivers.

Columns: `category,description,specification,part_status,manufacturer,
part_number,model,vendor,sku,uom,role,connector_a,connector_b,medium,strands,
length_m,form_factor,capacity_gbps,height_u,quantity`.

- `description`: plain words for a buyer (RT-ARCH-771). The bound part's
  `description` when it has one; then, for a device, its specification's
  source title (the display name, which tells a host from a XIAO board);
  otherwise built from the printed cells:
  `<role> switch`, `compute node`, `<height>U equipment rack`,
  `<role> rack equipment`, `patch panel chassis`,
  `<strands>-strand <medium> cable <length> m`, `<form factor> transceiver`
  and so on. Built descriptions contain no comma; authored text may, and the
  cell is then quoted. It depends only on the grouping key and on part
  metadata and the specification title, which must agree within a row, so it
  never splits or merges rows.

- `category`: `switch`, `gpu`, `nvswitch` or `compute` for devices, from the
  device's node kind (any other kind is rejected); `rack`, `rack_equipment`,
  `patch_panel_chassis`, `patch_panel_module`, `patch_panel_accessory`,
  `cable`, `cable_assembly` or `transceiver`. `view.bom` and the trust
  contract still categorize bound switch-class devices by tier
  (`gpu`/`nvswitch` tiers, otherwise `switch`), so a bound NVSwitch whose tier
  is `nvlink` is `switch` there and `nvswitch` here. Rows are compared with
  `view.bom` on component and part only; aligning the engine is a follow-up.
- `specification`: the device's hardware specification id, the rack type, the
  panel type or the transceiver catalog reference. It is empty for cables,
  assemblies and rack equipment, whose specification the validated view does
  not carry.
- `part_status`: `bound` when the component carries a part, otherwise
  `unbound` (all part columns empty).
- `role`: the device tier for `switch`, `gpu` and `nvswitch` rows; `power` or
  `cooling` for rack equipment.
- `connector_a`, `connector_b`: connector profiles, `<count>x<type>` runs
  joined by `+` (`1xMpo8+4xLcDuplex`). Cables print `1x<type>` for each end;
  panels print the front and back profiles in position order; assemblies print
  the common terminal and then the other terminals (`none` for a terminal
  without a connector); transceivers print their faces in `connector_a`.
- `medium`, `strands`, `length_m` (exact metres) for cables and assemblies;
  `form_factor` and `capacity_gbps` for transceivers; `height_u` for rack
  equipment. `capacity_gbps` is the transceiver's exact `capacity_bps` written
  as decimal Gbit/s without rounding (`400`, `2.5`, `0.1`; RT-ARCH-766).
- `quantity`: the summed part `qty` of bound components, one per unbound
  component.

Grouping: rows are keyed on exactly the printed cells other than `quantity`.
Part `qty` is summed and never keyed. Part tags, unit price and currency are
not printed, and the part description is printed only through `description`;
all four must agree within a row, otherwise generation
fails and names both components. Members of a purchased membership assembly
(RT-ARCH-105 schema 2) are billed with the assembly and never again as cables;
a member id that names no view cable fails generation. Generation also fails
unless the bound components (transceivers excepted, which the engine never
lists) are exactly the `view.bom` rows, compared on component and exact part.

## Validated BOM contract (RT-ARCH-757)

`validated_materialized_bom.csv` (`computwin.validated-materialized-bom.v1`)
has the `bom.csv` columns with `component` inserted after `category`, and one
row per purchasable component and printed identity (a panel's chassis, modules
and accessories are separate rows). Every purchasable component appears,
bound or not: `part_status` is `bound` or `unbound`. RT-ARCH-739 will add the
stand-in and omitted statuses. The bound rows other than transceivers are
exactly the engine BOM rows. The receipt `computwin.artifact-receipt.v1`
binds these bytes, so the per-status rows are covered by the receipt; the
receipt itself carries no counts. `artifacts` and `render-artifacts` warn on
stderr: `WARNING: N of M component lines in validated_materialized_bom.csv
have no bound part (part_status=unbound)`. N and M count rows of that file
(component lines), not distinct components.

## Costed BOM contract (RT-ARCH-757)

`costed_bom.csv` (`computwin.costed-bom.v1`) starts with exactly the `bom.csv`
columns and rows, in the same order, followed by
`price_status,price_key,price_part_number,unit_price,line_total,currency`.
Pricing resolves only the line's bound part; category, connector, length and
tags never select a price.

- Item rows have `price_status` `priced` (exact unit price, line total and
  currency) or `unpriced` (empty `unit_price`, `line_total` and `currency`).
- Summary rows leave the item columns empty except `quantity`. When every line
  is priced there is one `grand_total` row per currency. Otherwise there is
  one `priced_subtotal` row per currency and then one `unpriced_lines` row
  whose `quantity` is the number of unpriced lines, and no `grand_total` row.
- `costed-bom` prints `Priced subtotal: <amount> <currency> (N of M lines
  unpriced)` instead of `Grand total` when any line is unpriced, and every
  command that writes a costed BOM warns on stderr.

## Cable labels contract (RT-ARCH-757)

`cable_labels.csv` (`computwin.cable-labels.v1`) has the columns
`label,kind,id,end,device,port,rack,u` and one row per thing a technician
sticks a label on:

- `kind` `cable`: two rows per cable, `end` `a` and `b`, naming the device (or
  panel) and port that end plugs into. Labels end in `-A` and `-B`.
- `kind` `cable_assembly`: one row per assembly terminal in authored order,
  `end` = the terminal id. A mated terminal names its device and port; other
  terminations leave them empty. Labels end in `-1`, `-2`, ... in terminal
  order.

The code before the suffix is the same for every row of one cable or
assembly. It is the Crockford base32 text (`0-9A-Z` without `I L O U`) of
SHA-256 over `computwin.cable-labels.v1`, a zero byte, the kind, a zero byte,
the identity length as a big-endian u64, and the identity. A code is the first
10 characters; only codes that would collide with another code in the same set
get one more character until they are unique, so adding cables practically
never changes a printed label (about 0.0004 expected collisions at a million
cables). A label longer than 16 characters fails the export.

`rack` and `u` come from the view's rack placement of the device or panel. A
device or panel with a rack but no rack-U placement gets its rack and an empty
`u`; nothing is guessed. Rows sort by kind, id and end order.

## Panel face sheet contract (RT-ARCH-757)

Each `panels/panel-id-v1-sha256-<hex>.csv` (`computwin.panel-face-sheet.v1`)
has the columns
`panel,rack,u,zero_based_position,front_terminal,front_faceplate,front_device,front_port,back_terminal,back_faceplate,back_device,back_port`
and one row per position, front or back, whichever face has more. Every row
names the exact panel id, so a printed sheet identifies its panel without the
hashed filename or `panels/manifest.v1.json`. `rack` and `u` follow the cable
labels rule (an empty U when the view has no rack-U placement).

Positions are the model's zero-based indices, and the column says so.
`front_faceplate` and `back_faceplate` are the vendor faceplate label of that
terminal where the panel's specification authors `faceplate_numbering`
(RT-ARCH-813) and are empty everywhere else: a label is never derived from the
position or the terminal name. `front_terminal` and `back_terminal` are the
panel's authored port identities at that position for an ordered panel and are
empty for a legacy-indexed panel. The device and port columns name what is
cabled to each face.

## Work orders (RT-ARCH-767)

`work_orders.csv` (`computwin.work-orders.v1`) has the columns
`order_id,action,priority,reason,change_id,description,source,destination,cable_id,assembly,source_label,destination_label,length_m`
and one row per diff of the approved plan, in plan order (`WO-0001`, ...):

| Diff | Action | Priority |
| --- | --- | --- |
| Missing | `INSTALL` | high |
| Unexpected that the HEAD-desired change removes | `REMOVE` | high |
| Other Unexpected | `INVESTIGATE` | medium |
| Conflict | `CORRECT` | high |
| Stale | `VERIFY` | low |

`reason` is `stale_evidence` for a Stale diff; otherwise `planned_change`
when the HEAD-desired change explains the diff (a Missing link it adds, an
Unexpected link it removes, a Conflict on a link it changes), with that
change's id in `change_id`; `unexpected_drift` when a change was classified but
does not explain the diff; and `unclassified` when no change classification was
supplied. `change_id` is empty on every row that is not `planned_change`.
`unexpected_drift` also covers rollout left over from changes before
HEAD-desired. The classification labels rows and never removes one. The file
is written only when the plan has a diff. `render-artifacts --dry-run` prints
the same rows grouped by action and reason.

The last five columns name the cable a row acts on. When a designed cable or
assembly leg joins the row's `source` and `destination` ports, `cable_id` is
its `cable_schedule.csv` id (an assembly leg's is
`<assembly>#<terminal>.<pair>-<terminal>.<pair>`), `assembly` names a leg's
parent assembly (the description then leads with "Cable assembly <id> leg
<leg>:", since the crew installs the whole assembly), `source_label` and
`destination_label` are the printed `cable_labels.csv` labels at those two
ends, and `length_m` is the designed length, empty when the design carries
none. Otherwise an Unexpected row carries the observed cable id from the
evidence and the other four are empty. Because rows read the design, a set's
`work_orders.csv` entry also binds `materialized_view`. A standalone
`generate_work_orders` call has no view and leaves the five columns empty.

## Workspace-bound verification (RT-ARCH-767)

Without `--workspace`, `verify-artifacts` checks integrity and, with
`--price-list`, the pricing binding, and says that the input bindings were not
compared with a workspace. `verify-artifacts --workspace <ws>` also computes
what a set rendered now from `<ws>` would bind and compares it:
- `materialized_view` always (the current design);
- for sets that requested work orders, `reconcile_plan` and
  `drift_classification` exactly, absence included: the current approved plan
  and HEAD-desired change classification, or none.

Only a latest plan that is unapproved or stale against the current inputs (a
`PlanBindingError`) counts as "no current approved plan"; the command prints a
note and compares against no plan. A corrupt plan document, a corrupt or
unreadable observed snapshot, or any other workspace read failure is an error
("Failed to read the current inputs of workspace ..."), as it is for
`render-artifacts`. A stale set fails with "Artifact set <dir> is stale for
workspace <ws>; render it again" and lists each stale input; tampered or
incomplete files fail with "Artifact set <dir> failed integrity verification".
On success the command prints "Bound inputs match the current state of
workspace <ws>".

## Work-order authority (RT-ARCH-035)

`generate_work_orders`, `generate_work_orders_with_drift_classification`,
`work_orders`, `generate_artifacts`, `generate_artifacts_with_drift_classification` and
`ArtifactSetRequest` accept only a
`fabric_reconcile::receipt::ValidatedReconcilePlan`: a plan minted with a
receipt, explicitly approved, and rechecked against the current desired state,
observed snapshot and policy. A bare `ReconcilePlan` or a pending document
cannot reach work-order output; this is a compile-time property of the API.

## Paths (RT-ARCH-040)

Relative paths use at most two `/`-separated components of
`[a-z0-9._-]`, never empty, dot-leading, absolute or backslash forms. Opaque
identities never become path text: panel sheets use the versioned
domain-separated digest `panel-id-v1-sha256-<hex>.csv`, and the entry's
`subject_id` records the exact identity. The verifier re-encodes `subject_id`
and rejects a mismatch, so the mapping is checked from the manifest rather than
inferred from a filename.

## Commit and replacement

1. Every file is rendered to final bytes and every target path is preflighted
   before anything is written. A pricing or validation failure writes nothing.
2. A prior set manifest must parse strictly; it is then removed, before any byte
   is replaced, so an interrupted commit leaves no trusted set.
3. Files are published by staged write and rename; the panel directory is
   replaced as a unit by the panel writer.
4. Files owned by the prior manifest but absent from the new set are removed
   only when their bytes still match the prior manifest. An edited owned file
   stops generation before anything is written.
5. The new manifest is written last.

One output directory holds one set. Running `costed-bom` into a directory that
holds an `artifacts` set replaces that set. Use `artifacts --all --parts <file>`
for one set that includes the costed BOM.

## Cable schedule contract (RT-ARCH-037)

`cable_schedule.csv` (`computwin.cable-schedule.projection.v1`,
`exact_import: false`) is a human projection with the columns
`cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m,medium,a_label,b_label,a_rack,a_u,b_rack,b_u,a_faceplate,b_faceplate`.
`connector_a` and `connector_b` are the connector of each end of the cable, the
`connector` of the cable's terminal for that end (RT-ARCH-974), named as the bill
of materials names them; a cord whose ends differ (a C13 connector and a C14
plug) prints both, and a cable whose ends are equal prints the same spelling in
both. A cut sheet states the same pair: the importer refuses a sheet that has the
single column `connector_type` ("the cut sheet names one connector for a cable:
name the connector of each end in `connector_a` and `connector_b`"), and it
imports a row whose two ends state one connector; a row whose ends differ is
refused by name, because the importer builds links, panels and connections with
one connector per cable segment.
`medium` is `fiber` or `copper`; `a_label` and `b_label` are the same labels
as `cable_labels.csv`; the rack and U columns follow the cable labels rule (an
empty U when the view has no rack-U placement); `a_faceplate` and
`b_faceplate` are the vendor faceplate label of each end's port where its
specification authors `faceplate_numbering` (RT-ARCH-813), else empty. The manufacturing projection
(`computwin.manufacturing-cable-schedule.projection.v1`) has the same columns
with `manufactured_cable_id` first and `computwin_manufacturing_companion`
last.

Binary cables come first, one row each. Then every active leg of a passive
cable assembly whose two ends are mated gets its own row (XIAO retest of
RT-ARCH-767), so a cut-sheet built from the schedule observes trunk and
harness legs instead of reporting them missing: `cable_id` is
`<assembly>#<terminal>.<pair>-<terminal>.<pair>`, the ends are the two
terminals' lane ports, `connector_a`, `connector_b` (both the same) and `strands`
are the narrower terminal's (a fanout's branch end), and the labels are the two
terminals' assembly labels. When both terminals have the same width (for example a
trunk whose legs are lanes of one multi-lane connector at each end),
`connector_a`, `connector_b` and `strands` are that shared connector and its full
position count, not the strands of the one leg: cut-sheet import requires
`strands` to equal the connector's catalog positions, so a per-leg count
would not round-trip. The assembly stays one identity in
`cable_assembly_schedule.csv`, the labels and the BOM. Legs to an unmated,
unterminated or spliced end and the members of a membership assembly (already
binary rows) are not listed.

The projection omits part, each endpoint's role and port type, polarity,
bundle, status and provenance. It is not a lossless or exact round-trip
source; importing it is guided reconstruction, not exact import. `gather`
and `diff` read it as it is (RT-ARCH-771):
- `medium` is a cut-sheet field, so each row keeps its own medium, and a
  mixed `fiber`/`copper` schedule is gathered in one run. `--medium` applies
  only to rows without a `medium` cell and must agree with the rest.
- A sheet whose last eight headers are exactly `a_label,b_label,a_rack,a_u,
  b_rack,b_u,a_faceplate,b_faceplate`, right after `medium`, with every other
  header a cut-sheet field (after any field map), is the projection; those
  eight columns are
  recorded as ignored without `--ignore-column`. Any other unknown header
  still fails unless ignored explicitly, and a cut-sheet field can never be
  ignored.

## Money (RT-ARCH-043)

Costed BOM prices are exact non-negative integer minor units of an ISO 4217
currency. The currency exponent comes from `computwin.iso4217-minor-units.v1`
(for example JPY 0, USD 2, BHD 3, CLF 4). Codes without an ISO minor unit, such
as `XAU` or `XXX`, are rejected. Authored decimals are parsed as text and never
through binary floating point. Non-zero digits beyond the exponent are rejected
(`computwin.money-rounding.exact-reject.v1`), and arithmetic overflow fails.
Output text uses `computwin.money-decimal-text.v1` and has exactly the exponent's
fraction digits: `1500` JPY,
`0.10` USD, `1.234` BHD.

Price lists accept JSON exact decimal strings and CSV cells as exact text; JSON
numbers other than whole integers are rejected.
`PartSpec.unit_price` is still an authored `f64` in the shared model contract.
Its boundary conversion uses the value's shortest round-trip decimal text
(`computwin.partspec-price-f64-shortest-decimal.v1`), then the same exact parser.

## Apply semantics (RT-ARCH-046)

`render-artifacts` writes the files above. It changes no physical, desired or
observed state. `artifacts`, `render-artifacts` and `costed-bom` each record
one `ArtifactsGenerated { formats, manifest_digest, plan_digest }` row
(RT-ARCH-767):
- `formats` lists the families the set wrote (from the manifest entries, not
  the requested options), plus `artifact_set_manifest`. The names are
  `cable_schedule`, `cable_assembly_schedule`, `bom`,
  `validated_materialized_bom`, `validated_materialized_bom_receipt`,
  `labels`, `face_sheets`, `work_orders`, `costed_bom`, `authority_metadata`,
  `manufacturing_companion`, `manufacturing_model` and
  `manufacturing_model_integrity`.
- `plan_digest` is set whenever the set bound an approved plan, also when the
  plan produced no work orders.
- When work orders were requested but not written, `details` ends with
  `work orders not written: no approved reconciliation plan was supplied` or
  `work orders not written: the reconciliation plan has no diffs`, and the
  command prints the same reason.
- `render-artifacts` always requests work orders, so its manifest records
  `artifact_options.work_orders = true` even without a plan.

Rows written before RT-ARCH-767 listed the requested formats; the row
structure and `computwin.audit-entry` v1 are unchanged. `apply` is reserved for a versioned physical actuation adapter,
which the public core does not have, so it fails as unavailable and records
nothing. Historical `Applied` audit rows decode unchanged and are interpreted as
`LegacyAppliedArtifactOnly`: artifact generation, never a state transition.
