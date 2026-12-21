# One reachability domain over every computer; a lane link counts as one link however many
# cables and panels it crosses: NIC, leaf, spine, leaf, NIC is four links and three forwarding
# devices of two internal hops each, 10 graph-edge hops. Each leaf is exactly
# 1:1: two 400G downlinks (800G) against eight 100G uplink lanes (800G).
current_block ls_plane {
    set pins {}
    for {set l 0} {$l<4} {incr l} {
        for {set d 0} {$d<2} {incr d} {
            lappend pins {*}[get_pins [format {leaves[%d]/hosts[%d]/node/nic} $l $d]]
        }
        set leaf [format {leaves[%d]/leaf} $l]
        set down {}
        for {set d 0} {$d<2} {incr d} {lappend down {*}[get_pins [format {%s/down[%d]} $leaf $d]]}
        set up {}
        for {set k 0} {$k<8} {incr k} {lappend up {*}[get_pins [format {%s/up[%d]} $leaf $k]]}
        set_property RT_BANDWIDTH_DOWNLINKS $down [get_cells $leaf]
        set_property RT_BANDWIDTH_UPLINKS $up [get_cells $leaf]
        set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells $leaf]
    }
    create_network_domain fabric
    set_property RT_REACHABILITY_TERMINALS $pins [get_domains fabric]
    set_property RT_MAX_HOP_COUNT 10 [get_domains fabric]
    # Configured intent (RT-ARCH-818): 30 microseconds between the two furthest computers.
    set_property RT_MAX_LATENCY_PS 30000000 [get_domains fabric]
    # The trays stand one per rack unit from U1: the shuffle tray, then the cassette tray of each
    # part (RT-ARCH-814 step 4b.3g). A module in a tray has no RT_RACK_U of its own.
    set_property RT_RACK_U 1 [get_cells eor]
    for {set u 0} {[get_cells [format {cassettes[%d]/tray} $u]] ne {}} {incr u} {
        set_property RT_RACK_U [expr {2+$u}] [get_cells [format {cassettes[%d]/tray} $u]]
    }
    # Configured intent (RT-ARCH-818): the same latency whichever way a packet goes. The trunks are
    # one length and the spines one specification, so every minimum-hop path between two
    # computers takes the same time and the spread is zero by construction.
    set_property RT_MAX_LATENCY_PATH_SPREAD_PS 0 [get_domains fabric]
}
