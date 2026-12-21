# Rack units count upward from the floor. The row and hall own the
# configured 800 mm rack pitch and 2400 mm row pitch.
current_block rt_facility_compute_rack {
    set_property RT_RACK_U 1 [get_cells pp1]
    set computers [llength [get_cells -regexp {^computes\[[0-9]+\]/computer$}]]
    for {set c 0} {$c < $computers} {incr c} {
        set_property RT_RACK_U [expr {8-2*$c}] [get_cells [format {computes[%d]/computer} $c]]
    }
}
current_block rt_facility_leaf_rack {
    set_property RT_RACK_U 1 [get_cells pp1]
    set_property RT_RACK_U 2 [get_cells leaf]
}
current_block rt_facility_spine_rack {
    set_property RT_RACK_U 1 [get_cells spine]
}

foreach row_type {rt_facility_compute_row rt_facility_leaf_row} {
    current_block $row_type {
        set racks [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
        for {set r 0} {$r < $racks} {incr r} {
            set rack [get_cells [format {racks[%d]/rack} $r]]
            set_property RT_ROW [current_block] $rack
            set_property RT_POSITION_MM [list [expr {$r*800}] 0 0] $rack
        }
    }
}
current_block rt_facility_spine_row {
    set_property RT_ROW [current_block] [get_cells rack]
    set_property RT_POSITION_MM {0 0 0} [get_cells rack]
}
current_block rt_facility_hall {
    set_property RT_POSITION_MM {0 0 0} [get_cells ROW_0]
    set_property RT_POSITION_MM {0 0 2400} [get_cells LEAF_ROW]
    set_property RT_POSITION_MM {0 0 4800} [get_cells SPINE_ROW]
}

set members [get_pins -glob {DC/HALL/ROW_0/racks\[*\]/rack/computes\[*\]/computer/p}]
set_property RT_REACHABILITY_TERMINALS $members [create_network_domain fabric]
