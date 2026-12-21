# Design proposal: planes and isolation contracts (RT-ARCH-742)

- Status: approved by the owner on 2026-11-13 (relayed by the esp32_cube session) with all seven
  section 9 recommendations, option (a) for question 7. Slice A landed 2026-11-13; slice B landed 2026-11-13; slice C is next.
- Ticket: RT-ARCH-742, owner request
  of 2026-11-13. Builds on RT-ARCH-041.
- Repo note: `docs/designs/` did not exist and no other design directory does (`docs/` has
  `architecture.md`, `superpowers/`, `tickets/`); this proposal creates `docs/designs/`.
- Evidence read: `crates/fabric-engine/src/verilog_isolation.rs`, the `RT_ISOLATION_*` and
  `RT_REACHABILITY_TERMINALS` entries in `crates/fabric-design/src/constraints.rs`,
  `crates/fabric-verilog/src/constraints.tcl` (the safe Tcl interpreter: no `proc`; `get_cells`,
  `get_ports`, `get_pins`, `get_nets`, `get_domains`, `create_network_domain`, `set_property`),
  `NoBridges` / `NoPartitions` in `crates/fabric-validate/src/graph.rs`, `--find-critical` and
  `--fail-cable` in `crates/fabric-cli/src/cmd.rs`, `CableAssemblyDef` in
  `crates/fabric-model/src/cable_assembly.rs`, and the XIAO case under
  `~/scm/esp32_cube/xiao-cluster/computwin` (notes 9 and 10).

## 1. What is wrong today

Isolation is defined over racks and reachability domains, not over the things that fail:

- A plane is a reachability domain (a set of terminals). Isolation then asks "do two domains reach
  the same switch, cable or rack", which is a derived, indirect statement. A device can be in one
  domain per NIC, so "this endpoint is in 32 planes" has no spelling.
- Redundancy is not expressible. With one domain per plane, `no_bridges` is judged per domain, so
  every node's single link into a plane is a bridge (16 trunks, 456 pairs each on the dual-rail
  XIAO cluster) although every pair survives on the other plane. `--find-critical` evaluates the
  graph through one domain's component and reports only plane B (8 spine crossbars and 72 leaf
  vertices, against real totals of 16 and 144).
- Cable-level resilience is "unassessed" in `validate`; assembly lanes have no identity in
  constraints.

## 2. Concepts

**Element.** The unit that can fail and be shared. Kinds:

| Kind | Identity | Selected by |
| --- | --- | --- |
| `switch` | device path of a switch cell | `get_cells` |
| `crossbar` | switch path plus crossbar id (a switch's internal crossbar, for example one half of a Pico switch tray) | `get_crossbars` |
| `cable` | cable id (point-to-point cable or one leg of an assembly) | `get_cables` |
| `assembly` | cable assembly id (one inventory, route and failure identity, all legs) | `get_cables -assembly` |
| `lane` | assembly or cable id, terminal id and lane position (the same lane the dev-context emits as `lane_port_paths`) | `get_lanes` |
| `rack` | rack cell path | `get_cells` |
| `feed` | power feed or power domain (an existing `RT_POWER_MEMBERS` domain) | `get_domains` |
| `group` | a named shared-risk group: an authored set of any of the above (a conduit, a breakout body, a clock source, a chassis) | `create_risk_group` |

A `lane` failing takes out one strand pair only. An `assembly` failing takes out all its lanes. An
element that contains others (rack, assembly, switch) expands to its contained elements when a
failure is evaluated; membership is never inferred upward (a plane that owns one lane does not own
the assembly).

**Endpoint.** A non-switch terminal owner (computer, NIC, storage, management host) at any tier.
Endpoints are never planes' elements and are never judged for sharing; they are what planes
connect. Because membership is per link or lane, one endpoint carries one link into each plane it
is wired to, so "a device in N planes" is the consequence, not a declaration. The tier of the
switch an endpoint lands on is irrelevant, which removes the leaf-only and per-rack rules.

**Plane.** A named set of elements. Closure rule: a plane that claims a link (cable or lane) also
claims the switch or crossbar at each non-endpoint end. This is what makes a crossed trunk visible
without further authoring: the foreign spine becomes a member of the other plane.

**Contract.** A named set of planes, an endpoint filter, and a list of clauses with one severity.
Contract verdicts are evaluated on the built model; an authored contract never changes the model.

## 3. Authoring syntax

All new commands are registered objects and properties in the existing registry style
(`RT_<NOUN>_<FIELD>`, text, list or cell-reference values, `set_property OBJECT`). No `proc` is
needed; `foreach`, `for` and `lappend` generate repetition. New object kinds follow
`create_network_domain`: a creator that returns an id plus a `get_*` query.

New commands:

```tcl
create_plane NAME                      ;# returns a plane object; get_planes -glob / exact name
create_risk_group NAME                 ;# shared-risk group object; get_risk_groups
create_contract NAME                   ;# plane contract object; get_contracts
get_cables   ?-assembly? ?-glob|-regexp? PATTERN      ;# cable or assembly elements
get_lanes    ?-glob|-regexp? PATTERN ?-index I?        ;# lanes of cables or assemblies
get_crossbars ?-glob|-regexp? PATTERN                  ;# internal crossbars of switches
```

Plane properties (target: a plane):

| Property | Value | Meaning |
| --- | --- | --- |
| `RT_PLANE_ELEMENTS` | list of elements (cells, cables, assemblies, lanes, crossbars) | Explicit members. Repeatable; values accumulate. |
| `RT_PLANE_FROM_DOMAIN` | one network domain | Derive members from the domain: every switch, crossbar, cable and assembly its terminals reach, walking through switches and never through computers (the walk `domain_reach` does today). |
| `RT_PLANE_TERMINALS` | pins or ports | Optional: restrict which endpoint terminals the plane serves (needed only when one endpoint terminal is split across planes by lane). |

Risk group properties: `RT_RISK_MEMBERS` (any elements), `RT_RISK_KIND` (free text label for
findings, for example `conduit`, `clock`, `chassis`).

Contract properties (target: a contract):

| Property | Value | Meaning |
| --- | --- | --- |
| `RT_CONTRACT_PLANES` | list of planes | The planes, N is their count. Required. |
| `RT_CONTRACT_ENDPOINTS` | cells, default: every endpoint some plane serves | Pairs are all unordered pairs of these endpoints. |
| `RT_CONTRACT_DISJOINT` | element kinds, for example `switch crossbar cable lane` | Pairwise disjointness of planes over these kinds. Default when the property is absent: no disjointness check. |
| `RT_CONTRACT_ALLOW_SHARED` | list of elements or risk groups | Named elements exempt from disjointness (a chassis, a breakout body). Anything else shared is a finding. |
| `RT_CONTRACT_MIN_PLANES` | integer k | Every pair connected in at least k of the N planes. |
| `RT_CONTRACT_MAX_PLANES_LOST` | integer m | Removing any single element loses at most m planes for any pair. |
| `RT_CONTRACT_FAILURE_SET` | list of elements, risk groups or a list of such lists | Declared simultaneous failures (an extra case per list) evaluated against k and m. |
| `RT_CONTRACT_FAILURE_KINDS` | element kinds, default `switch crossbar cable assembly lane` | Which single-element failures are enumerated. Adding `rack` or `feed` enumerates those too. |
| `RT_CONTRACT_SEVERITY` | `error` (default) or `warning` | Per the 2026-10-31 decision: a warning never hides the finding from `validate` or model evidence. |

### 3.1 Dual-rail XIAO cluster (two planes, shared endpoints, management host on a spine)

Replaces `constraints-isolation.tcl`. The planes already exist as reachability domains
(`plane_a`, `plane_b`, including the management host), so membership is derived. Nothing lists
leaves or spines, the management host's spine needs no special case, and the destination-rack and
own-rack rules disappear.

```tcl
foreach plane {a b} {
    set p [create_plane rail_$plane]
    set_property RT_PLANE_FROM_DOMAIN [get_domains plane_$plane] $p
}
set c [create_contract dual_rail]
set_property RT_CONTRACT_PLANES        [get_planes -glob {rail_*}] $c
set_property RT_CONTRACT_DISJOINT      {switch crossbar cable lane} $c
set_property RT_CONTRACT_MIN_PLANES    1 $c        ;# every pair stays connected on one rail
set_property RT_CONTRACT_MAX_PLANES_LOST 1 $c      ;# no single element takes out both rails
```

The same contract can be authored with explicit membership when the domains are not a good source
(for example the domain also contains a service host that is not rail hardware):

```tcl
foreach plane {a b} {
    set p [create_plane rail_$plane]
    set_property RT_PLANE_ELEMENTS [get_cells -regexp \
        "^hall/rows\\\[\[01\]\\\]/row/leaf_racks\\\[\[0-3\]\\\]/rack/leaf_$plane\$"] $p
    set_property RT_PLANE_ELEMENTS [get_cells -regexp \
        "^hall/rows\\\[\[01\]\\\]/row/spine_rack/spines\\\[\[0-9\]+\\\]/spine\$"] $p ;# narrowed per row
    set_property RT_PLANE_ELEMENTS [get_cables -assembly -glob "*/trunk_$plane*"] $p
}
```

Cable and assembly names above are illustrative; the real ids come from `design.v`.

### 3.2 Striped 8-plane variant (one endpoint in 8 planes, one plane per fiber lane)

Each leaf has one breakout assembly with 8 fiber lanes, and lane `i` goes to plane `i`'s spine.
Leaves (and the nodes behind them) are endpoints and sit in all eight planes; each plane has its own
spines, so switches, cables and lanes are disjoint. The spines of all planes sit in one chassis per
row, which the contract allows as shared and names as the declared failure set. (A build where the
planes share a spine switch but use separate crossbars would list `crossbar` instead of `switch` in
`RT_CONTRACT_DISJOINT` and select `get_crossbars`.)

```tcl
for {set i 0} {$i < 8} {incr i} {
    set p [create_plane stripe$i]
    set_property RT_PLANE_ELEMENTS [get_lanes -glob {hall/*/leaf*/breakout} -index $i] $p
}
set spines [get_cells -regexp {^hall/rows\[[01]\]/row/spine_rack/spines\[[0-9]+\]/spine$}]
set chassis [create_risk_group spine_chassis]
set_property RT_RISK_MEMBERS $spines $chassis
set_property RT_RISK_KIND chassis $chassis

set c [create_contract striped]
set_property RT_CONTRACT_PLANES          [get_planes -glob {stripe*}] $c
set_property RT_CONTRACT_DISJOINT        {switch cable lane} $c
set_property RT_CONTRACT_ALLOW_SHARED    $chassis $c
set_property RT_CONTRACT_MIN_PLANES      6 $c       ;# any pair needs 6 of the 8 lanes
set_property RT_CONTRACT_MAX_PLANES_LOST 1 $c       ;# a shared element loses at most one plane
set_property RT_CONTRACT_FAILURE_SET     [list $chassis] $c   ;# losing a chassis is the declared worst case
set_property RT_CONTRACT_SEVERITY        error $c
```

Reading it: lane `i` of every leaf breakout is plane `i`, and the closure rule puts the spine at
that lane's far end in plane `i`. An endpoint reaches all 8 planes over its one breakout assembly (and its one NIC), so cutting that assembly loses every plane, but only for the
pairs that include that endpoint: the same fate as losing the endpoint, which the contract never
judges. Such endpoint-local elements (an element whose loss separates only pairs containing one
endpoint) are therefore exempt from `RT_CONTRACT_MAX_PLANES_LOST` and k-of-N by default and listed
separately as endpoint single points, with their count (question 7, option (a)). A design that
claims endpoint-level redundancy (two breakouts per node) sets `RT_CONTRACT_JUDGE_ENDPOINT_LOCAL true`
on the contract, and each endpoint-local element is then judged like any other. Trunk assemblies
between switches are not endpoint-local: one that carries lanes of several planes is a shared element
and must be allowed explicitly or fails `MAX_PLANES_LOST 1`. A 32-plane striping is the same text with
`8` replaced by a Tcl variable `$planes`.

### 3.3 A design that should fail (crossed trunk leg)

Take either 3.1 form and move leg 0 of leaf 0's plane-A trunk onto the plane-B spine (the
shuffle-board miswire from the XIAO retest). Contract unchanged:

```text
error: plane contract dual_rail: shared_element: spine hall/rows[1]/row/spine_rack/spines[0]/spine is in planes
  rail_a, rail_b (via cable trunk_a_leaf0 leg 0); sample pair node3 <-> node17
error: plane contract dual_rail: shared_element: cable trunk_a_leaf0 (assembly leg 0) is in planes rail_a, rail_b
error: plane contract dual_rail: single_failure: failing spine .../spines[0]/spine
  loses rail_a, rail_b for node3 <-> node17 (connected in 0 of 2 planes after failure, min 1)
```

(Every line starts with its finding kind, since slice B. The third line is a sketch: the built
crossed fixture loses one rail, not both, for the pairs a shared spine carries; see the slice B
notes.)

With `RT_CONTRACT_SEVERITY warning` the same three facts are listed under "Isolation findings" in
`validate` and the build passes.

## 4. Semantics and checks

Inputs: the built graph (switch, crossbar, cable, assembly and lane identities already persisted
in the physical and cable-assembly models) and the plane element sets. All checks are exact; none
sample.

### 4.1 Element sharing (disjointness)

1. Resolve each plane to its element set including the closure rule. For `RT_PLANE_FROM_DOMAIN`,
   run the existing reach walk from the domain's terminals.
2. Invert into `element -> bitset of planes`. Complexity `O(sum_p |E_p|)` time and `O(distinct
   elements)` space; N up to 64 is a `u64` bitset, larger N uses a sorted small vector.
3. Every element of a kind listed in `RT_CONTRACT_DISJOINT` with two or more planes, and not
   covered by `RT_CONTRACT_ALLOW_SHARED` (directly, through a risk group, or through an enclosing
   element), is a finding.

Containment is handled by a precomputed parent link (lane to assembly to cable, crossbar to
switch, switch to rack), so "assembly shared" and "lane shared" cannot both be reported for one
fact; the finest shared element is reported with its parent noted.

### 4.2 Per-plane connectivity

For each plane `p`, build the subgraph `G_p` of the plane's switches, crossbars and its links
(cables or lanes), plus the endpoint vertices those links land on. Compute connected components of
`G_p` by union-find, `O(alpha * (V_p + E_p))`. Because planes own distinct links, `sum_p E_p <= E`
and the total over all planes is `O(N_endpointlinks + E)`, not `O(N * E)`. An endpoint `e` gets a
signature `s(e) = (comp_1(e), ..., comp_N(e))` with a null entry where it has no link into a plane.

Pair `a,b` is connected in plane `p` iff `comp_p(a) = comp_p(b)` (non-null). The connected-plane
count of a pair is the number of agreeing entries. Group endpoints by signature (`T` distinct
signatures, usually 1 to a few). The minimum count over all pairs is computed over signature
classes in `O(T^2 * N)`, with the exact pair count per violating class pair taken from class sizes;
a hyperscale model with millions of endpoints but a regular plane structure has small `T`. If `T`
exceeds 4096 the checker still completes (it falls back to per-component hashing keyed by the
`(plane, component)` memberships) and says so in the evidence; it never samples.

`RT_CONTRACT_MIN_PLANES k` is violated by any pair whose count is below `k`.

### 4.3 Single-element failure (planes lost per pair)

For a single element `x` in the declared failure kinds:

- Planes touched `P(x)` come from the sharing map (typically one plane).
- A pair loses plane `p` in `P(x)` only if it was connected in `G_p` and is separated in
  `G_p - x`.
- A cable or lane is an edge of `G_p`: separated pairs come from the bridge decomposition. A switch
  or crossbar is a vertex: separated pairs come from articulation points. One Tarjan DFS per
  plane, `O(V_p + E_p)`, annotated with the endpoint count of each DFS subtree gives `s * (n - s)`
  pairs per bridge or articulation split in `O(1)` each, without enumerating pairs. Total
  `O(V + E)` over all planes for all single switch, crossbar, cable and lane failures. At 1.6M
  vertices this is a handful of linear passes, not a per-element re-run.
- For each pair class separated by `x`, `lost = |{p in P(x): pair connected in p, separated by x}|`.
  The at-most-m rule fails when `lost > m`; the k-of-N rule fails when `count - lost < k`.

Pruning for sets: an element or set that touches `<= m` planes cannot violate the at-most-m rule,
and one that touches `<= min_count - k` planes cannot violate the k rule, so no graph work is
needed. This is the common case for exclusive elements and makes `RT_CONTRACT_MAX_PLANES_LOST 1`
over disjoint planes a pure set computation.

Rack, feed, risk-group and declared failure sets remove many vertices and edges at once, so the
bridge shortcut does not apply. They are evaluated only for sets that pass the pruning test above,
by recomputing components of the touched planes only: `O(sum over touched planes (V_p + E_p))` per
set. The number of sets is authored or small (racks that host plane hardware); the checker reports
the number of sets that needed a recompute in the evidence. A design with many shared racks and
rack-kind enumeration turned on can cost `O(#racks * V_p)`; that is why `rack` and `feed` are
opt-in in `RT_CONTRACT_FAILURE_KINDS` and why large-design runs belong on the cluster.

### 4.4 Judged single points of failure

Once a contract exists over an endpoint set, those endpoints' single points of failure are
judged against the contract rather than by articulation per domain:

- A bridge or articulation point inside one `G_p` is a single point of failure only for the pairs
  whose connected-plane count after removal falls below `k`. It is reported as `degraded` (loses a
  plane, contract holds) or `critical` (contract broken).
- Elements outside every plane, and endpoints not covered by any contract, keep today's per-domain
  judgement unchanged.

## 5. Behavior changes in no_bridges, find-critical and simulate

- **`graph.no_bridges`.** Today it reports a graph bridge as a single point of failure for the
  pairs it separates within the domain. With a contract it computes the same bridges (they are the
  bridges of the `G_p`) and classifies them by 4.4. The dual-rail XIAO cluster reports 16 trunks as
  `degraded` with zero pairs below `k`, so the check passes, with the degraded count in the
  details so the information is not lost. A design whose trunk set is miswired reports the actual
  trunks with pairs below `k`.
- **`simulate --find-critical TIER`.** Today it ranks by graph vertices cut off inside one domain
  component, and sees one plane. New behavior: evaluate every element of the tier across every
  plane of every contract, rank by required pairs whose connected-plane count falls below `k`
  (then by pairs losing at least one plane), and report degraded and critical separately. The
  XIAO totals (16 spine crossbars, 144 leaf vertices) are the degraded counts; critical is 0. A
  spine whose failure cuts off only its own ports but loses no required pair is no longer
  critical (note 11).
- **`simulate --fail-cable/--fail-vertex`.** The lost-pairs output gains contract context: pairs
  lost entirely (count below `k`), pairs that lost a plane, and the contract name. Without a
  contract the output is unchanged.
- **`validate`.** The "cable-level resilience is unassessed" notice is replaced by a verdict per
  contract and, for endpoints in no contract, remains unassessed.

## 6. Findings format

One observable fact per violation. Each names the element, the planes, and a sample pair.

| Kind | Fact | Name fields |
| --- | --- | --- |
| `shared_element` | element `X` of kind `K` is in planes `P1, P2, ...` | element, element_kind, planes, via (the link that pulled it in), sample_pair |
| `crossing_link` | link `L` joins the region of plane `A` to a switch of plane `B` | link, ports, assembly, planes |
| `pair_below_min` | pair `a <-> b` is connected in `c` of N planes, below `k` | pair, connected_planes, min_planes, count_of_pairs |
| `single_failure` | failing `X` loses planes `[...]` for pair `a <-> b`, more than `m`, or below `k` | element, element_kind, planes_lost, remaining_planes, sample_pair, pairs_affected |
| `failure_set` | failing set `S` leaves pair `a <-> b` in `c` of N planes | set, members_count, remaining, sample_pair, pairs_affected |

Counted and capped lists ("and N more") as in the current findings. `validate` text and
`isolation_findings` JSON share the structure; each entry carries `contract`, `severity`, `kind`
and the fields above. JSON detail example:

```json
{"contract":"dual_rail","severity":"error","kind":"single_failure",
 "element":"hall/rows[1]/row/spine_rack/spines[0]/spine","element_kind":"switch",
 "planes_lost":["rail_a","rail_b"],"remaining_planes":[],"min_planes":1,
 "sample_pair":["node3","node17"],"pairs_affected":456}
```

Severity follows the 2026-10-31 decision: `error` fails `validate` and the build; `warning` lists
the finding in `validate` and in model evidence. Findings from a generator-emitted model are always
errors (generation postcondition box in the ticket, unchanged).

## 7. Interaction with existing properties, query contract and evidence

**Recommendation: replace, hard cut.** No customers, and the memory rule is no backward
compatibility. Remove `RT_ISOLATION_GROUP`, `RT_ISOLATION_DESTINATIONS` and
`RT_ISOLATION_SEVERITY`; remove `IsolationConstraints.destinations`; the destination-rack
diversity rule and the own-rack exemption go with them (racks are an optional element kind in the
new contract). `RT_REACHABILITY_TERMINALS` stays: reachability domains still define "required
pairs" for full-mesh and N-1 checks, and a plane can be derived from one. The persisted
`computwin.isolation-findings.v1` encoding is edited in place (formats stay v1 until v1 is declared
final; every in-repo user changes in the same commit). The six engine test files and the
XIAO `constraints-isolation.tcl` are rewritten to the new syntax in the same slice.

**Query contract (what agents can ask), via dev-context and `computwin target`:**

- `planes`: list planes with element counts per kind and their source (explicit or derived).
- `plane(NAME)`: its elements.
- `element_planes(ELEMENT)`: the planes an element is in (answers "can this cable cost two
  planes").
- `contracts`: each contract's planes, clauses, severity and verdict.
- `contract_findings(NAME)`: the findings above, paged.
- `impact(ELEMENT)`: planes lost and pairs affected for a single failure, under the contract.

**Model evidence.** The built model records per contract: the plane list, the element-to-plane map
digest, the clause values, the verdict and the findings (including accepted warnings), the number
of failure sets that needed a recompute, and the check algorithm identifiers. Reload recomputes
the verdict from the captured constraints and model, as the warning findings do today, and
rejects a mismatch.

## 8. Slicing and acceptance

### Slice A: plane membership and disjointness

Scope: `create_plane`, `get_planes`, `get_cables`, `get_lanes`, `get_crossbars`, the plane
properties, `create_contract` with `RT_CONTRACT_PLANES`, `RT_CONTRACT_DISJOINT`,
`RT_CONTRACT_ALLOW_SHARED`, `RT_CONTRACT_SEVERITY`, the sharing check (4.1), findings
`shared_element` and `crossing_link`, removal of `RT_ISOLATION_*`.

Acceptance (XIAO models):

- [x] `design-isolation.json` (MANAGEMENT 0 and 1, Cmod and Pico) passes with the 3.1 constraints.
  F1 (`examples/designs/dual-rail-clos`) has the Cmod set only; the Pico variant is not carried
  (8a). `verilog_plane_contracts::dual_rail_clos_passes_with_and_without_the_management_host`.
- [x] The crossed-trunk variant fails with the facts in 3.3 (first two); passes with the same
  facts listed when severity is `warning`.
  `crossed_trunk_fails_with_the_shared_spine_and_the_crossing_leg`,
  `crossed_trunk_passes_listing_the_same_facts_at_warning_severity`.
- [x] The dual top-of-rack case (red before in `verilog_domain_isolation`) still passes, now
  without any own-rack exemption.
  `verilog_domain_isolation::dual_top_of_rack_passes_without_an_own_rack_exemption`.
- [x] The management host on a spine needs no per-spine listing (same F1 test: the contract file
  names no switch, and the host's spine is in its rail by derivation).
- [x] The striped 8-plane fixture (F2, built in this repo from 3.2) passes disjointness
  at lane level and fails when two stripes are given the same lane.
  `striped_planes_are_disjoint_at_lane_level`, `two_stripes_on_the_same_lane_fail_naming_the_lane`.
- [x] Mutation: breaking the closure rule (a plane no longer claims the switch at a link's far
  end) makes the crossed-trunk regression pass wrongly and a test must catch it.
  `without_the_closure_rule_the_crossed_trunk_passes_wrongly` (the `ClosureRule::Skip` hook).

Slice A landed (2026-11-13). Decisions the implementation took where the text above left room:

- A derived plane (`RT_PLANE_FROM_DOMAIN`) is not the old flooding walk, which would swallow the
  other plane through any crossed link. Regions grow level by level from the switches the domain's
  terminals attach to, one label per switch (`region_labels`, kept from RT-ARCH-765). A cable or
  assembly is in the plane whose region holds one of its links, or in every plane it touches when
  no region holds one. The closure rule then pulls in the far-end switches, so a crossed leg makes
  the foreign spine shared.
- `crossing_link` is the closure's other face: a link a plane claims whose pulled-in far switch is
  native to another plane. It is not reported without the closure rule.
- A `cable` entry in `RT_CONTRACT_DISJOINT` covers assemblies too. A switch has one crossbar, so
  a shared crossbar is reported as its switch when both kinds are judged; a shared assembly whose
  lanes are shared with the same planes is reported as those lanes (parent noted).
- Lanes are selected by the cell and an index (`get_lanes ... -index I`, or all lanes) and named in
  findings by the lane port path of the common terminal. `get_crossbars` selects switch cells.
- Endpoint-local (option (a)): a cable or assembly all of whose links end on one endpoint, owned by
  several planes, is not a sharing finding unless `RT_CONTRACT_JUDGE_ENDPOINT_LOCAL true`; the
  analysis lists them as endpoint single points. Lanes are never exempt. The k-of-N and
  at-most-m clauses this exemption chiefly serves are slice B.
- The F2 plane count is read in Tcl by counting the cells the generate loop made (the Tcl subset
  cannot read a manifest parameter). The specifications bind the breakout to 8 lanes, so
  `design-32.json` is not shipped; it needs a 32-lane breakout specification.
- Deferred from slice A: `sample_pair` on `shared_element` (needs the slice B connectivity
  classes), the per-contract record in model evidence beyond the accepted findings, and the
  dev-context queries of section 7.

### Slice B: k-of-N, at-most-m and judged SPOF / find-critical / simulate

Scope: `RT_CONTRACT_MIN_PLANES`, `RT_CONTRACT_MAX_PLANES_LOST`, `RT_CONTRACT_ENDPOINTS`,
`RT_CONTRACT_FAILURE_KINDS`, checks 4.2 and 4.3 (components, bridge and articulation
decomposition, pruning), `no_bridges`, `--find-critical` and `simulate` judged by contract,
findings `pair_below_min` and `single_failure`, `validate` verdict.

Acceptance:

- [x] Dual-rail XIAO cluster: `validate` reports no single point of failure (16 trunks as
  degraded, 456 pairs each, 0 below k); `--find-critical` lists both planes (144 leaf vertices as
  degraded, 72 per rail; the spine tier lists 4 vertices, not 16: only spine 0 of each row carries
  the management host, so only its crossbar and its host port have a pair to lose; 0 critical).
  `plane_contract_judgement::dual_rail_validate_reports_no_single_point_of_failure`,
  `dual_rail_find_critical_lists_both_planes_as_degraded_and_none_critical`.
- [x] Red-then-green: the same graph with the old per-domain `no_bridges` reports 16 SPOFs; with
  the contract it reports none.
  `plane_contract_judgement::without_the_contract_the_same_graph_reports_16_single_points_of_failure`.
- [x] The crossed-trunk variant reports `single_failure` naming the shared spine and both planes.
  Exact result: one crossed leg costs no pair both rails, so under the dual-rail contract
  (`MIN_PLANES 1`, `MAX_PLANES_LOST 1`) the miswire is `shared_element` and `crossing_link` only
  (`verilog_plane_contracts::crossed_trunk_costs_no_pair_both_rails_so_the_contract_reports_no_single_failure`);
  under `MIN_PLANES 2` with endpoint-local elements judged the shared spine is a `single_failure`
  naming rail_a and rail_b (the planes it is in) and the rail its loss costs the host
  (`crossed_trunk_under_a_strict_limit_reports_single_failure_naming_the_shared_spine`).
- [x] An exact oracle (as in `n_minus_1_small_graph_oracle`): all small two-plane graphs by edge
  mask, verdicts from an independent transitive closure; a deliberately broken bridge count
  fails it. `plane_resilience_oracle::decomposition_matches_the_transitive_closure_on_every_small_two_plane_graph`,
  `recomputation_matches_the_transitive_closure_on_every_small_two_plane_graph`,
  `a_deliberately_broken_bridge_count_fails_the_oracle`.
- [x] Single-plane (N=1, k=1) contract reproduces today's per-domain `no_bridges` result, so the
  two paths agree.
  `plane_contract_judgement::a_single_plane_contract_reproduces_the_per_domain_no_bridges_result`.
- [x] The performance check on a hyperscale model (cluster run) records time for the single
  failure pass; it is linear in `V + E`, no per-element recompute. Timed 2026-11-13 on
  hyperscale-200mw: 3.0 s for 1600 switches and 5696 links, 0 recomputed
  (`plane_resilience_scale_times_the_single_failure_pass`; see the ticket).
- [x] F3 `k-of-n-violated` and `at-most-m-violated`, each with its positive twin:
  `verilog_plane_contracts::k_of_n_violated_names_the_leaf_and_a_sample_pair_and_its_twins_pass`,
  `at_most_m_violated_names_the_assembly_and_the_eight_planes_lost_and_its_twins_pass`.
- [x] The slice A coverage gap: `tests/fixtures/verilog/custom-pairing-hosts-in-one-plane` (renamed
  from `custom-pairing-source-invalid`) fails as `pair_below_min` under `MIN_PLANES 1`:
  `verilog_custom_wiring::original_custom_pairing_is_rejected_as_pair_below_min_and_its_control_is_not`.
- [x] Finding lines start with their kind:
  `verilog_plane_contracts::every_finding_line_starts_with_its_kind`.

Slice B landed (2026-11-13). Decisions the implementation took where the text above left room:

- Pairs and classes: endpoints never transit; two endpoints are connected in a plane when a switch
  one attaches to reaches a switch the other attaches to through the plane's switch-to-switch
  links. An endpoint attached to several components of one plane is connected through any of them.
  Counts are read from signature classes, so the pair list is never enumerated.
- The single-failure pass (`verilog_plane_resilience`): one Tarjan decomposition per plane for
  switches and single-link elements (a vertex per link) and a second for multi-link elements that
  are a star of links (a vertex per element), with per-class endpoint counts by discovery-time
  intervals: linear in V + E, no recomputation per element. A shared element (in several planes),
  a plane with a multi-homed endpoint or an element that is not a star is recomputed over the
  planes it touches, and only when the decomposition says it can separate something; the count is
  recorded (`recomputed_elements`). The recompute path is the exact reference and the oracle runs
  both paths.
- `RT_CONTRACT_MIN_PLANES k` charges `single_failure` only for pairs that had at least `k` planes
  and fall below it; pairs already short are `pair_below_min` and are not charged to every element
  again. With no `MIN_PLANES`, judging uses 1 (a pair cut off entirely is critical).
- `RT_CONTRACT_MAX_PLANES_LOST` and `RT_CONTRACT_MIN_PLANES` are integers of at least 1 (the
  property type is unsigned and positive). Endpoint-local elements are not charged to m or k unless
  `RT_CONTRACT_JUDGE_ENDPOINT_LOCAL true` (question 7 (a)); `RT_CONTRACT_ALLOW_SHARED` also exempts
  an element from `single_failure`. The F3 `at-most-m-violated` row therefore uses
  `RT_CONTRACT_JUDGE_ENDPOINT_LOCAL true`: the breakout is endpoint-local.
- A contract over one plane is valid (the N=1 case); the contract needs at least one plane.
- Graph checks: the model persists `isolation_constraints.contracts`, one record per contract (plane
  names, k, m, pair counts, the non-local single-element cuts with their pairs, the endpoint-local
  count and the plane membership of switches), recomputed on reload. `graph.no_bridges` judges a
  bridge by the first of its segments a contract records as a cut; `--find-critical` judges a
  listed vertex by its switch (a crossbar vertex by the switch's cut, a port vertex by the cut of the
  cable at the port) and, for an endpoint-local vertex, by the rule that it loses `n` planes for one
  endpoint's pairs and so is critical only if `min_connected - n < k`.
- `shared_element` findings carry a `sample_pair`: the two first endpoints, by path, that the
  planes sharing the element serve.

### Slice C: failure sets, power and clock groups

Scope: `create_risk_group`, `RT_RISK_*`, `RT_CONTRACT_FAILURE_SET`, `rack` and `feed` kinds in
`RT_CONTRACT_FAILURE_KINDS` (power feeds taken from the existing `RT_POWER_MEMBERS` domains),
findings `failure_set`.

Acceptance:

- [ ] A power-feed failure that takes a leaf of each plane (feeds not independent) is reported as
  `failure_set` naming the feed, both planes and a sample pair; with independent feeds it passes.
- [ ] A clock-source risk group covering both planes' timing hardware fails the contract as
  declared, and `warning` severity lists it.
- [ ] The recompute count and the pruning (sets touching at most m planes skip graph work) are
  asserted on a model that includes both kinds of set.

## 8a. Test fixtures (built in this repo, not in esp32_cube)

All fixtures live under `examples/designs/` and `tests/fixtures/verilog/`, are authored in
structural Verilog plus JSON and Tcl, and are validated by the slices' tests. F1, F2 and the
slice A rows of F3 exist (2026-11-13); the rest are created with their slices.

### F1. `examples/designs/dual-rail-clos/` (derived from esp32_cube/xiao-cluster/computwin)

Files: `design.v`, `parts.v`, `devices.v`, `design.json` (parameter `MANAGEMENT`, default 1),
`specifications.json`, `constraints.tcl` (domains `plane_a`, `plane_b`, placement) and
`constraints-contract.tcl` (section 3.1). Source files: `design.v`, `parts.v`, `devices.v`,
`specifications.json`, `design-isolation.json` and `constraints-isolation.tcl` from XIAO, and
notes 9, 10 and 25 for the cases to cover.

Keeps: the two-row hall, 8 leaf racks each holding one leaf per plane (dual top-of-rack), 8
spines per row, the per-spine-rack passive shuffle (`px_spine_rack`) with the trunk assemblies,
and the optional management host landing on spine 0 of each row through `MANAGEMENT`. Keeps the
real counts that matter to the checks: 16 trunks, 144 leaf vertices, 456 pairs per trunk, so the
tests can assert the numbers in the ticket.
Simplifies: drops the Cmod and Pico device variants (one device set), the firmware, the viewer
and the `check_model.py` scripts, and takes the 8-node leaf trays down to the smallest sizes
that still give 16 trunks and 456 pairs. Specifications stay vendor-sourced exactly as in the
XIAO model (no new hardware facts); where the XIAO specification is the owner's own board,
the copied specification keeps its recorded provenance.

### F2. `examples/designs/striped-planes/` (one breakout assembly per endpoint, N planes)

One endpoint (compute leaf) in N planes over the N lanes of one breakout cable assembly, with
the spine side being N independent plane crossbars (or a shared chassis, selected by a second
parameter). Parameter `PLANES` (default 8) is a Verilog parameter driving a `generate` loop for
the plane crossbars and the breakout lane connections, and the Tcl loop bound reads the same
number through a design-manifest parameter, so N=8 and N=32 build from one source
(`design.json` parameter `PLANES`; a second manifest `design-32.json` sets 32). The N=32 case
is a slice B/C scale case run on the cluster; the N=8 case is a default-lane test.
Open point: if the Tcl subset cannot read a manifest parameter, the loop bound is set by a
`parameter_domains` entry, or by a generated one-line include (a plain file, not a script).

### F3. Negative variants (one mutation each, as Verilog parameters or small `design-*.json` pairs)

Each is the positive fixture with one change, so the failing fact is attributable:

| Variant | Mutation | Slice | Expected finding |
| --- | --- | --- | --- |
| `crossed-trunk` (F1, `CROSSED=1`) | leg 0 of leaf 0's plane-A trunk lands on a plane-B spine | A | `shared_element` for the spine and `crossing_link` for the leg; as `warning`, listed and passing |
| `lane-wrong-plane` (F2, `SWAP_LANES=1`) | lane `i` of one breakout is connected to the crossbar of plane `j` | A | `shared_element` (the crossbar is in planes `i` and `j`) and the lane named |
| `shared-outside-allow-list` (F2, `SHARED_CHASSIS=1` without listing it) | planes share a spine chassis that is not in `RT_CONTRACT_ALLOW_SHARED` | A | `shared_element` naming the chassis; the same fixture with the chassis listed passes |
| `k-of-n-violated` (F2, `DEAD_STRIPES=3`) | 3 of 8 stripes lose their uplink on one leaf, `MIN_PLANES 6` | B | `pair_below_min` with connected count 5 of 8, naming the leaf and a sample pair |
| `at-most-m-violated` (F2, breakout not allow-listed) | `MAX_PLANES_LOST 1` over the shared breakout assembly | B | `single_failure` naming the assembly and the 8 planes lost |
| `shared-feed` (F1, `FEED_SHARED=1`) | one power feed supplies a leaf of each plane | C | `failure_set` naming the feed, both planes and a sample pair |

Every mutation test also asserts the positive fixture passes, and for oracle changes a
deliberately broken checker (dropped closure rule, off-by-one in `k`) fails the matching variant.

## 9. Open questions for the owner

1. **New plane and contract objects, or properties on domains?** Planes and contracts as their own
   objects (`create_plane`, `create_contract`) read cleanly and carry the allow-list, k and m as
   typed properties, but add two object kinds. The alternative stays closer to today's text
   (`RT_ISOLATION_GROUP`) and puts group-level values on every member domain, which is how the
   severity-agreement rule became awkward. Recommendation: new objects.
2. **Lane selection grammar.** `get_lanes -glob PATH -index I` assumes a lane has a stable
   ordinal within its assembly terminal. Do you prefer addressing by lane port path (the
   `lane_port_paths` form agents already see), by ordinal, or both? Recommendation: both, with the
   port path as the canonical identity in findings.
3. **Pairs: which endpoints?** Default "every endpoint any plane serves" gives 32-plane designs
   with millions of endpoints a huge pair set (handled by signature classes, but reported counts
   grow). Recommendation: keep the default, allow `RT_CONTRACT_ENDPOINTS` to narrow, and always
   report pair counts by class rather than listing pairs.
4. **Does a plane claim the switch at the far end of a link?** The closure rule makes the
   crossed-trunk case work with no extra authoring but means a plane cannot "use" a shared chassis
   without it being allowed explicitly. Recommendation: keep the closure rule and make sharing
   explicit through `RT_CONTRACT_ALLOW_SHARED`.
5. **Severity per contract or per clause?** One severity per contract is simple and matches the
   2026-10-31 decision. Per-clause lets a team accept a known shared chassis but keep k strict.
   Recommendation: per contract now; the same effect is available today by splitting one contract
   into two over the same planes.
6. **Hard cut of `RT_ISOLATION_*` and the destination-rack rule.** The rack-diversity rule is a
   separate real-world concern (rack failure) that the new contract covers only when `rack` is
   listed in the failure kinds. Recommendation: remove the old properties in slice A, and treat
   rack diversity as `RT_CONTRACT_FAILURE_KINDS` including `rack`, landing in slice C; accept that
   rack-failure checks are absent between A and C.
7. **Elements that serve only one endpoint.** In the striped fixture each endpoint reaches all N
   planes over one breakout assembly (and one NIC), so cutting that assembly loses every plane, but
   only for the pairs that include that endpoint: it is the same fate as losing the endpoint itself,
   which the contract never judges. Options: (a) treat such endpoint-local elements (an element whose
   loss separates only pairs containing one endpoint) like the endpoint: exempt from
   `RT_CONTRACT_MAX_PLANES_LOST` and k-of-N, and listed separately as "endpoint single points" with
   their count; (b) judge them like any element, so the author must allow-list every breakout and
   raise m to N, as section 3.2 does now. Recommendation: (a), with a contract switch to judge them
   when the design claims endpoint-level redundancy (dual breakouts per node). Section 3.2's text
   follows (b) and changes with this decision.
