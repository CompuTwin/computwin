current_block rt_fanout_compute_rack {
    set_property RT_RACK_U 1 [get_cells panel]
    set nodes [llength [get_cells -regexp {^nodes\[[0-9]+\]/unit$}]]
    for {set n 0} {$n < $nodes} {incr n} {
        set_property RT_RACK_U [expr {41-2*$n}] [get_cells [format {nodes[%d]/unit} $n]]
    }
}
current_block rt_fanout_leaf_rack {
    set_property RT_RACK_U 41 [get_cells panel]
    set_property RT_RACK_U 40 [get_cells leaf]
}
current_block rt_fanout_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}

current_block rt_fanout_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set r 0} {$r < $count} {incr r} {
        set rack [get_cells [format {racks[%d]/rack} $r]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$r*600}] 0 0] $rack
    }
    set planes [llength [get_cells -regexp {^planes\[[0-9]+\]/plane$}]]
    set column $count
    for {set p 0} {$p < $planes} {incr p} {
        for {set l 0} {$l < 2} {incr l} {
            set rack [get_cells [format {planes[%d]/plane/leaves[%d]/rack} $p $l]]
            set_property RT_ROW [current_block] $rack
            set_property RT_POSITION_MM [list [expr {$column*600}] 0 0] $rack
            incr column
        }
    }
}
current_block rt_fanout_spine_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set s 0} {$s < $count} {incr s} {
        set rack [get_cells [format {racks[%d]/rack} $s]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$s*600}] 0 0] $rack
    }
}
current_block rt_fanout_hall {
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

for {set p 0} {$p < 8} {incr p} {
    set members {}
    for {set w 0} {$w<2} {incr w} {
        for {set r 0} {$r<4} {incr r} {
            for {set n 0} {$n<16} {incr n} {
                lappend members {*}[get_pins [format {DC/HALL/rows[%d]/row/racks[%d]/rack/nodes[%d]/unit/p[%d]} $w $r $n $p]]
            }
        }
    }
    create_network_domain plane$p
    set_property RT_REACHABILITY_TERMINALS $members [get_domains plane$p]
}
