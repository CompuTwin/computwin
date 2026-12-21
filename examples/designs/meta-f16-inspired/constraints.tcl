# Rack coordinates and device elevations from the authored source.
current_block rt_meta_f16_compute_rack {
    set count [llength [get_cells -regexp {^nodes\[[0-9]+\]/unit$}]]
    for {set n 0} {$n < $count} {incr n} {
        set_property RT_RACK_U [expr {41-2*$n}] [get_cells [format {nodes[%d]/unit} $n]]
    }
}
current_block rt_meta_f16_leaf_rack {
    set count [llength [get_cells -regexp {^leaves\[[0-9]+\]/unit$}]]
    for {set l 0} {$l < $count} {incr l} {
        set_property RT_RACK_U [expr {42-$l}] [get_cells [format {leaves[%d]/unit} $l]]
    }
}
current_block rt_meta_f16_spine_rack {
    set count [llength [get_cells -regexp {^spines\[[0-9]+\]/unit$}]]
    for {set s 0} {$s < $count} {incr s} {
        set_property RT_RACK_U [expr {42-$s}] [get_cells [format {spines[%d]/unit} $s]]
    }
}
current_block rt_meta_f16_row {
    set width [llength [get_cells -regexp {^racks\[[0-9]+\]/unit$}]]
    set leaves [llength [get_cells -regexp {^leaf_racks\[[0-9]+\]/unit$}]]
    foreach {bank start count} [list racks 0 $width leaf_racks $width $leaves] {
        for {set j 0} {$j < $count} {incr j} {
            set rack [get_cells [format {%s[%d]/unit} $bank $j]]
            set_property RT_ROW [current_block] $rack
            set_property RT_POSITION_MM [list [expr {($start+$j)*600}] 0 0] $rack
        }
    }
}
current_block rt_meta_f16_spine_row {
    set_property RT_ROW [current_block] [get_cells rack]
    set_property RT_POSITION_MM {0 0 0} [get_cells rack]
}
current_block rt_meta_f16_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set r 0} {$r < $rows} {incr r} {
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] [get_cells [format {rows[%d]/row} $r]]
    }
    for {set p 0} {$p < 16} {incr p} {
        set_property RT_POSITION_MM [list 0 0 [expr {($rows+$p)*2400}]] [get_cells [format {planes[%d]/plane/spine_row} $p]]
    }
}

# The public domain names address each logical plane across all compute rows.
for {set p 0} {$p < 16} {incr p} {
    set members [get_pins -regexp [format {^DC/HALL/rows\[[0-9]+\]/row/racks\[[0-9]+\]/unit/nodes\[[0-9]+\]/unit/p\[%d\]$} $p]]
    create_network_domain plane$p
    set_property RT_REACHABILITY_TERMINALS $members [get_domains plane$p]
}
