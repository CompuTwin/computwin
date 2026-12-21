# Original top-down elevations expressed as bottom-up occupied rack units.
current_block rt_onboarding_ai_compute_rack {
    set_property RT_RACK_U 32 [get_cells panel]
    set_property RT_RACK_U 34 [get_cells switching]
    for {set c 0} {$c < 8} {incr c} {
        set_property RT_RACK_U [expr {42-$c}] [get_cells [format {nodes[%d]/node} $c]]
    }
}
current_block rt_onboarding_ai_leaf_rack {
    set_property RT_RACK_U 41 [get_cells leaf]
    set_property RT_RACK_U 42 [get_cells panel]
}
current_block rt_onboarding_ai_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}
current_block rt_onboarding_ai_core_rack {
    set_property RT_RACK_U 42 [get_cells core]
}
current_block rt_onboarding_ai_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set k 0} {$k < $count} {incr k} {
        set rack [get_cells [format {racks[%d]/rack} $k]]
        set_property RT_POSITION_MM [list [expr {$k*650}] 0 0] $rack
        set_property RT_ROW [current_block] $rack
    }
    # Eight installed plane uplinks per compute bay, including unfilled bays.
    set positions 0
    while {[llength [get_pins [format {planes[0]/plane/rack/panel/front[%d]} $positions]]]} {incr positions}
    set width [expr {$positions / 8}]
    for {set p 0} {$p < 4} {incr p} {
        set rack [get_cells [format {planes[%d]/plane/rack} $p]]
        set_property RT_POSITION_MM [list [expr {($width+$p)*650}] 0 0] $rack
        set_property RT_ROW [current_block] $rack
    }
}
current_block rt_onboarding_ai_spine_row {
    for {set s 0} {$s < 2} {incr s} {
        set rack [get_cells [format {racks[%d]/rack} $s]]
        set_property RT_POSITION_MM [list [expr {$s*650}] 0 0] $rack
        set_property RT_ROW [current_block] $rack
    }
}
current_block rt_onboarding_ai_core_row {
    set rack [get_cells {racks[0]/rack}]
    set_property RT_POSITION_MM {0 0 0} $rack
    set_property RT_ROW [current_block] $rack
}
current_block rt_onboarding_ai_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set r 0} {$r < $rows} {incr r} {
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] [get_cells [format {rows[%d]/row} $r]]
    }
}
current_block rt_onboarding_ai_datacenter {
    set max_rows 0
    for {set h 0} {$h < 2} {incr h} {
        set rows 0
        while {[llength [get_cells [format {halls[%d]/hall/rows[%d]/row} $h $rows]]]} {incr rows}
        set max_rows [expr {max($rows,$max_rows)}]
    }
    for {set h 0} {$h < 2} {incr h} {
        set hall [format {halls[%d]/hall} $h]
        set x [expr {$h*70000}]
        set_property RT_POSITION_MM [list $x 0 0] [get_cells $hall]
        for {set p 0} {$p < 4} {incr p} {
            set plane [format {%s/planes[%d]/plane} $hall $p]
            set_property RT_POSITION_MM [list $x 0 [expr {($max_rows+$p)*2400}]] [get_cells $plane/spine_row]
            set_property RT_POSITION_MM [list $x 0 [expr {($max_rows+$p+4)*2400}]] [get_cells $plane/core_row]
        }
    }
}
for {set p 0} {$p < 4} {incr p} {
    create_network_domain plane$p
    set members [get_pins -regexp [format {^DC/halls\[[0-9]+\]/hall/rows\[[0-9]+\]/row/racks\[[0-9]+\]/rack/nodes\[[0-7]\]/node/p\[%d\]$} $p]]
    set_property RT_REACHABILITY_TERMINALS $members [get_domains plane$p]
    set_property RT_PLANE_FROM_DOMAIN [get_domains plane$p] [create_plane plane$p]
}
set iso_c [create_contract independent_planes]
set_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $iso_c
set_property RT_CONTRACT_DISJOINT {switch cable} $iso_c
