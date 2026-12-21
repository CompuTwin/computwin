# One reachability domain over every computer; a lane link counts as one link however many
# cables and panels it crosses: NIC, leaf, spine, leaf, NIC is four links and three forwarding
# devices of two internal hops each, 10 graph-edge hops. Each leaf is exactly 1:1: two 800G
# downlinks (1600G) against sixteen 100G uplink lanes (1600G).
current_block ls8_plane {
    set pins {}
    for {set l 0} {$l<8} {incr l} {
        for {set d 0} {$d<2} {incr d} {
            lappend pins {*}[get_pins [format {leaves[%d]/hosts[%d]/node/nic} $l $d]]
        }
        set leaf [format {leaves[%d]/leaf} $l]
        set down {}
        for {set d 0} {$d<2} {incr d} {lappend down {*}[get_pins [format {%s/down[%d]} $leaf $d]]}
        set up {}
        for {set k 0} {$k<16} {incr k} {lappend up {*}[get_pins [format {%s/up[%d]} $leaf $k]]}
        set_property RT_BANDWIDTH_DOWNLINKS $down [get_cells $leaf]
        set_property RT_BANDWIDTH_UPLINKS $up [get_cells $leaf]
        set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells $leaf]
    }
    create_network_domain fabric
    set_property RT_REACHABILITY_TERMINALS $pins [get_domains fabric]
    set_property RT_MAX_HOP_COUNT 10 [get_domains fabric]
    # Configured intent (RT-ARCH-818): 30 microseconds between the two furthest computers.
    set_property RT_MAX_LATENCY_PS 30000000 [get_domains fabric]
    # The shuffle tray stands at U1 and the two spine-hall patch frames (mounted directly in the
    # rack, 1U each) at U2 and U3. A module in a tray has no RT_RACK_U of its own.
    set_property RT_RACK_U 1 [get_cells eor]
    set_property RT_RACK_U 2 [get_cells {frames[0]/frame}]
    set_property RT_RACK_U 3 [get_cells {frames[1]/frame}]
}
