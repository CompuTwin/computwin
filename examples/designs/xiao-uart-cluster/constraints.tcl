# The two channel pairs cross TX to RX. Each individual conductor has its own
# domain, and all three ground terminals share one domain.
for {set i 0} {$i < 2} {incr i} {
    set node [format {carrier/sockets[%d]/node} $i]
    foreach {direction board_pin host_pin} {to_node D7 tx from_node D6 rx} {
        set domain [format {%s_%d} $direction $i]
        create_network_domain $domain
        set host [format {carrier/host/%s[%d]} $host_pin $i]
        set_property RT_REACHABILITY_TERMINALS [concat [get_pins $host] [get_pins $node/$board_pin]] [get_domains $domain]
    }
}

create_network_domain signal_ground
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {carrier/host/gnd}] [get_pins {carrier/sockets[0]/node/GND}] [get_pins {carrier/sockets[1]/node/GND}]] [get_domains signal_ground]
