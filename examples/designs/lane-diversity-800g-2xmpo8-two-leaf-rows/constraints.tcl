# The compute, leaf and spine racks own their bottom-up elevations.
current_block rt_lane800_compute_rack {
    set_property RT_RACK_U 42 [get_cells panel]
    set_property RT_RACK_U 41 [get_cells node0]
}
current_block rt_lane800_leaf_rack {
    set_property RT_RACK_U 42 [get_cells panel]
    set_property RT_RACK_U 41 [get_cells leaf]
}
current_block rt_lane800_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}

current_block rt_lane800_row {
    set rack [get_cells {racks[0]/rack}]
    set_property RT_POSITION_MM {0 0 0} $rack
    set_property RT_ROW [current_block] $rack
}
current_block rt_lane800_leaf_row {
    set column 0
    for {set p 0} {$p < 8} {incr p} {
        set plane [get_cells [format {planes[%d]/plane} $p]]
        if {![llength $plane]} {continue}
        set_property RT_POSITION_MM [list [expr {$column*600}] 0 0] $plane
        set rack [get_cells [format {planes[%d]/plane/leaves[0]/rack} $p]]
        set_property RT_ROW [current_block] $rack
        incr column
    }
}
current_block rt_lane800_leaf_plane {
    set_property RT_POSITION_MM {0 0 0} [get_cells {leaves[0]/rack}]
}
current_block rt_lane800_spine_row {
    set rack [get_cells {racks[0]/rack}]
    set_property RT_POSITION_MM {0 0 0} $rack
    set_property RT_ROW [current_block] $rack
}
current_block rt_lane800_split_hall {
    set_property RT_POSITION_MM {0 0 2400} [get_cells LEAF_ROW_0]
    set_property RT_POSITION_MM {0 0 4800} [get_cells LEAF_ROW_1]
    for {set p 0} {$p < 8} {incr p} {
        set row [get_cells [format {planes[%d]/plane/spine_row} $p]]
        set_property RT_POSITION_MM [list 0 0 [expr {2400*($p+3)}]] $row
    }
}

# Lane p is the sole public endpoint of plane p.
for {set p 0} {$p < 8} {incr p} {
    set domain [create_network_domain plane$p]
    set pin [get_pins [format {DC/HALL/rows[0]/row/racks[0]/rack/node0/p[%d]} $p]]
    set_property RT_REACHABILITY_TERMINALS $pin $domain
}
