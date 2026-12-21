# Source-authored rack origins and top-down U placements; no invented device XYZ.
current_block host_rack {
    set_property RT_RACK_U 42 [get_cells node0]
}
current_block leaf_rack {
    set_property RT_RACK_U 42 [get_cells leaf]
}
current_block spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}

current_block hall {
    set_property RT_POSITION_MM {0 0 0} [get_cells ROW_0/RACK_0]
    set_property RT_POSITION_MM {600 0 0} [get_cells ROW_0/LEAF_RACK_0]
    set_property RT_POSITION_MM {0 0 2400} [get_cells SPINE_ROW/SPINE_RACK_0]
}
