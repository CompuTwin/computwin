# The two UART terminals of a compute tray belong to independent data rails.
foreach rail {a b} {
    set domain [create_network_domain data_$rail]
    set members {}
    for {set i 0} {$i < 3} {incr i} {
        lappend members {*}[get_pins [format {lab/bench/data/rack/trays[%d]/node/uart_%s} $i $rail]]
    }
    set_property RT_REACHABILITY_TERMINALS $members $domain
}

# The USB hub inside the operator station joins the two management links.
create_network_domain management_usb
set_property RT_REACHABILITY_TERMINALS [concat \
    [get_pins {lab/bench/operator_station/usb[0]}] \
    [get_pins {lab/bench/west_station/usb}] \
    [get_pins {lab/bench/east_station/usb}]] [get_domains management_usb]
