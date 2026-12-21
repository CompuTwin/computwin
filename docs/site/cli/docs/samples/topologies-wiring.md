# Composition and wiring patterns

The minimal fabric demonstrates generated server instances, explicit cable
modules, bus slicing and a reusable leaf-spine wiring module. The rack example
adds hierarchical computers, two ToR switches and two external spines.

In `libraries/topologies/rack.v`, each server has two uplinks. Separate fiber
instances connect the first uplink to ToR A and the second to ToR B. The top
module uses `rt_leaf_spine_links` with two leaves, two spines and two links per
pair, creating eight rack-to-spine cables in addition to 16 server cables.

Internal links in `libraries/devices/rack_components.v` model CPU peer, PCIe,
DDR and DIMM connections. They are not interchangeable with removable external
cables. Keep a connection's modeled scope explicit when interpreting a cable
schedule, path trace or reconciliation plan.

Use the [walkthrough](../learning/getting-started.md) to build and inspect the
actual native model. Consult [Verilog composition](../dsl/verilog.md) before
extending module interfaces.
