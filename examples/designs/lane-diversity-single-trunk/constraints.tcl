current_block rt_single_trunk_compute_rack {
    set_property RT_RACK_U 1 [get_cells panel]
    set nodes [llength [get_cells -regexp {^nodes\[[0-9]+\]/unit$}]]
    for {set n 0} {$n < $nodes} {incr n} {
        set_property RT_RACK_U [expr {41-2*$n}] [get_cells [format {nodes[%d]/unit} $n]]
    }
}
current_block rt_single_trunk_leaf_rack {
    set_property RT_RACK_U 42 [get_cells panel]
    set_property RT_RACK_U 41 [get_cells leaf]
}
current_block rt_single_trunk_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}

current_block rt_single_trunk_row {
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
current_block rt_single_trunk_spine_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set s 0} {$s < $count} {incr s} {
        set rack [get_cells [format {racks[%d]/rack} $s]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$s*600}] 0 0] $rack
    }
}
current_block rt_single_trunk_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set w 0} {$w < $rows} {incr w} {
        set_property RT_POSITION_MM [list 0 0 [expr {$w*2400}]] [get_cells [format {rows[%d]/row} $w]]
    }
    set_property RT_POSITION_MM [list 0 0 [expr {$rows*2400}]] [get_cells spine_row]
}

set row {DC/HALL/rows[0]/row}
set count [llength [get_cells -regexp {^DC/HALL/rows\[0\]/row/racks\[[0-9]+\]/rack$}]]
set members {}
for {set r 0} {$r < $count} {incr r} {
    for {set n 0} {$n < 16} {incr n} {
        set pin [get_pins [format {%s/racks[%d]/rack/nodes[%d]/unit/p} $row $r $n]]
        lappend members {*}$pin
    }
}
create_network_domain fabric
set_property RT_REACHABILITY_TERMINALS $members [get_domains fabric]
