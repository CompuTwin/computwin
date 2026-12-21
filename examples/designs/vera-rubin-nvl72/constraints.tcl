# Configured positions in millimeters. No claim about the building or tray elevations.
current_block vr_su {
    set n [llength [get_cells -regexp {^compute\[[0-9]+\]/rack$}]]
    for {set i 0} {$i < $n} {incr i} {
        set_property RT_POSITION_MM [list [expr {1000*$i}] 0 0] [get_cells [format {compute[%d]/rack} $i]]
    }
    set_property RT_POSITION_MM {0 0 3000} [get_cells {planes[0]/rack}]
    set_property RT_POSITION_MM {2000 0 3000} [get_cells {planes[1]/rack}]
}

# One independent network per NVSwitch ASIC. Each of the 18 hosts exports
# one port per GPU for ASIC a. A path has two links and two forwarding edges.
current_block vr_rack {
    for {set a 0} {$a < 36} {incr a} {
        set d [create_network_domain asic$a]
        set ports [format {%d|%d|%d|%d} $a [expr {$a+36}] [expr {$a+72}] [expr {$a+108}]]
        set members [get_pins -regexp [format {^hosts\[[0-9]+\]/node/nv\[(%s)\]$} $ports]]
        set_property RT_REACHABILITY_TERMINALS $members $d
        set_property RT_MAX_HOP_COUNT 4 $d
    }
}

# Each GPU has a port on each plane. The two planes never share a switch or a cable.
foreach {p positions} {0 {0|2|4|6} 1 {1|3|5|7}} {
    set d [create_network_domain plane$p]
    set members [get_pins -regexp [format {^unit/compute\[[0-9]+\]/rack/hosts\[[0-9]+\]/node/nic\[(%s)\]$} $positions]]
    set_property RT_REACHABILITY_TERMINALS $members $d
    set_property RT_MAX_HOP_COUNT 10 $d
    set_property RT_PLANE_FROM_DOMAIN $d [create_plane plane$p]
}
set separation [create_contract scale_out]
set_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $separation
set_property RT_CONTRACT_DISJOINT {switch cable} $separation
