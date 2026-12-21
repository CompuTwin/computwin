# Compute and leaf racks occupy consecutive slots in the compute row.
current_block scope_2 {
    for {set r 0} {$r < 8} {incr r} {
        set_property RT_POSITION_MM [list [expr {600*$r}] 0 0] [get_cells RACK_$r]
        set_property RT_POSITION_MM [list [expr {600*(8+$r)}] 0 0] [get_cells LEAF_RACK_$r]
    }
}

current_block scope_0 {
    for {set n 0} {$n < 4} {incr n} {
        set_property RT_RACK_U [expr {41-2*$n}] [get_cells node$n]
    }
}
current_block scope_1 {
    set_property RT_RACK_U 41 [get_cells leaf]
}
current_block scope_3 {
    set_property RT_RACK_U 41 [get_cells spine]
}

# The two spine rows have distinct authored positions in the hall.
current_block scope_4 {
    set_property RT_POSITION_MM {0 0 2400} [get_cells SPINE_RACK_0]
    set_property RT_POSITION_MM {600 0 2400} [get_cells SPINE_RACK_1]
}
current_block scope_6 {
    set_property RT_POSITION_MM {0 0 4800} [get_cells SPINE_RACK_0]
    set_property RT_POSITION_MM {600 0 4800} [get_cells SPINE_RACK_1]
}

create_network_domain plane0
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^DC/HALL/ROW_0/RACK_[0-7]/node[0-3]/p\[(0|2|4|6|8|10|12|14)\]$}] [get_domains plane0]
set_property RT_PLANE_FROM_DOMAIN [get_domains plane0] [create_plane plane0]
create_network_domain plane1
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^DC/HALL/ROW_0/RACK_[0-7]/node[0-3]/p\[(1|3|5|7|9|11|13|15)\]$}] [get_domains plane1]
set_property RT_PLANE_FROM_DOMAIN [get_domains plane1] [create_plane plane1]
set iso_c [create_contract backend_planes]; set_property RT_CONTRACT_PLANES [get_planes -glob plane*] $iso_c; set_property RT_CONTRACT_DISJOINT {switch cable} $iso_c
for {set r 0} {$r < 8} {incr r} {
    for {set n 0} {$n < 4} {incr n} {
        foreach pin {16 17} {
            set domain frontend_${r}_${n}_$pin
            create_network_domain $domain
            set_property RT_REACHABILITY_TERMINALS [get_pins [format {DC/HALL/ROW_0/RACK_%d/node%d/p[%d]} $r $n $pin]] [get_domains $domain]
        }
    }
}
