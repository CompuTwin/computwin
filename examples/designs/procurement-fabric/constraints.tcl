# The compute racks use bottom-up U numbering and a 600 mm rack pitch.
current_block rt_eval_compute_rack {
    set_property RT_RACK_U 1 [get_cells panel]
    set count [llength [get_cells -regexp {^nodes\[[0-9]+\]/node$}]]
    for {set n 0} {$n < $count} {incr n} {
        set_property RT_RACK_U [expr {42-$n}] [get_cells [format {nodes[%d]/node} $n]]
    }
}
current_block rt_eval_leaf_rack {
    set_property RT_RACK_U 42 [get_cells panel]
    set_property RT_RACK_U 41 [get_cells leaf]
}
current_block rt_eval_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}
current_block rt_procurement_compute_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set r 0} {$r < $count} {incr r} {
        set rack [get_cells [format {racks[%d]/rack} $r]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$r*600}] 0 0] $rack
    }
}
current_block rt_procurement_leaf_row {
    for {set p 0} {$p < 2} {incr p} {
        for {set l 0} {$l < 4} {incr l} {
            set rack [get_cells [format {planes[%d]/plane/leaves[%d]/rack} $p $l]]
            set_property RT_ROW [current_block] $rack
            set_property RT_POSITION_MM [list [expr {($p*4+$l)*600}] 0 0] $rack
        }
    }
}
current_block rt_eval_spine_row {
    set count [llength [get_cells -regexp {^spines\[[0-9]+\]/rack$}]]
    for {set s 0} {$s < $count} {incr s} {
        set rack [get_cells [format {spines[%d]/rack} $s]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$s*600}] 0 0] $rack
    }
}
current_block rt_procurement_hall {
    set_property RT_POSITION_MM {0 0 2400} [get_cells leaf_row]
    for {set p 0} {$p < 2} {incr p} {
        set_property RT_POSITION_MM [list 0 0 [expr {(2+$p)*2400}]] [get_cells [format {planes[%d]/plane/spine_row} $p]]
    }
}

for {set p 0} {$p < 2} {incr p} {
    set prefix [format {DC/HALL/leaf_row/planes[%d]/plane} $p]
    set members {}; set leaves {}
    for {set r 0} {$r<4} {incr r} {
        for {set c 0} {$c<4} {incr c} {
            lappend members {*}[get_pins [format {DC/HALL/rows[0]/row/racks[%d]/rack/nodes[%d]/node/p[%d]} $r $c $p]]
        }
        lappend leaves {*}[get_cells [format {%s/leaves[%d]/rack/leaf} $prefix $r]]
    }
    create_network_domain plane$p
    set_property RT_REACHABILITY_TERMINALS $members [get_domains plane$p]
    set_property RT_PLANE_FROM_DOMAIN [get_domains plane$p] [create_plane plane$p]
}
set iso_c [create_contract independent_planes]; set_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $iso_c; set_property RT_CONTRACT_DISJOINT {switch cable} $iso_c
