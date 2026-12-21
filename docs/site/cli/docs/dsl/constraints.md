# Tcl constraints

List project constraint scripts in `design.json`. CompuTwin evaluates a
restricted Tcl surface against the elaborated objects. Cell and pin selectors
refer to the authored hierarchy; constraints express requirements on that
hierarchy and its physical interfaces.

The minimal example contains:

```tcl
set_property RT_PHYSICAL_PORT nic0 [get_pins {hosts[0]/server/uplink}]
```

This selects a physical terminal already supplied by the server specification.
It cannot manufacture another terminal.

The rack-to-chip example places its eight computers explicitly:

```tcl
for {set i 0} {$i < 8} {incr i} {
    set cell [format {rack/servers[%d]/host} $i]
    set_property RT_RACK_U [expr {1+2*$i}] [get_cells $cell]
}
set_property RT_RACK_U 39 [get_cells {rack/tor_a_switch}]
set_property RT_RACK_U 40 [get_cells {rack/tor_b_switch}]
```

The 2U computer heights, 1U switch heights and 42U rack are illustrative
specification facts. Placement at those rack units does not supply all geometry
needed to establish cable reach. Missing geometry must remain unknown.

Use the [quickstart](../learning/getting-started.md) to validate and inspect the
result. For supported selectors and properties, consult the
[language contract](https://github.com/CompuTwin/computwin/blob/main/docs/contracts/verilog-design-conventions.md).
