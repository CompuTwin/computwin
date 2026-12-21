# Reachability domains over terminals; nothing here is specific to power.
#
# data: every server port, so validate checks that every server reaches every other.
# power_a and power_b: one power source set per feed. Each holds the feed's outputs and the power
# inputs it supplies (ac[0] of both ToRs and every server for feed A, every ac[1] for feed B).
# The feed and the PDUs between them forward power, so `computwin simulate design.graph
# --fail-vertex feed_a` (or racks[0]/rack/pdu_a) lists the inputs that lost their source. A device
# is lost only when both of its inputs are.
create_network_domain data
set nics {}
foreach r {0 1} {
    foreach i {0 1 2 3} {
        lappend nics {*}[get_pins [format {racks[%d]/rack/servers[%d]/server/uplink[0]} $r $i]]
        lappend nics {*}[get_pins [format {racks[%d]/rack/servers[%d]/server/uplink[1]} $r $i]]
    }
}
set_property RT_REACHABILITY_TERMINALS $nics [get_domains data]

foreach {side bit} {a 0 b 1} {
    create_network_domain power_$side
    set power [concat [get_pins [format {feed_%s/out[0]} $side]] [get_pins [format {feed_%s/out[1]} $side]]]
    foreach r {0 1} {
        foreach tor {a b} {
            lappend power {*}[get_pins [format {racks[%d]/rack/tor_%s/ac[%d]} $r $tor $bit]]
        }
        foreach i {0 1 2 3} {
            lappend power {*}[get_pins [format {racks[%d]/rack/servers[%d]/server/ac[%d]} $r $i $bit]]
        }
    }
    set_property RT_REACHABILITY_TERMINALS $power [get_domains power_$side]
}
