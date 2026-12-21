# Oriented frames: 32 pods on the faces of a buckyball

RT-ARCH-820 stage a. A placement frame may turn a block in any direction, not only about the
vertical axis. This design places one pod block 32 times, at the 32 faces of a truncated
icosahedron (12 pentagons and 20 hexagons) of edge `a = 81.3 m`, each pod turned so its `+y` is its
face's outward normal. It is the geometry only: a pod is a rack of a computer, a leaf switch and the
cable between them, and a core rack of one switch has a trunk to every pod, so the design is one
connected fabric and validates. The [2 GW space study](../space-datacenter-2gw/README.md)
uses these directions at a larger radius and adds a radiator surface, dual radial
fabrics, placed payloads, electrical and latency limits, and a thermal calculation.

- **Frames.** `constraints.tcl` authors, per face, `RT_POSITION_MM` (the face centre, rounded once to
  whole millimeters) and `RT_ORIENTATION_AXES {x {..} y {..}}`, the directions of the pod's own `+x`
  and `+y` in the shell's frame (`z = x cross y`). A component is an integer, or `{a b}` meaning
  `a + b*phi` with `phi` the golden ratio, so every direction is exact; the engine checks each pair
  for exact orthogonality and never adjusts it.
- **Closed forms.** Pentagon normals are the cyclic permutations of `(0, +-1, +-phi)`; hexagon normals
  are `(+-1, +-1, +-1)` and the cyclic permutations of `(0, +-phi, +-(phi - 1))`. A face plane is
  `a (3 sqrt 3 + sqrt 15) / 4 = 184.330 m` from the centre for a hexagon and
  `a sqrt((125 + 41 sqrt 5) / 10) / 2 = 189.221 m` for a pentagon. The pod's `+x` is `(1, 0, 0)` for
  `(0, 1, phi)` and `(0, phi, phi - 1)` and `(1, -1, 0)` for `(1, 1, 1)`; the same sign changes and
  cyclic permutation apply to both vectors for the others.
- **One term.** The pod is one block type placed 32 times with no variant: the 32 frames are rows at
  the shell's term, each `{"offset_mm":[x,y,z],"axes":{"x":[..],"y":[..]}}`, and the pod's own two
  frames (the computer and the leaf at positions in the pod) are two rows at the pod's term. A rack
  that a frame turned in three dimensions stores `orientation`, nine Q60 entries as decimal strings.

```sh
computwin validate examples/designs/oriented-frames/design.v
cargo test -p fabric-engine --test verilog_orientation
```

`crates/fabric-engine/tests/verilog_orientation.rs` checks every pod position and orientation and
every device position against the closed forms (within 1 mm, stated by formula: half a millimeter
for the authored centre and half for the one rounding of the chain), the term structure, the two
tracks, one and eight workers, and the refusals.
