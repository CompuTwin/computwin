# Hierarchical Wiring Graph Derivation from Normalized System Models

**Architecture White Paper — CompuTwin `term_graph` Engine**

---

## 1. Executive Summary

A hyperscale datacenter design such as `hyperscale-2gw` contains **34,869,521 physical components**, **8,847,360 compute NICs**, and **128,286,720 flat nets**, yet is authored as **32 distinct structural Verilog module definitions (terms)** nested across six physical scales: computer/switch tray, rack, row, hall, floor, and datacenter.

`computwin build` lowers and validates this hierarchy in **~5 seconds**, writing an **18.6 MB** normalized SQLite archive (`model.sqlite`, format `computwin.physical-snapshot.v1`) that stores each unique module definition once along with its placement counts. Rather than persisting gigabytes of pre-expanded wiring tables inside `model.sqlite`, CompuTwin derives the term-level wiring graph (`TermGraphs`) in memory when a graph reader opens the archive.

Previously, opening the 2 GW saved model took **~195 seconds** and **~11 GB RSS** because two steps lost hierarchical compression at the top (`hs_datacenter`) level:
1. **Per-bit port-exit resolution** walked net sections one bit at a time across `8,847,360` datacenter port bits (~25 s).
2. **Leaf-to-spine panel closure** represented route bundles only as 1D/2D ranges; row-end lane shuffles and modular spine face assignments cut across those ranges, shattering leaf-to-spine trunks into **17.7 million lane endpoints**, **4.2 million panel groups**, and **4.4 million stored `tg_chain` rows** (~170 s, ~10.4 GB).

The redesigned pipeline preserves multi-axis affine structure end to end from net sections through patch panels, failure-unit assignment, table packing, and downstream graph readers:

| Metric (`hyperscale-2gw`, 34.9M components) | Previous Pipeline | Current Pipeline | Improvement |
| --- | --- | --- | --- |
| Top-level (`hs_datacenter`) `tg_chain` rows | ~4,400,000 | **24,036** (from **9,973** closed families) | **183× reduction** |
| Peak RSS (`analyze --reachability`, cluster `epyc`) | ~11.0 GB | **1.99 GiB** (`derive` HWM **1.87 GiB**) | **5.5× reduction** |
| `derive` wall time (Apple Silicon `--release`) | ~195 s | **21.8 s** (`4.2 s` exits + `17.6 s` chains) | **8.9× speedup** |
| `derive` wall time (single core, cluster `epyc`) | >195 s | **73.6 s** (`12.5 s` exits + `61.1 s` chains) | **2.6×+ speedup** |
| Saved-model `computwin validate` (no graph derive) | ~195 s (when deriving) | **2.92 s**, **265 MiB** RSS | **66× speedup** |

Every graph query—`trace`, `ports`, `analyze --reachability` (any-path and valley-free), `analyze --articulation-points --bridges`, `simulate` single-point-of-failure and cable-cut checks, `target`, and `view`—operates directly on the compressed multi-axis representation and produces **100% identical outputs** to flat graph lowering.

---

## 2. End-to-End Architecture Overview

```mermaid
flowchart TD
    SQLite["Saved Archive: model.sqlite (18.6 MB, 32 terms)"]
    Load["physical::load_for_graph"]
    Stage1["Stage 1: Term Inventory & Interval Exit Rows (derive.rs)"]
    Stage2["Stage 2: Multi-Axis Panel Closure & Bundling (chains.rs, bundle.rs)"]
    Stage3["Stage 3: Failure-Unit Contact Refinement (unit_contacts.rs)"]
    Stage4["Stage 4: Multi-Axis Packing (tg_vertex, tg_edge, tg_chain, tg_name)"]
    Readers["On-Demand Quotient & Algebraic Graph Readers"]

    SQLite --> Load
    Load --> Stage1
    Stage1 --> Stage2
    Stage2 --> Stage3
    Stage3 --> Stage4
    Stage4 --> Readers
```

> [!IMPORTANT]
> **One model at every scale (RT-ARCH-799).** Nothing in the derivation pipeline hardcodes datacenter tiers, racks, shuffles, or topology formulas. Every stage operates purely on normalized module terms, cell placements, port bit intervals, and $N$-dimensional integer affine maps (`AffN` / `FamilyN`). The same solver closes die-to-package bumps, board-level connectors, rack patch panels, and multi-floor spine trunks.

---

## 3. Input Representation: The Normalized Physical Snapshot

When `computwin build` publishes a design, `model.sqlite` stores a DAG of module terms (`TermKey(0..T)`). For each term, the snapshot records only intrinsic definition tables:

- **`Cells`**: Child module instantiations (or arrays of placements) with child `TermKey` and local cell indices.
- **`Faces`**: Device terminals and passive connector pins (`pin`, `fabric_port`, protocol/mode bindings).
- **`Cables` & `CableTypes`**: Two-port connection cells (optical trunks, patch cords, breakout cassettes, shuffle modules, copper traces) and their pin-to-pin lane maps.
- **`Nets` / `NetSections`**: Contiguous bit-interval connectivity mapping module port bit ranges and child cell port bit ranges onto canonical local nets.
- **`TopoInstances` & `Domains`**: Internal switch/NVLink chip topologies and declared reachability domains.

No derived `tg_*` wiring tables are stored in `computwin.physical-snapshot.v1`. Instead, opening a saved model for a graph query calls `physical::load_for_graph`, which invokes `term_graph::derive::derive` in [`crates/fabric-engine/src/term_graph/derive.rs`](../crates/fabric-engine/src/term_graph/derive.rs).

---

## 4. Stage 1: Bottom-Up Term Inventory and Interval Port-Exit Resolution

### 4.1 Device Vertices and Forwarding Edges
For each term in bottom-up topological order, [`derive.rs`](../crates/fabric-engine/src/term_graph/derive.rs) inspects `PartInfo`:
- **Device terms** (computers, switches, composite chip envelopes) emit port vertices (`tg_vertex`) ordered by pin and, if `has_crossbar` holds, a `#crossbar` vertex with bidirectional `forwarding` edges (`tg_edge`) to each fabric port.
- **Container terms** emit `tg_device` placement rows referencing child device port counts and accumulate hierarchical component/vertex/cable totals (`tg_count`) by linear composition over child cells.

### 4.2 Interval Wire-Run `exit_rows`
A container term's internal cables either terminate on a local child device/panel or exit the term through one of the term's upward-facing module ports (`^<port>` at bit `b`) to be closed by an enclosing parent term.

Previously, `exit_rows` iterated over every bit of every boundary port on the module (`8,847,360` bits on `hs_datacenter`) and resolved each bit individually through `resolve_net_in`.

Now, `exit_rows` in [`derive.rs`](../crates/fabric-engine/src/term_graph/derive.rs) resolves contiguous wire intervals in $O(1)$ per run using:
1. **`NetSections` (`pub(crate)`)** in [`wiring.rs`](../crates/fabric-engine/src/build/wiring.rs) and [`net_sections.rs`](../crates/fabric-engine/src/build/wiring/net_sections.rs): binary-searches contiguous `(local_net_start, bit_count)` slices across port bit ranges (`PortBitRanges`).
2. **`terminals_with_bounds`**: maps each net-section span directly to its target `(cell_path, pin_base, pin_stride, count)` terminal run without per-bit iteration.
3. **`EdgePacker::push_linear`** in [`runs.rs`](../crates/fabric-engine/src/term_graph/runs.rs): packs an entire linear run of `count` lanes in $O(1)$ time while preserving exact parity with `count` individual `push` calls (merging seamlessly with adjacent runs that share the same step vector).

On `hyperscale-2gw`, this reduces full-model `exit_rows` from ~25 s to **4.23 s** locally (**12.47 s** on `epyc`) while producing byte-for-byte identical `tg_edge` rows.

---

## 5. Stage 2: Multi-Axis Affine Route Families and Panel Closure

### 5.1 Mathematical Model: Multi-Axis Affine Families (`Fam`)
Inside [`chains.rs`](../crates/fabric-engine/src/term_graph/chains.rs) and [`bundle.rs`](../crates/fabric-engine/src/term_graph/chains/bundle.rs), a bundle of routes within a term is represented as an $r$-dimensional affine family `Fam` over an integer box domain:

$$D = [0, d_0) \times [0, d_1) \times \dots \times [0, d_{r-1}) \subset \mathbb{Z}^r, \quad |D| = \prod_{k=0}^{r-1} d_k$$

Every coordinate of a route—its two endpoints `e[0]`, `e[1]` (`Kind::Dev`, `Kind::Panel(panel_term)`, or `Kind::Port`) and each traversed cable hop `Hop` (`cell_path`, `pin_in`, `pin_out`)—is an affine form `AffN` over $\mathbf{x} = (x_0, \dots, x_{r-1}) \in D$:

$$f(\mathbf{x}) = b + \sum_{k=0}^{r-1} c_k x_k$$

Size-1 dummy axes are stripped canonically by `normalize_fam` in [`bundle.rs`](../crates/fabric-engine/src/term_graph/chains/bundle.rs) so equivalent geometries share one minimal rank and coefficient signature.

### 5.2 Why 1D/2D Range Joining Shattered at the Datacenter Level
At lower levels (`hs_row`, `hs_hall`, `hs_floor`), internal routes solve once per term (~346 cases) and lift into parent terms by substituting child cell coordinates. Open routes leaving the 12 floors enter `hs_datacenter` where they traverse:
1. **Row-end lane shuffles** (`hs_shuffle2`, mapping `[0, 4, 1, 5, 6, 2, 7, 3]`, which interleaves two 4-lane parity halves across paired rows $2q$ and $2q+1$),
2. **4-lane MPO trunks** and passive patch panels,
3. **Spine-hall split and circle-method round-robin** across spine racks and faces.

A 1D range representation can only bundle contiguous pin intervals with uniform stride. Because `hs_shuffle2` interleaves pins with step $+4$ and step $-3$, and spine assignment steps across `(floor, hall, row_pair, trunk_class)`, 1D coalescing broke down into individual fibers: **17.7M lane endpoints** and **4.4M rows**.

### 5.3 Multi-Level Exit and Route Bundling (`bundle_exits` & `bundle_families`)
For `SystemModelFormat::Physical`, [`bundle.rs`](../crates/fabric-engine/src/term_graph/chains/bundle.rs) introduces multi-pass $N$-dimensional affine packing:

- **Canonical Structural Signatures:** Families (or lifted child `ExitRun`s) are grouped by structural invariants: endpoint kinds, leaf term IDs, port names, hop sequence types, existing `dim` vector, and existing slope vectors `coef`. Only base offsets $(b_1, b_2, \dots)$ vary within a group.
- **Multi-Level Lexicographic Progression Packing:** Sorting base tuples in both endpoint orders (`[0, 1]` and `[1, 0]`), `pack_fam_group` greedily detects arithmetic progressions $\mathbf{b}_0, \mathbf{b}_0 + \Delta, \dots, \mathbf{b}_0 + (m-1)\Delta$ across all endpoint and hop coordinates simultaneously, prepending a new axis of extent $m$ with slope vector $\Delta$.
- **2-Way Shuffle and Cell-Pair Admission:** General $m \ge 3$ progressions are always packed. For $m = 2$, packing admits clean non-degenerate steps (such as 2-way parity shuffles within a trunk or adjacent row/floor pairs with $|\Delta\text{cell}| \le 4$), keeping shuffled 4-lane trunks intact as $2 \times 2$ or $2 \times 2 \times K$ boxes rather than splitting into points.
- **Iterative Dimension Promotion:** Repeating packing across `MAX_LEVELS` promotes 1D runs $\to$ 2D trunks $\to$ 3D row pairs $\to$ 4D halls $\to$ 5D–8D multi-floor leaf-to-spine families.

```mermaid
flowchart LR
    Lanes["17.7M Flat Fiber Endpoints"]
    Exits["6,358 Bundled Child Exits"]
    PanelOpen["9,164 Resolved Affine Panel Families"]
    Closed["9,973 Closed Multi-Axis Families"]
    Units["24,036 Unit-Aligned tg_chain Rows"]

    Lanes -. "Replaced by" .-> Exits
    Exits --> PanelOpen
    PanelOpen --> Closed
    Closed --> Units
```

### 5.4 Patch-Panel Closure with Multi-Claim Donor Sharing and `ClaimBitmap`
In `join_panel_families` ([`chains.rs`](../crates/fabric-engine/src/term_graph/chains.rs)), two families meeting at opposite sides of the same patch-panel pin set are intersected via linear Diophantine / lattice box intersection (`join_runs_n`).

When a large bundled spine-side family (a *donor*, e.g., all faces of a spine hall) meets dozens of floor/class trunk families in the same panel round, restricting each donor to one match per round would force hundreds of sequential rounds and fragment remainders. Instead:

1. **Single-Round Multi-Claim Sharing ([`chains.rs`](../crates/fabric-engine/src/term_graph/chains.rs)):** Multiple matches may claim disjoint strided sub-boxes (`StridedBox`) of the same live donor family within a single round.
2. **Lazy `ClaimBitmap` Disjointness ([`bundle.rs`](../crates/fabric-engine/src/term_graph/chains/bundle.rs)):** Pairwise strided-box intersection over $35,000+$ claims on one spine donor would require $O(M^2) \approx 2.4 \times 10^9$ checks. Once a donor accumulates prior claims, `RemainderClaims` lazily materializes a packed `Vec<u64>` occupancy bitset over the donor's domain $D$ (up to `MAX_BITMAP_POINTS = 16,777,216` bits = 2 MiB), testing and recording new strided sub-boxes in **$O(\text{sub-box volume})$** bit operations.
3. **Remainder Extraction Without Per-Point Fallback ([`chains.rs`](../crates/fabric-engine/src/term_graph/chains.rs)):**
   - **Unit-stride claims:** Subtracted via a recursive **KD-tree box subtractor** (`subtract_kd_many` for $>8$ boxes), splitting along interior hyperplanes in $O(B \log B)$ instead of quadratic box slicing.
   - **Multi-stride claims ($\le 64$ residue classes):** Subtracted algebraically per residue lattice in `subtract_strided_many`.
   - **High-fragmentation strided donors (e.g., 128 spine faces with sparse unoccupied slots):** Extracted directly from `ClaimBitmap::unclaimed_boxes`, which scans `u64` words via `trailing_zeros`, coalesces uniform rows in place along axis $r-2$, and merges axis-aligned hyper-rectangles across lower axes.
4. **Streaming Closed-Family Compaction ([`chains.rs`](../crates/fabric-engine/src/term_graph/chains.rs)):** On `hyperscale-2gw`, panel round 1 closes `581,504` trunk-level intersections. Rather than buffering all `581,504` unbundled `Fam` structs in RAM (~3.25 GiB), `pending_closed_fams` flushes in batches of `STREAM_CLOSED_BUNDLE_BATCH = 32,768` through `bundle::bundle_families`, keeping `derive` peak HWM at **1.87 GiB**.

---

## 6. Stage 3: Shared-Risk Failure Units and Multi-Column Contact Refinement

Closing logical port-to-port paths is not enough for physical survivability: two logical routes that share any physical multi-fiber cable, MPO trunk, shuffle module, or breakout cassette must belong to the same **failure unit** (or physical cut unit) when their carrier cells coincide.

### 6.1 Per-Hop Tied-Axis Evaluation
In a multi-hop bundled family, a single cable hop (for instance, a 4-lane MPO trunk) may be constant along a shuffle parity axis $x_s$ (`hop_axis_tied = true`), whereas an adjacent 1-fiber patch-cord hop varies along $x_s$ (`hop_axis_tied = false`).

Consider `hs_shuffle2` pairing Row $2q$ and Row $2q+1$:
- Two 4-lane trunks carry 8 lanes total across the two rows, cross-wired by the 8-port shuffle so all 8 lanes form **one connected 8-lane failure unit**.
- In [`chains.rs`](../crates/fabric-engine/src/term_graph/chains.rs), `route_class_cols` and `point_hop` compute `hop_axis_tied` **per hop** rather than zeroing out family-wide tied axes across all hops. Thus the patch-cord hop retains its variation across Row $2q$ and Row $2q+1$, allowing `align_apply` (which permits zero-slope tied parameters when aligning affine unit expressions) to unify both trunks into the exact 8-lane unit produced by flat lowering.

### 6.2 Multi-Varying Contact Refinement (`unit_contacts.rs`)
When two route families touch the same cable type across multiple varying cell-path columns simultaneously (e.g., floor index, hall index, and trunk index all varying across a multi-axis bundle), projecting onto only a single varying column would over-merge unrelated placements into one giant contact equivalence class.

In [`unit_contacts.rs`](../crates/fabric-engine/src/term_graph/chains/unit_contacts.rs), `refine_multi_varying` and `join_contacts_refined` recursively partition contact candidates across **all** `other_varying` cell-path columns before splitting or aligning unit IDs:
- Intact regular trunks stay bundled (`9,973` closed families refine to `23,809` unit-homogeneous families and `23,996` assigned units on `hs_datacenter`).
- **Single-lane defect sensitivity:** If even **one fiber** inside a 4-lane trunk is miswired (tested by `bundled_physical_snapshot_detects_a_single_miswired_trunk_lane` in `term_graph_derive.rs`), panel intersection and unit refinement automatically split that 4-lane trunk into a `3`-lane family and a `1`-lane family, matching flat lowering lane-for-lane.

---

## 7. Stage 4: Multi-Axis Table Encoding and On-Demand Graph Readers

### 7.1 Backward-Compatible `v1` In-Memory Table Encoding
CompuTwin keeps format identifiers fixed at `v1`. Both `tg_chain` and `tg_name` encode arbitrary-rank families without breaking rank-1/rank-2 compact rows:

| Table | Rank $\le 2$ Encoding | Rank $> 2$ Encoding |
| --- | --- | --- |
| `tg_chain` | Classic scalar columns (`n`, `outer`, linear step integers) | `ChainAxes` JSON payload (`dim`, endpoint slopes, hop slopes, unit slopes); `PackedRow::chain_count()` returns $\prod d_k$ |
| `tg_name` | Scalar `n` (inner count), `outer`, `pstep`, `pouter`, `l_step`, `l_outer` | `ChainAxes` JSON in `tg_name.n` ([`cable_runs.rs`](../crates/fabric-engine/src/term_graph/cable_runs.rs), [`runs.rs`](../crates/fabric-engine/src/term_graph/runs.rs)); `PackedRow::name_count()` returns $\prod d_k$ |

> [!NOTE]
> Historical `SystemModelFormat::Terms` archives set `bundle_routes = false` so their sealed SQLite row digests remain byte-for-byte unchanged (`RT-ARCH-2070`), while every `SystemModelFormat::Physical` snapshot enables full multi-axis bundling automatically.

### 7.2 How Every Reader Queries the Multi-Axis Graph Without Flat Expansion

Once `derive` produces `TermGraphs`, each reader queries the hierarchical structure directly:

```mermaid
flowchart TD
    TG["Derived TermGraphs (24,036 top-level RankedChains)"]
    LG["LocalGraph: trace, ports, algebraic cable lookup"]
    Quotient["Domain Quotient Engine: analyze --reachability / valley-free"]
    Cuts["SwitchForest & Optical Cut Refiner: articulation, bridges, simulate"]
    Target["System Model Consumers: target (fabric-dev-context) & view (fabric-viewer)"]

    TG --> LG
    TG --> Quotient
    TG --> Cuts
    TG --> Target
```

1. **Point & Path Queries (`ports`, `trace`, `--fail-cable`) — [`local_graph.rs`](../crates/fabric-engine/src/term_graph/local_graph.rs):**
   - Resolving a named physical cable (such as `DC/multi_floor/floors[0]/.../trunks[0]/trunk/cables[0]/cable`) parses the hierarchical cell path into integer coordinates `wanted` and solves `join_runs_n(&name_run_family, &wanted_point)` algebraically in microseconds—never enumerating the 11 million cables.
   - `RankedChain` evaluates endpoints and hops at a specific coordinate vector $\mathbf{x} \in D$ on demand to trace hop-by-hop physical cable paths and check failed-cable isolation.
2. **All-Pairs Domain Reachability & Valley-Free Routing (`analyze --reachability`) — [`connectivity.rs`](../crates/fabric-engine/src/term_graph/connectivity.rs) / [`connectivity_joint.rs`](../crates/fabric-engine/src/term_graph/connectivity_joint.rs):**
   - Composes term-level sparse incidence matrices over the 32 declared plane domains (`276,480` NICs per plane; `1,223,054,622,720` required in-domain NIC pairs) directly from the `23,996` ranked edges of `hs_datacenter` in ~31 s on `epyc` (~16 s locally).
3. **Articulation Points, Bridges, and Shared-Risk Cuts (`analyze --articulation-points --bridges`, `simulate`) — [`pairs.rs`](../crates/fabric-engine/src/build/paths/pairs.rs), [`listed_switches.rs`](../crates/fabric-engine/src/term_graph/physical_hops/anchor_cover/listed_switches.rs), [`physical_cuts.rs`](../crates/fabric-engine/src/term_graph/physical_cuts.rs), [`routed_optical.rs`](../crates/fabric-engine/src/term_graph/physical_cuts/routed_optical.rs):**
   - `RankedChain::visit_lanes` and `SwitchGraph::read` stream switch-to-switch adjacencies and physical unit attachments directly from `row.ranked_chains`, eliminating the previous `GraphIR` flat fallback completely.
4. **System-Model Side & Viewer (`computwin target`, `computwin view`) — [`fabric.rs`](../crates/fabric-dev-context/src/term_certificate/report/fabric.rs), [`crates/fabric-viewer`](../crates/fabric-viewer):**
   - Target session certificates, BOM/power/scoped-record tallies ([`scoped_records.rs`](../crates/fabric-engine/src/scoped_records.rs), [`power_budget.rs`](../crates/fabric-engine/src/build/power_budget.rs)), and 3D/2D viewer hierarchy inspection read `chain.chain_count()` and `row.name_count()` in $O(\text{bundled rows})$.

---

## 8. Empirical Breakdown on Full 2 GW (`hyperscale-2gw`)

Measured on the `epyc` Kubernetes cluster node (`CARGO_PROFILE_RELEASE_LTO=false`, single-threaded execution) and local Apple Silicon (`--release`):

| Pipeline Stage | `epyc` Time | `epyc` HWM RSS | Notes |
| --- | --- | --- | --- |
| `computwin build` (from Verilog + Tcl) | `5.19 s` | `454 MiB` | Publishes `18,640,896`-byte `model.sqlite` (32 terms) |
| `derive`: `part_info` + cells & cables | `0.03 s` | `126 MiB` | Per-term device/port metadata |
| `derive`: `exit_rows` (interval `NetSections`) | `12.47 s` | `628 MiB` | `4.23 s` on Apple Silicon |
| `derive`: `chains` child-exit resolution & bundling | `3.24 s` | `628 MiB` | `9,164` affine panel families in `207` shapes |
| `derive`: `chains` panel rounds 1–4 + `ClaimBitmap` | `41.22 s` | `1,916 MiB` | `581,504` trunk matches $\to$ `9,973` closed families |
| `derive`: `unit_contacts` split & alignment | `9.85 s` | `1,916 MiB` | `23,809` unit-clean families, `23,996` failure units |
| `derive`: `cable_runs` & `tg_*` row emission | `6.74 s` | `1,916 MiB` | `24,036` `hs_datacenter` `tg_chain` rows |
| **Total `derive` (`load_for_graph`)** | **`73.55 s`** | **`1,916 MiB`** | **`21.82 s` on Apple Silicon** |
| Reachability quotient + diameter check | `31.96 s` | `2,036 MiB` | `1.223e12` NIC pairs across 32 planes, 10-hop max |
| **Total `computwin analyze --reachability`** | **`105.51 s`** | **`1.99 GiB`** | **`38.03 s` on Apple Silicon** |

> [!TIP]
> **Remaining Optimization Headroom.** Because `derive` currently runs on a single CPU thread (`99%` of 1 core), two localized follow-ups could reduce 2 GW cold-query latency into the single-digit seconds without changing any data formats:
> 1. **Parallelizing independent panel-key buckets and `exit_rows` across `rayon`** (both operate on disjoint `(panel_term, pin_class)` / net-section partitions).
> 2. **Quotienting modular wraparound families** so circle-method spine assignments that wrap modulo `SPINE_FACES` close as a single modular family rather than `581,504` trunk-level intersections.
