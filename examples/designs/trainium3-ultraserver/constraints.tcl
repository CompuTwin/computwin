set chips [get_pins -regexp {^.+/chips\[[0-9]+\]/node/p$}]
set_property RT_REACHABILITY_TERMINALS $chips [create_network_domain scale_up]
# The longest shortest path uses 3 forwarding steps in Gen1 and 5 in Gen2.
set steps [expr {[llength $chips] == 64 ? 3 : 5}]
set_property RT_MAX_HOP_COUNT [expr {3*$steps+4}] [get_domains scale_up]
