# Positions and elevations are in the source's coordinate system.
current_block rt_opg_full_compute_rack {
    for {set c 0} {$c < 4} {incr c} {
        set_property RT_RACK_U [expr {41-2*$c}] [get_cells [format {nodes[%d]/node} $c]]
    }
}
current_block rt_opg_full_leaf_rack {
    set_property RT_RACK_U 41 [get_cells leaf]
}
current_block rt_opg_full_fe_leaf_rack {
    set_property RT_RACK_U 41 [get_cells leaf]
}
current_block rt_opg_full_spine_rack {
    set_property RT_RACK_U 41 [get_cells spine]
}
current_block rt_opg_full_row {
    set racks [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set r 0} {$r < $racks} {incr r} {
        set rack [get_cells [format {racks[%d]/rack} $r]]
        set_property RT_POSITION_MM [list [expr {$r*600}] 0 0] $rack
        set_property RT_ROW [current_block] $rack
    }
    foreach {group count offset} {leaves 8 4800 fe_leaves 2 9600} {
        for {set l 0} {$l < $count} {incr l} {
            set rack [get_cells [format {%s[%d]/rack} $group $l]]
            set_property RT_POSITION_MM [list [expr {$offset+$l*600}] 0 0] $rack
            set_property RT_ROW [current_block] $rack
        }
    }
}
current_block rt_opg_full_spine_row {
    for {set s 0} {$s < 2} {incr s} {
        set_property RT_ROW [current_block] [get_cells [format {racks[%d]/rack} $s]]
    }
}
current_block rt_opg_full_hall {
    for {set p 0} {$p < 2} {incr p} {
        for {set s 0} {$s < 2} {incr s} {
            set rack [get_cells [format {planes[%d]/plane/spine_row/racks[%d]/rack} $p $s]]
            set_property RT_POSITION_MM [list [expr {$s*600}] 0 [expr {($p+1)*2400}]] $rack
        }
    }
}
current_block rt_opg_full_fe_spine_row {
    set_property RT_ROW [current_block] [get_cells rack]
    set_property RT_POSITION_MM {11400 0 0} [get_cells rack]
}

set row DC/HALL/row
set racks [llength [get_cells -regexp {^DC/HALL/row/racks\[[0-9]+\]/rack$}]]
set even {}; set odd {}; set frontend {}
for {set r 0} {$r<$racks} {incr r} {
    set rack [format {%s/racks[%d]/rack} $row $r]
    for {set c 0} {$c<4} {incr c} {
        set node [format {%s/nodes[%d]/node} $rack $c]
        for {set k 0} {$k<16} {incr k 2} {
            lappend even {*}[get_pins [format {%s/p[%d]} $node $k]]
            lappend odd {*}[get_pins [format {%s/p[%d]} $node [expr {$k+1}]]]
        }
        lappend frontend {*}[get_pins [format {%s/p[16]} $node]] {*}[get_pins [format {%s/p[17]} $node]]
    }
}
# The source's three compute reachability domains: even rails, odd rails, frontend.
create_network_domain backend_even
set_property RT_REACHABILITY_TERMINALS $even [get_domains backend_even]
create_network_domain backend_odd
set_property RT_REACHABILITY_TERMINALS $odd [get_domains backend_odd]
create_network_domain frontend
set_property RT_REACHABILITY_TERMINALS $frontend [get_domains frontend]
