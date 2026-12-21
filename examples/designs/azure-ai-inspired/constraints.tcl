# Native U1 is at the bottom of each rack.
current_block rt_azure_compute_rack {
    for {set c 0} {$c < 8} {incr c} {
        set_property RT_RACK_U [expr {42-$c}] [get_cells [format {computers[%d]/unit} $c]]
        set_property RT_RACK_U [expr {34-$c}] [get_cells [format {trays[%d]/unit} $c]]
    }
    set_property RT_RACK_U 25 [get_cells panel]
}
current_block rt_azure_leaf_rack {
    set positions [llength [get_pins -regexp {^panel/front\[[0-9]+\]$}]]
    set height [expr {($positions+23)/24}]
    set_property RT_RACK_U [expr {43-$height}] [get_cells panel]
    set leaves [llength [get_cells -regexp {^leaves\[[0-9]+\]/unit$}]]
    for {set l 0} {$l < $leaves} {incr l} {
        set_property RT_RACK_U [expr {42-$height-$l}] [get_cells [format {leaves[%d]/unit} $l]]
    }
}
current_block rt_azure_spine_rack {
    set count [llength [get_cells -regexp {^spines\[[0-9]+\]/unit$}]]
    for {set s 0} {$s < $count} {incr s} {
        set_property RT_RACK_U [expr {42-$s}] [get_cells [format {spines[%d]/unit} $s]]
    }
}
current_block rt_azure_compute_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/unit$}]]
    for {set j 0} {$j < $count} {incr j} {
        set rack [get_cells [format {racks[%d]/unit} $j]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$j*600}] 0 0] $rack
    }
    # The leaf's downlink bank spans the full row, including any unoccupied slots.
    set width [expr {[llength [get_pins -regexp {^leaf/down\[[0-9]+\]$}]]/32}]
    set_property RT_ROW [current_block] [get_cells leaf]
    set_property RT_POSITION_MM [list [expr {$width*600}] 0 0] [get_cells leaf]
}
current_block rt_azure_spine_row {
    set_property RT_ROW [current_block] [get_cells rack]
    set_property RT_POSITION_MM {0 0 0} [get_cells rack]
}
current_block rt_azure_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set r 0} {$r < $rows} {incr r} {
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] [get_cells [format {rows[%d]/row} $r]]
    }
    for {set p 0} {$p < 4} {incr p} {
        set_property RT_POSITION_MM [list 0 0 [expr {($rows+$p)*2400}]] [get_cells [format {planes[%d]/plane/spine_row} $p]]
    }
}

for {set p 0} {$p < 4} {incr p} {
    set domain [create_network_domain plane$p]
    set pins [get_pins -regexp [format {^DC/HALL/rows\[[0-9]+\]/row/racks\[[0-9]+\]/unit/computers\[[0-9]+\]/unit/uplink\[%d\]$} $p]]
    set_property RT_REACHABILITY_TERMINALS $pins $domain
}
