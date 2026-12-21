# The lower compute trays start at U11, the switch trays at U19 and the upper compute trays at U28.
current_block nvl_compute_rack {
    foreach {prefix base} {gb200_tray_s0 11 nvswitch_tray_s1 19 gb200_tray_s2 28} {
        set count [llength [get_cells -regexp [format {^%s_[0-9]+$} $prefix]]]
        for {set i 0} {$i < $count} {incr i} {
            set_property RT_RACK_U [expr {$base+$i}] [get_cells [format {%s_%d} $prefix $i]]
        }
    }
}
current_block nvl_leaf_rack {
    set_property RT_RACK_U 48 [get_cells pp1]
    set count [llength [get_cells -regexp {^leaf[0-9]+$}]]
    for {set i 0} {$i < $count} {incr i} {
        set_property RT_RACK_U [expr {46-2*$i}] [get_cells [format {leaf%d} $i]]
    }
}
current_block nvl_spine_rack {
    set_property RT_RACK_U 48 [get_cells pp1]
    set count [llength [get_cells -regexp {^spine[0-9]+$}]]
    for {set i 0} {$i < $count} {incr i} {
        set_property RT_RACK_U [expr {46-2*$i}] [get_cells [format {spine%d} $i]]
    }
}

current_block nvl_row {
    set racks [llength [get_cells -regexp {^RACK_[0-9]+$}]]
    for {set r 0} {$r < $racks} {incr r} {
        set rack [get_cells [format {RACK_%d} $r]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$r*600}] 0 0] $rack
    }
    set planes [llength [get_cells -regexp {^LEAF_PLANE_[0-9]+$}]]
    for {set p 0} {$p < $planes} {incr p} {
        set rack [get_cells [format {LEAF_PLANE_%d/LEAF_RACK_0} $p]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {($racks+$p)*600}] 0 0] $rack
    }
}
current_block nvl_spine_row {
    set_property RT_ROW [current_block] [get_cells SPINE_RACK_0]
    set_property RT_POSITION_MM {0 0 0} [get_cells SPINE_RACK_0]
}
current_block nvl_hall {
    set planes [llength [get_cells -regexp {^PLANE_[0-9]+$}]]
    for {set p 0} {$p < $planes} {incr p} {
        set row [get_cells [format {PLANE_%d/SPINE_ROW} $p]]
        set_property RT_POSITION_MM [list 0 0 [expr {2400*($p+1)}]] $row
    }
}

create_network_domain plane0
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^DC/HALL/ROW_0/RACK_[0-0]/gb200_tray_s[02]_[0-9]+/ethernet\[[01]\]$}] [get_domains plane0]
set_property RT_PLANE_FROM_DOMAIN [get_domains plane0] [create_plane plane0]
create_network_domain plane1
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^DC/HALL/ROW_0/RACK_[0-0]/gb200_tray_s[02]_[0-9]+/ethernet\[[23]\]$}] [get_domains plane1]
set_property RT_PLANE_FROM_DOMAIN [get_domains plane1] [create_plane plane1]
create_network_domain plane2
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^DC/HALL/ROW_0/RACK_[0-0]/gb200_tray_s[02]_[0-9]+/ethernet\[[45]\]$}] [get_domains plane2]
set_property RT_PLANE_FROM_DOMAIN [get_domains plane2] [create_plane plane2]
create_network_domain plane3
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^DC/HALL/ROW_0/RACK_[0-0]/gb200_tray_s[02]_[0-9]+/ethernet\[[67]\]$}] [get_domains plane3]
set_property RT_PLANE_FROM_DOMAIN [get_domains plane3] [create_plane plane3]
set iso_c [create_contract independent_planes]; set_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $iso_c; set_property RT_CONTRACT_DISJOINT {switch cable} $iso_c
