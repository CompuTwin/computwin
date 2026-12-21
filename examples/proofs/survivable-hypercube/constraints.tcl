create_network_domain routers
set members {}
for {set n 0} {$n < 16} {incr n} {
    lappend members {*}[get_pins [format {nodes[%d]/router/p[0]} $n]]
}
set_property RT_REACHABILITY_TERMINALS $members [get_domains routers]
set_property RT_PROVE_CABLE_FAILURES 3 [get_domains routers]
