# Rack elevations are in U. Each rack position is relative to its row, in millimeters.
current_block rt_mixed_enterprise_compute_rack {
    set_property RT_RACK_U 40 [get_cells panel]
    set count [llength [get_cells -regexp {^large\[[0-9]+\]/node$}]]
    for {set n 0} {$n < $count} {incr n} {
        set_property RT_RACK_U [expr {9+4*$n}] [get_cells [format {large[%d]/node} $n]]
    }
    set count [llength [get_cells -regexp {^small\[[0-9]+\]/node$}]]
    for {set n 0} {$n < $count} {incr n} {
        set_property RT_RACK_U [expr {1+$n}] [get_cells [format {small[%d]/node} $n]]
    }
}
current_block rt_mixed_enterprise_leaf_rack {
    set_property RT_RACK_U 42 [get_cells panel]
    set_property RT_RACK_U 41 [get_cells leaf]
}
current_block rt_mixed_enterprise_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}

current_block rt_mixed_enterprise_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set k 0} {$k < $count} {incr k} {
        set rack [get_cells [format {racks[%d]/rack} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
    }
    set width $count
    set count [llength [get_cells -regexp {^leaves\[[0-9]+\]/rack$}]]
    for {set k 0} {$k < $count} {incr k} {
        set rack [get_cells [format {leaves[%d]/rack} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {($width+$k)*600}] 0 0] $rack
    }
}
current_block rt_mixed_enterprise_spine_row {
    set_property RT_ROW [current_block] [get_cells rack]
    set_property RT_POSITION_MM {0 0 0} [get_cells rack]
}
current_block rt_mixed_enterprise_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set r 0} {$r < $rows} {incr r} {
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] [get_cells [format {rows[%d]/row} $r]]
    }
    set_property RT_POSITION_MM {0 0 2400} [get_cells spine_row]
}

# Keep the fabric domain shared by the large and small hosts.
set members [get_pins -regexp {^DC/HALL/rows\[0\]/row/racks\[[0-9]+\]/rack/(large|small)\[[0-9]+\]/node/p$}]
set_property RT_REACHABILITY_TERMINALS $members [create_network_domain fabric]
