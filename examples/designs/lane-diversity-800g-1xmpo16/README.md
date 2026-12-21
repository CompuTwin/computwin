# 800G optic, one MPO16 face

This configured design has one computer with one installed OSFP 800G optic.
Its eight HDL bits are the optic's eight 100G Tx/Rx lanes, and lane `n` joins
plane `n`. Each plane has one leaf rack and one spine. Every lane runs on its
own 3 m LC trunk to its plane's leaf panel and a 6 m uplink to the spine.

The optic exposes one MPO16 face carrying all eight lanes. One 16-strand
MPO16 patch runs 1 m to a breakout cassette whose eight back LC positions
each carry one lane.

The specification lane groups own the physical faces. A face's lane count must
match its connector's active pair count: LC duplex 1, MPO8 4, MPO16 8. A
patch-cable end mates exactly one whole face, lane `i` to lane `i`. One
physical cable that carries several lanes is a shared GraphIR v5 failure
segment, so cutting it fails every lane route it carries.

The design uses `rt_lane800_datacenter` with `PRODUCT=2` from the reusable 800G lane library.
Tcl supplies the rack positions, occupied U ranges and one reachability domain
per plane. Optic lane-to-silicon mapping, vendor part numbers and endpoint
geometry remain unknown. The source describes configured hardware, not a
vendor deployment.

```sh
computwin validate examples/designs/lane-diversity-800g-1xmpo16/design.v
computwin build examples/designs/lane-diversity-800g-1xmpo16/design.v -o /tmp/lane-diversity-800g-1xmpo16.graph
computwin inspect /tmp/lane-diversity-800g-1xmpo16.graph
```

Implementation and independent comparisons are present; runtime qualification is
pending.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/lane-diversity-800g-1xmpo16.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/lane-diversity-800g-1xmpo16/design.json` passes.
