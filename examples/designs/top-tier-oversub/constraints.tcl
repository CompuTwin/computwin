# The compute racks use bottom-up U numbering and a 600 mm rack pitch.
current_block rt_eval_compute_rack {
    set_property RT_RACK_U 1 [get_cells panel]
    set count [llength [get_cells -regexp {^nodes\[[0-9]+\]/node$}]]
    for {set n 0} {$n < $count} {incr n} {
        set_property RT_RACK_U [expr {42-$n}] [get_cells [format {nodes[%d]/node} $n]]
    }
}
current_block rt_eval_leaf_rack {
    set_property RT_RACK_U 42 [get_cells panel]
    set_property RT_RACK_U 41 [get_cells leaf]
}
current_block rt_eval_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}
current_block rt_top_tier_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set r 0} {$r < $count} {incr r} {
        set rack [get_cells [format {racks[%d]/rack} $r]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$r*600}] 0 0] $rack
    }
    set leaves [llength [get_cells -regexp {^leaves\[[0-9]+\]/rack$}]]
    for {set l 0} {$l < $leaves} {incr l} {
        set rack [get_cells [format {leaves[%d]/rack} $l]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {($count+$l)*600}] 0 0] $rack
    }
}
current_block rt_eval_spine_row {
    set count [llength [get_cells -regexp {^spines\[[0-9]+\]/rack$}]]
    for {set s 0} {$s < $count} {incr s} {
        set rack [get_cells [format {spines[%d]/rack} $s]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$s*600}] 0 0] $rack
    }
}
current_block rt_top_tier_hall {
    set_property RT_POSITION_MM {0 0 2400} [get_cells spine_row]
}
