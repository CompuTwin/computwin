# Reachability domains of the striped plane fixture: stripe i holds lane i of every endpoint, and
# every endpoint must reach every other within its stripe.
#
# The plane count is read from the elaborated design (one switch per plane), so PLANES in the
# manifest is the only place it is written: the Tcl subset cannot read a manifest parameter, but
# it can count the cells the generate loop made.
set planes [llength [get_cells -regexp {^(separate/planes|shared/chassis/sw)\[[0-9]+\]/(rack/)?switch$}]]
set nodes [llength [get_cells -regexp {^nodes\[[0-9]+\]/node$}]]

for {set i 0} {$i < $planes} {incr i} {
    set members {}
    for {set k 0} {$k < $nodes} {incr k} {
        lappend members {*}[get_pins [format {nodes[%d]/node/nic[%d]} $k $i]]
    }
    create_network_domain stripe$i
    set_property RT_REACHABILITY_TERMINALS $members [get_domains stripe$i]
}
