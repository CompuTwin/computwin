# Striped row, 800G (RT-ARCH-814 decisions 35 and 36, step 4b.3i-vocab)

A row pair at lane level, the small proof of the forms the 2 GW striped row needs. Defaults: 2 rows,
2 node racks per row, 6 nodes per rack, 1 NIC (800G) per node, 4 spine halls.

- Node: one 800G OSFP NIC is two 4-lane faces (two 400G breakouts), each an MPO12 face. Trunk
  position `p = 2k + b` for NIC `k`, breakout `b`.
- Trunk `(r, p)`: a module of NODES four-lane cables, one connector per node, one failure unit.
- Patch group `g = p` (two to a leaf rack): one 2U nine-module tray per two node racks, holding the
  4 x 4 lane shuffle modules, and four single-plane leaves. Rear position `q = NODES*(r mod 2) + n`,
  module `m = q div 4`, in face `i = q mod 4`, lane `y` leaves on out face `o = (i + y) mod 4`;
  plane `P = 4p + o`; leaf down face `(NODES/2)*(r div 2) + m`, lane position `i`.
- Leaf: up faces equal down faces (odd with the defaults: 3 each way). The leaf SKU is two terminal
  template runs (`d` with `DOWN_FACES` faces, `u` with `UP_FACES`), packed two faces to an OSFP cage
  with an installed optic, down faces first: with 3 + 3 faces that is one down cage, one cage holding
  the last down face and the first up face, and one up cage, so 3 optics, none spare; with 45 + 45
  it is 45 optics.
- Row end: a two-face shuffle part per plane and up face `t` takes up face `t` of the leaf of each row
  of the pair; lane `y` of in face `i` leaves on out face `(i + y) mod 2` at position `2i + y div 2`.
  Trunk `T = 2t + o` goes to spine hall `T mod SPINE_HALLS`, through a one-pair patch frame to a spine.
- Parameters are `localparam`s of `sr_site`; the guards are named `rt_error_striped_row_*`.

The leaf, the spine (`ceil(PAIRS/2)` cages of two faces) and the computer (`NICS` cages) are templated
SKUs whose port counts follow the design (`terminal_templates` with `faces` and `cage`); no unused cage
is generated. The spine stays one cage because a row pair needs one face and the patch frame has two
positions (`ROWS` 2 or 4).

```sh
computwin validate examples/designs/striped-row-800g/design.json
computwin build examples/designs/striped-row-800g/design.v -o /tmp/striped-row-800g.graph
```

The wiring, counts, failure units, optical, polarity and latency facts are checked by analysis in
`crates/fabric-engine/tests/verilog_striped_row_800g.rs`. All facts are configured intent.
