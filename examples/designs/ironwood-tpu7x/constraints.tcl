set chips [get_pins -regexp {^.+/node/p$}]
set_property RT_REACHABILITY_TERMINALS $chips [create_network_domain ici]
# Maximum neighbor distance in each supported slice. Each step adds three graph edges.
set n [llength $chips]
if {$n == 64} {
    set distance 6
} elseif {$n == 32} {
    set distance 7
} else {
    set distance [expr {1 + $n/4}]
}
set_property RT_MAX_HOP_COUNT [expr {3*$distance+4}] [get_domains ici]
