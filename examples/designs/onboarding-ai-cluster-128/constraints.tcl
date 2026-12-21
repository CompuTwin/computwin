# Each row places its racks at 600 mm intervals. The hall places its rows 2400 mm apart.
current_block rt_onboarding_cluster_compute_rack {
    set_property RT_RACK_U 1 [get_cells panel]
    set_property RT_RACK_U 34 [get_cells switching]
    set count [llength [get_cells -regexp {^nodes\[[0-9]+\]/node$}]]
    for {set c 0} {$c < $count} {incr c} {
        set_property RT_RACK_U [expr {42-$c}] [get_cells [format {nodes[%d]/node} $c]]
    }
}

current_block rt_onboarding_cluster_leaf_rack {
    set_property RT_RACK_U 41 [get_cells leaf]
    set_property RT_RACK_U 42 [get_cells panel]
}

current_block rt_onboarding_cluster_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}

current_block rt_onboarding_cluster_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set k 0} {$k < $count} {incr k} {
        set rack [get_cells [format {racks[%d]/rack} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
    }
    set slot $count
    for {set p 0} {$p < 4} {incr p} {
        for {set l 0} {$l < 4} {incr l} {
            set rack [get_cells [format {planes[%d]/plane/racks[%d]/rack} $p $l]]
            set_property RT_ROW [current_block] $rack
            set_property RT_POSITION_MM [list [expr {$slot*600}] 0 0] $rack
            incr slot
        }
    }
}

current_block rt_onboarding_cluster_spine_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set s 0} {$s < $count} {incr s} {
        set rack [get_cells [format {racks[%d]/rack} $s]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$s*600}] 0 0] $rack
    }
}

current_block rt_onboarding_cluster_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set r 0} {$r < $rows} {incr r} {
        set row [get_cells [format {rows[%d]/row} $r]]
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] $row
    }
    for {set p 0} {$p < 4} {incr p} {
        set row [get_cells [format {planes[%d]/plane/spine_row} $p]]
        set_property RT_POSITION_MM [list 0 0 [expr {($rows+$p)*2400}]] $row
    }
}

for {set p 0} {$p < 4} {incr p} {
    set domain [create_network_domain plane$p]
    set members [get_pins -regexp [format {^DC/HALL/rows\[[0-9]+\]/row/racks\[[0-9]+\]/rack/nodes\[[0-9]+\]/node/p\[%d\]$} $p]]
    set_property RT_REACHABILITY_TERMINALS $members $domain
    set_property RT_PLANE_FROM_DOMAIN $domain [create_plane plane$p]
}
set contract [create_contract independent_planes]
set_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $contract
set_property RT_CONTRACT_DISJOINT {switch cable} $contract
