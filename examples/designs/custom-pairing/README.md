# custom-pairing

Native translation of `examples/customize/wiring-patterns/custom_pairing.intent.yaml`. Uses reusable device and rack modules, explicit
panel faces and physical cable instances. Configured 100G SFP LC
optics are source facts, not a vendor product claim. Chip inventory, electrical
lanes and connector geometry remain unknown; cable reach is unassessed.

Run from the repository root:

```sh
computwin validate examples/designs/custom-pairing/design.v
computwin build examples/designs/custom-pairing/design.v -o /tmp/custom-pairing.graph
computwin inspect /tmp/custom-pairing.graph
```

The original callback placed both NICs of computer c in plane c%2, so a computer
did not reach both planes. This example explicitly corrects that:
NIC n selects plane n, computer parity selects a leaf, and the computer ordinal
selects its port. The original wiring remains a fixture under
`tests/fixtures/verilog/custom-pairing-hosts-in-one-plane`; the plane contract
requires the planes to share no switch or cable and every pair of computers to be
connected in at least one plane (`RT_CONTRACT_MIN_PLANES 1`), so that wiring (two
computers of different parity share no plane) is rejected as `pair_below_min`. The independent oracle
expands a separately corrected original callback and checks every relation,
including the resulting panel face permutation. Hardware facts are unchanged.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/custom-pairing.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/custom-pairing/design.json` passes.
