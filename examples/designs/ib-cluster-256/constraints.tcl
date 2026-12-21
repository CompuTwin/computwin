# Rack positions are relative to each row. Each named rail keeps its own NIC ports.
current_block rt_ib64_compute_rack {
    set_property RT_RACK_U 42 [get_cells pp1]
    set count [llength [get_cells -regexp {^nodes\[[0-9]+\]/node$}]]
    for {set n 0} {$n < $count} {incr n} {
        set_property RT_RACK_U [expr {40-2*$n}] [get_cells [format {nodes[%d]/node} $n]]
    }
}
current_block rt_ib64_leaf_rack {
    set_property RT_RACK_U 41 [get_cells pp1]
    set_property RT_RACK_U 40 [get_cells leaf]
}
current_block rt_ib64_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}
current_block rt_ib64_core_rack {
    set_property RT_RACK_U 42 [get_cells core]
}

current_block rt_ib64_compute_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set k 0} {$k < $count} {incr k} {
        set rack [get_cells [format {racks[%d]/rack} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
    }
    set slot $count
    set planes [llength [get_cells -regexp {^planes\[[0-9]+\]/plane$}]]
    for {set p 0} {$p < $planes} {incr p} {
        for {set k 0} {1} {incr k} {
            set rack [get_cells [format {planes[%d]/plane/racks[%d]/rack} $p $k]]
            if {![llength $rack]} {break}
            set_property RT_ROW [current_block] $rack
            set_property RT_POSITION_MM [list [expr {$slot*600}] 0 0] $rack
            incr slot
        }
    }
}
current_block rt_ib64_spine_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set k 0} {$k < $count} {incr k} {
        set rack [get_cells [format {racks[%d]/rack} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
    }
}
current_block rt_ib64_core_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set k 0} {$k < $count} {incr k} {
        set rack [get_cells [format {racks[%d]/rack} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
    }
}
current_block rt_ib64_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set r 0} {$r < $rows} {incr r} {
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] [get_cells [format {rows[%d]/row} $r]]
    }
    set planes [llength [get_cells -regexp {^planes\[[0-9]+\]/plane$}]]
    for {set p 0} {$p < $planes} {incr p} {
        set spine [get_cells [format {planes[%d]/plane/spine_row} $p]]
        set_property RT_POSITION_MM [list 0 0 [expr {($rows+$p)*2400}]] $spine
        set core [get_cells [format {planes[%d]/plane/with_core/core_row} $p]]
        if {[llength $core]} {
            set_property RT_POSITION_MM [list 0 0 [expr {($rows+$planes+$p)*2400}]] $core
        }
    }
}

for {set p 0} {$p < 2} {incr p} {
    set domain [create_network_domain rail$p]
    set members [get_pins -regexp [format {^DC/HALL/rows\[[0-9]+\]/row/racks\[[0-9]+\]/rack/nodes\[[0-9]+\]/node/p\[%d\]$} $p]]
    set_property RT_REACHABILITY_TERMINALS $members $domain
    set_property RT_PLANE_FROM_DOMAIN $domain [create_plane rail$p]
}
set contract [create_contract independent_rails]
set_property RT_CONTRACT_PLANES [get_planes -glob {rail*}] $contract
set_property RT_CONTRACT_DISJOINT {switch cable} $contract
