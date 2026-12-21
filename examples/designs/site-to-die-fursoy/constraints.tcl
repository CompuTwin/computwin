# Placement is a configured envelope, never a vendor measurement.
current_block st_row {
    set r 0
    foreach rack [get_cells -regexp {^racks\[[0-9]+\]/rack$}] {
        set_property RT_POSITION_MM [list [expr {$r*800}] 0 0] $rack
        incr r
    }
}

current_block st_rack {
    set_property RT_RACK_U 40 [get_cells tor]
    for {set n 0} {$n < 2} {incr n} {
        set_property RT_RACK_U [expr {1+2*$n}] [get_cells [format {nodes[%d]/node} $n]]
    }
}

# Data: every node NIC and the switch ports, through the switches.
create_network_domain data
set nics {}
for {set r 0} {$r < 2} {incr r} {
    for {set n 0} {$n < 2} {incr n} {
        lappend nics {*}[get_pins [format {SITE/hall/row/racks[%d]/rack/nodes[%d]/node/nic} $r $n]]
    }
}
set_property RT_REACHABILITY_TERMINALS $nics [get_domains data]

# Recovery: the management host's USB ports and each board's USB port. This is an
# ordinary reachability domain over terminals; nothing in it is specific to recovery.
create_network_domain recovery
set usb {}
for {set i 0} {$i < 4} {incr i} {
    lappend usb {*}[get_pins [format {SITE/hall/mgmt/usb[%d]} $i]]
}
for {set r 0} {$r < 2} {incr r} {
    for {set n 0} {$n < 2} {incr n} {
        lappend usb {*}[get_pins [format {SITE/hall/row/racks[%d]/rack/nodes[%d]/node/usb} $r $n]]
        foreach pin {tck tms tdi tdo} {
            lappend usb {*}[get_pins [format {SITE/hall/row/racks[%d]/rack/nodes[%d]/node/board/pkg/die/%s} $r $n $pin]]
        }
    }
}
set_property RT_REACHABILITY_TERMINALS $usb [get_domains recovery]

# Power: the feed and the supply pin of every die (the CPU die and the DRAM die of each package). A power source set is an ordinary
# reachability domain over terminals; the equipment between them (UPS, PDU, PSU, regulator)
# forwards, so failing any of it cuts off the dies behind it.
create_network_domain power
set rail [get_pins SITE/feed/out]
for {set r 0} {$r < 2} {incr r} {
    for {set n 0} {$n < 2} {incr n} {
        lappend rail {*}[get_pins [format {SITE/hall/row/racks[%d]/rack/nodes[%d]/node/board/pkg/die/vdd} $r $n]]
        lappend rail {*}[get_pins [format {SITE/hall/row/racks[%d]/rack/nodes[%d]/node/board/pkg/dram/vdd} $r $n]]
    }
}
set_property RT_REACHABILITY_TERMINALS $rail [get_domains power]

# Board as built: the reference designator printed on the board (and used in its routed
# netlist) names the instance it stands for. Board pin ids are the terminal ids.
set board {SITE/hall/row/racks[0]/rack/nodes[0]/node/board}
set_property RT_REFERENCE_DESIGNATOR U1 [get_cells $board/pkg]
set_property RT_REFERENCE_DESIGNATOR C1 [get_cells $board/coupling]
set_property RT_REFERENCE_DESIGNATOR J1 [get_cells $board/cage]
