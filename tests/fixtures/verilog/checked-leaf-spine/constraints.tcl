# Overlay for the stock minimal leaf-spine. The named fabric contains its NICs.
create_network_domain fabric
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^hosts\[[0-7]\]/server/uplink$}] [get_domains fabric]
