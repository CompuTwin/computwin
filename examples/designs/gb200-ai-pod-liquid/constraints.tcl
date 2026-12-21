# Rack origins and elevations are those of the configured liquid-cooled pod.
current_block rt_gb200l_pod {
    set_property RT_POSITION_MM {-2400 0 -3000} [get_cells MMR]
    set_property RT_POSITION_MM {-1200 0 -3000} [get_cells HDA]
    set_property RT_POSITION_MM {-600 0 0} [get_cells EDA_ROW_A]
    set_property RT_POSITION_MM {-600 0 3000} [get_cells EDA_ROW_B]
    set_property RT_POSITION_MM {0 0 3000} [get_cells ROW_B]
}
current_block rt_gb200l_mmr_rack {
    set_property RT_RACK_U 41 [get_cells P1]
}
current_block rt_gb200l_hda_rack {
    set_property RT_RACK_U 41 [get_cells P1_MMR]
    set_property RT_RACK_U 40 [get_cells P1_A]
    set_property RT_RACK_U 39 [get_cells P1_B]
}
current_block rt_gb200l_eda_rack {
    set_property RT_RACK_U 42 [get_cells P1]
}
current_block rt_gb200l_spine_row {
    set_property RT_ROW [current_block] [get_cells SPINE_RACK]
    set_property RT_POSITION_MM {-1800 0 1500} [get_cells SPINE_RACK]
}
current_block rt_gb200l_spine_rack {
    set_property RT_RACK_U 42 [get_cells PP1]
    for {set s 0} {$s < 4} {incr s} {
        set_property RT_RACK_U [expr {38+$s}] [get_cells [format {spines[%d]/unit} $s]]
    }
}
current_block rt_gb200l_compute_rack {
    set_property RT_RACK_U 41 [get_cells node0]
    set_property RT_RACK_U 42 [get_cells PP1]
}
current_block rt_gb200l_leaf_rack {
    set_property RT_RACK_U 42 [get_cells PP1]
    for {set l 0} {$l < 4} {incr l} {
        set_property RT_RACK_U [expr {38+$l}] [get_cells [format {leaves[%d]/unit} $l]]
    }
}
current_block rt_gb200l_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/unit$}]]
    for {set r 0} {$r < $count} {incr r} {
        set rack [get_cells [format {racks[%d]/unit} $r]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$r*600}] 0 0] $rack
    }
    set_property RT_ROW [current_block] [get_cells leaf_rack]
    set_property RT_POSITION_MM {4800 0 0} [get_cells leaf_rack]
}
create_network_domain pod
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^POD/ROW_[AB]/racks\[[0-9]+\]/unit/node0/nic\[[0-3]\]$}] [get_domains pod]
