current_block rt_breakout_compute_rack {
    set_property RT_RACK_U 1 [get_cells panel]
    set nodes [llength [get_cells -regexp {^nodes\[[0-9]+\]/unit$}]]
    for {set n 0} {$n < $nodes} {incr n} {
        set_property RT_RACK_U [expr {41-2*$n}] [get_cells [format {nodes[%d]/unit} $n]]
    }
}
current_block rt_breakout_leaf_rack {
    # Each installed patch occupies one panel position, with 24 positions per U.
    set positions [llength [get_cells -regexp {^patches\[[0-9]+\]/cable$}]]
    set height [expr {($positions+23)/24}]
    set_property RT_RACK_U [expr {43-$height}] [get_cells panel]
    set_property RT_RACK_U [expr {42-$height}] [get_cells leaf]
}
current_block rt_breakout_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}

current_block rt_breakout_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set r 0} {$r < $count} {incr r} {
        set rack [get_cells [format {racks[%d]/rack} $r]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$r*600}] 0 0] $rack
    }
    set planes [llength [get_cells -regexp {^planes\[[0-9]+\]/plane$}]]
    set column $count
    for {set p 0} {$p < $planes} {incr p} {
        set rack [get_cells [format {planes[%d]/plane/leaves[0]/rack} $p]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$column*600}] 0 0] $rack
        incr column
    }
}
current_block rt_breakout_spine_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set s 0} {$s < $count} {incr s} {
        set rack [get_cells [format {racks[%d]/rack} $s]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$s*600}] 0 0] $rack
    }
}
current_block rt_breakout_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set w 0} {$w < $rows} {incr w} {
        set_property RT_POSITION_MM [list 0 0 [expr {$w*2400}]] [get_cells [format {rows[%d]/row} $w]]
    }
    set planes [llength [get_cells -regexp {^planes\[[0-9]+\]/plane$}]]
    for {set p 0} {$p < $planes} {incr p} {
        set row [get_cells [format {planes[%d]/plane/spine_row} $p]]
        set_property RT_POSITION_MM [list 0 0 [expr {($rows+$p)*2400}]] $row
    }
}

set row {DC/HALL/rows[0]/row}
set count [llength [get_cells -regexp {^DC/HALL/rows\[0\]/row/racks\[[0-9]+\]/rack$}]]
for {set p 0} {$p < 2} {incr p} {
    set members {}
    for {set r 0} {$r<$count} {incr r} {
        for {set n 0} {$n<16} {incr n} {
            lappend members {*}[get_pins [format {%s/racks[%d]/rack/nodes[%d]/unit/p[%d]} $row $r $n $p]]
        }
    }
    create_network_domain plane$p
    set_property RT_REACHABILITY_TERMINALS $members [get_domains plane$p]
}
