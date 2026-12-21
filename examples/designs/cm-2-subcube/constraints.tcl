# One injection point per site. This is point-to-point reach, not a collective algorithm.
set endpoints [get_pins -regexp {^.+/node/p$}]
set_property RT_REACHABILITY_TERMINALS $endpoints [create_network_domain interconnect]
# At neighbor distance d the graph uses d+2 links and 2*(d+1) forwarding edges.
set d 0
while {(1 << $d) < [llength $endpoints]} {incr d}
set_property RT_MAX_HOP_COUNT [expr {3*$d+4}] [get_domains interconnect]
