# Lane-level two-stage shuffle fabric

One plane of a 2-tier leaf-spine fabric at lane level (RT-ARCH-814, decisions 21 and 22), small
enough for the default test lane. Two rows of two leaves form one quad. Every leaf has two 400G
downlinks (a computer on each, link granular) and two uplink ports, each a face of four 100G
lanes on one MPO12 connector (`4 x 100G`).

- **End of row.** One fixed 16-lane shuffle part per uplink index takes the quad's four patch
  cables (one per leaf) on its four front faces. Lane `y` of front face `i` leaves on back face
  `(i + y) mod 4` at lane position `i`, so each back face, and each of the four trunks, holds one
  lane from each leaf (two from each row).
- **Spine halls.** Trunk `j` goes to spine hall `j mod 2`. Its end is a breakout cassette: one
  4-lane MPO12 front face, four single-lane duplex back positions. Lane `k` of the cassette goes by
  a duplex 100G cable to spine `(2u + j div 2 + C * k) mod 4` of the hall, at single-lane port
  `k`, with `C = max(1, 2 * UPLINKS div 4) = 1`.
- **Trays.** The parts and cassettes are modules of a 1U tray with 4 positions
  (`lane-shuffle.tray-1u4.v1`, configured intent): the two parts side by side in one shuffle tray
  `plane/eor` (`slots[u]/part`), and the four cassettes of each part in a cassette tray
  `plane/cassettes[u]/tray` (`slots[j]/cassette`, `slots[j]/fibers[k]/cable`). The trays stand at
  U1 and U2 + u of the plane rack; a module has no rack height of its own.
- **Spines.** Eight chassis spines (four per hall). A spine is one device whose port count follows
  the `PORTS` parameter through a terminal template (`p0`, `p1`, ...); the design needs one
  single-lane port per leaf of the plane, and a leaf is on the same port number of every spine.

Every leaf therefore has eight lanes, one to each of the eight spines; a trunk carries four
lanes from four leaves onto four different spines. The configured parts are in
`specifications/configured/lane-shuffle-two-stage.json` and claim no vendor identity. The whole plane
sits in one rack specification (48U, configured); the trays stand from U1, every other part has no
rack unit placed. A spine states a configured 1U so that the whole fabric materializes.

```sh
computwin validate examples/designs/lane-shuffle-two-stage/design.v
computwin build examples/designs/lane-shuffle-two-stage/design.v -o /tmp/lane-shuffle.graph
computwin simulate /tmp/lane-shuffle.graph --fail-cable 'plane/eor/slots[0]/trunks[0]/trunk'
```

The wiring is checked as a closed form of the dimensions, with failure sets, the hop bound and the
bandwidth sum, in `crates/fabric-engine/tests/verilog_lane_shuffle_two_stage.rs`.

## Optical loss budget (RT-ARCH-817)

The patch, trunk and single-lane cables, the shuffle part, the cassette, the `Mpo12` and
`LcDuplex` connectors and the leaf and spine 100G modes state optical loss facts, so the 32 lane
links from leaf to spine are one path class, within budget, with margins equal to a closed formula
(`crates/fabric-engine/tests/verilog_optical_budget.rs`). **Every figure is configured intent, not a
sourced datasheet or standard value** (each component's source title says so). The eight computer to
leaf links state none, so they are reported unknown, never passing. Lengthen the trunk past the
leaf's reach and `computwin build` fails with the shortfall; `--constraints warn` builds and records
it as a warning.

## Latency bound (RT-ARCH-818)

The cables state a propagation delay, the leaf and the spine a forwarding latency per mode and the
shuffle part and cassette an internal latency of 0, and `RT_MAX_LATENCY_PS` bounds the plane domain
at 30 microseconds. The two furthest computers (on different leaves) are 3 devices and 8 cables
apart; the result equals a closed formula
(`crates/fabric-engine/tests/verilog_latency_bound.rs`). **Every figure is configured intent, not a
sourced datasheet or standard value** (5 ns per meter, 7 microseconds per switch, 0 inside passive
parts, and the 30 microsecond bound; each component's source title says so). The chassis spine is
one figure for the device.

## Fiber type, grade and polarity (RT-ARCH-817)

Every cable and passive part states single-mode fiber (`os2`), and the leaf and spine 100G modes
require `single_mode`, so all 32 leaf-to-spine links are `matched` with worst grade `os2`. The
polarity is stated so that each link is `correct`. **Every value is configured intent, not a sourced
datasheet or standard value.**

A position is a zero-based fiber position of a connector face. The Mpo12 profile transmits lane `y`
on position `y` and receives on `8 + y`; LcDuplex transmits on 0 and receives on 1. Composition:

- Every cable is `type_a` (position `p` to `p`). On the 4-lane Mpo12 face this is the only named type
  that keeps each lane on its own lane: `type_b` sends lane `y` to lane `3 - y` and `type_c` to
  lane `y xor 1`, which differ from the cables' lane map (lane `y` to lane `y`), so building with
  them is refused naming the cable, the type and the lanes. A duplex cord may be `type_a` (straight)
  or `type_b` (crossed).
- Every adapter is `key_up_key_down` (keeps positions).
- The shuffle part's `fiber_map` is `crossed`: a lane's transmit position goes to the receive position
  of the back lane (`8 + l` for leaf `l`). The cassette's is `straight`: the receive position `8 + l`
  goes to the LcDuplex receive position 1, which is the spine's receive position. Read the other way
  the leaf's receive position becomes the LcDuplex transmit position 0, the spine's transmit
  position. One crossing is the one swap a link needs; the single crossing sits in the shuffle part
  because no cable of this design can carry it.
- The computer-to-leaf links state nothing of this and stay `unknown` for fiber and polarity.

`crates/fabric-engine/tests/verilog_fiber_polarity.rs` proves the closed form, the findings
(flipping the shuffle part's map flips all 32 links; flipping one cassette flips exactly the 4 lanes of
its trunk; a multimode cord on the path is a type mismatch naming it) and the multimode variant
(reach per grade).

`RT_MAX_LATENCY_PATH_SPREAD_PS 0` states that a packet takes the same time whichever of the equal-hop
paths between two computers it takes (between two leaves, one through each of the eight spines, in
both spine halls). The spread is zero by construction: every trunk is one length (400 m) and the
spines are one specification, so the paths differ only by which spine instance they cross. Make the
trunks to one spine hall longer by D and every cross-leaf pair has a spread of exactly twice D's
propagation delay (the path goes out and back on trunks of the same hall), and a pair on one leaf
still has none (it crosses no trunk); the build then fails naming the spread, and
`--constraints warn` records it. The pair spread (`RT_MAX_LATENCY_PAIR_SPREAD_PS`) compares the
fastest paths of pairs that cross the same number of switches and is reported without a bound here.
