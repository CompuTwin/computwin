# 2 GW stress fixture: the striped-row datacenter

RT-ARCH-814 decisions 35 to 38, step 4b.3i. 192 compute halls on 12 floors around a core, 32
independent two-tier fabrics (planes), 276,480 nodes of four 800G NICs, 49,152 single-plane leaves,
17,280 spines. Every figure of cable, optic, loss and latency is configured intent (a source title
that starts `Configured`); no power fact is authored. The verification is by analysis: the tests
derive every count and every lane link from the formulas below (`crates/fabric-engine/tests/support/hyperscale_closed_form.rs`),
never from saved output.

Files: `design.v` (the design), `components.v` (parts and the node), `specifications.json` (the
fixture's own configured specifications), `constraints.tcl` (placement, rack units, plane domains,
bounds), `design.json` (defaults and budgets).

## Parameters

`design #(HALLS=192, FLOORS=12, SPINE_HALLS=4, ROWS_PER_HALL=8, RACKS_PER_ROW=10, FLOOR_SCOPE=0,
SPINE_FACES=128)`. FLOORS and SPINE_HALLS are separate parameters; a node has 18 per rack, 4 NICs
(fixed); a row has 4 leaf racks (fixed).

Named guards (`rt_error_hs_*`): RACKS_PER_ROW even from 2 to 14 (two node racks to a panel; a leaf has
`D = 9 RACKS / 2` faces each way and a 64-cage switch caps `D` at 64, 14 racks is 63); ROWS_PER_HALL
even; SPINE_HALLS in {1, 2, 4} (it divides the four lanes of a face) and not above FLOORS; HALLS a
multiple of FLOORS; at most 16 halls per floor; SPINE_FACES one of the enumerated frame sizes 4 to
128; halls a multiple of 32 (row pairs a multiple of `2 CELL`, `CELL = SPINE_FACES / 2`) or the plane
fits one spine (`PAIRS <= 2 CELL`); a spine's faces at most 128 and its cages at most 64; a row-end
tray count above the rack's 48 units; a row-end tray with more than 8 parts.

## The mapping (closed form)

Node rack `r`, node `n` (0..17), NIC `k`, breakout `b`, lane `y`; face `f = 2k + b` is also the
trunk position (8 per node rack: a trunk is one breakout position striped vertically over the
rack, one 4-lane connector per node, 18 per trunk).

* Patch group `g = f` (2 per leaf rack, leaf rack `f div 2`); panel `j = r div 2` (two node racks per
  panel: a 2U tray of 9 shuffle modules, 36 connectors); rear position `q = 18 (r mod 2) + n`;
  module `m = q div 4`, in face `i = q mod 4`; lane `y` leaves on out face `o = (i + y) mod 4`
  (position `i`) to switch `o` of the group: plane `P = 4 f + o`, leaf down face `9 j + m`.
  Every leaf is one plane with one lane from each node of its row; a node's 32 lanes are on 32 planes.
* A leaf is a 64-port 800G switch (the library's Arista 7060X6-64PE entry for identity and 2U)
  with `D = 9 RACKS / 2 = 45` down faces and 45 up faces (180 lanes each way, exactly 1:1) as 45
  optics: 22 down cages, 22 up cages and one mixed cage (`faces_per_cage: 2`).
* Row end: a two-face part per row pair `w`, plane `P` and up face `t`; in face 0 is up face `t` of
  the leaf of row `2w`, in face 1 of row `2w+1`; lane `z` of in face `i` leaves on out face
  `o2 = (i + z) mod 2` at position `2 i + z div 2` (mapping `[0,4,1,5,6,2,7,3]`); out face `o2` is a
  whole trunk `T = 2 t + o2` (0..89). 8 parts in a 1U tray; 45 trays in a rack of 8 planes; 4 racks
  to a row pair (2 beside each row).
* Trunk `T` goes to spine hall `T mod SPINE_HALLS`, class `c = T div SPINE_HALLS`; spine halls 0 and 1
  hold 23 classes, 2 and 3 hold 22.
* Spines: standard 64-port 800G (128 faces), a trunk lands whole on one face through a patch frame.
  A plane has `W = 4 HALLS` row pairs in `C = W / 64` cells of 64 pairs (a cell is 16 halls: one floor).
  Class `c` has `C / 2` spines, round `rnd = c mod (C-1)` of the circle-method round robin: spine 0
  joins cells `rnd` and `C-1`; spine `k` (1..C/2-1) joins `(rnd - k) mod (C-1)` and
  `(rnd + k) mod (C-1)`; the pair at offset `e` of a cell in slot `s` is on face `64 s + e`. Any two
  row pairs of different cells share at least 8 spines (2 in every spine hall); pairs of one cell
  share all 90 trunks' spines. A plane that fits one spine (`W <= 128`) has one spine per class.
  Spines per plane: 540 (138, 138, 132, 132); 17,280 in all.
* Planes are 32 independent two-tier fabrics; the plane domains compose upward (row, hall, floor,
  site `DC:plane<P>`); any two nodes of a plane are two switch hops apart (hop bound 10 graph edges).

## Totals at the defaults (formulas of the dimensions)

| Thing | Formula | Count |
|---|---|---|
| halls, rows, row pairs | 192; 8 x 192; 4 x 192 | 192; 1,536; 768 |
| node racks, nodes | 10 x 1,536; 18 x node racks | 15,360; 276,480 |
| trunks, node cables | 8 x node racks; 18 x trunks | 122,880; 2,211,840 |
| leaf racks, leaves | 4 x rows; 8 x leaf racks | 6,144; 49,152 |
| panels, shuffle modules, panel patches | 10 x leaf racks; 9 x panels; 4 x modules | 61,440; 552,960; 2,211,840 |
| row-end parts, trays, racks | 1,440 x pairs; 180 x pairs; 4 x pairs | 1,105,920; 138,240; 3,072 |
| spine trunks, spine patches | 90 x 32 x pairs | 2,211,840 |
| spines (per spine hall) | 32 (23 or 22) 6 | 17,280 (4,416; 4,416; 4,224; 4,224) |
| spine racks | spines / 6 | 2,880 (736, 736, 704, 704) |
| node lane links, uplink lanes | 32 x nodes; 4 x 45 x leaves | 8,847,360; 8,847,360 |
| racks | 15,360 + 6,144 + 3,072 + 2,880 | 27,456 |

## Terms

32 terms at the defaults (one per module and parameter set; nothing takes a plane, hall, row or pair
index):

| Module | Terms | What forks it |
|---|---|---|
| `design`, `hs_datacenter`, `hs_floor`, `hs_hall`, `hs_row`, `hs_trunk`, `hs_switch_tray`, `hs_leaf_rack`, `hs_group`, `hs_panel_tray`, `hs_eor_rack` | 1 each | nothing |
| `hs_gpu`, `hs_asic`, `hs_incidence`, `hs_leaf`, `hs_spine`, `hs_shuffle`, `hs_shuffle2`, `hs_frame` | 1 each | nothing (parts) |
| `hs_computer` | 4 | `PHASE = (2 (rack mod 2) + node) mod 4`: a node's rear position mod 4 is its shuffle in face, so its lanes' planes are `4 f + (PHASE + y) mod 4`; the composition of a hall from its blocks needs plane membership to be a property of the term |
| `hs_compute_rack` | 2 | `PARITY = rack mod 2`, which sets its nodes' phases |
| `hs_lane_cable` | 3 | the stock lengths 1.5 m, 15 m and 175 m |
| `hs_eor_tray` | 1 | `POPULATED` (a second term only at 12 or 14 racks per row) |
| `hs_spine_hall` | 2 | `CH` = 23 (halls 0, 1) and 22 (halls 2, 3) |
| `hs_spine_rack` | 1 | spines per rack (a second term only when a hall's spines are not a multiple of 6) |

The spine racks hold mixed planes; the covering is carried by the spine hall's wiring.

## The building

Racks 0.6 m, rows 2.4 m, floors 5 m. A row is 10 node racks, 4 leaf racks and 2 row-end racks
(16 positions); a hall is 8 rows. Slot 15 m x 26 m, a 5 x 5 grid, the 16 outer slots are halls (core
3 x 3, 45 m x 78 m), halls east of the centre line turned a half turn so the row ends face the core.

```
Row (plan, along x; 16 rack positions of 0.6 m = 9.6 m)
  x=0                      6.0        8.4     9.6 m
  +--+--+--+--+--+--+--+--+--+--+----+----+----+----+--+--+
  |N0|N1|N2|N3|N4|N5|N6|N7|N8|N9| L0 | L1 | L2 | L3 |E0|E1|   one row, 2.4 m deep
  +--+--+--+--+--+--+--+--+--+--+----+----+----+----+--+--+
   <------ 10 node racks ------> <-- 4 leaf racks --> <EOR>
   N: 18 nodes (U1-18) + 9 NVLink trays (U19-27), 8 trunks to the leaf racks
   L: 2 groups of 5 panels (2U) and 4 leaves (2U): U 1..36
   E: row-end racks: 45 1U trays of 8 parts each (row pair: 4 racks, 2 per row)

Hall (plan; rows along x, 8 rows 2.4 m apart = 19.2 m; row ends at x = 9.6 m)
   z=0     row 0 ===N N N N N N N N N N L L L L E E
           row 1 ===                                    (E racks of pair 0 in rows 0 and 1)
           ...
   z=19.2  row 7 ===

Floor (plan, 75 m x 130 m; slots 15 m x 26 m, hall 9.6 m x 19.2 m centred in its slot)
   i=0   1   2   3   4          x:  -37.5 .. 37.5 m
  +----+----+----+----+----+   j=0
  | H0 | H1 | H2 | H3 | H4 |
  +----+----+----+----+----+   j=1
  | H15|  core 45 x 78  |H5 |   halls east of the centre line (i >= 3) are turned 180 degrees
  +----+                +----+  so every row-end face looks to the core; a hall in column i < 3
  | H14|   spine halls  |H6 |  looks east, in column i > 2 west
  +----+                +----+
  | H13|                |H7 |
  +----+----+----+----+----+   j=4
  | H12| H11| H10| H9 | H8 |
  +----+----+----+----+----+

Building elevation (12 floors of 5 m = 60 m; core column)
  floor 11  compute halls
  floor 10  compute halls
  floor  9  compute halls
  floor  8  compute halls
  floor  7  compute halls + SPINE HALL 3 (floor (12-4) div 2 + 3)
  floor  6  compute halls + SPINE HALL 2        spine hall: 16 rows of 46 racks,
  floor  5  compute halls + SPINE HALL 1        27.6 m x 38.4 m, racks of 6 spines
  floor  4  compute halls + SPINE HALL 0        (8U each: 2U switch + 6U frame)
  floor  3  compute halls
  floor  2  compute halls
  floor  1  compute halls
  floor  0  compute halls
```

Run lengths (shuffle rack to the centre of its spine hall), by formula: horizontal along the grid,
best 26.7 m, worst 86.5 m, mean 59.0 m; vertical leg `5 m |floor - spine floor|`, worst 35 m; inside
the core at most 13.8 + 19.2 = 33 m. Worst run 86.5 + 35 + 33 = 154.5 m, best 26.7 m, mean 90.9 m.
The one trunk stock is 175 m (13 percent margin): every leaf-to-spine path of a plane is the same
length, 15 + 175 + 15 = 205 m, the node-to-leaf path 15 + 1.5 = 16.5 m. Equal runs are stock, not
route: a short run stores its slack.

## Optics, fiber, polarity, latency (configured intent)

Mated pair 350 mdB, fiber 0.4 dB/km, 5 ns per meter, 7 microseconds per switch and 0 inside passive
parts, single-mode OS2, every mode 3.0 dB and 500 m. Node to leaf: 2 mated pairs, 16.5 m; leaf to
spine: 3 mated pairs (two of the two-face part and one of the frame), 205 m, 1,132 mdB (3 x 350 + 82), margin 1,868
mdB, reach margin 295 m. Worst latency of a plane `3 x 7 us + 2 x (16.5 + 205) m x 5 ns/m =
23.215 us` within the authored 30 us; path spread zero (`RT_MAX_LATENCY_PATH_SPREAD_PS 0`).
Every cable is an MPO12 four-lane Type A single-mode cable, the only type the built-in MPO12 lane
profile keeps lane for lane (the polarity follow-up of RT-ARCH-817 is open; no profile was changed);
each lane link crosses exactly one crossing part, so transmit meets receive. The design builds under
`strict` on the reduced builds.

## Specifications enumerated

A panel's position count cannot follow a parameter, so the spine patch frame is the fixed sizes 2, 4,
8, 16, 32, 64 and 128 positions (`hyperscale.frame<F>.v1`, 24 positions to a rack unit, 6U for 128),
the design choosing the smallest that holds a spine's faces; a templated panel would remove all seven
and the named guard on `SPINE_FACES`. The leaf, the spine and the node are terminal templates
(`faces` and `cage`), so their port counts follow the design; no unused cage is modelled (a named
guard caps a switch at 64 cages).

## Verification

`crates/fabric-engine/tests/verilog_hyperscale_fabric.rs` (wiring and covering on reduced builds, the
two full-dimension-hall XL builds), `verilog_hyperscale_units.rs` (failure units, materialize,
optics), `term_lower_differential.rs` and `rt814_composition_proof.rs` (the full design on the term
track, never expanded).
