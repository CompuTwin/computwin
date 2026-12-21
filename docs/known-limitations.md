# Known Functional Limitations

These limits apply to the native path: Verilog designs with Tcl constraints
and JSON side inputs, compiled by `computwin`. The desktop viewer runs the same
engine; edit Verilog, Tcl and JSON in an external editor.

Last updated: 2026-11-30

## What a passing check means

CompuTwin is useful on serious projects as a design and verification copilot
and in a supervised diagnostic or shadow role. It makes a design
reproducible, expands it into concrete physical inventory, rejects many
inconsistent inputs and produces evidence for engineering review. It is not
construction-authoritative.

A passing check establishes only the contracts named by that result over the
supplied inputs. It does not establish that a vendor document was interpreted
correctly, that a catalog is current, that the modeled site matches the
as-built site, or that a design has vendor, facilities, safety, regulatory,
procurement or change-control approval. It is not approval to procure,
construct or execute a change; those decisions belong to their owners.

CompuTwin builds one physical model from the site down to the board, the
package, and the die into `model.sqlite` (`computwin.model.v1`). Remaining
scale, routing, and validation gaps are tracked in
RT-ARCH-799 and its
child tickets.

## 1. Every command rebuilds the whole design

**Impact:** Medium — performance friction for large topologies.

Every command re-elaborates and re-lowers the whole design; there is no
incremental rebuild. In an earlier pre-normalized-model measurement on
`hyperscale-200mw` (2026-11-01 with `v0.2.0-dev.20261031.3`), `validate` took
about 252 s on one core with 13-15 GB peak RSS. The full-hall examples
therefore remain the cluster/HPC validation lane (`deploy/diag/run-k8s-job.sh`
and `make test-k8s`) rather than a tight local edit loop.

**Workaround:** Iterate on a smaller parameterization of the design (fewer rows
or racks), then validate the full design before release.

**Fix:** Remove the repeated whole-model work found by the
Repository review (2026-11-01) (removed 2026-11-22; `git show 49d5f9d0:docs/reviews/2026-11-01-repo-review.md`): RT-ARCH-760 (derived
indexes computed once per build) and RT-ARCH-774 (bounded elaboration and
search costs).

## 2. Bundled parts library is sample data

**Impact:** Low — affects only the bundled reference catalog, not customer pricing.

`examples/references/parts/parts_reference.json` has sample prices and part
numbers for common cable types, switches, and panels. The costed BOM pipeline
uses explicit unit-price facts or exact authored part/catalog identity only;
it does not select prices from tags or descriptions. The *bundled* reference
data is illustrative, not production-grade.

**Workaround / resolution:** Customers supply their own catalog.
`PriceList::load()` accepts a parts JSON file, whose prices are exact decimal
strings (whole numbers may be JSON integers; other JSON numbers are rejected),
or a vendor-exported CSV. Pricing is deliberately non-heuristic: a BOM line
resolves only from an explicit inline unit price or exact authored
part/catalog identity. Tags and descriptions do not select a price.
Unidentified lines remain unresolved for engineering and procurement
disposition.

**Remaining:** Partner with switch/cable vendors to include real reference pricing by default, and add a direct NetBox parts API import.

## 3. Checked authority covers only supported native projects

**Impact:** High — affects authoritative use of compiled designs.

An ordinary `design`, `build` or `validate` reports
`evidence_level=diagnostic_only`. `--require-checked` asks for the checked
native chain (`trust/native-design.json`): the source and binding anchor, the
elaboration evidence, the FabricDef identity and the lowered graph. It passes
only for the projects the checker supports, such as `minimal-leaf-spine`, and
fails otherwise; the graph-directory re-check is still open in
RT-ARCH-379.
Anchored admission elaborates the source a second time but does not compare a
fresh FabricDef with the persisted one
(RT-ARCH-759).

**Workaround:** Pass `--require-checked` in automation and treat a
`diagnostic_only` result as unchecked. Retain the exact source, constraints,
side inputs, generated artifacts and validation output, and get an independent
engineering review. A checked result is not a construction authorization.

**Fix:** Complete RT-ARCH-379 and RT-ARCH-759.

## 4. Vendor switch facts are pending review and nothing compares against them

**Impact:** High — affects claims of vendor/reference conformance.

The switch facts in `specifications/configured/hardware-reference.json` (NVIDIA
SN5600 and QM9700, Arista 7060X6-64PE, Cisco N9364E-SG2-O) come from four
vendor documents retrieved on 2026-07-20 and listed in
`specifications/configured/hardware-reference.sources.json`. Each transcription
has `declared_review_status: pending_human_review`, and the optical faces come
from the authored fixture, not the documents. No command compares a design
against a vendor reference.

**Workaround:** Check every vendor fact a project relies on against the
current vendor document, and do not describe a result as vendor
certification.

**Fix:** Human review of the five transcriptions in
`hardware-reference.sources.json` and an owner decision on whether a
reference-comparison command returns.

## 5. Cable reach is a straight-line lower bound from authored geometry

**Impact:** High — affects physical feasibility and construction use of
native designs.

Native validation compares each cable's authored stock with a straight-line
lower bound derived from authored geometry, never from guessed positions:

- Exact connector positions (`RT_CONNECTOR_POSITION_MM` on both ends) give an
  exact straight-line span.
- Otherwise a placed rack envelope (`RT_POSITION_MM` plus the rack
  specification's authored width, depth and height) gives a looser lower
  bound for every end whose device or panel belongs to that rack.
- Stock below either bound is a hard rejection at compile and on source-free
  reopen, naming the cable or assembly and the position clauses behind it.
- `verify.CableLengthFeasibility` passes only when every cable has an exact
  span within its stock. Cables whose rack-envelope bound is met are reported
  as `bounded` and stay unassessed, because the bound cannot prove reach.
- Cables whose rack lacks a position or one of the three dimensions, whose
  dimensions are stand-ins, or whose device sits outside any rack are
  unassessed.
- Strand-form cable assemblies are included, bounded by their farthest mated
  strand pair.
- Ports with authored face geometry (a row facing, a rack U frame and port
  offsets, RT-ARCH-807) have an exact derived point, so a cable between two
  such ports is assessed exactly, not bounded.
- Slack, service loops and bend allowances are not modeled by this bound.
  A route policy may author `service_allowance_mm`, which an assigned route
  must fit with its length; otherwise comparisons are exact (zero slack).

Shipped examples without authored rack dimensions, including the
`dual-row-leaf` example, therefore stay unassessed: a grossly misplaced rack
there still validates with only the unassessed warning.

**Workaround:** Author exact connector positions, or rack width, depth and
height together with `RT_POSITION_MM`, and treat
`--deny-warning verify.CableLengthFeasibility` as the acceptance gate for
construction use. Independently review routing, service allowance and the
selected stock length.

**Fix:** RT-ARCH-754
delivered the exact integer reach, rack-envelope bounds and assembly coverage.
Its open owner decisions are the authored slack surface, accepting the
documented search-abort behavior of route alternatives with unknown facts,
whether unassessed reach blocks construction authority, an authored device and
rack face geometry that would make connector points exact, and authored
dimensions for the shipped examples.

## 6. CSV reconciliation and cable-schedule egress are physical projections

**Impact:** High — affects brownfield accounting, as-built comparison, and
construction handoff.

Strict CSV parsing produces a physical `FabricDef`, but the observed-state
projection used by cross-kind reconciliation does not retain the complete
physical contract. Current reconciliation compares normalized endpoint-key
multiplicity and exact length. It does not establish equality of cable/segment
identity, connector profile, medium, strand map, bundle/pathway, lifecycle or
cable class, ordered panel route, assembly semantics, or source provenance.
Likewise, the generated `cable_schedule.csv` (`computwin.cable-schedule.projection.v1`:
endpoints, connector, strands, length, medium, end labels and rack/U) is useful
field output but cannot reconstruct all physical model facts: it has no endpoint
roles, polarity, bundle, status or provenance.

Import accounts for every source row and column: absent endpoint roles
resolve only from an exact authored device class, and an unmapped header fails
unless it is named with `--ignore-column`. A row with status `decommissioned`
fails the import unless `--decommissioned exclude|include` authors the policy.
`gather` and `diff` print the disposition of every row (gathered, planned,
excluded decommissioned, blank) and ignored column, and `--dispositions-out`
writes it as `computwin.cutsheet-dispositions/v1` JSON. A row with status
`planned` fails the import unless `--planned exclude|include` authors the
policy (`exclude` is what the NetBox path does: it counts planned cables and
does not gather them).

The BOM and field artifacts (RT-ARCH-757) have these remaining limits:
- The `specification` column of `bom.csv`, `costed_bom.csv` and
  `validated_materialized_bom.csv` is empty for cables, cable assemblies and
  rack equipment, because the materialized view carries no specification id
  for them (RT-ARCH-782).
- Device categories in those files follow the node kind; `view.bom` and the
  trust contract still use the tier string, so an NVSwitch with tier `nvlink`
  is `nvswitch` in `bom.csv` and `switch` in `view.bom` (RT-ARCH-782).
- The cable schedule has no polarity column: no source carries a polarity
  fact yet (RT-ARCH-180).
- Cable labels are hash codes (`<code>-A`, `<code>-1`); the rack and U of each
  end are separate columns, not part of the label.
- Face sheets print zero-based positions beside the vendor faceplate label
  only where the panel's specification authors `faceplate_numbering`
  (RT-ARCH-813); `cable_schedule.csv` does the same with `a_faceplate` and
  `b_faceplate`. Only the NVIDIA SN5600 (`swp<N>s<lane>`) and QM9700
  (`1/<cage>/<port>`) specifications state theirs from a vendor manual; the
  Arista 7060X6 and Cisco N9364E specifications, every illustrative
  specification and every NIC and server specification have none, so their
  ports print no label. Which of a cage's two terminals is the vendor's first
  connector is the specification's order, not a vendor fact.
- Stand-in and omission statuses are not in any BOM or schedule yet
  (RT-ARCH-739).
- Pinouts, install sequences and bring-up checklists are not exported
  (RT-ARCH-783).

**Workaround:** Treat import, mapping reports, reconciliation, and generated
cable schedules as scoped projections. Retain the original source bytes,
separate row/column disposition, mapping/co-constraint versions, full
intermediates, and an independently reviewed canonical physical oracle.
Compare attributes outside the current reconciliation contract separately.
Never describe a zero connectivity plan as complete physical equality.

**Fix:** Complete
RT-ARCH-037,
add a versioned lossless physical interchange and source disposition, and
extend desired/observed reconciliation only with typed attribute-specific
differences and preserved provenance.

## 7. A panel contract is not visible in observed state

**Impact:** Medium — affects panel-routed CSV comparison.

`gather --panels` and `diff --panels` load a typed panel contract
(`computwin.cutsheet-panels/v1`) and the import fails closed on any panel row
it does not cover (an unbound port, a wrong capacity). The saved observed
state and the reconciliation still keep only endpoint keys and length (section
6), so panel identity, faces and wiring are checked at import and not
compared afterwards. Without `--panels`, panel rows import as opaque devices.

**Workaround:** Pass `--panels` for every panel-routed sheet so a bad contract
stops the import, and compare panel routes against the authored design and an
independently reviewed panel schedule.

**Fix:** Extend the observed projection with panel faces
(RT-ARCH-037).

## 8. The packet simulator is a unit-capacity model

**Impact:** Medium — packet heatmaps, aggregates and run records show
queueing under a stated model, not timed link behaviour.

- **Unit capacity.** Each link carries at most one packet per direction per
  tick, each switch vertex serves at most one packet per output link per tick
  from one shared 16-slot buffer, and an endpoint receives at most one packet
  per tick. Packet size and link rate are not modelled; every packet domain
  states `link_model: unit-capacity`. Timing from the checked model's rates
  and lengths is RT-ARCH-749.
- **Endpoints.** Incast senders and targets are `ComputeNic` vertices inside
  the target's declared reachability domain. Designs without compute NICs
  (torus, mesh, hypercube) and targets alone in their domain are rejected
  with the domain named.
- **FatTree routing** is valley-free over the persisted Leaf, Spine and Core
  switch tier roles. Generic or untiered switches, and links between switches
  of the same tier, count as lateral hops, so a path through such a switch can
  be physically valley-shaped. ShortestPath never transits an endpoint.
- **Chaos clock and degradations.** Chaos runs on a simulated clock
  (`UNIX_EPOCH`, one second per tick), so the 90-day staleness horizon is not
  reached in practical runs. A degradation re-uses a connector type or length
  the design uses for the cable's medium; otherwise it scales the cable's own
  length by 50 % to 150 % in whole centimetres. That range is a chaos
  simulation assumption, not a hardware fact.
- **Reconciliation gaps seen by chaos.** `reconcile_at` ignores
  `connector_type`, so a connector-only degradation raises no diff or ticket.
  `fabric_to_observed` types observed devices from tier strings, so a native
  NVLink switch is observed as `Switch` while chaos transceiver events label it
  `nvswitch`. The connector gap is
  RT-ARCH-805; the tier typing is a box on
  RT-ARCH-758.

**Workaround:** Read packet results as relative congestion under the stated
model. Use ShortestPath on designs whose forwarding switches carry no Leaf,
Spine or Core role.

**Fix:** RT-ARCH-749 for
link timing; the reconciliation gaps go to the ticket the owner chooses.
