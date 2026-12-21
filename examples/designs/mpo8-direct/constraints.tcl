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
current_block rt_wp_mpo_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set r 0} {$r < $count} {incr r} {
        set rack [get_cells [format {racks[%d]/rack} $r]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$r*600}] 0 0] $rack
    }
    set leaves [llength [get_cells -regexp {^leaf_racks\[[0-9]+\]/rack$}]]
    for {set i 0} {$i < $leaves} {incr i} {
        set rack [get_cells [format {leaf_racks[%d]/rack} $i]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {($count+$i)*600}] 0 0] $rack
    }
}
current_block rt_wp_spine_row {
    set rack [get_cells {racks[0]/rack}]
    set_property RT_ROW [current_block] $rack
    set_property RT_POSITION_MM {0 0 0} $rack
}
current_block rt_wp_mpo_hall {
    set_property RT_POSITION_MM {0 0 2400} [get_cells spine_row]
}
