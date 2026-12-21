# Explicit baseline placement: eight 2U computers plus two 1U ToR switches = 18U.
current_block rt_computer_rack {
    for {set i 0} {$i < 8} {incr i} {
        set cell [format {servers[%d]/host} $i]
        set_property RT_RACK_U [expr {1+2*$i}] [get_cells $cell]
    }
    set_property RT_RACK_U 39 [get_cells {tor_a_switch}]
    set_property RT_RACK_U 40 [get_cells {tor_b_switch}]
    set_property RT_PHYSICAL_PORT nic0 [get_pins {servers[0]/host/uplink[0]}]
}
