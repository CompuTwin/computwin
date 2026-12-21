create_network_domain plane0
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {net/rack_a/host/uplink[0]}] [get_pins {net/rack_b/host/uplink[0]}]] [get_domains plane0]
set_property RT_MAX_HOP_COUNT 12 [get_domains plane0]
create_network_domain plane1
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {net/rack_a/host/uplink[1]}] [get_pins {net/rack_b/host/uplink[1]}]] [get_domains plane1]
set_property RT_MAX_HOP_COUNT 12 [get_domains plane1]
set_property RT_PLANE_FROM_DOMAIN [get_domains plane0] [create_plane plane0]
set_property RT_PLANE_FROM_DOMAIN [get_domains plane1] [create_plane plane1]
set iso_c [create_contract independent_planes]; set_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $iso_c; set_property RT_CONTRACT_DISJOINT {switch cable} $iso_c
set_property RT_CONTRACT_SEVERITY warning $iso_c
set_property RT_POWER_MEMBERS [concat [get_cells net/rack_a] [get_cells net/rack_b]] [get_cells net]
set_property RT_MAX_POWER_MILLIWATTS 2400000000 [get_cells net]
