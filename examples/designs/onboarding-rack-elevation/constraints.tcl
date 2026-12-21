# Each row places its racks at 600 mm intervals. The hall places its rows 2400 mm apart.
current_block rt_onboarding_elevation_compute_rack {
    set_property RT_RACK_U 37 [get_cells panel]
    set_property RT_RACK_U 38 [get_cells switching]
    set count [llength [get_cells -regexp {^nodes\[[0-9]+\]/node$}]]
    for {set c 0} {$c < $count} {incr c} {
        set_property RT_RACK_U [expr {42-$c}] [get_cells [format {nodes[%d]/node} $c]]
    }
}

current_block rt_onboarding_elevation_leaf_rack {
    set_property RT_RACK_U 41 [get_cells leaf]
    set_property RT_RACK_U 42 [get_cells panel]
}

current_block rt_onboarding_elevation_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}

current_block rt_onboarding_elevation_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set k 0} {$k < $count} {incr k} {
        set rack [get_cells [format {racks[%d]/rack} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
    }
    for {set p 0} {$p < 4} {incr p} {
        set rack [get_cells [format {planes[%d]/plane/rack} $p]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {($count+$p)*600}] 0 0] $rack
    }
}

current_block rt_onboarding_elevation_spine_row {
    set_property RT_ROW [current_block] [get_cells rack]
    set_property RT_POSITION_MM {0 0 0} [get_cells rack]
}

current_block rt_onboarding_elevation_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set r 0} {$r < $rows} {incr r} {
        set row [get_cells [format {rows[%d]/row} $r]]
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] $row
    }
    for {set p 0} {$p < 4} {incr p} {
        set row [get_cells [format {planes[%d]/plane/row} $p]]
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
