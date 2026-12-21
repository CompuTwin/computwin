# Original placement: rack k of row r at x=k*600 mm, z=r*2400 mm (0.6 m rack
# and 2.4 m row pitch, one hall). Every computer NIC belongs to one required
# reachability domain over the torus. The script follows the elaborated
# row, rack and computer populations.
# Blade U slots are not authored: each original 1U blade tray holds both its
# computer and router in one slot, which native per-device rack placement cannot
# express without overlap (README boundary). Router-only tail blades have no
# computer pin.
current_block rt_jaguar_row {
    set racks [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set k 0} {$k < $racks} {incr k} {
        set rack [get_cells [format {racks[%d]/rack} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
    }
}
current_block rt_jaguar_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set r 0} {$r < $rows} {incr r} {
        set row [get_cells [format {rows[%d]/row} $r]]
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] $row
    }
}

set members [get_pins -glob {DC/HALL/rows\[*\]/row/racks\[*\]/rack/blades\[*\]/slot/blade/cpu/p}]
set_property RT_REACHABILITY_TERMINALS $members [create_network_domain torus]
