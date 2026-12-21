# Racks use bottom-up start units. The spine row sits 2400 mm behind the compute row.
current_block rt_cutsheet_co_compute_rack {
    set count [llength [get_cells -regexp {^nodes\[[0-9]+\]/node$}]]
    for {set c 0} {$c < $count} {incr c} {
        set_property RT_RACK_U [expr {41-2*$c}] [get_cells [format {nodes[%d]/node} $c]]
    }
}

current_block rt_cutsheet_co_leaf_rack {
    set_property RT_RACK_U 42 [get_cells leaf]
}

current_block rt_cutsheet_co_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}

current_block rt_cutsheet_co_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set i 0} {$i < $count} {incr i} {
        set rack [get_cells [format {racks[%d]/rack} $i]]
        set leaf [get_cells [format {leaves[%d]/rack} $i]]
        set_property RT_ROW [current_block] $rack
        set_property RT_ROW [current_block] $leaf
        set_property RT_POSITION_MM [list [expr {$i*600}] 0 0] $rack
        set_property RT_POSITION_MM [list [expr {($count+$i)*600}] 0 0] $leaf
    }
}

current_block rt_cutsheet_co_spine_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set i 0} {$i < $count} {incr i} {
        set rack [get_cells [format {racks[%d]/rack} $i]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$i*600}] 0 0] $rack
    }
}

current_block rt_cutsheet_co_hall {
    set_property RT_POSITION_MM {0 0 2400} [get_cells spine_row]
}
