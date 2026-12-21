# Original CM-5 placement (examples/showcase/cm-5/cm5.intent.yaml): row r sits at
# z = r x 2400 mm; its compute racks then its leaf racks run along x at the
# 600 mm rack pitch. The spine row follows the 16 compute rows at
# z = 16 x 2400 mm. Top-down slots normalized to bottom-up rack units; device
# and connector XYZ stay unknown.
current_block rt_scl_compute_rack {
    set_property RT_RACK_U 42 [get_cells panel]
    set nodes [llength [get_cells -regexp {^nodes\[[0-9]+\]/node$}]]
    for {set n 0} {$n < $nodes} {incr n} {
        set_property RT_RACK_U [expr {42-2*($n+1)}] [get_cells [format {nodes[%d]/node} $n]]
    }
}

current_block rt_scl_leaf_rack {
    set_property RT_RACK_U 42 [get_cells panel]
    set_property RT_RACK_U 41 [get_cells leaf]
}

current_block rt_scl_row {
    set racks [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set k 0} {$k < $racks} {incr k} {
        set rack [get_cells [format {racks[%d]/rack} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
    }
    set slot $racks
    set leaves [llength [get_cells -regexp {^leaf_racks\[[0-9]+\]/rack$}]]
    for {set l 0} {$l < $leaves} {incr l} {
        set rack [get_cells [format {leaf_racks[%d]/rack} $l]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$slot*600}] 0 0] $rack
        incr slot
    }
}

current_block rt_scl_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}

current_block rt_scl_spine_row {
    set racks [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set k 0} {$k < $racks} {incr k} {
        set rack [get_cells [format {racks[%d]/rack} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
    }
}

current_block rt_scl_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set r 0} {$r < $rows} {incr r} {
        set row [get_cells [format {rows[%d]/row} $r]]
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] $row
    }
    set_property RT_POSITION_MM [list 0 0 [expr {$rows*2400}]] [get_cells spine_row]
}

# The design declares one domain containing the computer NICs.
set members [get_pins -glob {DC/HALL/rows\[*\]/row/racks\[*\]/rack/nodes\[*\]/node/p\[0\]}]
set_property RT_REACHABILITY_TERMINALS $members [create_network_domain fabric]
