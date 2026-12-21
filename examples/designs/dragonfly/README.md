# Dragonfly fabric with local computers

Build four groups of four routers and 128 single-NIC computers:

```sh
computwin build examples/designs/dragonfly/design.v -o /tmp/dragonfly.graph
```

There are 158 explicitly modeled 100G duplex LC cables: 24 local mesh cables
and 128 computer attachments at 2 m, plus six inter-group cables at 10 m.
`rt_dragonfly_links` and `rt_local_endpoint_links` generate the connections;
the [library interface](../../../libraries/README.md) documents their exact
physical port mappings and capacity rules.

Each router has sixteen specified ports. Ports 0–2 are the local mesh, port 3
is reserved for global links, and ports 4–11 attach local computers. A group
contains 32 computers; computer `e` attaches to router `e%4` at port `4+e/4`.
Unused ports remain available. The budgets are authored parameters, and each
router's actual demand must fit them. Spare ports elsewhere cannot hide a
locally overloaded router.

The group/router population and inter-group arrangement follow the existing
small Dragonfly corpus design. This example deliberately selects the shared
illustrative 16-port device; it does not claim exact hardware inventory parity
with the earlier 32-port product. Port capacities, rates and connectors remain
explicit device specifications, while the reusable modules only express wiring.

Change top-level parameters or the adjacent manifest to select another valid
population. Increase the global budget when its exact busiest-router demand
requires it. A different router product needs a wrapper with its real pinout;
this wrapper rejects attachment banks exceeding its sixteen physical ports.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/illustrative.json`
- Constraints: none
- Expected outcome: `computwin validate examples/designs/dragonfly/design.json` passes.
