# Convert each top-down source elevation to its bottom-up start unit in the rack.
current_block rt_dgx_superpod_compute_rack {
    set_property RT_RACK_U 1 [get_cells panel]
    for {set c 0} {$c < 4} {incr c} {
        set_property RT_RACK_U [expr {42-$c}] [get_cells [format {computers[%d]/unit} $c]]
    }
    for {set s 0} {$s < 16} {incr s} {
        set_property RT_RACK_U [expr {38-$s}] [get_cells [format {trays[%d]/unit} $s]]
    }
}
current_block rt_dgx_superpod_leaf_rack {
    set_property RT_RACK_U 37 [get_cells panel]
    for {set l 0} {$l < 8} {incr l} {
        set_property RT_RACK_U [expr {36-$l}] [get_cells [format {leaves[%d]/unit} $l]]
    }
}
current_block rt_dgx_superpod_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}

current_block rt_dgx_superpod_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/unit$}]]
    for {set k 0} {$k < $count} {incr k} {
        set rack [get_cells [format {racks[%d]/unit} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
    }
    set_property RT_ROW [current_block] [get_cells leaf]
    set_property RT_POSITION_MM [list [expr {$count*600}] 0 0] [get_cells leaf]
}
current_block rt_dgx_superpod_spine_row {
    set_property RT_ROW [current_block] [get_cells rack]
    set_property RT_POSITION_MM {0 0 0} [get_cells rack]
}
current_block rt_dgx_superpod_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set r 0} {$r < $rows} {incr r} {
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] [get_cells [format {rows[%d]/row} $r]]
    }
    for {set p 0} {$p < 8} {incr p} {
        set row [get_cells [format {planes[%d]/plane/spine_row} $p]]
        set_property RT_POSITION_MM [list 0 0 [expr {($rows+$p)*2400}]] $row
    }
}

# The eight public planes each span all compute racks at the same NIC index.
for {set p 0} {$p < 8} {incr p} {
    set domain [create_network_domain plane$p]
    set pins [get_pins -regexp [format {^DC/HALL/rows\[[0-9]+\]/row/racks\[[0-9]+\]/unit/computers\[[0-9]+\]/unit/uplink\[%d\]$} $p]]
    set_property RT_REACHABILITY_TERMINALS $pins $domain
}
