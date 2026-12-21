current_block rt_wp_compute_rack {
    set_property RT_RACK_U 1 [get_cells pp1]
    set count [llength [get_cells -regexp {^nodes\[[0-9]+\]/node$}]]
    for {set i 0} {$i < $count} {incr i} {
        set node [get_cells [format {nodes[%d]/node} $i]]
        set_property RT_RACK_U [expr {42-$i}] $node
    }
}
current_block rt_wp_leaf_rack {
    set_property RT_RACK_U 42 [get_cells pp1]
    set_property RT_RACK_U 41 [get_cells leaf]
}
current_block rt_wp_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}
current_block rt_wp_custom_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set r 0} {$r < $count} {incr r} {
        set rack [get_cells [format {racks[%d]/rack} $r]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$r*600}] 0 0] $rack
    }
    set planes [llength [get_cells -regexp {^planes\[[0-9]+\]/plane$}]]
    for {set p 0} {$p < $planes} {incr p} {
        for {set i 0} {$i < 2} {incr i} {
            set rack [get_cells [format {planes[%d]/plane/leaf_racks[%d]/rack} $p $i]]
            set_property RT_ROW [current_block] $rack
            set_property RT_POSITION_MM [list [expr {($count+$p*2+$i)*600}] 0 0] $rack
        }
    }
}
current_block rt_wp_spine_row {
    set rack [get_cells {racks[0]/rack}]
    set_property RT_ROW [current_block] $rack
    set_property RT_POSITION_MM {0 0 0} $rack
}
current_block rt_wp_custom_hall {
    set planes [llength [get_cells -regexp {^planes\[[0-9]+\]/plane$}]]
    for {set p 0} {$p < $planes} {incr p} {
        set row [get_cells [format {planes[%d]/plane/spine_row} $p]]
        set_property RT_POSITION_MM [list 0 0 [expr {($p+1)*2400}]] $row
    }
}

# Each named plane uses the corresponding NIC on every computer.
for {set p 0} {$p < 2} {incr p} {
    set members {}
    for {set r 0} {$r < 2} {incr r} {
        for {set c 0} {$c < 4} {incr c} {
            set port [format {DC/HALL/rows[0]/row/racks[%d]/rack/nodes[%d]/node/p[%d]} $r $c $p]
            lappend members {*}[get_pins $port]
        }
    }
    create_network_domain plane$p
    set_property RT_REACHABILITY_TERMINALS $members [get_domains plane$p]
    set_property RT_PLANE_FROM_DOMAIN [get_domains plane$p] [create_plane plane$p]
}
set isolation [create_contract independent_planes]
set_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $isolation
set_property RT_CONTRACT_DISJOINT {switch cable} $isolation
set_property RT_CONTRACT_MIN_PLANES 1 $isolation
