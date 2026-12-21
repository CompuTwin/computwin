# Three cable failures in a 16-router hypercube

This design asks whether the selected port on each of sixteen routers can reach every
other selected port after any three modeled physical cables fail. Its Verilog is the
ordinary four-dimensional hypercube example. The requirement and domain members live
in `constraints.tcl`. To request a single-failure guarantee, use
`set_property RT_PROVE_CABLE_FAILURES 1 [get_domains routers]`.

With the repository CLI and Lean 4.19.0 on PATH, run these commands from the checkout.

```sh
computwin build examples/proofs/survivable-hypercube/design.v -o /tmp/survivable-hypercube.graph
computwin inspect /tmp/survivable-hypercube.graph | python3 -c 'import json,sys; p,=json.load(sys.stdin)["survivability_proofs"]; print(p["status"],p["domain"],p["terminals"],p["physical_cables"],p["failure_budget"],p["lean"])'
```

The filtered inspection prints

```text
proved domain:routers 16 32 3 4.19.0
```

The six fields are the verdict, domain, terminal count, physical cable count,
failure budget, and Lean version. The full inspection also exposes the member paths,
axioms, theorem, graph digest, model identity, and projected-facts digest.

The forwarding profile uses the installed, bidirectional packet cable connections and
explicit switch crossbar spokes with unrestricted routing. A cable failure removes
every lane carried by its full placement path. Forwarding elements and surviving cables
continue to operate. The current checker admits plain Ethernet or InfiniBand fabrics
sharing a protocol. An unsupported fabric or an unsuccessful route search cannot
satisfy a proof requirement. A reported disconnecting failure set has its own Lean
proof that every surviving edge stays on its side of the cut.

The trusted boundary includes the normalized model reader and graph projector, the
compiled-in theorem, and the installed Lean executable and standard library. The CLI
checks the Lean release and commit. The numeric certificate lives in
`trust/survivability.json`. Inspect checks its bindings against the sealed model,
regenerates the theorem from typed integers, and invokes the kernel again. The axiom
allowlist is `propext`, `Classical.choice`, and `Quot.sound`. Designs with no such
obligation can build and inspect on machines without Lean.

Run `python3 -B tests/lean/check.py --computwin "$(command -v computwin)"` for the
ring, bridge, shared cable lanes, checker failure, edited proof and replay controls.
