# Scott and Thorson's 8 x 32 x 8 torus. The opposite processor is
# 4 + 16 + 4 steps away, with injection and forwarding at both ends.
set endpoints [get_pins -regexp {^.+/node/p$}]
set_property RT_REACHABILITY_TERMINALS $endpoints [create_network_domain interconnect]
set_property RT_MAX_HOP_COUNT [expr {3*(4+16+4)+4}] [get_domains interconnect]
