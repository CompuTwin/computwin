current_block b200_rack {
    set nodes [get_cells -regexp {^hosts\[[0-9]+\]/node$}]
    for {set i 0} {$i < [llength $nodes]} {incr i} {
        set_property RT_RACK_U [expr {1+10*$i}] [get_cells [format {hosts[%d]/node} $i]]
    }
}
current_block b200_network_rack {
    for {set i 0} {$i < 8} {incr i} {
        set_property RT_RACK_U [expr {1+$i}] [get_cells [format {rails[%d]/edge_switch} $i]]
    }
    for {set i 0} {$i < 4} {incr i} {
        set_property RT_RACK_U [expr {10+$i}] [get_cells [format {cores[%d]/core} $i]]
    }
    set_property RT_RACK_U 15 [get_cells {managers[0]/peer}]
    set_property RT_RACK_U 17 [get_cells {managers[1]/peer}]
}
current_block b200_su {
    set_property RT_POSITION_MM {2800 0 3000} [get_cells network]
    for {set r 0} {$r < 8} {incr r} {
        set_property RT_POSITION_MM [list [expr {800*$r}] 0 0] [get_cells [format {racks[%d]/rack} $r]]
    }
}
# 31 * 14.3 kW, input maximum. Excludes UFM and switches.
set computers [get_cells -regexp {^unit/racks\[[0-7]\]/rack/hosts\[[0-3]\]/node$}]
set_property RT_POWER_MEMBERS $computers [get_cells unit]
set_property RT_MAX_POWER_MILLIWATTS 443300000 [get_cells unit]
set fabric [create_network_domain compute]
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^unit/(racks\[[0-7]\]/rack/hosts\[[0-3]\]/node|network/managers\[[01]\]/peer)/p\[[0-7]\]$}] $fabric
set_property RT_MAX_HOP_COUNT 10 $fabric
