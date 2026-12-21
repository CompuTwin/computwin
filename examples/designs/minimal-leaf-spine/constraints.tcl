current_block design {
    set_property RT_PHYSICAL_PORT nic0 [get_pins {hosts[0]/server/uplink}]
}
# Only the first placed host is constrained to its specified nic0.
