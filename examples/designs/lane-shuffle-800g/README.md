# Lane-level two-stage shuffle at 800G

One octet of a 2-tier leaf-spine plane at lane level with 800G ports of eight 100G lanes
(RT-ARCH-814, decisions 32 to 34, step 4b.3h-vocab). It is the 8-lane sibling of
`lane-shuffle-two-stage` and proves the vocabulary the 2 GW fabric at 800G needs.

- **Leaves and nodes.** Eight leaves. Every leaf has two link-granular 800G downlinks (a computer
  on each, one OSFP 800G optic with one MPO-16 face at both ends of the whole link) and two
  uplink ports, each a lane-granular face of eight 100G lanes on one MPO-16 connector with an
  installed OSFP 800G optic (`osfp_800g_1xmpo16`). Link ports and lane faces share one device.
- **End of row.** One 64-lane 8 x 8 shuffle part per uplink index takes the octet's eight 15 m
  patch cables (one per leaf) on its eight front faces. Lane `y` of front face `i` leaves on back
  face `(i + y) mod 8` at lane position `i`, so each back face, and each of the eight 200 m
  trunks, holds one lane from each leaf. The two parts sit in one shuffle tray (1U, 4 module
  positions, `lane-shuffle-800g.tray-1u4.v1`, configured intent) at U1.
- **Spine halls.** Trunk `t` of uplink `u` goes to spine hall `t mod 2` and lands whole on the
  one 8-lane port of spine `4u + t div 2` of the hall, lane `i` of the trunk on lane `i` of the
  port, through the hall's patch frame (eight straight-through MPO-16 adapters of one mated pair,
  1U, frame position = spine) and a 15 m patch. The frames stand at U2 and U3 of the plane rack.
- **Spines.** Sixteen chassis spines (eight per hall), each with one lane-granular 800G port.

Every leaf therefore has sixteen lanes, one to each of the sixteen spines; a trunk carries eight
lanes from eight leaves onto one spine port, and every spine port holds one lane from each leaf. The
parts are in `specifications/configured/lane-shuffle-800g.json` and claim no vendor identity.
**Every figure (loss, fiber, polarity, latency, rack heights) is configured intent, not a sourced
datasheet or standard value**; each component's source title says so.

```sh
computwin validate examples/designs/lane-shuffle-800g/design.v
computwin build examples/designs/lane-shuffle-800g/design.v -o /tmp/lane-shuffle-800g.graph
computwin simulate /tmp/lane-shuffle-800g.graph --fail-scope 'plane/eor/slots[0]/part'
```

The wiring, the optical budget, the fiber type and polarity, the latency bound and the failure sets
are checked as closed forms of the dimensions in
`crates/fabric-engine/tests/verilog_lane_shuffle_800g.rs`.

## Polarity on MPO-16

The `Mpo16` connector states eight pairs: lane `y` transmits on position `y` and receives on
`8 + y` (the built-in profile, restated in the specification as configured intent). Under it only
`type_a` (position `p` to `p`) keeps each lane on its own lane: `type_b` sends lane `y` to lane
`7 - y` with transmit and receive swapped, and `type_c` to lane `y xor 1`, so an 8-lane cable of
either is refused at bind. As with MPO-12 (RT-ARCH-817 follow-up) this is the profile as authored,
not a sourced fact: real MPO-16 optics may be laid out so that `type_b` is the lane-preserving
trunk. Here every cable is `type_a`, the shuffle part's `fiber_map` is `crossed` (the one swap a
link needs) and the frame is a keeping adapter, so all 128 lane links are `correct`. The whole 800G
computer-to-leaf links name no lane on their faces, so their polarity is reported unknown.
