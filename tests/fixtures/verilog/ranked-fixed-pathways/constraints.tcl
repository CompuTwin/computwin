create_network_domain link0
set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left0/uplink] [get_pins site/right0/uplink]] [get_domains link0]
create_network_domain link1
set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left1/uplink] [get_pins site/right1/uplink]] [get_domains link1]
set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/left0/uplink]
set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins site/right0/uplink]
set_property RT_CONNECTOR_POSITION_MM {1000 2000 5000} [get_pins site/left1/uplink]
set_property RT_CONNECTOR_POSITION_MM {5000 2000 5000} [get_pins site/right1/uplink]
set_property RT_ROUTE_POLICY fixed [get_cells site/cable0]
set_property RT_ROUTE_POLICY fixed [get_cells site/cable1]
set_property RT_REQUIRED_ROUTE {{a0x a0y} {b0x b0y b0z}} [get_cells site/cable0]
set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells site/cable0]
set_property RT_REQUIRED_ROUTE {{a1x a1y} {b1x b1y b1z}} [get_cells site/cable1]
set_property RT_PREFERRED_ROUTE {{b1x b1y b1z} {a1x a1y}} [get_cells site/cable1]
current_block site {
  set_property RT_PREFERRED_CABLE_STOCK {example.fiber1.v1 example.fiber0.v1} [get_nets l0]
}
