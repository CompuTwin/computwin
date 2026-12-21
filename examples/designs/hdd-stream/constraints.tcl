current_block rt_service_hdd_datacenter {
    set_property RT_POSITION_MM {0 0 0} [get_cells A]
    set_property RT_POSITION_MM {2000 0 0} [get_cells B]
    set_property RT_POSITION_MM {1000 0 2000} [get_cells N]
}

current_block rt_service_hdd_compute_rack {
    set_property RT_RACK_U 10 [get_cells machine/host]
}
current_block rt_service_hdd_network_rack {
    set_property RT_RACK_U 10 [get_cells leaf]
}
