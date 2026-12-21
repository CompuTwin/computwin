# Both explicitly authored ToR heights fit: 1U or 2U at U39 and U41.
current_block rt_computer_rack {
    for {set i 0} {$i < 8} {incr i} {
        set cell [format {servers[%d]/host} $i]
        set_property RT_RACK_U [expr {1+2*$i}] [get_cells $cell]
    }
    set_property RT_RACK_U 39 [get_cells {tor_a_switch}]
    set_property RT_RACK_U 41 [get_cells {tor_b_switch}]
    set_property RT_PHYSICAL_PORT nic0 [get_pins {servers[0]/host/uplink[0]}]

    # Exact target collection; finite HDL profiles choose the permitted specification.
    set tors [concat [get_cells {tor_a_switch}] [get_cells {tor_b_switch}]]
    set_property RT_ALLOWED_DEVICES {illustrative.tor32.v1 illustrative.tor32.roomy.v1} $tors
    set_property RT_PREFERRED_DEVICE {illustrative.tor32.roomy.v1 illustrative.tor32.v1} $tors
}
