# Compute elevations count from the bottom. The 48U switch racks count from the top.
current_block rt_gb200r_aria_compute_rack {
    set computers [llength [get_cells -regexp {^computers\[[0-9]+\]/unit$}]]
    for {set t 0} {$t < $computers} {incr t} {
        set_property RT_RACK_U [expr {$t < 8 ? 11+$t : 20+$t}] [get_cells [format {computers[%d]/unit} $t]]
    }
    set trays [llength [get_cells -regexp {^trays\[[0-9]+\]/unit$}]]
    for {set s 0} {$s < $trays} {incr s} {
        set_property RT_RACK_U [expr {19+$s}] [get_cells [format {trays[%d]/unit} $s]]
    }
}
current_block rt_gb200r_aria_leaf_rack {
    set_property RT_RACK_U 46 [get_cells panel]
    set count [llength [get_cells -regexp {^leaves\[[0-9]+\]/unit$}]]
    for {set l 0} {$l < $count} {incr l} {
        set_property RT_RACK_U [expr {44-2*$l}] [get_cells [format {leaves[%d]/unit} $l]]
    }
}
current_block rt_gb200r_aria_spine_rack {
    set_property RT_RACK_U 46 [get_cells panel]
    set count [llength [get_cells -regexp {^spines\[[0-9]+\]/unit$}]]
    for {set s 0} {$s < $count} {incr s} {
        set_property RT_RACK_U [expr {44-2*$s}] [get_cells [format {spines[%d]/unit} $s]]
    }
}

current_block rt_gb200r_aria_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/unit$}]]
    for {set k 0} {$k < $count} {incr k} {
        set rack [get_cells [format {racks[%d]/unit} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
    }
    set width $count
    set count [llength [get_cells -regexp {^leaf_planes\[[0-9]+\]/plane$}]]
    for {set k 0} {$k < $count} {incr k} {
        set rack [get_cells [format {leaf_planes[%d]/plane/rack} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {($width+$k)*600}] 0 0] $rack
    }
}
current_block rt_gb200r_aria_spine_row {
    set_property RT_ROW [current_block] [get_cells rack]
    set_property RT_POSITION_MM {0 0 0} [get_cells rack]
}
current_block rt_gb200r_aria_hall {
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
