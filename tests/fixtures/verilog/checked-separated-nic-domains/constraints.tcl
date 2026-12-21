create_network_domain zeta
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^blue\[[0-1]\]/server/uplink$}] [get_domains zeta]
create_network_domain alpha
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^green\[[0-2]\]/server/uplink$}] [get_domains alpha]
