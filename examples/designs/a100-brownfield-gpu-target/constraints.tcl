# Original top-down elevations, expressed in bottom-up rack units.
current_block rt_a100_scaling_compute_rack {
    set_property RT_RACK_U 2 [get_cells panel]
    for {set c 0} {$c < 4} {incr c} {
        set_property RT_RACK_U [expr {37-$c*6}] [get_cells [format {computers[%d]/unit} $c]]
    }
    for {set s 0} {$s < 8} {incr s} {
        set_property RT_RACK_U [expr {18-$s}] [get_cells [format {trays[%d]/unit} $s]]
    }
}
current_block rt_a100_scaling_compute_row {
    set column 0
    foreach rack [get_cells -regexp {^racks\[[0-9]+\]/rack$}] {
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$column*600}] 0 0] $rack
        incr column
    }
}
current_block rt_a100_scaling_leaf_rack {
    set_property RT_RACK_U 41 [get_cells panel]
    set_property RT_RACK_U 40 [get_cells leaf]
}
current_block rt_a100_scaling_leaf_row {
    set column 0
    for {set p 0} {$p < 8} {incr p} {
        for {set l 0} {$l < 1} {incr l} {
            set rack [get_cells [format {planes[%d]/plane/racks[%d]/rack} $p $l]]
            set_property RT_ROW [current_block] $rack
            set_property RT_POSITION_MM [list [expr {$column*600}] 0 0] $rack
            incr column
            # Count the connected ports on this leaf.
            set down {}
            for {set i 0} {$i < 32} {incr i} {
                lappend down {*}[get_pins [format {planes[%d]/plane/racks[%d]/rack/leaf/p[%d]} $p $l $i]]
            }
            set up {}
            for {set i 32} {$i < 64} {incr i} {
                lappend up {*}[get_pins [format {planes[%d]/plane/racks[%d]/rack/leaf/p[%d]} $p $l $i]]
            }
            set_property RT_BANDWIDTH_DOWNLINKS $down $rack
            set_property RT_BANDWIDTH_UPLINKS $up $rack
            set_property RT_MAX_OVERSUBSCRIPTION {1 1} $rack
        }
    }
}
current_block rt_a100_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}
current_block rt_a100_spine_row {
    set rack [get_cells rack]
    set_property RT_POSITION_MM {0 0 0} $rack
    set_property RT_ROW [current_block] $rack
}
current_block rt_a100_scaling_hall {
    set row_index 0
    foreach row [get_cells -regexp {^rows\[[0-9]+\]/row$}] {
        set_property RT_POSITION_MM [list 0 0 [expr {$row_index*2400}]] $row
        incr row_index
    }
    set_property RT_POSITION_MM {0 0 4800} [get_cells leaf_row]
    for {set p 0} {$p < 8} {incr p} {
        set row [get_cells [format {planes[%d]/plane/spine_row} $p]]
        set_property RT_POSITION_MM [list 0 0 [expr {7200+$p*2400}]] $row
    }
}

# Each public rail selects the corresponding uplink of every source computer.
for {set p 0} {$p < 8} {incr p} {
    set members [get_pins -regexp [format {^DC/HALL/rows\[[0-9]+\]/row/racks\[[0-9]+\]/rack/computers\[[0-9]+\]/unit/uplink\[%d\]$} $p]]
    set domain [create_network_domain rail$p]
    set_property RT_REACHABILITY_TERMINALS $members $domain
    set_property RT_PLANE_FROM_DOMAIN $domain [create_plane rail$p]
}
set contract [create_contract independent_rails]
set_property RT_CONTRACT_PLANES [get_planes -glob {rail*}] $contract
set_property RT_CONTRACT_DISJOINT {switch cable} $contract
