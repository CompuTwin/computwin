# Compute racks count U from the bottom; leaf and spine racks count from the top.
current_block rt_gb200r_compute_rack {
    set computers [llength [get_cells -regexp {^computers\[[0-9]+\]/unit$}]]
    for {set t 0} {$t < $computers} {incr t} {
        set_property RT_RACK_U [expr {$t < 8 ? 11+$t : 20+$t}] [get_cells [format {computers[%d]/unit} $t]]
    }
    set trays [llength [get_cells -regexp {^trays\[[0-9]+\]/unit$}]]
    for {set s 0} {$s < $trays} {incr s} {
        set_property RT_RACK_U [expr {19+$s}] [get_cells [format {trays[%d]/unit} $s]]
    }
    set_property RT_RACK_U 43 [get_cells panel]
}
current_block rt_gb200r_leaf_rack {
    set panel_u 16
    set_property RT_RACK_U [expr {49-$panel_u}] [get_cells panel]
    set leaves [llength [get_cells -regexp {^leaves\[[0-9]+\]/unit$}]]
    for {set l 0} {$l < $leaves} {incr l} {
        set_property RT_RACK_U [expr {48-$panel_u-$l}] [get_cells [format {leaves[%d]/unit} $l]]
    }
}
current_block rt_gb200r_spine_rack {
    set spines [llength [get_cells -regexp {^spines\[[0-9]+\]/unit$}]]
    for {set s 0} {$s < $spines} {incr s} {
        set_property RT_RACK_U [expr {48-$s}] [get_cells [format {spines[%d]/unit} $s]]
    }
}

current_block rt_gb200r_row {
    set slot 0
    foreach collection {racks leaf_racks} {
        set count [llength [get_cells -regexp [format {^%s\[[0-9]+\]/unit$} $collection]]]
        for {set k 0} {$k < $count} {incr k} {
            set rack [get_cells [format {%s[%d]/unit} $collection $k]]
            set_property RT_ROW [current_block] $rack
            set_property RT_POSITION_MM [list [expr {$slot*600}] 0 0] $rack
            incr slot
        }
    }
}
current_block rt_gb200r_spine_row {
    set_property RT_ROW [current_block] [get_cells rack]
    set_property RT_POSITION_MM {0 0 0} [get_cells rack]
}
current_block rt_gb200r_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set r 0} {$r < $rows} {incr r} {
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] [get_cells [format {rows[%d]/row} $r]]
    }
    set planes [llength [get_cells -regexp {^planes\[[0-9]+\]/plane$}]]
    for {set p 0} {$p < $planes} {incr p} {
        set_property RT_POSITION_MM [list 0 0 [expr {($rows+$p)*2400}]] [get_cells [format {planes[%d]/plane/spine_row} $p]]
    }
}

# Each named plane uses a consecutive pair of computer uplinks.
foreach p {0 1 2 3} {
    set first [expr {2*$p}]
    set last [expr {$first+1}]
    set members [get_pins -regexp [format {^DC/HALL/rows\[[0-9]+\]/row/racks\[[0-9]+\]/unit/computers\[[0-9]+\]/unit/uplink\[(%d|%d)\]$} $first $last]]
    set_property RT_REACHABILITY_TERMINALS $members [create_network_domain plane$p]
}
