# Compute elevations count from the bottom. Each switch occupies two units in its 48U rack.
current_block rt_gb300_factory_compute_rack {
    set computers [llength [get_cells -regexp {^computers\[[0-9]+\]/unit$}]]
    for {set t 0} {$t < $computers} {incr t} {
        set_property RT_RACK_U [expr {$t < 8 ? 11+$t : 20+$t}] [get_cells [format {computers[%d]/unit} $t]]
    }
    set trays [llength [get_cells -regexp {^trays\[[0-9]+\]/unit$}]]
    for {set s 0} {$s < $trays} {incr s} {
        set_property RT_RACK_U [expr {19+$s}] [get_cells [format {trays[%d]/unit} $s]]
    }
}
current_block rt_gb300_factory_leaf_rack {
    set count [llength [get_cells -regexp {^leaves\[[0-9]+\]/unit$}]]
    for {set l 0} {$l < $count} {incr l} {
        set_property RT_RACK_U [expr {47-2*$l}] [get_cells [format {leaves[%d]/unit} $l]]
    }
}
current_block rt_gb300_factory_spine_rack {
    set count [llength [get_cells -regexp {^spines\[[0-9]+\]/unit$}]]
    for {set s 0} {$s < $count} {incr s} {
        set_property RT_RACK_U [expr {47-2*$s}] [get_cells [format {spines[%d]/unit} $s]]
    }
}

current_block rt_gb300_factory_compute_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/unit$}]]
    for {set k 0} {$k < $count} {incr k} {
        set rack [get_cells [format {racks[%d]/unit} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
    }
}

current_block rt_gb300_factory_leaf_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/unit$}]]
    for {set k 0} {$k < $count} {incr k} {
        set rack [get_cells [format {racks[%d]/unit} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
    }
}
current_block rt_gb300_factory_spine_row {
    set_property RT_ROW [current_block] [get_cells rack]
    set_property RT_POSITION_MM {0 0 0} [get_cells rack]
}
current_block rt_gb300_factory_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set r 0} {$r < $rows} {incr r} {
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] [get_cells [format {rows[%d]/row} $r]]
    }
    set_property RT_POSITION_MM [list 0 0 [expr {$rows*2400}]] [get_cells leaf_row]
    set planes [llength [get_cells -regexp {^planes\[[0-9]+\]/plane$}]]
    for {set p 0} {$p < $planes} {incr p} {
        set_property RT_POSITION_MM [list 0 0 [expr {($rows+1+$p)*2400}]] [get_cells [format {planes[%d]/plane/spine_row} $p]]
    }
}

# The two NIC faces alternate planes in pairs across each computer's eight uplinks.
foreach {plane indices} {0 {0|1|4|5} 1 {2|3|6|7}} {
    set members [get_pins -regexp [format {^DC/HALL/rows\[[0-9]+\]/row/racks\[[0-9]+\]/unit/computers\[[0-9]+\]/unit/uplink\[(%s)\]$} $indices]]
    set_property RT_REACHABILITY_TERMINALS $members [create_network_domain plane$plane]
}
